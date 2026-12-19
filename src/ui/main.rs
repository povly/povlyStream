//! Корневой view: состояние + вёрстка (сайдбар, вкладки, чат) + события.
//!
//! Паттерны gpui — `docs/gpui-kit.md`; разбор кода — `docs/ui.md`.
//! Сетевые события приходят из хаба через mpsc и применяются к
//! `AppState` в pump-задаче (никаких `.await` в render).

use gpui_kit::component::Icon;
use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::component::{
	button::{Button, ButtonVariants},
	input::{Input, InputState},
	label::Label,
	notification::NotificationType,
	WindowExt,
	IconName,
	TitleBar,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use tokio::sync::mpsc::Receiver;

use crate::app::{EmoteGlobal, HubGlobal, TokioGlobal};
use crate::chat::hub::{ConnectionKey, TransportFactory};
use crate::chat::models::ChatEvent;
use crate::chat::transport::MockTransport;
use crate::emotes::tokenize::EmoteDictionary;
use crate::state::{AppState, StateGlobal};
use crate::twitch::transport::TwitchIrcTransport;
use crate::ui::platforms::{LinkState, Platform};
use crate::ui::view_models::Tab;
use crate::ui::views::chat_panel::{messages_list, PanelColors};

/// Корневой view приложения.
pub struct BaseRender {
	/// Общее состояние (entity из `StateGlobal`).
	state: Entity<AppState>,
	/// Активная вкладка-фильтр.
	tab: Tab,
	/// Режим «только чат»: сайдбар и вкладки скрыты.
	chat_only: bool,
	/// Хендл окна — для уведомлений из pump-задачи (AsyncApp → update_window).
	window_handle: AnyWindowHandle,
	/// Поле ввода сообщения (ленивое: нужен `window`).
	message_input: Option<Entity<InputState>>,
	/// Поля «канал» каждой платформы (ленивые).
	channel_inputs: [Option<Entity<InputState>>; Platform::ALL.len()],
	/// Состояние чатового скроллера (виртуализация + скроллбар + follow-tail,
	/// Task 15.4).
	chat_scroller: Entity<MessageScrollerState>,
	/// Сколько prune'ов истории скроллер уже знает (Task 15.6).
	synced_pruned: usize,
}

impl BaseRender {
	/// Создание корневого view; здесь же стартует UI-pump — задача,
	/// перекладывающая события хаба в состояние + уведомления
	/// (паттерн gpui: docs/gpui-kit.md §4).
	pub fn new(
		event_rx: Receiver<ChatEvent>,
		window_handle: AnyWindowHandle,
		cx: &mut Context<Self>,
	) -> Self {
		cx.spawn(async move |_this, cx| {
			let mut event_rx = event_rx;
			let tokio_handle = cx
				.update(|app| app.global::<TokioGlobal>().0.handle().clone());
			while let Some(event) = event_rx.recv().await {
				cx.update(|app| {
					let state = app.global::<StateGlobal>().state.clone();
					state.update(app, |s, s_cx| {
						s.apply(&event);
						s_cx.notify();
					});
				});

				// Канальные наборы смайлов (Task 15.7): pump узнал Twitch
				// user id нового канала — фоново грузим канальные наборы
				// BTTV/7TV/FFZ и вливаем в словарь (канальные коды
				// перезаписывают глобальные), история пересобирается.
				let pending_ids = cx.update(|app| {
					let state = app.global::<StateGlobal>().state.clone();
					state.update(app, |s, _| s.take_pending_channel_ids())
				});
				let pending_count = pending_ids.len();
				if !pending_ids.is_empty() {
					let (cache, providers) = cx.update(|app| {
						let emotes = app.global::<EmoteGlobal>();
						(emotes.cache.clone(), emotes.providers.clone())
					});
					let sets = tokio_handle
						.spawn(async move {
							let mut all = Vec::new();
							for user_id in &pending_ids {
								all.extend(
									crate::emotes::load_channel_sets(
										cache.clone(),
										providers.clone(),
										user_id,
									)
									.await,
								);
							}
							all
						})
						.await
						.unwrap_or_default();
					if !sets.is_empty() {
						cx.update(|app| {
							let state = app.global::<StateGlobal>().state.clone();
							state.update(app, |s, s_cx| {
								let mut dict = s.emote_dictionary.clone();
								dict.extend_from_sets(&sets);
								s.set_emote_dictionary(dict);
								s_cx.notify();
							});
						});
						tracing::debug!(
							channels = pending_count,
							sets = sets.len(),
							"[app.pump] канальные наборы загружены"
						);
					}
				}
				// Уведомления о смене жизненного цикла — справа сверху.
				let note = match &event {
					ChatEvent::Connected { platform, channel } => Some((
						NotificationType::Success,
						format!("Подключено: {}#{}", platform.label(), channel),
					)),
					ChatEvent::Disconnected { platform, channel } => Some((
						NotificationType::Warning,
						format!("Отключено: {}#{}", platform.label(), channel),
					)),
					_ => None,
				};
				if let Some((kind, text)) = note {
					let _ = cx.update_window(window_handle, |_, window, cx| {
						window.push_notification((kind, text), cx);
					});
				}
			}
			tracing::warn!("[app.pump] канал событий закрыт — pump остановлен");
		})
		.detach();

		// Фоновая загрузка глобальных наборов смайлов (BTTV/7TV/FFZ):
		// кеш → сеть, словарь токенизатора — в состояние для рендера.
		// Сеть — в tokio-рантайме (docs/gpui-kit.md §4: без .await в render).
		// Retry с backoff (Task 15.6): сеть могла быть недоступна при старте.
		let (cache, providers) = {
			let emotes = cx.global::<EmoteGlobal>();
			(emotes.cache.clone(), emotes.providers.clone())
		};
		let tokio_handle = cx.global::<TokioGlobal>().0.handle().clone();
		cx.spawn(async move |_this, cx| {
			let dictionary = tokio_handle
				.spawn(async move {
					let mut attempt = 0usize;
					loop {
						let dict = crate::emotes::bootstrap_dictionary(
							cache.clone(),
							providers.clone(),
						)
						.await;
						if !dict.is_empty() || attempt >= 2 {
							break dict;
						}
						let backoff = [15, 30][attempt.min(1)];
						tracing::warn!(
							"[app.emotes] словарь пуст — повтор через {backoff}с (попытка {})",
							attempt + 2
						);
						tokio::time::sleep(std::time::Duration::from_secs(backoff)).await;
						attempt += 1;
					}
				})
				.await
				.unwrap_or_else(|err| {
					tracing::error!("[app.emotes] задача загрузки смайлов упала: {err}");
					EmoteDictionary::empty()
				});
			cx.update(|app| {
				let state = app.global::<StateGlobal>().state.clone();
				state.update(app, |s, s_cx| {
					s.set_emote_dictionary(dictionary);
					s_cx.notify();
				});
			});
			tracing::debug!("[app.emotes] глобальные наборы загружены, словарь применён");
		})
		.detach();

		let chat_scroller = cx
			.new(|cx| MessageScrollerState::new(0, cx).with_alignment(ListAlignment::Bottom));

		Self {
			state: cx.global::<StateGlobal>().state.clone(),
			tab: Tab::All,
			chat_only: false,
			window_handle,
			message_input: None,
			channel_inputs: Default::default(),
			chat_scroller,
			synced_pruned: 0,
		}
	}

	/// Счётчик онлайна «онлайн: N/4».
	fn online_counter(&self, cx: &Context<Self>) -> String {
		let online = self
			.state
			.read(cx)
			.links
			.iter()
			.filter(|l| **l == LinkState::Online)
			.count();
		format!("онлайн: {online}/{}", Platform::ALL.len())
	}
}

impl Render for BaseRender {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		// 1. Ленивые инпуты: InputState требует window, который есть только здесь.
		if self.message_input.is_none() {
			self.message_input = Some(cx.new(|cx| {
				InputState::new(window, cx).placeholder("Сообщение…")
			}));
		}
		for (idx, platform) in Platform::ALL.iter().enumerate() {
			if self.channel_inputs[idx].is_none() {
				self.channel_inputs[idx] = Some(cx.new(|cx| {
					InputState::new(window, cx).placeholder(platform.placeholder())
				}));
			}
		}

		// 2. Handle на себя для замыканий (клон живёт в дереве элементов).
		let view = cx.entity();

		// 3. Цвета активной темы.
		let theme_colors = &cx.theme().colors;
		let panel = PanelColors {
			background: theme_colors.background,
			border: theme_colors.border,
			foreground: theme_colors.foreground,
		};

		// 4. Сайдбар: карточки платформ (точка статуса + поле канала + кнопка).
		let mut sidebar = div()
			.flex()
			.flex_col()
			.gap_2()
			.p_2()
			.child(Label::new("Мультичат"))
			.child(div().text_color(panel.foreground).child(self.online_counter(cx)));

		for (idx, platform) in Platform::ALL.iter().enumerate() {
			let link = self.state.read(cx).links[idx];
			let input = self.channel_inputs[idx].clone().expect("инпуты созданы выше");

			let status_row = div()
				.flex()
				.flex_row()
				.items_center()
				.gap_1()
				.child(
					// Иконка платформы в фирменном цвете (Task 15.9).
					svg()
						.path(platform.icon_path())
						.text_color(rgb(platform.color()))
						.size(px(16.)),
				)
				.child(Label::new(platform.label()))
				.child(div().text_color(panel.border).child(link.label()));

			let connect = connect_button(view.clone(), idx, *platform, link, input.clone());

			sidebar = sidebar.child(
				div()
					.flex()
					.flex_col()
					.gap_1()
					.p_1()
					.border_1()
					.border_color(panel.border)
					.rounded_md()
					.child(status_row)
					.child(Input::new(&input))
					.child(connect),
			);
		}

		// 5. Вкладки: «Все» + по платформе; активная — с подчёркиванием.
		// В режиме «только чат» вкладки скрыты.
		let mut tabs = div().flex().flex_row().gap_1().p_2();
		let all_tabs = [Tab::All]
			.into_iter()
			.chain(Platform::ALL.iter().map(|p| Tab::Channel(*p)));
		for tab in all_tabs {
			tabs = tabs.child(tab_button(view.clone(), tab, self.tab));
		}

		// 6. Список сообщений: MessageScroller — виртуализация (Task 15.3)
		// + видимая полоса прокрутки (Task 15.4). Синхронизация количества
		// строк и prune'ов головы истории (Task 15.6).
		let (visible_count, pruned_total) = {
			let s = self.state.read(cx);
			(
				s.messages.iter().filter(|m| self.tab.matches(m.platform)).count(),
				s.pruned_total(),
			)
		};
		if visible_count > 0 {
			let dropped = pruned_total.saturating_sub(self.synced_pruned);
			self.chat_scroller.update(cx, |s, scx| {
				let old = s.item_count();
				if dropped > 0 && dropped >= old {
					// Голова уехала дальше, чем знает список — пересборка.
					s.reset(visible_count, scx);
					s.scroll_to_end(scx);
				} else {
					if dropped > 0 {
						s.splice(0..dropped, 0, scx);
					}
					let now = s.item_count();
					if visible_count > now {
						s.append(visible_count - now, scx);
					} else if visible_count < now {
						s.reset(visible_count, scx);
						s.scroll_to_end(scx);
					}
				}
			});
			self.synced_pruned = pruned_total;
		}
		let list = messages_list(self.state.read(cx), self.tab, &panel, &self.chat_scroller);

		// 7. Поле ввода + отправка.
		let message_input = self.message_input.clone().expect("инпут создан выше");
		let send = {
			let view = view.clone();
			let input = message_input.clone();
			Button::new("send-message")
				.primary()
				.label("Отправить")
				.on_click(move |_, window, cx| {
					let text = input.read(cx).value().trim().to_string();
					if text.is_empty() {
						return;
					}
					let handle = cx.global::<TokioGlobal>().0.handle().clone();
					let keys: Vec<ConnectionKey> =
						cx.global::<HubGlobal>().hub.lock().unwrap().connections();
					let targets = keys.len();

					// Честное эхо (Task 15.6): сначала отправляем, потом
					// показываем сообщение со статусом доставки.
					let mut delivered = 0usize;
					{
						let hub = cx.global::<HubGlobal>().hub.lock().unwrap();
						handle.block_on(async {
							for key in keys {
								match hub.send(&key, text.clone()).await {
									Ok(()) => delivered += 1,
									Err(err) => tracing::warn!(
										"[app] отправка в {} не удалась: {err}",
										key.label()
									),
								}
							}
						});
					}
					let author = if targets == 0 {
						"вы (нет подключения)"
					} else if delivered == 0 {
						"вы (не отправлено)"
					} else {
						"вы"
					};

					view.update(cx, |root, rcx| {
						let echo_platform = match root.tab {
							Tab::Channel(p) => p,
							Tab::All => Platform::Twitch,
						};
						root.state.update(rcx, |s, s_cx| {
							s.push_view(echo_platform, author.to_owned(), String::new(), None, None, text.clone(), false, Vec::new());
							s_cx.notify();
						});
					});

					input.update(cx, |s, s_cx| s.set_value("", window, s_cx));
				})
		};

		let composer = div()
			.flex()
			.flex_row()
			.gap_2()
			.p_2()
			.child(div().flex_1().child(Input::new(&message_input)))
			.child(send);

		// 8. Чат-область: список + поле ввода (в «только чат» — на всю ширину).
		let chat_area = div()
			.flex()
			.flex_col()
			.flex_1()
			.min_h_0()
			.child(if self.chat_only { div() } else { tabs })
			.child(list)
			.child(composer);

		// 9. TitleBar: заголовок + тумблер «только чат» (иконка меняется)
		// + кнопка настроек. Контролы окна (закрыть/растянуть) рисует gpui-kit.
		let view_toggle = view.clone();
		let title_bar = TitleBar::new()
			.child(Label::new("povly-stream"))
			.child(div().flex_1())
			.child(
				Button::new("toggle-chat-only")
					.icon(if self.chat_only {
						IconName::PanelRightOpen
					} else {
						IconName::PanelRightClose
					})
					.on_click(move |_, _window, cx| {
						view_toggle.update(cx, |root, rcx| {
							root.chat_only = !root.chat_only;
							tracing::debug!("[app.ui] режим «только чат»: {}", root.chat_only);
							rcx.notify();
						});
					}),
			)
			.child(
				Button::new("open-settings")
					.icon(IconName::Settings)
					.on_click(move |_, _window, cx| {
						crate::ui::settings::open_settings_window(cx);
					}),
			);

		// 10. Корень: TitleBar → (сайдбар? + чат-область).
		let body = div()
			.flex()
			.flex_row()
			.flex_1()
			.min_h_0()
			.child(if self.chat_only { div() } else { sidebar.w(px(300.)) })
			.child(chat_area);

		div()
			.flex()
			.flex_col()
			.size_full()
			.child(title_bar)
			.child(body)
	}
}

/// Кнопка подключения/отключения платформы. Точка старта транспорта —
/// перевод в `LinkState::Connecting` (docs/ui.md §9).
fn connect_button(
	view: Entity<BaseRender>,
	idx: usize,
	platform: Platform,
	link: LinkState,
	input: Entity<InputState>,
) -> Button {
	match link {
		LinkState::Online => Button::new(format!("disconnect-{idx}"))
			.danger()
			.label("Отключить")
			.on_click(move |_, window, cx| {
				let key = ConnectionKey::new(platform, input.read(cx).value().trim());
				view.update(cx, |root, rcx| {
					root.state.update(rcx, |s, s_cx| {
						// Честное состояние: именно «отключаемся», а не «подключение».
						s.links[idx] = LinkState::Disconnecting;
						s_cx.notify();
					});
				});
				let handle = cx.global::<TokioGlobal>().0.handle().clone();
				let mut hub = cx.global::<HubGlobal>().hub.lock().unwrap();
				let result = handle.block_on(async { hub.disconnect(&key).await });
				drop(hub);
				match result {
					Ok(()) => {
						window.push_notification(
							(NotificationType::Info, format!("Отключаемся от {}…", platform.label())),
							cx,
						);
						// Событие Disconnected от задачи связи переведёт в Offline.
					}
					Err(err) => {
						tracing::warn!("[app] отключение не удалось: {err}");
						view.update(cx, |root, rcx| {
							root.state.update(rcx, |s, s_cx| {
								s.links[idx] = LinkState::Offline;
								s_cx.notify();
							});
						});
						window.push_notification(
							(NotificationType::Error, format!("Не удалось отключиться: {err}")),
							cx,
						);
					}
				}
			}),
		// Отмена подключения (запрос пользователя 2026-12-18): во время
		// Connecting кнопка — «Отключить» с disconnect-логикой. Хаб
		// поддерживает Disconnect в offline-фазе (handle_cmd_while_offline):
		// задача связи обработает команду в очереди и закроется сама.
		LinkState::Connecting => Button::new(format!("connect-{idx}"))
			.danger()
			.label("Отключить")
			.on_click(move |_, window, cx| {
				let key = ConnectionKey::new(platform, input.read(cx).value().trim());
				tracing::info!("[app] отмена подключения {}", key.label());
				let handle = cx.global::<TokioGlobal>().0.handle().clone();
				let mut hub = cx.global::<HubGlobal>().hub.lock().unwrap();
				let result = handle.block_on(async { hub.disconnect(&key).await });
				drop(hub);
				// Точка в Offline независимо от ответа: задача связи
				// закроется по команде; парный Disconnected придёт из хаба.
				view.update(cx, |root, rcx| {
					root.state.update(rcx, |s, s_cx| {
						s.links[idx] = LinkState::Offline;
						s_cx.notify();
					});
				});
				if let Err(err) = result {
					tracing::warn!("[app] отмена подключения: {err}");
					window.push_notification(
						(NotificationType::Warning, format!("Остановка: {err}")),
						cx,
					);
				}
			}),
		LinkState::Disconnecting => Button::new(format!("connect-{idx}")).label("Отключение…"),
		_ => Button::new(format!("connect-{idx}"))
			.primary()
			.label("Подключить")
			.on_click(move |_, window, cx| {
				let channel = input.read(cx).value().trim().to_string();
				if channel.is_empty() {
					tracing::warn!("[app] пустое поле канала: {}", platform.label());
					window.push_notification(
						(NotificationType::Warning, "Укажите канал для подключения"),
						cx,
					);
					return;
				}
				let key = ConnectionKey::new(platform, channel.clone());
				let factory = transport_factory(platform, &channel);

				view.update(cx, |root, rcx| {
					root.state.update(rcx, |s, s_cx| {
						s.links[idx] = LinkState::Connecting;
						s_cx.notify();
					});
				});
				tracing::info!("[app] запуск подключения {}#{}", platform.label(), channel);
				window.push_notification(
					(NotificationType::Info, format!("Подключаемся к {}#{channel}…", platform.label())),
					cx,
				);

				let handle = cx.global::<TokioGlobal>().0.handle().clone();
				let mut hub = cx.global::<HubGlobal>().hub.lock().unwrap();
				let result = handle.block_on(async { hub.connect(key, factory).await });
				drop(hub);
				if let Err(err) = result {
					tracing::error!("[app] подключение не удалось: {err}");
					// Возврат в Offline — иначе точка навсегда «подключение…».
					view.update(cx, |root, rcx| {
						root.state.update(rcx, |s, s_cx| {
							s.links[idx] = LinkState::Offline;
							s_cx.notify();
						});
					});
					window.push_notification(
						(NotificationType::Error, format!("Не удалось подключиться: {err}")),
						cx,
					);
				}
			}),
	}
}

/// Кнопка вкладки с активным подчёркиванием.
fn tab_button(view: Entity<BaseRender>, tab: Tab, active: Tab) -> Div {
	// Вкладка канала — с иконкой платформы (Task 15.9); «Все» — без.
	let button = match tab {
		Tab::All => Button::new(format!("tab-{}", tab.label())).label(tab.label()),
		Tab::Channel(p) => Button::new(format!("tab-{}", tab.label()))
			.icon(Icon::default().path(p.icon_path()))
			.label(tab.label()),
	};
	// Активная вкладка — сама кнопка в активном стиле (Task 15.9):
	// не подчёркивание, а состояние кнопки.
	let button = if tab == active {
		button.primary()
	} else {
		button
	};
	let button = button.on_click(move |_, _window, cx| {
			view.update(cx, |root, rcx| {
				root.tab = tab;
				// При смене вкладки показываем свежие сообщения хвоста.
				root.chat_scroller.update(rcx, |s, scx| {
					s.scroll_to_end(scx);
				});
				rcx.notify();
			});
		});

	div().flex().flex_col().child(button)
}

/// Фабрика транспорта по платформе: Twitch — реальный IRC-транспорт;
/// остальные — мок с демо-скриптом, чтобы UI был живым до их фаз плана.
fn transport_factory(platform: Platform, channel: &str) -> TransportFactory {
	match platform {
		Platform::Twitch => Box::new(|| Box::new(TwitchIrcTransport::new())),
		Platform::YouTube => {
			tracing::debug!("[app.ui] фабрика: реальный innertube-транспорт YouTube");
			// Default = new() с expect: сборка reqwest-клиента практически
			// не может упасть (TLS-инициализация).
			Box::new(|| Box::new(crate::youtube::transport::YouTubeChatTransport::default()))
		}
		Platform::Kick => {
			tracing::debug!("[app.ui] фабрика: реальный Pusher-транспорт Kick");
			Box::new(|| Box::new(crate::kick::transport::KickChatTransport::new()))
		}
		other => {
			let channel = channel.to_owned();
			Box::new(move || {
				Box::new(MockTransport::new(vec![
					ChatEvent::System {
						platform: other,
						channel: channel.clone(),
						text: format!("{}: демо-режим (транспорт появится в следующих фазах плана)", other.label()),
					},
					ChatEvent::Message(
						crate::chat::models::ChatMessage::new(
							other,
							channel.clone(),
							crate::chat::models::Author {
								id: "demo".to_owned(),
								login: "demo".to_owned(),
								display: "DemoBot".to_owned(),
								badges: Vec::new(),
								color: None,
							},
							"демо-сообщение мок-транспорта",
						)
						.expect("демо-сообщение валидно"),
					),
				]))
			})
		}
	}
}
