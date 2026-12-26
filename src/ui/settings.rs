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
#[allow(clippy::wildcard_imports)]
// gpui-kit prelude: сознательный glob поверх UI-библиотеки (Ф8.5)
use gpui_kit::*;
use rust_i18n::t;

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
			.map_or((false, crate::overlay::models::DEFAULT_PORT), |p| {
				(p.server_enabled, p.port)
			});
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
		let overlay_port_input = if let Some(entity) = self.overlay_port_input.clone() {
			entity
		} else {
			let entity = cx.new(|cx| InputState::new(window, cx));
			entity.update(cx, |state, cx| {
				state.set_value(overlay_port.to_string(), window, cx);
			});
			self.overlay_port_input = Some(entity.clone());
			entity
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
					crate::ui::locale::refresh_all_windows(cx);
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
					crate::ui::locale::refresh_all_windows(cx);
				}
			});

		let overlay_editor_button = Button::new("overlay-open-editor")
			.label(t!("settings.overlay.open_editor"))
			.on_click(move |_, _window, cx| {
				let port = cx
					.try_global::<OverlayGlobal>()
					.map_or(crate::overlay::models::DEFAULT_PORT, |g| {
						g.prefs.read(cx).port
					});
				crate::infrastructure::opener::open_in_browser(&format!(
					"http://127.0.0.1:{port}/editor"
				));
			});

		let overlay_copy_button = Button::new("overlay-copy-url")
			.label(t!("settings.overlay.copy_url"))
			.on_click(move |_, window, cx| {
				let port = cx
					.try_global::<OverlayGlobal>()
					.map_or(crate::overlay::models::DEFAULT_PORT, |g| {
						g.prefs.read(cx).port
					});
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

		// Экспорт состояния (Ф9.2): JSON-снимок журнала и статусов в
		// `<data>/povly-stream/dumps/state-<unixstamp>.json` — файл
		// присылается для разбора, когда «не те данные». Поведение
		// приложения не меняется: кнопка ТОЛЬКО пишет файл, никаких
		// автоматических дампов. Каталог данных недоступен — WARN и
		// клик ничего не делает (gpui-kit Button без disabled-состояния,
		// паттерн «молча выйти» — как пустой канал в connect.rs).
		let export_state_button = Button::new("export-state")
			.label(t!("settings.diagnostics.export_state"))
			.on_click(move |_, window, cx| {
				let Some(data_dir) = crate::infrastructure::paths::data_dir() else {
					tracing::warn!(
						"[diagnostics] экспорт состояния не удался: каталог данных недоступен"
					);
					return;
				};
				let Some(global) = cx.try_global::<crate::state::StateGlobal>() else {
					tracing::warn!(
						"[diagnostics] экспорт состояния не удался: состояние недоступно"
					);
					return;
				};
				let dump = global.state.read(cx).debug_dump();
				let dumps_dir = data_dir.join("dumps");
				let stamp = std::time::SystemTime::now()
					.duration_since(std::time::UNIX_EPOCH)
					.map_or(0, |d| d.as_secs());
				let path = dumps_dir.join(format!("state-{stamp}.json"));
				let json = serde_json::to_string_pretty(&dump).unwrap_or_else(|_| dump.to_string());
				let written =
					std::fs::create_dir_all(&dumps_dir).and_then(|()| std::fs::write(&path, json));
				match written {
					Ok(()) => {
						tracing::info!(
							path = %path.display(),
							"[diagnostics] состояние экспортировано в файл"
						);
						window.push_notification(
							(
								NotificationType::Success,
								t!(
									"settings.diagnostics.export_state_done",
									path = path.display()
								),
							),
							cx,
						);
					}
					Err(err) => {
						tracing::warn!(
							path = %path.display(),
							"[diagnostics] экспорт состояния не удался: {err}"
						);
						window.push_notification(
							(
								NotificationType::Error,
								t!("settings.diagnostics.export_state_failed", err = err),
							),
							cx,
						);
					}
				}
			});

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
					(
						NotificationType::Warning,
						t!("settings.logging.rust_log_override"),
					)
				};
				window.push_notification((kind, message), cx);
				// Switch управляемый: перерисовать с новым состоянием.
				view_refresh.update(cx, |_, cx| cx.notify());
			});

		// Живая диагностика (Ф5.3): RSS процесса, наборы смайлов в памяти
		// кеша, сообщения в журнале. Пересчитываются на каждый рендер
		// окна (открытие/перерисовка) — пересчитывать безопасно: чтение
		// /proc, короткие lock'и кеша/состояния, без файловой работы.
		let diagnostics_rows = {
			let rss = process_rss_mb();
			let memory_sets = cx
				.try_global::<crate::app::EmoteGlobal>()
				.map_or(0, |global| global.cache.memory_entries());
			let journal_lines = cx
				.try_global::<crate::state::StateGlobal>()
				.map_or(0, |global| global.state.read(cx).snapshot.len());
			div()
				.flex()
				.flex_col()
				.gap_px()
				.text_color(muted)
				.child(t!("settings.diagnostics.rss", value = rss))
				.child(t!("settings.diagnostics.emotes", value = memory_sets))
				.child(t!("settings.diagnostics.journal", value = journal_lines))
		};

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
			let label = label.to_string();
			let url = (*url).clone();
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

		// Настройки чата: фильтр ботов. Стилевое (шрифты/размер/тема) —
		// в редакторе оверлея; дублировать не нужно (решение 2026-12-25).
		// Ник для упоминаний не настраивается (фидбек 2026-12-22) —
		// выводится автоматически из подключённых Twitch-каналов.
		// Скрывать ботов (запрос 2026-12-24): строки авторов с «bot» в
		// логине/имени прячутся целиком (chat.json, применяется сразу).
		let hide_bots = cx
			.global::<crate::ui::preferences::ChatPrefsGlobal>()
			.prefs
			.read(cx)
			.hide_bots;
		let hide_bots_switch =
			Switch::new("chat-hide-bots")
				.checked(hide_bots)
				.on_click(move |checked, _, cx| {
					tracing::info!("[ui.settings] скрывать ботов: {checked}");
					crate::ui::preferences::update_global(cx, |prefs| {
						prefs.hide_bots = *checked;
					});
				});

		// Бюджеты кешей (Ф5.3): числового ввода в настройках нет, поэтому
		// пресет-кнопки (малый/средний/большой) — клик применяет и сохраняет
		// сразу (update_global + apply_cache_budgets). Текущие значения —
		// в подписях строк, обновляются перерисовкой окна после смены.
		let (image_cache_mb, disk_cache_mb) = {
			let prefs = cx
				.global::<crate::ui::preferences::ChatPrefsGlobal>()
				.prefs
				.read(cx);
			(prefs.image_cache_mb, prefs.disk_cache_mb)
		};
		// Подсветка активного пресета не делается: текущее значение видно
		// в подписи строки, кнопки равнозначны (минимум API зависимостей).
		let cache_preset_buttons =
			|tag: &'static str, presets: &[u32], pick: fn(&mut App, u32)| -> Div {
				let mut row = div().flex().flex_row().gap_1();
				for mb in presets.iter().copied() {
					row = row.child(
						Button::new(format!("{tag}-{mb}"))
							.label(t!("settings.chat.mb_value", value = mb))
							.on_click(move |_, _, cx| {
								tracing::info!("[ui.settings] пресет бюджета {tag}: {mb} МБ");
								pick(cx, mb);
							}),
					);
				}
				row
			};

		let chat_section = div()
			.flex()
			.flex_col()
			.gap_1()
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
			)
			.child(
				div()
					.flex()
					.flex_col()
					.gap_1()
					.child(
						div()
							.flex()
							.flex_row()
							.items_center()
							.gap_2()
							.child(
								div()
									.child(t!("settings.chat.image_cache", value = image_cache_mb)),
							)
							.child(cache_preset_buttons(
								"image-cache",
								&[128, 512, 2048],
								crate::ui::preferences::set_image_cache_budget,
							)),
					)
					.child(
						div()
							.text_color(muted)
							.child(t!("settings.chat.image_cache_hint")),
					)
					.child(
						div()
							.flex()
							.flex_row()
							.items_center()
							.gap_2()
							.child(
								div().child(t!("settings.chat.disk_cache", value = disk_cache_mb)),
							)
							.child(cache_preset_buttons(
								"disk-cache",
								&[256, 1024, 4096],
								crate::ui::preferences::set_disk_cache_budget,
							)),
					)
					.child(
						div()
							.text_color(muted)
							.child(t!("settings.chat.disk_cache_hint")),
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
				.on_click(move |_, _window, cx| {
					// Fn-замыкание: клонируем view на каждый вызов —
					// внутренняя async-задача забирает свой клон.
					let view = view.clone();
					let http = cx.global::<crate::app::HelixGlobal>().http();
					let tokio = cx.global::<crate::app::TokioGlobal>().0.handle().clone();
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
							.is_some_and(|tag| updater::is_newer(tag, env!("CARGO_PKG_VERSION")));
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
							notify_main_window(
								cx,
								NotificationType::Info,
								t!("settings.updater.found"),
							);
						} else if has_any {
							notify_main_window(
								cx,
								NotificationType::Info,
								t!("settings.updater.none"),
							);
						} else {
							notify_main_window(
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
									updater::open_releases_page();
									return;
								}
								updater::LinuxChannel::Flatpak => {
									// Песочница: бинарник и терминалы хоста недоступны.
									window.push_notification(
										(NotificationType::Warning, t!("settings.updater.flatpak")),
										cx,
									);
									updater::open_releases_page();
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
											updater::open_releases_page();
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
									updater::open_releases_page();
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
												notify_main_window(
													cx,
													NotificationType::Success,
													t!("settings.updater.package_manager_done"),
												);
												cx.update(|app| {
													view.update(app, |s, s_cx| {
														s.update_busy = false;
														s.latest_version = None;
														s_cx.notify();
													});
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
														notify_main_window(
															cx,
															NotificationType::Info,
															t!("settings.updater.polkit_fallback"),
														);
													}
													Err(term_err) => {
														tracing::warn!(
															"[ui.updates] терминал не открыт: {term_err:#}"
														);
														notify_main_window(
															cx,
															NotificationType::Error,
															t!(
																"settings.updater.failed_releases",
																err = err
															),
														);
														updater::open_releases_page();
													}
												}
												cx.update(|app| {
													view.update(app, |s, s_cx| {
														s.update_busy = false;
														s_cx.notify();
													});
												});
											}
											Err(join_err) => {
												notify_main_window(
													cx,
													NotificationType::Error,
													t!(
														"settings.updater.update_task_aborted",
														err = join_err
													),
												);
												cx.update(|app| {
													view.update(app, |s, s_cx| {
														s.update_busy = false;
														s_cx.notify();
													});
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
									notify_main_window(
										cx,
										NotificationType::Error,
										t!("settings.updater.failed", err = err),
									);
									cx.update(|app| {
										view.update(app, |s, s_cx| {
											s.update_busy = false;
											s_cx.notify();
										});
									});
									return;
								}
								Err(err) => {
									tracing::warn!(
										"[ui.updates] задача скачивания прервана: {err}"
									);
									notify_main_window(
										cx,
										NotificationType::Error,
										t!("settings.updater.download_task_aborted"),
									);
									cx.update(|app| {
										view.update(app, |s, s_cx| {
											s.update_busy = false;
											s_cx.notify();
										});
									});
									return;
								}
							};

							// Установка по платформе/способу (updater.rs).
							if cfg!(target_os = "windows") {
								let installed = tokio
									.spawn_blocking(move || updater::run_installer(&archive))
									.await;
								if let Ok(Ok(())) = installed {
									notify_main_window(
										cx,
										NotificationType::Success,
										t!("settings.updater.installer_started"),
									);
									cx.update(|app| app.quit());
								} else {
									notify_main_window(
										cx,
										NotificationType::Error,
										t!("settings.updater.installer_failed"),
									);
									cx.update(|app| {
										view.update(app, |s, s_cx| {
											s.update_busy = false;
											s_cx.notify();
										});
									});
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
										notify_main_window(
											cx,
											NotificationType::Success,
											t!("settings.updater.installed_restart"),
										);
										cx.update(|app| app.quit());
									}
									Ok(Err(err)) => {
										tracing::warn!(
											"[ui.updates] установка не удалась: {err:#}"
										);
										notify_main_window(
											cx,
											NotificationType::Error,
											t!("settings.updater.install_failed", err = err),
										);
										cx.update(|app| {
											view.update(app, |s, s_cx| {
												s.update_busy = false;
												s_cx.notify();
											});
										});
									}
									Err(err) => {
										notify_main_window(
											cx,
											NotificationType::Error,
											t!("settings.updater.install_task_aborted", err = err),
										);
										cx.update(|app| {
											view.update(app, |s, s_cx| {
												s.update_busy = false;
												s_cx.notify();
											});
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
					// Язык интерфейса: EN⇄RU на лету (как в главном окне).
					.child(crate::ui::locale::locale_toggle_button()),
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
										div().text_color(muted).child(t!("settings.logging.hint")),
									),
							)
							.child(diagnostics_rows)
							.child(export_state_button)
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

/// RSS процесса для живой диагностики (Ф5.3). Linux: VmRSS из
/// `/proc/self/status` (VmHWM и счётчики smaps не нужны, зависимостей
/// не добавляем); прочие ОС и сбой чтения — «н/д». Вызывается из
/// render(): чтение маленького файла — один быстрый syscall.
fn process_rss_mb() -> String {
	#[cfg(target_os = "linux")]
	{
		if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
			for line in status.lines() {
				let Some(rest) = line.strip_prefix("VmRSS:") else {
					continue;
				};
				// Строка вида «VmRSS:\t 123456 kB» — число до единицы.
				let kb = rest
					.split_whitespace()
					.next()
					.and_then(|value| value.parse::<u64>().ok())
					.unwrap_or(0);
				if kb > 0 {
					return t!("settings.diagnostics.mb", value = kb / 1024).to_string();
				}
			}
		}
	}
	t!("settings.diagnostics.na").to_string()
}

/// Открыть отдельное окно настроек (можно несколько — каждые независимо).
/// Компактное окно по центру основного (фидбек 2026-12-22): ширина 500
/// по умолчанию, высота 680 — влезает на большинство экранов; контент
/// скроллится целиком (см. render), окно можно растянуть.
pub fn open_settings_window(cx: &mut App) {
	tracing::info!("[ui.settings] открытие окна настроек");
	let mut options = centered_window_options(cx, 500.0, 680.0);
	options.app_id = Some(crate::infrastructure::paths::APP_ID.into());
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

/// Уведомление из фоновой задачи обновления. Ф3.11: уведомление через
/// главное окно — закрывающееся окно настроек не гарантирует доставку:
/// задача обновления может пережить окно, чей хендл был захвачен при
/// клике (update_window на закрытое окно молча теряет уведомление).
fn notify_main_window(
	cx: &mut gpui_kit::AsyncApp,
	kind: NotificationType,
	text: impl Into<String>,
) {
	// Главное окно открывается при старте раньше всех дополнительных
	// (см. centered_window_options) — windows().first() это оно.
	cx.update(|app| {
		if let Some(main) = app.windows().first() {
			let _ = main.update(app, |_, window, cx| {
				window.push_notification((kind, text.into()), cx);
			});
		}
	});
}
