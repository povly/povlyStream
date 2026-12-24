//! Окно настроек: выбор темы из стандартного набора gpui-kit.
//!
//! Открывается из TitleBar главного окна (`open_settings_window`).
//! Список тем строится из реестра на момент рендера — клик применяет
//! тему немедленно (State-driven: поменялся реестр/тема → перерисовка).
//!
//! Секция «Twitch API» скрыта (решение 2026-12-19): впереди OAuth-
//! авторизация на всех платформах — отправка сообщений, модерация и
//! прочие действия; ручной ввод токенов вернётся уже в её составе.
//! Учётные данные продолжают читаться при старте из
//! `<config>/povly-stream/twitch.json`.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
	Theme, ThemeMode, TitleBar, WindowExt,
	button::Button,
	input::{Input, InputState},
	label::Label,
	notification::NotificationType,
	switch::Switch,
};
use gpui_kit::*;
use rust_i18n::t;

use crate::app::TokioGlobal;
use crate::infrastructure::updater;
use crate::overlay::server::{OverlayGlobal, ServerStatus};
use crate::ui::theme;

/// View окна настроек.
pub struct SettingsView {
	/// Дублирует `ThemeMode` для состояния Switch (осознанно — читать
	/// текущий режим темы напрямую gpui-kit не даёт).
	dark: bool,
	/// Тег новой версии, если найдена (появляется кнопка «Обновить до …»).
	latest_version: Option<String>,
	/// Идёт сетевая операция обновления — кнопки блокируются.
	update_busy: bool,
	/// Инпут порта оверлея — лениво в render (InputState требует
	/// window; паттерн инпута чата в main.rs).
	overlay_port_input: Option<gpui_kit::Entity<InputState>>,
}

impl SettingsView {
	pub fn new() -> Self {
		tracing::debug!("[ui.settings] окно настроек создано");
		Self {
			dark: true,
			latest_version: None,
			update_busy: false,
			overlay_port_input: None,
		}
	}
}

impl Default for SettingsView {
	fn default() -> Self {
		Self::new()
	}
}

impl Render for SettingsView {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme_colors = &cx.theme().colors;
		let (background, foreground, muted, link, link_hover) = (
			theme_colors.background,
			theme_colors.foreground,
			theme_colors.muted_foreground,
			theme_colors.link,
			theme_colors.link_hover,
		);

		let view = cx.entity();

		// OBS-оверлей (Plan Task 10): статус сервера, порт, тумблер и
		// кнопки редактора/URL. Глобал зарегистрирован всегда (app::run).
		// Чтение глобала — в scoped-блоке: дальше нужен &mut cx (создание
		// InputState и клонирование entity).
		let (overlay_status, overlay_prefs, overlay_prefs_entity) = {
			let global = cx.try_global::<OverlayGlobal>();
			match global {
				Some(global) => (
					Some(global.status.lock().unwrap().clone()),
					Some(global.prefs.read(cx).clone()),
					Some(global.prefs.clone()),
				),
				None => (None, None, None),
			}
		};
		let (overlay_enabled, overlay_port) = overlay_prefs
			.as_ref()
			.map(|p| (p.server_enabled, p.port))
			.unwrap_or((false, crate::overlay::models::DEFAULT_PORT));
		let overlay_status_text = match overlay_status {
			Some(ServerStatus::Listening { port }) => {
				t!("settings.overlay.status_listening", port = port).to_string()
			}
			Some(ServerStatus::Failed(err)) => {
				t!("settings.overlay.status_failed", error = err).to_string()
			}
			_ => t!("settings.overlay.status_disabled").to_string(),
		};

		// Инпут порта: создаётся лениво (InputState требует window —
		// паттерн инпута чата в main.rs), значение — текущий порт.
		let overlay_port_input = match self.overlay_port_input.clone() {
			Some(entity) => entity,
			None => {
				let entity = cx.new(|cx| InputState::new(window, cx));
				entity.update(cx, |state, cx| {
					state.set_value(&overlay_port.to_string(), window, cx)
				});
				self.overlay_port_input = Some(entity.clone());
				entity
			}
		};

		// Замыкания не захватывают внешний window (кнопки требуют 'static):
		// у каждого — свой параметр window, глобал — через клон entity.
		let overlay_switch = Switch::new("overlay-enabled")
			.checked(overlay_enabled)
			.on_click({
				let prefs_entity = overlay_prefs_entity.clone();
				move |checked, window, cx| {
					let Some(prefs_entity) = prefs_entity.clone() else {
						return;
					};
					let mut new_prefs = prefs_entity.read(cx).clone();
					new_prefs.server_enabled = *checked;
					prefs_entity.update(cx, |p, _| *p = new_prefs.clone());
					crate::overlay::server::apply_from_global(cx);
					window.push_notification(
						(
							NotificationType::Success,
							t!("settings.overlay.port_applied"),
						),
						cx,
					);
					for handle in cx.windows() {
						let _ = handle.update(cx, |_, window, _| window.refresh());
					}
				}
			});

		let port_apply_button = Button::new("overlay-port-apply")
			.label(t!("settings.overlay.apply"))
			.on_click({
				let prefs_entity = overlay_prefs_entity.clone();
				let port_input = overlay_port_input.clone();
				move |_, window, cx| {
					let Some(prefs_entity) = prefs_entity.clone() else {
						return;
					};
					let raw = port_input.read(cx).value().trim().to_string();
					let Ok(new_port) = raw.parse::<u16>() else {
						window.push_notification(
							(NotificationType::Error, t!("settings.overlay.port_invalid")),
							cx,
						);
						return;
					};
					if !(1024..=65535).contains(&new_port) {
						window.push_notification(
							(NotificationType::Error, t!("settings.overlay.port_invalid")),
							cx,
						);
						return;
					}
					let mut new_prefs = prefs_entity.read(cx).clone();
					if new_prefs.port == new_port {
						return;
					}
					new_prefs.port = new_port;
					prefs_entity.update(cx, |p, _| *p = new_prefs.clone());
					crate::overlay::server::apply_from_global(cx);
					window.push_notification(
						(
							NotificationType::Success,
							t!("settings.overlay.port_applied"),
						),
						cx,
					);
					for handle in cx.windows() {
						let _ = handle.update(cx, |_, window, _| window.refresh());
					}
				}
			});

		let overlay_editor_button = Button::new("overlay-open-editor")
			.label(t!("settings.overlay.open_editor"))
			.on_click(move |_, _window, cx| {
				let port = cx
					.try_global::<OverlayGlobal>()
					.map(|g| g.prefs.read(cx).port)
					.unwrap_or(crate::overlay::models::DEFAULT_PORT);
				crate::infrastructure::opener::open_in_browser(&format!(
					"http://127.0.0.1:{port}/editor"
				));
			});

		let overlay_copy_button = Button::new("overlay-copy-url")
			.label(t!("settings.overlay.copy_url"))
			.on_click(move |_, window, cx| {
				let port = cx
					.try_global::<OverlayGlobal>()
					.map(|g| g.prefs.read(cx).port)
					.unwrap_or(crate::overlay::models::DEFAULT_PORT);
				cx.write_to_clipboard(ClipboardItem::new_string(format!(
					"http://127.0.0.1:{port}/overlay"
				)));
				window.push_notification(
					(NotificationType::Success, t!("settings.overlay.copied")),
					cx,
				);
			});

		let overlay_section = div()
			.flex()
			.flex_col()
			.gap_2()
			.child(Label::new(overlay_status_text))
			.child(
				div()
					.flex()
					.flex_row()
					.items_center()
					.gap_2()
					.child(Label::new(t!("settings.overlay.port")))
					.child(
						div()
							.flex_1()
							.min_w_0()
							.child(Input::new(&overlay_port_input)),
					)
					.child(port_apply_button),
			)
			.child(
				div()
					.flex()
					.flex_row()
					.items_center()
					.gap_2()
					.child(Label::new(t!("settings.overlay.enabled")))
					.child(overlay_switch),
			)
			.child(
				div()
					.flex()
					.flex_row()
					.gap_2()
					.child(overlay_editor_button)
					.child(overlay_copy_button),
			)
			.child(
				div()
					.text_color(muted)
					.child(t!("settings.overlay.editor_hint")),
			);

		// Быстрый тумблер светлой/тёмной темы поверх точного выбора.
		let view_switch = view.clone();
		let dark_switch =
			Switch::new("dark-mode")
				.checked(self.dark)
				.on_click(move |checked, _window, cx| {
					let mode = if *checked {
						ThemeMode::Dark
					} else {
						ThemeMode::Light
					};
					tracing::info!("[ui.settings] режим темы: {mode:?}");
					view_switch.update(cx, |s, s_cx| {
						s.dark = *checked;
						Theme::change(mode, None, s_cx);
						theme::persist_mode_default(*checked, s_cx);
						s_cx.notify();
					});
				});

		// Сетка кнопок тем: клик — немедленное применение из реестра.
		let mut grid = div().flex().flex_wrap().gap_1();
		for name in theme::available_themes(cx) {
			let view = view.clone();
			grid = grid.child(
				Button::new(format!("theme-{name}"))
					.label(name.clone())
					.on_click(move |_, _window, cx| {
						let name = name.clone();
						view.update(cx, |_, s_cx| {
							theme::apply_theme(&name, s_cx);
							s_cx.notify();
						});
					}),
			);
		}

		// Диагностика (Task 25): экспорт логов для разработчика —
		// буфер обмена или файл в `<cache>/povly-stream/logs/`.
		let copy_logs_button = Button::new("copy-dev-logs")
			.label(t!("settings.logs.copy_button"))
			.on_click(move |_, window, cx| {
				let text = crate::infrastructure::logging::export_logs();
				cx.write_to_clipboard(ClipboardItem::new_string(text));
				tracing::info!("[diagnostics] логи скопированы в буфер обмена");
				window.push_notification(
					(NotificationType::Success, t!("settings.logs.copy_done")),
					cx,
				);
			});
		let save_logs_button = Button::new("save-dev-logs")
			.label(t!("settings.logs.save_button"))
			.on_click(
				move |_, window, cx| match crate::infrastructure::logging::save_logs() {
					Ok(path) => {
						tracing::info!(
							path = %path.display(),
							"[diagnostics] логи сохранены в файл"
						);
						window.push_notification(
							(
								NotificationType::Success,
								t!("settings.logs.save_done", path = path.display()),
							),
							cx,
						);
					}
					Err(err) => {
						tracing::warn!("[diagnostics] сохранение логов не удалось: {err}");
						window.push_notification(
							(
								NotificationType::Error,
								t!("settings.logs.save_failed", err = err),
							),
							cx,
						);
					}
				},
			);

		// Переключатель логирования (запрос 2026-12-24: «логи — только при
		// разборе багов»): уровень меняется на лету (reload-фильтр), без
		// перезапуска; `RUST_LOG` перекрывает свитч — тогда уведомление.
		let view_refresh = view.clone();
		let logging_switch = Switch::new("logging-enabled")
			.checked(crate::infrastructure::logging::is_enabled())
			.on_click(move |checked, window, cx| {
				let live = crate::infrastructure::logging::set_enabled(*checked);
				let (kind, message) = if live {
					(
						NotificationType::Info,
						t!(
							"settings.logging.changed",
							state = if *checked {
								t!("settings.logging.state_on")
							} else {
								t!("settings.logging.state_off")
							}
						),
					)
				} else {
					(NotificationType::Warning, t!("settings.logging.rust_log_override"))
				};
				window.push_notification((kind, message), cx);
				// Switch управляемый: перерисовать с новым состоянием.
				view_refresh.update(cx, |_, cx| cx.notify());
			});

		// Контакты и поддержка (Task 26): GitHub issues — репозиторий
		// релизов из единого RELEASES_REPO (updater.rs); Telegram — связь
		// с автором; Boosty — донаты на поддержку проекта.
		let issues_url = format!("https://github.com/{}/issues", updater::RELEASES_REPO);
		let contacts = [
			(t!("settings.contacts.issues"), issues_url),
			(
				t!("settings.contacts.telegram"),
				"https://t.me/povly0".to_owned(),
			),
			(
				t!("settings.contacts.boosty"),
				"https://boosty.to/povly0".to_owned(),
			),
			(
				t!("settings.contacts.donatepay"),
				"https://donatepay.ru/don/povly0".to_owned(),
			),
			(
				t!("settings.contacts.memealerts"),
				"https://memealerts.com/povly".to_owned(),
			),
		];
		let mut contacts_list = div().flex().flex_col().gap_px();
		for (index, (label, url)) in contacts.iter().enumerate() {
			let label = (*label).to_owned();
			let url = (*url).to_owned();
			contacts_list = contacts_list.child(
				div()
					.id(format!("contact-{index}"))
					.on_click(move |_, _, _| {
						tracing::debug!(url = %url, "[ui.settings] открытие ссылки контакта");
						crate::infrastructure::opener::open_in_browser(&url);
					})
					.text_color(link)
					.underline()
					.hover(move |style| {
						style
							.text_color(link_hover)
							.bg(crate::ui::views::chat_panel::link_hover_bg(link))
					})
					.child(label),
			);
		}

		// Настройки чата (запрос 2026-12-22): размер текста сообщений.
		// Ник для упоминаний не настраивается (фидбек 2026-12-22) —
		// выводится автоматически из подключённых Twitch-каналов.
		let current_size = cx
			.global::<crate::ui::preferences::ChatPrefsGlobal>()
			.prefs
			.read(cx)
			.text_size;
		let mut chat_size_row = div().flex().flex_row().gap_1().items_center();
		for size in crate::ui::preferences::ChatTextSize::ALL {
			let size_label = match size {
				crate::ui::preferences::ChatTextSize::Small => t!("settings.chat.size.small"),
				crate::ui::preferences::ChatTextSize::Normal => t!("settings.chat.size.normal"),
				crate::ui::preferences::ChatTextSize::Large => t!("settings.chat.size.large"),
			};
			// Активный размер помечаем галочкой в тексте — контраст
			// кнопок не трогаем (тема сама различает primary/secondary).
			let label = if size == current_size {
				format!("✓ {size_label}")
			} else {
				size_label.to_string()
			};
			chat_size_row = chat_size_row.child(
				Button::new(format!("chat-size-{:?}", size))
					.label(label)
					.on_click(move |_, _, cx| {
						crate::ui::preferences::update_global(cx, |prefs| {
							prefs.text_size = size;
						});
					}),
			);
		}
		// Скрывать ботов (запрос 2026-12-24): строки авторов с «bot» в
		// логине/имени прячутся целиком (chat.json, применяется сразу).
		let hide_bots = cx
			.global::<crate::ui::preferences::ChatPrefsGlobal>()
			.prefs
			.read(cx)
			.hide_bots;
		let hide_bots_switch = Switch::new("chat-hide-bots")
			.checked(hide_bots)
			.on_click(move |checked, _, cx| {
				tracing::info!("[ui.settings] скрывать ботов: {checked}");
				crate::ui::preferences::update_global(cx, |prefs| {
					prefs.hide_bots = *checked;
				});
			});

		let chat_section = div()
			.flex()
			.flex_col()
			.gap_1()
			.child(div().text_color(muted).child(t!("settings.chat.text_size")))
			.child(chat_size_row)
			.child(
				div()
					.flex()
					.flex_row()
					.items_center()
					.gap_2()
					.child(hide_bots_switch)
					.child(
						div()
							.text_color(muted)
							.child(t!("settings.chat.hide_bots_hint")),
					),
			);

		// Обновления (infrastructure/updater.rs): проверка по кнопке и
		// установка с учётом способа установки — portable: самообновление,
		// Windows: установщик, /usr/bin: подсказка + страница релизов.
		let check_updates_button = {
			let view = view.clone();
			let busy = self.update_busy;
			Button::new("check-updates")
				.label(if busy {
					t!("settings.updater.checking")
				} else {
					t!("settings.updater.check_button")
				})
				.on_click(move |_, window, cx| {
					// Fn-замыкание: клонируем view на каждый вызов —
					// внутренняя async-задача забирает свой клон.
					let view = view.clone();
					let http = cx.global::<crate::app::HelixGlobal>().http();
					let tokio = cx.global::<crate::app::TokioGlobal>().0.handle().clone();
					let window_handle = window.window_handle();
					view.update(cx, |s, s_cx| {
						s.update_busy = true;
						s_cx.notify();
					});
					cx.spawn(async move |cx| {
						let latest = tokio
							.spawn(async move { updater::fetch_latest_tag(&http).await })
							.await;
						let latest = match latest {
							Ok(Ok(tag)) => Some(tag),
							Ok(Err(err)) => {
								tracing::warn!("[ui.updates] проверка не удалась: {err:#}");
								None
							}
							Err(err) => {
								tracing::warn!("[ui.updates] задача проверки прервана: {err}");
								None
							}
						};
						let found = latest
							.as_ref()
							.map(|tag| updater::is_newer(tag, env!("CARGO_PKG_VERSION")))
							.unwrap_or(false);
						let has_any = latest.is_some();
						cx.update(|app| {
							view.update(app, |s, s_cx| {
								s.update_busy = false;
								s.latest_version = latest.filter(|tag| {
									updater::is_newer(tag, env!("CARGO_PKG_VERSION"))
								});
								s_cx.notify();
							});
						});
						if found {
							notify_window(
								window_handle,
								cx,
								NotificationType::Info,
								t!("settings.updater.found"),
							);
						} else if has_any {
							notify_window(
								window_handle,
								cx,
								NotificationType::Info,
								t!("settings.updater.none"),
							);
						} else {
							notify_window(
								window_handle,
								cx,
								NotificationType::Error,
								t!("settings.updater.check_failed"),
							);
						}
					})
					.detach();
				})
		};
		let mut updates_row = div().flex().flex_row().gap_2().child(check_updates_button);
		if let Some(tag) = self.latest_version.clone() {
			let view = view.clone();
			let tag_label = tag.clone();
			updates_row = updates_row.child(
				Button::new("apply-update")
					.label(t!("settings.updater.update_to", tag = tag_label.clone()))
					.on_click(move |_, window, cx| {
						// Linux: канал доставки решает стратегию ДО скачивания.
						// Приоритет — пакетный менеджер (pkexec GUI-пароль; при
						// неудаче — терминал; если и там никак — подсказка с учётом
						// канала: pacman/paru, apt, dnf, flatpak, install.sh).
						if cfg!(target_os = "linux") {
							let channel = updater::detect_channel();
							match &channel {
								updater::LinuxChannel::AppImage => {
									window.push_notification(
										(
											NotificationType::Warning,
											t!("settings.updater.appimage"),
										),
										cx,
									);
									crate::infrastructure::opener::open_in_browser(&format!(
										"https://github.com/{}/releases/latest",
										updater::RELEASES_REPO
									));
									return;
								}
								updater::LinuxChannel::Flatpak => {
									// Песочница: бинарник и терминалы хоста недоступны.
									window.push_notification(
										(NotificationType::Warning, t!("settings.updater.flatpak")),
										cx,
									);
									crate::infrastructure::opener::open_in_browser(&format!(
										"https://github.com/{}/releases/latest",
										updater::RELEASES_REPO
									));
									return;
								}
								updater::LinuxChannel::Pacman { package, helper } => {
									// pacman/AUR требует TTY (интерактив paru + sudo).
									match updater::spawn_channel_update_terminal(&channel) {
										Ok(()) => {
											window.push_notification(
												(
													NotificationType::Info,
													t!(
														"settings.updater.terminal_opened",
														helper = helper
															.as_deref()
															.unwrap_or("sudo pacman"),
														package = package
													),
												),
												cx,
											);
										}
										Err(err) => {
											tracing::warn!(
												"[ui.updates] терминал не открыт: {err:#}"
											);
											window.push_notification(
												(
													NotificationType::Warning,
													t!(
														"settings.updater.terminal_failed",
														err = err
													),
												),
												cx,
											);
											crate::infrastructure::opener::open_in_browser(
												&format!(
													"https://github.com/{}/releases/latest",
													updater::RELEASES_REPO
												),
											);
										}
									}
									return;
								}
								updater::LinuxChannel::Unknown => {
									window.push_notification(
										(
											NotificationType::Warning,
											t!("settings.updater.system_install"),
										),
										cx,
									);
									crate::infrastructure::opener::open_in_browser(&format!(
										"https://github.com/{}/releases/latest",
										updater::RELEASES_REPO
									));
									return;
								}
								updater::LinuxChannel::Dpkg { .. }
								| updater::LinuxChannel::Rpm { .. } => {
									// pkexec GUI-пароль; при неудаче (нет агента polkit в
									// Niri/Hyprland и т.п.) — откат в терминал.
									let channel_task = channel.clone();
									let view = view.clone();
									let tokio =
										cx.global::<crate::app::TokioGlobal>().0.handle().clone();
									let window_handle = window.window_handle();
									view.update(cx, |s, s_cx| {
										s.update_busy = true;
										s_cx.notify();
									});
									window.push_notification(
										(
											NotificationType::Info,
											t!("settings.updater.package_manager"),
										),
										cx,
									);
									cx.spawn(async move |cx| {
										let result = tokio
											.spawn_blocking(move || {
												updater::run_channel_update(&channel_task)
											})
											.await;
										match result {
											Ok(Ok(_)) => {
												notify_window(
													window_handle,
													cx,
													NotificationType::Success,
													t!("settings.updater.package_manager_done"),
												);
												let _ = cx.update(|app| {
													view.update(app, |s, s_cx| {
														s.update_busy = false;
														s.latest_version = None;
														s_cx.notify();
													})
												});
											}
											Ok(Err(err)) => {
												// polkit мог быть не настроен (Niri/Hyprland)
												// — откат: терминал с той же командой.
												tracing::warn!(
													"[ui.updates] pkexec не сработал: {err:#}"
												);
												match updater::spawn_channel_update_terminal(
													&channel,
												) {
													Ok(()) => {
														notify_window(
															window_handle,
															cx,
															NotificationType::Info,
															t!("settings.updater.polkit_fallback"),
														);
													}
													Err(term_err) => {
														tracing::warn!(
															"[ui.updates] терминал не открыт: {term_err:#}"
														);
														notify_window(
															window_handle,
															cx,
															NotificationType::Error,
															t!(
																"settings.updater.failed_releases",
																err = err
															),
														);
														crate::infrastructure::opener::open_in_browser(&format!(
															"https://github.com/{}/releases/latest",
															updater::RELEASES_REPO
														));
													}
												}
												let _ = cx.update(|app| {
													view.update(app, |s, s_cx| {
														s.update_busy = false;
														s_cx.notify();
													})
												});
											}
											Err(join_err) => {
												notify_window(
													window_handle,
													cx,
													NotificationType::Error,
													t!(
														"settings.updater.update_task_aborted",
														err = join_err
													),
												);
												let _ = cx.update(|app| {
													view.update(app, |s, s_cx| {
														s.update_busy = false;
														s_cx.notify();
													})
												});
											}
										}
									})
									.detach();
									return;
								}
								updater::LinuxChannel::Portable => {}
							}
						}
						// Fn-замыкание: клонируем view на каждый вызов.
						let view = view.clone();
						let http = cx.global::<crate::app::HelixGlobal>().http();
						let tokio = cx.global::<crate::app::TokioGlobal>().0.handle().clone();
						let window_handle = window.window_handle();
						let tag = tag_label.clone();
						view.update(cx, |s, s_cx| {
							s.update_busy = true;
							s_cx.notify();
						});
						window.push_notification(
							(
								NotificationType::Info,
								t!("settings.updater.downloading", tag = tag.as_str()),
							),
							cx,
						);
						cx.spawn(async move |cx| {
							let downloaded = tokio
								.spawn(async move { updater::download_update(&http, &tag).await })
								.await;
							let archive = match downloaded {
								Ok(Ok(path)) => path,
								Ok(Err(err)) => {
									tracing::warn!("[ui.updates] скачивание не удалось: {err:#}");
									notify_window(
										window_handle,
										cx,
										NotificationType::Error,
										t!("settings.updater.failed", err = err),
									);
									let _ = cx.update(|app| {
										view.update(app, |s, s_cx| {
											s.update_busy = false;
											s_cx.notify();
										})
									});
									return;
								}
								Err(err) => {
									tracing::warn!(
										"[ui.updates] задача скачивания прервана: {err}"
									);
									notify_window(
										window_handle,
										cx,
										NotificationType::Error,
										t!("settings.updater.download_task_aborted"),
									);
									let _ = cx.update(|app| {
										view.update(app, |s, s_cx| {
											s.update_busy = false;
											s_cx.notify();
										})
									});
									return;
								}
							};

							// Установка по платформе/способу (updater.rs).
							if cfg!(target_os = "windows") {
								let installed = tokio
									.spawn_blocking(move || updater::run_installer(&archive))
									.await;
								match installed {
									Ok(Ok(())) => {
										notify_window(
											window_handle,
											cx,
											NotificationType::Success,
											t!("settings.updater.installer_started"),
										);
										let _ = cx.update(|app| app.quit());
									}
									_ => {
										notify_window(
											window_handle,
											cx,
											NotificationType::Error,
											t!("settings.updater.installer_failed"),
										);
										let _ = cx.update(|app| {
											view.update(app, |s, s_cx| {
												s.update_busy = false;
												s_cx.notify();
											})
										});
									}
								}
								return;
							}

							{
								// Linux portable / macOS: распаковать и заменить бинарник.
								let applied = tokio
									.spawn_blocking(move || updater::apply_archive(&archive))
									.await;
								match applied {
									Ok(Ok(())) => {
										notify_window(
											window_handle,
											cx,
											NotificationType::Success,
											t!("settings.updater.installed_restart"),
										);
										let _ = cx.update(|app| app.quit());
									}
									Ok(Err(err)) => {
										tracing::warn!(
											"[ui.updates] установка не удалась: {err:#}"
										);
										notify_window(
											window_handle,
											cx,
											NotificationType::Error,
											t!("settings.updater.install_failed", err = err),
										);
										let _ = cx.update(|app| {
											view.update(app, |s, s_cx| {
												s.update_busy = false;
												s_cx.notify();
											})
										});
									}
									Err(err) => {
										notify_window(
											window_handle,
											cx,
											NotificationType::Error,
											t!("settings.updater.install_task_aborted", err = err),
										);
										let _ = cx.update(|app| {
											view.update(app, |s, s_cx| {
												s.update_busy = false;
												s_cx.notify();
											})
										});
									}
								}
							}
						})
						.detach();
					}),
			);
		}

		div()
			.flex()
			.flex_col()
			.size_full()
			.bg(background)
			// TitleBar обязателен в дереве: он рисует контролы окна
			// (закрыть/растянуть); window_options только отдаёт ему drag.
			.child(
				TitleBar::new()
					.child(Label::new(t!("settings.title")))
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
			// Вся страница скроллится с видимым скроллбаром (фидбек
			// 2026-12-22: overflow_y_scroll рисовал полосу невидимой).
			.child(
				div()
					.id("settings-scroll")
					.flex_1()
					.min_h_0()
					.overflow_y_scrollbar()
					.child(
						div()
							.flex()
							.flex_col()
							.p_4()
							.gap_3()
							.text_color(foreground)
							.child(
								div()
									.flex()
									.flex_row()
									.items_center()
									.gap_2()
									.child(dark_switch)
									.child(
										div()
											.text_color(foreground)
											.child(t!("settings.theme.dark_switch")),
									),
							)
							.child(div().text_color(muted).child(t!("settings.section.themes")))
							// Скролл всей страницы — списку тем он больше не нужен
							// (вложенные скроллы перехватывают колесо мыши).
							.child(grid)
							.child(div().text_color(muted).child(t!("settings.section.chat")))
							.child(chat_section)
							.child(
								div()
									.text_color(muted)
									.child(t!("settings.section.overlay")),
							)
							.child(overlay_section)
							.child(div().text_color(muted).child(t!(
								"settings.section.updates",
								version = env!("CARGO_PKG_VERSION")
							)))
							.child(updates_row)
							.child(
								div()
									.text_color(muted)
									.child(t!("settings.section.diagnostics")),
							)
							.child(
								div()
									.flex()
									.flex_row()
									.gap_2()
									.child(copy_logs_button)
									.child(save_logs_button),
							)
							.child(
								div()
									.flex()
									.flex_row()
									.items_center()
									.gap_2()
									.child(logging_switch)
									.child(
										div()
											.text_color(muted)
											.child(t!("settings.logging.hint")),
									),
							)
							.child(
								div()
									.text_color(muted)
									.child(t!("settings.section.contacts")),
							)
							.child(contacts_list),
					),
			)
	}
}

/// Открыть отдельное окно настроек (можно несколько — каждые независимо).
/// Компактное окно по центру основного (фидбек 2026-12-22): ширина 500
/// по умолчанию, высота 680 — влезает на большинство экранов; контент
/// скроллится целиком (см. render), окно можно растянуть.
pub fn open_settings_window(cx: &mut App) {
	tracing::info!("[ui.settings] открытие окна настроек");
	let mut options = centered_window_options(cx, 500.0, 680.0);
	options.app_id = Some("povly-stream".into());
	open_window(options, cx, |_, cx| cx.new(|_| SettingsView::new())).detach_and_log_err(cx);
}

/// Варианты окна с bounds по центру главного окна (первого в списке):
/// общий хелпер дополнительных окон — настройки, история сессии.
/// Главное окно открывается при старте раньше всех дополнительных,
/// поэтому `windows().first()` — оно.
pub(crate) fn centered_window_options(cx: &mut App, width: f32, height: f32) -> WindowOptions {
	let mut options = TitleBar::window_options();
	if let Some(main) = cx.windows().first()
		&& let Ok(main_bounds) = main.update(cx, |_, window, _| window.bounds())
	{
		let center_x = main_bounds.origin.x + main_bounds.size.width / 2.0;
		let center_y = main_bounds.origin.y + main_bounds.size.height / 2.0;
		let origin_x = (center_x - px(width / 2.0)).max(px(0.0));
		let origin_y = (center_y - px(height / 2.0)).max(px(0.0));
		options.window_bounds = Some(WindowBounds::Windowed(Bounds {
			origin: point(origin_x, origin_y),
			size: size(px(width), px(height)),
		}));
	} else {
		tracing::debug!("[ui.settings] главное окно не найдено — окно в дефолтной позиции");
	}
	options
}

/// Уведомление в конкретное окно из фоновой задачи обновления.
fn notify_window(
	window_handle: gpui_kit::AnyWindowHandle,
	cx: &mut gpui_kit::AsyncApp,
	kind: NotificationType,
	text: impl Into<String>,
) {
	use gpui_kit::AppContext as _;
	let _ = cx.update_window(window_handle, |_, window, cx| {
		window.push_notification((kind, text.into()), cx);
	});
}
