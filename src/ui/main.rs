//! Корневой view: состояние + вёрстка (сайдбар, вкладки, чат) + события.
//!
//! Паттерны gpui — `docs/gpui-kit.md`; разбор кода — `docs/ui.md`.
//! Сетевые события приходят из хаба через mpsc и применяются к
//! `AppState` в pump-задаче (никаких `.await` в render).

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

use crate::app::{HubGlobal, TokioGlobal};
use crate::chat::hub::{ConnectionKey, TransportFactory};
use crate::chat::models::ChatEvent;
use crate::chat::transport::MockTransport;
use crate::state::{AppState, ChatMessageView, StateGlobal};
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
			while let Some(event) = event_rx.recv().await {
				cx.update(|app| {
					let state = app.global::<StateGlobal>().state.clone();
					state.update(app, |s, s_cx| {
						s.apply(&event);
						s_cx.notify();
					});
				});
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

		Self {
			state: cx.global::<StateGlobal>().state.clone(),
			tab: Tab::All,
			chat_only: false,
			window_handle,
			message_input: None,
			channel_inputs: Default::default(),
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
				.child(div().size(px(8.)).rounded_full().bg(rgb(link.color())))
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

		// 6. Список сообщений (фильтрация — при построении дерева).
		let list = messages_list(&self.state.read(cx), self.tab, &panel);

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

					// Эхо-сообщение в список (MVP: реальная отправка появится
					// в фазе авторизации; адаптеры залогируют Unsupported).
					view.update(cx, |root, rcx| {
						let echo_platform = match root.tab {
							Tab::Channel(p) => p,
							Tab::All => Platform::Twitch,
						};
						root.state.update(rcx, |s, s_cx| {
							s.messages.push(ChatMessageView {
								platform: echo_platform,
								author: "вы".to_owned(),
								color: None,
								text: text.clone(),
								time: ChatMessageView::now_hhmm(),
								system: false,
							});
							s_cx.notify();
						});
					});

					{
						let hub = cx.global::<HubGlobal>().hub.lock().unwrap();
						handle.block_on(async {
							for key in keys {
								if let Err(err) = hub.send(&key, text.clone()).await {
									tracing::warn!("[app] отправка в {} не удалась: {err}", key.label());
								}
							}
						});
					} // guard хаба отпущен до мутации cx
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
			.child(list.flex_1())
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
		_ => Button::new(format!("connect-{idx}"))
			.primary()
			.label(if link == LinkState::Connecting {
				"Подключение…"
			} else if link == LinkState::Disconnecting {
				"Отключение…"
			} else {
				"Подключить"
			})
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
	let underline_color = match tab {
		Tab::All => 0x808080,
		Tab::Channel(p) => p.color(),
	};
	let is_active = tab == active;

	let button = Button::new(format!("tab-{}", tab.label()))
		.label(tab.label())
		.on_click(move |_, _window, cx| {
			view.update(cx, |root, rcx| {
				root.tab = tab;
				rcx.notify();
			});
		});

	let underline = if is_active {
		div().h(px(2.)).bg(rgb(underline_color))
	} else {
		div().h(px(2.))
	};

	div().flex().flex_col().child(button).child(underline)
}

/// Фабрика транспорта по платформе: Twitch — реальный IRC-транспорт;
/// остальные — мок с демо-скриптом, чтобы UI был живым до их фаз плана.
fn transport_factory(platform: Platform, channel: &str) -> TransportFactory {
	match platform {
		Platform::Twitch => Box::new(|| Box::new(TwitchIrcTransport::new())),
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
