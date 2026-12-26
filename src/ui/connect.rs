//! Окно подключения платформ: по строке на платформу — иконка, статус,
//! поле «канал», кнопка Connect/Disconnect. Рендерится как содержимое
//! диалога (gpui-kit Dialog; решение Task 1 плана platform-connect-modal).
//!
//! Билдер контента диалога может перезапускаться при перестройке слоя —
//! поэтому persistent-сущности (`InputState`) создаются один раз и
//! хранятся здесь, а в билдер уходит только `Entity<ConnectView>`.
//! Состояние связей читается из `AppState.links` (глобал `StateGlobal`);
//! команды подключения — конечный автомат `connect_button`, перенесённый
//! из `ui/main.rs` без изменения поведения (Task 3 плана
//! platform-connect-modal). Kick-профиль пишется в корневой view по
//! слабой ссылке.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
	TitleBar, WindowExt,
	button::{Button, ButtonVariants},
	input::{Input, InputState},
	label::Label,
	notification::NotificationType,
};
use gpui_kit::*;

use futures::FutureExt as _;
use rust_i18n::t;

use crate::app::{HubGlobal, TokioGlobal};
use crate::chat::hub::{ConnectionKey, HubError, TransportFactory};
use crate::state::StateGlobal;
use crate::ui::connections::SavedConnections;
use crate::ui::main::BaseRender;
use crate::ui::platforms::{LinkState, Platform};
use crate::ui::views::chat_panel::PanelColors;

/// Содержимое окна подключения: поля «канал» всех платформ + строки
/// статусов. Ссылка на корневой view — слабая (kick_profile пишется туда).
pub struct ConnectView {
	/// Корневой view (слабо): при отключении Kick сбрасывает kick_profile.
	root: WeakEntity<BaseRender>,
	/// Поля «канал» каждой платформы (ленивые: `InputState` требует window).
	pub(crate) channel_inputs: [Option<Entity<InputState>>; Platform::ALL.len()],
	/// Сохранённые каналы (`connections.json`, репорт 2026-12-24: ник
	/// пропадал при повторном открытии окна) — предзаполнение инпутов
	/// при создании. Читается один раз на окно.
	saved: SavedConnections,
}

impl ConnectView {
	/// Создание без сети и без window: инпуты — лениво в render.
	pub fn new(root: WeakEntity<BaseRender>) -> Self {
		let saved = crate::ui::connections::load();
		tracing::debug!("[ui.connect] view окна подключения создан");
		Self {
			root,
			channel_inputs: Default::default(),
			saved,
		}
	}
}

impl Render for ConnectView {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		// 1. Ленивые инпуты: InputState требует window, который есть только здесь.
		for (idx, platform) in Platform::ALL.iter().enumerate() {
			if self.channel_inputs[idx].is_none() {
				let input =
					cx.new(|cx| InputState::new(window, cx).placeholder(platform.placeholder()));
				// Репорт 2026-12-24: ник пропадал при повторном открытии окна —
				// предзаполняем сохранённым каналом (connections.json).
				if let Some(channel) = self.saved.channel(*platform) {
					input.update(cx, |state, cx| state.set_value(channel, window, cx));
				}
				self.channel_inputs[idx] = Some(input);
			}
		}

		// 2. Цвета активной темы + состояние связей из глобального AppState.
		let theme_colors = &cx.theme().colors;
		let panel = PanelColors::from_theme(theme_colors);
		let links = &cx.global::<StateGlobal>().state.read(cx).links;

		// 3. Строка на платформу: иконка + статус + инпут канала + кнопка.
		// Зазор между карточками 10px (запрос 2026-12-23: «между ними
		// тоже») — ступени gap_2_5 нет, берём px.
		let mut rows = div().flex().flex_col().gap(px(10.));
		for (idx, platform) in Platform::ALL.iter().enumerate() {
			let link = links[idx];
			let input = self.channel_inputs[idx]
				.clone()
				.expect("инпуты созданы выше");

			// Цвет статуса — семантика активной темы (как было в сайдбаре):
			// офлайн — muted, подключение/отключение — yellow, онлайн — green.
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
					// Иконка платформы в фирменном цвете (как было в сайдбаре).
					svg()
						.path(platform.icon_path())
						.text_color(rgb(platform.color()))
						.size(px(16.)),
				)
				.child(Label::new(platform.label()))
				.child(div().text_color(status_color).child(link.label()));

			let connect = connect_button(self.root.clone(), idx, *platform, link, input.clone());

			let row = div()
				.flex()
				.flex_col()
				// Зазор между статусом/инпутом/кнопкой: 6px (запрос
				// 2026-12-23: «отступ между инпутом и кнопкой добавить»).
				.gap(px(6.))
				// Отступы карточки: 6px (запрос 2026-12-23: «на 2-3 пикселя
				// больше») — ступени p_1_5 в вендорном gpui нет, берём px.
				.p(px(6.))
				.border_1()
				.border_color(panel.border)
				.rounded_md()
				.child(status_row)
				// Инпут заблокирован, пока связь активна (фидбек
				// 2026-12-22): смена канала — только после disconnect.
				.child(Input::new(&input).disabled(link != LinkState::Offline))
				.child(connect);

			rows = rows.child(row);
		}

		// Корень окна подключения: фон темы, на всю площадь окна
		// (окно отдельное, перетаскиваемое; решение 2026-12-23 —
		// Dialog не перетаскивается, окно инициализируется по центру).
		// Скролл: сузил окно — карточки не влезают, полоса видимая
		// («скроллбар нужен везде», запрос 2026-12-23).
		div()
			.flex()
			.flex_col()
			.size_full()
			.bg(theme_colors.background)
			// TitleBar обязателен в дереве: он рисует контролы окна
			// (закрыть/растянуть); window_options только отдаёт ему drag
			// (как в settings.rs; фикс 2026-12-24: окно не закрывалось).
			.child(
				TitleBar::new()
					.child(Label::new(t!("main.connect_window.title")))
					.child({
						// Язык интерфейса: EN⇄RU на лету (как в главном окне).
						let current_lang = crate::ui::locale::current();
						Button::new("locale-toggle")
							.label(if current_lang == "ru" { "EN" } else { "RU" })
							.tooltip(if current_lang == "ru" {
								t!("main.tooltip.locale_switch_to_en")
							} else {
								t!("main.tooltip.locale_switch_to_ru")
							})
							.on_click(move |_, _window, cx| {
								crate::ui::locale::toggle(cx);
							})
					}),
			)
			.child(
				div()
					.id("connect-scroll")
					.flex_1()
					.min_h_0()
					.overflow_y_scrollbar()
					.child(div().flex().flex_col().p_3().child(rows)),
			)
	}
}

/// Кнопка подключения/отключения платформы. Точка старта транспорта —
/// перевод в `LinkState::Connecting` (docs/ui.md §9). Перенесено из
/// `ui/main.rs` (сайдбар) без изменения поведения: состояние — напрямую
/// в `AppState` (глобал), kick-профиль — в корневой view по слабой ссылке.
fn connect_button(
	root: WeakEntity<BaseRender>,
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
				tracing::debug!("[ui.connect] кнопка Disconnect: {}", platform.label());
				if platform == Platform::Kick {
					// Task 15: профиль обновится при следующем подключении.
					let _ = root.update(cx, |root, _| root.kick_profile = None);
				}
				// Честное состояние: именно «отключаемся», а не «подключение».
				let state = cx.global::<StateGlobal>().state.clone();
				state.update(cx, |s, s_cx| {
					s.links[idx] = LinkState::Disconnecting;
					s_cx.notify();
				});
				// Task 4 (плана MVP): без block_on — команда уходит в задачу
				// связи синхронно (короткий lock), ответ ждём в gpui-задаче
				// с таймаутом 5 c: UI-поток не блокируется даже при забитом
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
									let state = app.global::<StateGlobal>().state.clone();
									state.update(app, |s, s_cx| {
										s.links[idx] = LinkState::Offline;
										s_cx.notify();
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
						let state = cx.global::<StateGlobal>().state.clone();
						state.update(cx, |s, s_cx| {
							s.links[idx] = LinkState::Offline;
							s_cx.notify();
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
				// Task 4 (плана MVP): без block_on — команда синхронно,
				// ответ в gpui-задаче.
				let reply = cx
					.global::<HubGlobal>()
					.hub
					.lock()
					.unwrap()
					.disconnect_request(&key);
				// Точка в Offline независимо от ответа: задача связи
				// закроется по команде; парный Disconnected придёт из хаба.
				let state = cx.global::<StateGlobal>().state.clone();
				state.update(cx, |s, s_cx| {
					s.links[idx] = LinkState::Offline;
					s_cx.notify();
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
				tracing::debug!("[ui.connect] кнопка Connect: {}", platform.label());
				let channel = input.read(cx).value().trim().to_string();
				if channel.is_empty() {
					tracing::warn!("[app] пустое поле канала: {}", platform.label());
					window.push_notification(
						(NotificationType::Warning, t!("main.notif.channel_required")),
						cx,
					);
					return;
				}
				// Репорт 2026-12-24: канал запоминается при подключении —
				// подставляется при следующем открытии окна и перезапуске
				// (connections.json). Disconnect значение не трогает.
				crate::ui::connections::save_channel(platform, &channel);
				let key = ConnectionKey::new(platform, channel.clone());
				let factory = transport_factory(platform, &channel);

				let state = cx.global::<StateGlobal>().state.clone();
				state.update(cx, |s, s_cx| {
					s.links[idx] = LinkState::Connecting;
					s_cx.notify();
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

				// Task 4 (плана MVP): connect спавнится в tokio-рантайме
				// (tokio::spawn требует его контекст); lock берётся в задаче
				// на мгновение, сети нет. Ответ — в gpui-задаче: UI-поток
				// не блокируется.
				let handle = cx.global::<TokioGlobal>().0.handle().clone();
				// Task 15: профиль Kick-канала — фоновый fetch в шапку вкладки
				// (титул, фолловеры, live). Не влияет на подключение.
				if platform == Platform::Kick {
					let root = root.clone();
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
							let _ = root.update(app, |root, rcx| {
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
				let window_handle = window.window_handle();
				cx.spawn(async move |cx| {
					let result = task
						.await
						.unwrap_or_else(|err| Err(HubError::Closed(format!("runtime: {err}"))));
					if let Err(err) = result {
						tracing::error!("[app] подключение не удалось: {err}");
						// Возврат в Offline — иначе точка навсегда «подключение…».
						cx.update(|app| {
							let state = app.global::<StateGlobal>().state.clone();
							state.update(app, |s, s_cx| {
								s.links[idx] = LinkState::Offline;
								s_cx.notify();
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

/// Фабрика транспорта по платформе: Twitch — реальный IRC-транспорт;
/// остальные — реальные адаптеры соответствующих модулей. Перенесено из
/// `ui/main.rs` вместе с логикой подключения (план platform-connect-modal).
fn transport_factory(platform: Platform, _channel: &str) -> TransportFactory {
	match platform {
		Platform::Twitch => {
			Box::new(|| Box::new(crate::twitch::transport::TwitchIrcTransport::new()))
		}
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
			// Ф4.4: один KickApi на все соединения и реконнекты — TTL-кеш
			// channel_ids шарится (клон дёшев — Arc внутри).
			let kick_api = crate::kick::api::KickApi::new();
			Box::new(move || {
				Box::new(crate::kick::transport::KickChatTransport::with_api(
					kick_api.clone(),
				))
			})
		}
		Platform::VkLive => {
			tracing::debug!("[app.ui] фабрика: Centrifugo-транспорт VK");
			Box::new(|| Box::new(crate::vk::transport::VkChatTransport::new()))
		}
		Platform::GoodGame => {
			tracing::debug!("[app.ui] фабрика: WS-транспорт GoodGame (гость)");
			Box::new(|| Box::new(crate::goodgame::transport::GoodGameChatTransport::new()))
		}
	}
}

/// Открыть окно подключения платформ (можно несколько — каждые
/// независимо): отдельное перетаскиваемое окно, инициализируется
/// по центру главного (запрос 2026-12-23; Dialog не перетаскивается).
pub fn open_connect_window(cx: &mut App, root: WeakEntity<BaseRender>) {
	tracing::info!("[ui.connect] открытие окна подключения");
	let mut options = crate::ui::settings::centered_window_options(cx, 420.0, 500.0);
	options.app_id = Some(crate::infrastructure::paths::APP_ID.into());
	open_window(options, cx, move |_, cx| cx.new(|_| ConnectView::new(root)))
		.detach_and_log_err(cx);
}
