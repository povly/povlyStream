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

use rust_i18n::t;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
// gpui-kit prelude: сознательный glob поверх UI-библиотеки (Ф8.5)
use gpui_kit::*;

use tokio::sync::mpsc::Receiver;

use crate::app::{EmoteGlobal, HelixGlobal, HubGlobal, TokioGlobal};
use crate::chat::hub::ConnectionKey;
use crate::chat::models::ChatEvent;
use crate::emotes::tokenize::EmoteDictionary;
use crate::overlay::models::OverlayEvent;
use crate::state::{AppState, ChatMessageView, StateGlobal, StreamStatus};
use crate::ui::platforms::{LinkState, Platform};
use crate::ui::view_models::{DotTone, Tab, channel_tabs, status_dot};
use crate::ui::views::chat_panel::{PanelColors, messages_list};

/// Корневой view приложения.
pub struct BaseRender {
	/// Общее состояние (entity из `StateGlobal`).
	state: Entity<AppState>,
	/// Активная вкладка-фильтр.
	tab: Tab,
	/// Поле ввода сообщения (ленивое: нужен `window`).
	message_input: Option<Entity<InputState>>,
	/// Состояние чатового скроллера (виртуализация + скроллбар + follow-tail,
	/// Task 15.4).
	chat_scroller: Entity<MessageScrollerState>,
	/// Профиль Kick-канала для шапки вкладки (Task 15): титул, фолловеры,
	/// live. Грузится фоново при подключении Kick; `None` — нет данных.
	/// pub(crate): сбрасывается/пишется из окна подключения (ui/connect.rs).
	pub(crate) kick_profile: Option<crate::kick::api::KickChannelProfile>,
	/// Сколько prune'ов истории скроллер уже знает (Task 15.6).
	synced_pruned: usize,
	/// Подсветка строки после клика по цитате (запрос 2026-12-24):
	/// view id строки + поколение (старый таймер не снимает новую
	/// подсветку); `None` — нет активной подсветки. pub(crate): читается
	/// из chat_panel (клик по цитате).
	pub(crate) reply_flash: Option<usize>,
	pub(crate) reply_flash_gen: u64,
}

impl BaseRender {
	/// Создание корневого view; здесь же стартует UI-pump — задача,
	/// перекладывающая события хаба в состояние + уведомления
	/// (паттерн gpui: docs/gpui-kit.md §4).
	pub fn new(
		event_rx: Receiver<ChatEvent>,
		overlay_tx: tokio::sync::broadcast::Sender<OverlayEvent>,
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
				// Plan Task 5: готовые вьюхи после нормализации — в шину
				// оверлея; подписчиков нет (сервер выключен) — send даёт
				// Err, тихо игнорируем.
				// Жизненные события — в шину оверлея ДО apply (H7: apply
				// разбирает Message move'ом, event после него не читается).
				match &event {
					ChatEvent::Connected { platform, channel } => {
						let _ = overlay_tx.send(OverlayEvent::Status {
							platform: *platform,
							channel: channel.clone(),
							online: true,
						});
					}
					ChatEvent::Disconnected { platform, channel } => {
						let _ = overlay_tx.send(OverlayEvent::Status {
							platform: *platform,
							channel: channel.clone(),
							online: false,
						});
					}
					// Паритет с приложением: удалённое модератором сообщение
					// уходит и с оверлея (Twitch CLEARMSG, Kick).
					ChatEvent::MessageDeleted {
						platform,
						message_id,
						..
					} => {
						let _ = overlay_tx.send(OverlayEvent::Deleted {
							platform: *platform,
							message_id: message_id.clone(),
						});
					}
					_ => {}
				}
				// Уведомления о смене жизненного цикла — справа сверху
				// (до apply: event разбирается move'ом, H7).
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
				let mut created: Vec<Arc<ChatMessageView>> = Vec::new();
				cx.update(|app| {
					let state = app.global::<StateGlobal>().state.clone();
					state.update(app, |s, s_cx| {
						created = s.apply(event);
						s_cx.notify();
					});
				});
				for view in created {
					let _ = overlay_tx.send(OverlayEvent::Message(view));
				}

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
			message_input: None,
			chat_scroller,
			kick_profile: None,
			synced_pruned: 0,
			reply_flash: None,
			reply_flash_gen: 0,
		}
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
		// 2. Handle на себя для замыканий (клон живёт в дереве элементов).
		let view = cx.entity();

		// 3. Цвета активной темы.
		let theme_colors = &cx.theme().colors;
		let panel = PanelColors::from_theme(theme_colors);

		// 4. Сайдбар удалён целиком (план platform-connect-modal; запрос
		// пользователя 2026-12-23: «сайдбар вообще убираем, лишнее»):
		// подключения — кнопка в тайтлбаре → Dialog (ui/connect.rs),
		// статусы связей — точки на канальных вкладках (Task 5).

		// 5. Вкладки: «Все» + по платформе; активная — с подчёркиванием.
		// Вкладки видны всегда (фидбек 2026-12-22). Горизонтальный скролл
		// (фидбек 2026-12-22): на узком окне 6 кнопок не влезают —
		// прокручиваются вбок со скроллбаром вместо выезда за границы.
		let mut tabs = div().flex().flex_row().gap_1().p_2();
		// Динамические вкладки (план platform-connect-modal): «Все» всегда,
		// канальная платформа — только пока связь не Offline.
		let links = self.state.read(cx).links;
		for tab in channel_tabs(&links) {
			// Task 14: live-статус стрима платформы — для бейджа вкладки.
			let live = match &tab {
				Tab::Channel(p) => self.state.read(cx).live[p.index()],
				Tab::All => None,
			};
			// Точка статуса — только у канальных вкладок; цвет — активная
			// тема (yellow/green/danger), семантика — DotTone из вью-модели.
			let dot_color = match &tab {
				Tab::Channel(p) => status_dot(links[p.index()]).map(|tone| match tone {
					DotTone::Online => theme_colors.green,
					DotTone::Progress => theme_colors.yellow,
					DotTone::Ending => theme_colors.danger,
				}),
				Tab::All => None,
			};
			let link = match &tab {
				Tab::Channel(p) => links[p.index()],
				Tab::All => LinkState::Offline,
			};
			tabs = tabs.child(tab_button(
				view.clone(),
				tab,
				self.tab,
				live,
				link,
				dot_color,
			));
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
		// строк и prune'ов головы истории (Task 15.6). Счётчик — по ТОЙ ЖЕ
		// функции фильтрации, что строит строки (`visible_indices`): иначе
		// скроллер просит строку, которой нет в списке — паника
		// (репорт 2026-12-24).
		// H1: снимок настроек чата один на кадр — раньше снимался на
		// каждую строку рендера (клон логинов + sort ≈ тысячи аллокаций/с).
		let chat_prefs = std::rc::Rc::new(crate::ui::preferences::chat_render_prefs(cx));
		// H3: visible_indices один на кадр — Rc уезжает и в счётчик
		// скроллера, и в список строк (раньше считался дважды: Vec на
		// тысячи элементов выбрасывался ради .len()).
		let (visible_indices, pruned_total) = {
			let s = self.state.read(cx);
			(
				std::rc::Rc::new(crate::ui::view_models::visible_indices(
					&s.snapshot,
					self.tab,
					chat_prefs.hide_bots,
				)),
				s.pruned_total(),
			)
		};
		let visible_count = visible_indices.len();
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
		// H7: ширина пробела — один замер на кадр, не на строку.
		let space = crate::ui::views::chat_panel::space_width(window);
		let list = messages_list(
			self.state.read(cx),
			&panel,
			&self.chat_scroller,
			&chat_prefs,
			space,
			std::rc::Rc::clone(&visible_indices),
			self.reply_flash,
			view.downgrade(),
		);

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
								Err(err) => {
									tracing::warn!("[app] отправка в {key} не удалась: {err}");
								}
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
								None,
								None,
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

		// 9. TitleBar: заголовок + кнопки подключения/языка/настроек.
		// Контролы окна (закрыть/растянуть) рисует gpui-kit.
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
			.child(div().flex_1());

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
		title_bar = title_bar.child(crate::ui::locale::locale_toggle_button());
		// Окно подключения платформ: отдельное перетаскиваемое окно,
		// инициализируется по центру (запрос 2026-12-23: Dialog не
		// перетаскивается). Иконка — plug-zap из каталога Lucide (AllAssets).
		let open_connect_root = view.clone();
		title_bar = title_bar.child(
			Button::new("open-connect")
				.icon(Icon::default().path("icons/plug-zap.svg"))
				.tooltip(t!("main.tooltip.connect"))
				.on_click(move |_, _window, cx| {
					crate::ui::connect::open_connect_window(cx, open_connect_root.downgrade());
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

		// 10. Корень: TitleBar → чат-область на всю ширину (сайдбар удалён,
		// план platform-connect-modal; запрос пользователя 2026-12-23).
		// 10. Корень: TitleBar → чат-область на всю ширину (сайдбар удалён,
		// план platform-connect-modal; запрос пользователя 2026-12-23).
		let body = div().flex().flex_row().flex_1().min_h_0().child(chat_area);

		// Ф5.3-активация: движковый кеш декодированных кадров — все img
		// поддерева используют RetainAllImageCache с бюджетом imageCacheMb
		// (set_image_cache_budget_bytes → evict_over_budget, LRU): кадры
		// гифок вытесняются за пределом вместо неограниченного роста
		// (репорт: 555 МБ за 10 минут пяти чатов).
		// Ф5.3-активация: движковый кеш декодированных кадров — все img
		// поддерева используют RetainAllImageCache с бюджетом imageCacheMb
		// (set_image_cache_budget_bytes → evict_over_budget, LRU): кадры
		// гифок вытесняются за пределом вместо неограниченного роста
		// (репорт: 555 МБ за 10 минут пяти чатов). Обёртка наследует
		// размер/флекс корня — иначе внутренний size_full схлопывается.
		gpui::image_cache(gpui::retain_all("chat-frames"))
			.size_full()
			.flex()
			.flex_col()
			.child(
				div()
					.flex()
					.flex_col()
					.size_full()
					.child(title_bar)
					.child(body),
			)
	}
}

/// Кнопка вкладки с активным подчёркиванием. Для канальных вкладок —
/// точка статуса связи (бейдж в углу) и подсказка со статусом.
fn tab_button(
	view: Entity<BaseRender>,
	tab: Tab,
	active: Tab,
	live: Option<StreamStatus>,
	link: LinkState,
	dot_color: Option<Hsla>,
) -> Div {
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
	// Репорт пользователя: у вкладок каналов был один id → клики не
	// работали. slug платформы — уникальная статическая строка (без
	// format! на кадр).
	let button = match tab {
		Tab::All => Button::new("tab-all").label(label),
		Tab::Channel(p) => Button::new(p.slug())
			.icon(Icon::default().path(p.icon_path()))
			.label(label),
	};
	// Подсказка: на живой вкладке — что за число зрителей; на остальных
	// канальных — текст статуса связи (запрос 2026-12-23: статус при
	// наведении на вкладку с точкой).
	let button = if live_viewers {
		button.tooltip(t!("main.tooltip.viewers"))
	} else if matches!(tab, Tab::Channel(_)) {
		button.tooltip(link.label())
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

	// Точка статуса — абсолютный бейдж в углу вкладки. Дети Button
	// рендерятся у её края (урок пача 2026-12-22) — поэтому точка —
	// снаружи кнопки, в относительной обёртке ячейки вкладки.
	let mut cell = div().flex().flex_col().relative().child(button);
	if let Some(color) = dot_color {
		cell = cell.child(
			div()
				.absolute()
				.top(px(2.))
				.right(px(2.))
				.size(px(6.))
				.rounded_full()
				.bg(color),
		);
	}
	cell
}
