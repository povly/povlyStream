//! Корневой view: состояние + вёрстка (сайдбар, вкладки, чат) + события.
//!
//! Паттерны gpui — `docs/gpui-kit.md`; разбор кода — `docs/ui.md`.
//! Сетевые события приходят из хаба через mpsc и применяются к
//! `AppState` в pump-задаче (никаких `.await` в render).

use gpui_kit::component::Icon;
use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::component::{
	IconName, TitleBar, WindowExt,
	button::{Button, ButtonVariants},
	input::{Input, InputState},
	label::Label,
	notification::NotificationType,
};
use std::collections::HashSet;
use std::sync::Arc;

use futures::FutureExt as _;
use rust_i18n::t;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::*;

use tokio::sync::mpsc::Receiver;

use crate::app::{EmoteGlobal, HelixGlobal, HubGlobal, TokioGlobal};
use crate::chat::hub::{ConnectionKey, HubError, TransportFactory};
use crate::chat::models::ChatEvent;
use crate::emotes::tokenize::EmoteDictionary;
use crate::state::{AppState, StateGlobal, StreamStatus};
use crate::twitch::transport::TwitchIrcTransport;
use crate::ui::platforms::{LinkState, Platform};
use crate::ui::view_models::Tab;
use crate::ui::views::chat_panel::{PanelColors, messages_list};

/// Корневой view приложения.
pub struct BaseRender {
	/// Общее состояние (entity из `StateGlobal`).
	state: Entity<AppState>,
	/// Активная вкладка-фильтр.
	tab: Tab,
	/// Режим «только чат»: сайдбар и вкладки скрыты.
	chat_only: bool,
	/// Поле ввода сообщения (ленивое: нужен `window`).
	message_input: Option<Entity<InputState>>,
	/// Поля «канал» каждой платформы (ленивые).
	channel_inputs: [Option<Entity<InputState>>; Platform::ALL.len()],
	/// Состояние чатового скроллера (виртуализация + скроллбар + follow-tail,
	/// Task 15.4).
	chat_scroller: Entity<MessageScrollerState>,
	/// Профиль Kick-канала для шапки вкладки (Task 15): титул, фолловеры,
	/// live. Грузится фоново при подключении Kick; `None` — нет данных.
	kick_profile: Option<crate::kick::api::KickChannelProfile>,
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
			let tokio_handle = cx.update(|app| app.global::<TokioGlobal>().0.handle().clone());
			// Task 5: дедупликация параллельных загрузок одного канала —
			// pump спавнит загрузки, не дожидаясь их завершения.
			let emote_loads_in_flight: Arc<std::sync::Mutex<HashSet<String>>> = Arc::default();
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
				// Task 5: загрузка спавнится без .await в pump-цикле —
				// дренаж событий не останавливается (худший случай без
				// фикса — 3 провайдера × 15 c timeout на канал).
				let pending_ids = cx.update(|app| {
					let state = app.global::<StateGlobal>().state.clone();
					state.update(app, |s, _| s.take_pending_channel_ids())
				});
				// Отдельное имя (не shadowing-move `pending_ids`): после
				// условного перемещения в блоке компилятор считает значение
				// возможно-перемещённым (panic-путь lock), и повторное
				// использование (бейджи ниже) не компилируется.
				let new_ids: Vec<String> = {
					let mut guard = emote_loads_in_flight.lock().unwrap();
					pending_ids
						.into_iter()
						.filter(|id| guard.insert(id.clone()))
						.collect()
				};
				let pending_count = new_ids.len();
				if !new_ids.is_empty() {
					let (cache, providers) = cx.update(|app| {
						let emotes = app.global::<EmoteGlobal>();
						(emotes.cache.clone(), emotes.providers.clone())
					});
					let inflight = emote_loads_in_flight.clone();
					// Клоны для задачи: хендл нужен pump-циклу на следующих
					// итерациях, ids — для снятия in-flight после завершения.
					let load_handle = tokio_handle.clone();
					let load_ids = new_ids.clone();
					cx.spawn(async move |cx| {
						// Свой клон для внутренней задачи: inner async move
						// захватывает по значению, и общий load_ids тогда
						// недоступен снаружи (снятие in-flight ниже).
						let inner_ids = load_ids.clone();
						let sets = load_handle
							.spawn(async move {
								let mut all = Vec::new();
								for user_id in &inner_ids {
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
							.await;
						// Task 5: паника/отмена задачи — WARN, не пустой дефолт
						// (unwrap_or_default глотал причину).
						let sets = match sets {
							Ok(sets) => sets,
							Err(err) => {
								tracing::warn!("[ui.emotes] задача загрузки наборов упала: {err}");
								Vec::new()
							}
						};
						{
							let mut guard = inflight.lock().unwrap();
							// load_ids — клон new_ids, уже захваченный этим
							// замыканием: повторный захват new_ids move'ом
							// лишил бы pump-цикл значения (бейджи ниже).
							for id in &load_ids {
								guard.remove(id);
							}
						}
						if sets.is_empty() {
							return;
						}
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
					})
					.detach();
				}

				// Живой каталог сезонных бейджей (запрос 2026-12-21): один
				// fetch на сессию — пока каталог в состоянии пуст. Без
				// Helix-токена это единственный источник картинок сезонных
				// бейджей; офлайн — встроенный срез в бинарнике.
				let catalog_empty = cx.update(|app| {
					app.global::<StateGlobal>()
						.state
						.read(app)
						.runtime_badges()
						.is_empty()
				});
				if catalog_empty {
					let fetch_handle = tokio_handle.clone();
					cx.spawn(async move |cx| {
						let outcome = fetch_handle
							.spawn(
								async move { crate::twitch::badges_catalog::fetch_runtime().await },
							)
							.await;
						let catalog = match outcome {
							Ok(Some(catalog)) => {
								tracing::info!(
									sets = catalog.len(),
									"[app.pump] живой каталог сезонных бейджей загружен"
								);
								catalog
							}
							Ok(None) => {
								tracing::warn!(
									"[app.pump] живой каталог сезонных бейджей пуст — смена формата?"
								);
								return;
							}
							Err(err) => {
								tracing::warn!(
									"[app.pump] живой каталог сезонных бейджей не скачан: {err}"
								);
								return;
							}
						};
						cx.update(|app| {
							let state = app.global::<StateGlobal>().state.clone();
							state.update(app, |s, s_cx| {
								s.set_runtime_badges(catalog);
								s_cx.notify();
							});
						});
					})
					.detach();
				}

				// Наборы бейджей Twitch (Task 18, `chat/badges/*`) для тех
				// же новых каналов + глобальные один раз. Без токена —
				// деградация (бейджи без картинок), не ошибка: чат работает.
				let badge_credentials = cx.update(|app| app.global::<HelixGlobal>().credentials());
				if let Some(credentials) = badge_credentials {
					let http = cx.update(|app| app.global::<HelixGlobal>().http());
					let badge_ids = new_ids.clone();
					let badge_handle = tokio_handle.clone();
					cx.spawn(async move |cx| {
						let outcome = badge_handle
							.spawn(async move {
								let client = crate::twitch::helix::HelixClient::with_client(
									http,
									(*credentials).clone(),
								);
								let mut channels = Vec::new();
								for id in &badge_ids {
									match client.channel_chat_badges(id).await {
										Ok(sets) => channels.push((id.clone(), sets)),
										Err(err) => tracing::warn!(
											channel_id = %id,
											%err,
											"[twitch.helix] бейджи канала не получены"
										),
									}
								}
								let global = match client.global_chat_badges().await {
									Ok(sets) => sets,
									Err(err) => {
										tracing::warn!(
											%err,
											"[twitch.helix] глобальные бейджи не получены"
										);
										Vec::new()
									}
								};
								(channels, global)
							})
							.await;
						let (channels, global) = match outcome {
							Ok(result) => result,
							Err(err) => {
								tracing::warn!(
									"[twitch.helix] задача загрузки бейджей упала: {err}"
								);
								return;
							}
						};
						if channels.is_empty() && global.is_empty() {
							return;
						}
						cx.update(|app| {
							let state = app.global::<StateGlobal>().state.clone();
							state.update(app, |s, s_cx| {
								if !global.is_empty() {
									s.set_global_badges(global);
								}
								for (channel_id, sets) in channels {
									s.set_channel_badges(&channel_id, sets);
								}
								s_cx.notify();
							});
						});
						tracing::debug!("[app.pump] наборы бейджей загружены");
					})
					.detach();
				} else {
					tracing::debug!(
						"[app.pump] токен Helix не настроен — бейджи Twitch без картинок"
					);
				}
				// Уведомления о смене жизненного цикла — справа сверху.
				let note = match &event {
					ChatEvent::Connected { platform, channel } => Some((
						NotificationType::Success,
						t!(
							"main.notif.connected",
							platform = platform.label(),
							channel = channel
						),
					)),
					ChatEvent::Disconnected { platform, channel } => Some((
						NotificationType::Warning,
						t!(
							"main.notif.disconnected",
							platform = platform.label(),
							channel = channel
						),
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
						let dict =
							crate::emotes::bootstrap_dictionary(cache.clone(), providers.clone())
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

		let chat_scroller =
			cx.new(|cx| MessageScrollerState::new(0, cx).with_alignment(ListAlignment::Bottom));

		Self {
			state: cx.global::<StateGlobal>().state.clone(),
			tab: Tab::All,
			chat_only: false,
			message_input: None,
			channel_inputs: Default::default(),
			chat_scroller,
			kick_profile: None,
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
		t!("main.online", count = online, total = Platform::ALL.len()).to_string()
	}
}

impl Render for BaseRender {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		// 1. Ленивые инпуты: InputState требует window, который есть только здесь.
		if self.message_input.is_none() {
			self.message_input =
				Some(cx.new(|cx| {
					InputState::new(window, cx).placeholder(t!("main.input.placeholder"))
				}));
		}
		for (idx, platform) in Platform::ALL.iter().enumerate() {
			if self.channel_inputs[idx].is_none() {
				self.channel_inputs[idx] = Some(
					cx.new(|cx| InputState::new(window, cx).placeholder(platform.placeholder())),
				);
			}
		}

		// 2. Handle на себя для замыканий (клон живёт в дереве элементов).
		let view = cx.entity();

		// 3. Цвета активной темы.
		let theme_colors = &cx.theme().colors;
		let panel = PanelColors::from_theme(theme_colors);

		// 4. Сайдбар: счётчик + ПРОКРУЧИВАЕМЫЙ список карточек платформ.
		// Платформы будут добавляться (мультиплатформенный мультичат) —
		// список обязан скроллиться, а не растягивать окно. Скролл-контейнер
		// в gpui требует .id() (docs/gpui-kit.md §7) и цепочку flex_1/min_h_0.
		let mut platform_list = div()
			.id("platform-list")
			.flex()
			.flex_col()
			.gap_2()
			.flex_1()
			.min_h_0()
			.overflow_y_scroll();

		for (idx, platform) in Platform::ALL.iter().enumerate() {
			let link = self.state.read(cx).links[idx];
			let input = self.channel_inputs[idx]
				.clone()
				.expect("инпуты созданы выше");

			// Цвет статуса — семантика активной темы (не хардкод):
			// офлайн — muted (читаем и на светлой, и на тёмной),
			// подключение/отключение — base.yellow, онлайн — base.green.
			// Раньше текст красился panel.border — у тёмных тем он
			// сливается с фоном, и «офлайн» был нечитаем.
			let status_color = match link {
				LinkState::Online => theme_colors.green,
				LinkState::Connecting | LinkState::Disconnecting => theme_colors.yellow,
				LinkState::Offline => theme_colors.muted_foreground,
			};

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
				.child(div().text_color(status_color).child(link.label()));

			let connect = connect_button(view.clone(), idx, *platform, link, input.clone());

			platform_list = platform_list.child(
				div()
					.flex()
					.flex_col()
					.gap_1()
					.p_1()
					.border_1()
					.border_color(panel.border)
					.rounded_md()
					.child(status_row)
					// Инпут заблокирован, пока связь активна (фидбек
					// 2026-12-22): иначе можно поменять канал и подключить
					// новый, потеряв старое соединение. Редактирование —
					// только после disconnect.
					.child(Input::new(&input).disabled(link != LinkState::Offline))
					.child(connect),
			);
		}

		let sidebar = div()
			.flex()
			.flex_col()
			.gap_2()
			.p_2()
			.h_full()
			.min_h_0()
			.child(
				div()
					.text_color(panel.foreground)
					.child(self.online_counter(cx)),
			)
			.child(platform_list);

		// 5. Вкладки: «Все» + по платформе; активная — с подчёркиванием.
		// В режиме «только чат» вкладки скрыты. Горизонтальный скролл
		// (фидбек 2026-12-22): на узком окне 6 кнопок не влезают —
		// прокручиваются вбок со скроллбаром вместо выезда за границы.
		let mut tabs = div().flex().flex_row().gap_1().p_2();
		let all_tabs = [Tab::All]
			.into_iter()
			.chain(Platform::ALL.iter().map(|p| Tab::Channel(*p)));
		for tab in all_tabs {
			// Task 14: live-статус стрима платформы — для бейджа вкладки.
			let live = match &tab {
				Tab::Channel(p) => self.state.read(cx).live[p.index()],
				Tab::All => None,
			};
			tabs = tabs.child(tab_button(view.clone(), tab, self.tab, live));
		}
		let tabs = div()
			.id("tabs-scroll")
			.min_w_0()
			.overflow_x_scrollbar()
			.child(tabs);

		// Task 15: профиль Kick-канала — строка-шапка под вкладками
		// (титул, фолловеры, live), только на активной Kick-вкладке.
		// Lucide-иконки users/radio вместо эмодзи 👥/🔴 (запрос
		// 2026-12-22); live — фирменный зелёный Kick, закреплён справа
		// и не сжимается, левая часть переносится и сжимается
		// (фидбек 2026-12-22: в узком окне шапка вылезала за границы).
		let kick_header = if self.tab == Tab::Channel(Platform::Kick) {
			self.kick_profile.as_ref().map(|profile| {
				let title = profile.title.clone().unwrap_or_default();
				let followers = profile.followers_count;
				let is_live = profile.is_live;

				// Левая часть: титул словами (перенос, как в чате) +
				// фолловеры; сжимается в узком окне (min_w_0 + flex_1).
				let mut left = div()
					.flex()
					.flex_row()
					.flex_wrap()
					.items_center()
					.gap_1()
					.flex_1()
					.min_w_0();
				for word in title.split_whitespace() {
					left = left.child(word.to_owned());
				}
				if let Some(n) = followers {
					left = left
						.child(svg().path("icons/users.svg").size(px(12.)))
						.child(format!("{n}"));
				}

				let mut row = div()
					.flex()
					.flex_row()
					.items_center()
					.gap_2()
					.px_2()
					.min_w_0()
					.text_size(px(13.))
					.text_color(theme_colors.muted_foreground)
					.child(left);
				if is_live {
					let kick_green = rgb(Platform::Kick.color());
					row = row.child(
						// Правая часть: live-бейдж не сжимается и не
						// переносится — заметный сигнал статуса.
						div()
							.flex_shrink_0()
							.flex()
							.flex_row()
							.items_center()
							.gap_1()
							.text_color(kick_green)
							.child(
								svg()
									.path("icons/radio.svg")
									.size(px(12.))
									.text_color(kick_green),
							)
							.child("live"),
					);
				}
				row
			})
		} else {
			None
		};

		// 6. Список сообщений: MessageScroller — виртуализация (Task 15.3)
		// + видимая полоса прокрутки (Task 15.4). Синхронизация количества
		// строк и prune'ов головы истории (Task 15.6).
		let (visible_count, pruned_total) = {
			let s = self.state.read(cx);
			(
				s.messages
					.iter()
					.filter(|m| self.tab.matches(m.platform))
					.count(),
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
				.label(t!("main.send"))
				.on_click(move |_, window, cx| {
					let text = input.read(cx).value().trim().to_string();
					if text.is_empty() {
						return;
					}
					let keys: Vec<ConnectionKey> =
						cx.global::<HubGlobal>().hub.lock().unwrap().connections();
					let targets = keys.len();

					// Честное эхо (Task 15.6): сначала отправляем, потом
					// показываем сообщение со статусом доставки.
					// Task 4: send_now — синхронный push в командный канал
					// задачи связи (сети нет): UI-поток не блокируется.
					let mut delivered = 0usize;
					{
						let hub = cx.global::<HubGlobal>().hub.lock().unwrap();
						for key in keys {
							match hub.send(&key, text.clone()) {
								Ok(()) => delivered += 1,
								Err(err) => tracing::warn!(
									"[app] отправка в {} не удалась: {err}",
									key.label()
								),
							}
						}
					}
					let author = if targets == 0 {
						t!("main.echo.you_no_connection")
					} else if delivered == 0 {
						t!("main.echo.you_not_sent")
					} else {
						t!("main.echo.you")
					};

					view.update(cx, |root, rcx| {
						let echo_platform = match root.tab {
							Tab::Channel(p) => p,
							Tab::All => Platform::Twitch,
						};
						root.state.update(rcx, |s, s_cx| {
							s.push_view(
								echo_platform,
								String::new(),
								author.into_owned(),
								String::new(),
								None,
								None,
								text.clone(),
								false,
								false,
								Vec::new(),
								Vec::new(),
								Vec::new(),
							);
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
			.min_w_0()
			.child(div().flex_1().min_w_0().child(Input::new(&message_input)))
			.child(send);

		// 8. Чат-область: список + поле ввода (в «только чат» — на всю ширину).
		// min_w_0 по всей цепочке (фидбек 2026-12-22: ниже 300px вкладки
		// не сжимались и расталкивали колонку за границы окна).
		let chat_area = div()
			.flex()
			.flex_col()
			.flex_1()
			.min_h_0()
			.min_w_0()
			.child(
				div()
					.flex()
					.flex_col()
					.min_w_0()
					// Вкладки-фильтры сообщений видны и в режиме «только
					// чат» (фидбек 2026-12-22): переключение платформ
					// туда-сюда без выхода из режима.
					.child(tabs)
					.children(kick_header),
			)
			.child(list)
			.child(composer);

		// 9. TitleBar: заголовок + тумблер «только чат» (иконка меняется)
		// + кнопка настроек. Контролы окна (закрыть/растянуть) рисует gpui-kit.
		let view_toggle = view.clone();
		let mut title_bar = TitleBar::new()
			// Логотип + имя приложения. Иконка вшита rust-embed'ом
			// (assets/ целиком), путь — от корня каталога assets.
			// Свой flex-контейнер: у TitleBar нет gap между детьми.
			.child(
				div()
					.flex()
					.items_center()
					.gap_2()
					.child(img("icon/povly-stream-128.png").size(px(16.)))
					.child(Label::new("PovlyStream")),
			)
			.child(div().flex_1())
			.child(
				Button::new("toggle-chat-only")
					.icon(if self.chat_only {
						IconName::PanelRightOpen
					} else {
						IconName::PanelRightClose
					})
					.tooltip(if self.chat_only {
						t!("main.tooltip.chat_only_off")
					} else {
						t!("main.tooltip.chat_only_on")
					})
					.on_click(move |_, _window, cx| {
						view_toggle.update(cx, |root, rcx| {
							root.chat_only = !root.chat_only;
							tracing::debug!("[app.ui] режим «только чат»: {}", root.chat_only);
							rcx.notify();
						});
					}),
			);

		// Индикатор обновления: появляется, когда проверка при старте
		// нашла новую версию (infrastructure/update_check.rs). Клик —
		// открывает настройки, раздел «Обновления».
		if let Some(tag) = cx
			.try_global::<crate::infrastructure::updater::UpdateGlobal>()
			.and_then(|state| state.latest.clone())
		{
			title_bar = title_bar.child(
				Button::new("open-updates")
					.label(t!("main.update.button", tag = tag))
					.tooltip(t!("main.update.tooltip", tag = tag))
					.on_click(move |_, _window, cx| {
						crate::ui::settings::open_settings_window(cx);
					}),
			);
		}
		// Язык интерфейса: EN⇄RU на лету (set_locale + refresh всех окон).
		let current_lang = crate::ui::locale::current();
		title_bar = title_bar.child(
			Button::new("locale-toggle")
				.label(if current_lang == "ru" { "EN" } else { "RU" })
				.tooltip(if current_lang == "ru" {
					t!("main.tooltip.locale_switch_to_en")
				} else {
					t!("main.tooltip.locale_switch_to_ru")
				})
				.on_click(move |_, _window, cx| {
					crate::ui::locale::toggle(cx);
				}),
		);
		title_bar = title_bar.child(
			Button::new("open-settings")
				.icon(IconName::Settings)
				.tooltip(t!("main.tooltip.settings"))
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
			.child(if self.chat_only {
				div()
			} else {
				sidebar.w(px(300.))
			})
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
			.label(t!("main.disconnect"))
			.on_click(move |_, window, cx| {
				let key = ConnectionKey::new(platform, input.read(cx).value().trim());
				view.update(cx, |root, rcx| {
					if platform == Platform::Kick {
						// Task 15: профиль обновится при следующем подключении.
						root.kick_profile = None;
					}
					root.state.update(rcx, |s, s_cx| {
						// Честное состояние: именно «отключаемся», а не «подключение».
						s.links[idx] = LinkState::Disconnecting;
						s_cx.notify();
					});
				});
				// Task 4: без block_on — команда уходит в задачу связи
				// синхронно (короткий lock), ответ ждём в gpui-задаче с
				// таймаутом 5 c: UI-поток не блокируется даже при забитом
				// канале событий.
				let reply = cx
					.global::<HubGlobal>()
					.hub
					.lock()
					.unwrap()
					.disconnect_request(&key);
				match reply {
					Ok(reply) => {
						window.push_notification(
							(
								NotificationType::Info,
								t!("main.notif.disconnecting", platform = platform.label()),
							),
							cx,
						);
						// Событие Disconnected от задачи связи переведёт в Offline.
						let view = view.clone();
						let window_handle = window.window_handle();
						cx.spawn(async move |cx| {
							// Фикс-регрессии (репорт 2026-12-19): tokio::time::timeout
							// требует tokio-контекст, которого в gpui-задаче нет —
							// паника «there is no reactor running». Таймер —
							// исполнителя gpui (как в helix-контроллере app/mod.rs).
							let mut timer = cx
								.update(|app| {
									app.background_executor()
										.timer(std::time::Duration::from_secs(5))
								})
								.fuse();
							let mut reply = reply.fuse();
							let result = futures::select! {
								res = reply => match res {
									Ok(res) => res,
									Err(_) => {
										Err(crate::chat::transport::TransportError::Connection(
											t!("main.error.no_reply").into_owned(),
										))
									}
								},
								() = timer => {
									Err(crate::chat::transport::TransportError::Connection(
										t!("main.error.disconnect_timeout").into_owned(),
									))
								}
							};
							if let Err(err) = result {
								tracing::warn!("[app] отключение не удалось: {err}");
								cx.update(|app| {
									view.update(app, |root, rcx| {
										root.state.update(rcx, |s, s_cx| {
											s.links[idx] = LinkState::Offline;
											s_cx.notify();
										});
									});
								});
								let _ = cx.update_window(window_handle, |_, window, cx| {
									window.push_notification(
										(
											NotificationType::Error,
											t!("main.notif.disconnect_failed", error = err),
										),
										cx,
									);
								});
							}
						})
						.detach();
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
							(
								NotificationType::Error,
								t!("main.notif.disconnect_failed", error = err),
							),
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
			.label(t!("main.disconnect"))
			.on_click(move |_, window, cx| {
				let key = ConnectionKey::new(platform, input.read(cx).value().trim());
				tracing::info!("[app] отмена подключения {}", key.label());
				// Task 4: без block_on — команда синхронно, ответ в gpui-задаче.
				let reply = cx
					.global::<HubGlobal>()
					.hub
					.lock()
					.unwrap()
					.disconnect_request(&key);
				// Точка в Offline независимо от ответа: задача связи
				// закроется по команде; парный Disconnected придёт из хаба.
				view.update(cx, |root, rcx| {
					root.state.update(rcx, |s, s_cx| {
						s.links[idx] = LinkState::Offline;
						s_cx.notify();
					});
				});
				match reply {
					Ok(reply) => {
						cx.spawn(async move |_cx| {
							// Offline уже поставлен; ответ ждём с таймаутом 5 c,
							// чтобы gpui-задача не висела вечно. Таймер — gpui
							// (tokio::time::timeout в gpui-задаче паникует).
							let mut timer = _cx
								.update(|app| {
									app.background_executor()
										.timer(std::time::Duration::from_secs(5))
								})
								.fuse();
							let mut reply = reply.fuse();
							let result = futures::select! {
								res = reply => match res {
									Ok(res) => res,
									Err(_) => {
										Err(crate::chat::transport::TransportError::Connection(
											t!("main.error.no_reply").into_owned(),
										))
									}
								},
								() = timer => {
									Err(crate::chat::transport::TransportError::Connection(
										t!("main.error.disconnect_timeout").into_owned(),
									))
								}
							};
							if let Err(err) = result {
								tracing::warn!("[app] отмена подключения: {err}");
							}
						})
						.detach();
					}
					Err(err) => {
						tracing::warn!("[app] отмена подключения: {err}");
						window.push_notification(
							(
								NotificationType::Warning,
								t!("main.notif.stopping", error = err),
							),
							cx,
						);
					}
				}
			}),
		LinkState::Disconnecting => {
			Button::new(format!("connect-{idx}")).label(t!("main.disconnecting"))
		}
		_ => Button::new(format!("connect-{idx}"))
			.primary()
			.label(t!("main.connect"))
			.on_click(move |_, window, cx| {
				let channel = input.read(cx).value().trim().to_string();
				if channel.is_empty() {
					tracing::warn!("[app] пустое поле канала: {}", platform.label());
					window.push_notification(
						(NotificationType::Warning, t!("main.notif.channel_required")),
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
					(
						NotificationType::Info,
						t!(
							"main.notif.connecting",
							platform = platform.label(),
							channel = channel
						),
					),
					cx,
				);

				// Task 4: connect спавнится в tokio-рантайме (tokio::spawn
				// требует его контекст); lock берётся в задаче на мгновение,
				// сети нет. Ответ — в gpui-задаче: UI-поток не блокируется.
				let handle = cx.global::<TokioGlobal>().0.handle().clone();
				// Task 15: профиль Kick-канала — фоновый fetch в шапку вкладки
				// (титул, фолловеры, live). Не влияет на подключение.
				if platform == Platform::Kick {
					let view = view.clone();
					let slug = channel.clone();
					let profile_handle = handle.clone();
					cx.spawn(async move |cx| {
						let profile = profile_handle
							.spawn(async move {
								crate::kick::api::KickApi::new()
									.channel_profile(&slug)
									.await
							})
							.await;
						let profile = match profile {
							Ok(Ok(profile)) => {
								tracing::debug!(
									title = ?profile.title,
									"[ui.kick] профиль канала получен"
								);
								Some(profile)
							}
							Ok(Err(err)) => {
								tracing::warn!("[ui.kick] профиль канала не получен: {err}");
								None
							}
							Err(err) => {
								tracing::warn!("[ui.kick] задача профиля упала: {err}");
								None
							}
						};
						cx.update(|app| {
							view.update(app, |root, rcx| {
								root.kick_profile = profile;
								rcx.notify();
							});
						});
						tracing::debug!("[ui.kick] профиль применён к вью");
					})
					.detach();
				}
				let hub = cx.global::<HubGlobal>().hub.clone();
				let task = handle.spawn(async move { hub.lock().unwrap().connect(key, factory) });
				let view = view.clone();
				let window_handle = window.window_handle();
				cx.spawn(async move |cx| {
					let result = task
						.await
						.unwrap_or_else(|err| Err(HubError::Closed(format!("runtime: {err}"))));
					if let Err(err) = result {
						tracing::error!("[app] подключение не удалось: {err}");
						// Возврат в Offline — иначе точка навсегда «подключение…».
						cx.update(|app| {
							view.update(app, |root, rcx| {
								root.state.update(rcx, |s, s_cx| {
									s.links[idx] = LinkState::Offline;
									s_cx.notify();
								});
							});
						});
						let _ = cx.update_window(window_handle, |_, window, cx| {
							window.push_notification(
								(
									NotificationType::Error,
									t!("main.notif.connect_failed", error = err),
								),
								cx,
							);
						});
					}
				})
				.detach();
			}),
	}
}

/// Кнопка вкладки с активным подчёркиванием.
fn tab_button(view: Entity<BaseRender>, tab: Tab, active: Tab, live: Option<StreamStatus>) -> Div {
	// Вкладка канала — с иконкой платформы (Task 15.9); «Все» — без.
	// Task 14: live-стрим — счётчик зрителей в подписи вкладки, прямо
	// внутри кнопки (фидбек 2026-12-22: отдельно от названия нельзя —
	// «дети» Button рендерятся в корне кнопки и уезжают к её краю,
	// поэтому счётчик — часть текста кнопки, рядом с названием).
	let live_viewers = matches!(
		live,
		Some(StreamStatus {
			live: true,
			viewers: Some(_)
		})
	);
	let label = match live {
		Some(StreamStatus {
			live: true,
			viewers: Some(n),
		}) => format!("{} · {n}", tab.label()),
		_ => tab.label(),
	};
	let button = match tab {
		Tab::All => Button::new(format!("tab-{}", tab.label())).label(label),
		Tab::Channel(p) => Button::new(format!("tab-{}", tab.label()))
			.icon(Icon::default().path(p.icon_path()))
			.label(label),
	};
	// На живой вкладке со зрителями подсказываем, что это за число.
	let button = if live_viewers {
		button.tooltip(t!("main.tooltip.viewers"))
	} else {
		button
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
fn transport_factory(platform: Platform, _channel: &str) -> TransportFactory {
	match platform {
		Platform::Twitch => Box::new(|| Box::new(TwitchIrcTransport::new())),
		Platform::YouTube => {
			tracing::debug!("[app.ui] фабрика: реальный innertube-транспорт YouTube");
			// Общий HTTP-клиент строится один раз на фабрику: reconnect
			// внутри связи клонирует его (внутренний Arc), а не собирает
			// новый TLS-клиент на каждую попытку. Ошибка сборки — fallback
			// на per-attempt new() (транспорт в состоянии ошибки, Task 12).
			match crate::youtube::transport::YouTubeChatTransport::build_http_client() {
				Ok(http) => Box::new(move || {
					Box::new(
						crate::youtube::transport::YouTubeChatTransport::with_client(http.clone()),
					)
				}),
				Err(err) => {
					tracing::warn!("[app.ui] клиент фабрики не собран — per-attempt сборка: {err}");
					Box::new(|| Box::new(crate::youtube::transport::YouTubeChatTransport::new()))
				}
			}
		}
		Platform::Kick => {
			tracing::debug!("[app.ui] фабрика: реальный Centrifugo-транспорт Kick");
			Box::new(|| Box::new(crate::kick::transport::KickChatTransport::new()))
		}
		Platform::VkLive => {
			tracing::debug!("[app.ui] фабрика: Centrifugo-транспорт VK");
			Box::new(|| Box::new(crate::vk::transport::VkChatTransport::new()))
		}
	}
}
