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
use gpui_kit::component::{
	Theme, ThemeMode, TitleBar, WindowExt, button::Button, label::Label,
	notification::NotificationType, switch::Switch,
};
use gpui_kit::*;

use crate::ui::theme;

/// View окна настроек.
pub struct SettingsView {
	/// Дублирует `ThemeMode` для состояния Switch (осознанно — читать
	/// текущий режим темы напрямую gpui-kit не даёт).
	dark: bool,
}

impl SettingsView {
	pub fn new() -> Self {
		tracing::debug!("[ui.settings] окно настроек создано");
		Self { dark: true }
	}
}

impl Default for SettingsView {
	fn default() -> Self {
		Self::new()
	}
}

impl Render for SettingsView {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme_colors = &cx.theme().colors;
		let (background, foreground, muted) = (
			theme_colors.background,
			theme_colors.foreground,
			theme_colors.muted_foreground,
		);

		let view = cx.entity();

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
			.label("Скопировать логи для разработчика")
			.on_click(move |_, window, cx| {
				let text = crate::infrastructure::logging::export_logs();
				cx.write_to_clipboard(ClipboardItem::new_string(text));
				tracing::info!("[diagnostics] логи скопированы в буфер обмена");
				window.push_notification(
					(NotificationType::Success, "Логи скопированы в буфер обмена"),
					cx,
				);
			});
		let save_logs_button = Button::new("save-dev-logs")
			.label("Сохранить логи в файл")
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
								format!("Логи сохранены: {}", path.display()),
							),
							cx,
						);
					}
					Err(err) => {
						tracing::warn!("[diagnostics] сохранение логов не удалось: {err}");
						window.push_notification(
							(
								NotificationType::Error,
								format!("Не удалось сохранить логи: {err}"),
							),
							cx,
						);
					}
				},
			);

		// Контакты (Task 26): «Сообщить о проблеме». GitHub issues —
		// репозиторий релизов (плейсхолдер <owner> уточняет владелец,
		// docs/releases.md); Telegram/email — плейсхолдеры.
		let contacts: [(&str, &str); 3] = [
			(
				"GitHub Issues — сообщить о проблеме",
				"https://github.com/<owner>/povly-stream-releases/issues",
			),
			("Telegram — канал проекта", "https://t.me/povly_stream"),
			("Email — povly@example.com", "mailto:povly@example.com"),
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
					.text_color(rgb(0x3B82F6))
					.underline()
					.hover(|style| style.bg(rgba(0x3B82F620)))
					.child(label),
			);
		}

		div()
			.flex()
			.flex_col()
			.size_full()
			.bg(background)
			// TitleBar обязателен в дереве: он рисует контролы окна
			// (закрыть/растянуть); window_options только отдаёт ему drag.
			.child(TitleBar::new().child(Label::new("Настройки")))
			.child(
				div()
					.flex()
					.flex_col()
					.flex_1()
					.min_h_0()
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
							.child(div().text_color(foreground).child("Тёмная тема")),
					)
					.child(div().text_color(muted).child(
						"Тема оформления — наборы из каталога конфига (povly-stream/themes)",
					))
					.child(
						div()
							.id("themes-list")
							.flex_1()
							.overflow_y_scroll()
							.child(grid),
					)
					.child(
						div()
							.text_color(muted)
							.child("Диагностика — последние 500 строк логов для разработчика"),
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
							.text_color(muted)
							.child("Контакты / Сообщить о проблеме"),
					)
					.child(contacts_list),
			)
	}
}

/// Открыть отдельное окно настроек (можно несколько — каждое независимо).
pub fn open_settings_window(cx: &mut App) {
	tracing::info!("[ui.settings] открытие окна настроек");
	open_window(TitleBar::window_options(), cx, |_, cx| {
		cx.new(|_| SettingsView::new())
	})
	.detach_and_log_err(cx);
}
