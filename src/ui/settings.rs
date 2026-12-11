//! Окно настроек: выбор темы из стандартного набора gpui-kit.
//!
//! Открывается из TitleBar главного окна (`open_settings_window`).
//! Список тем строится из реестра на момент рендера — клик применяет
//! тему немедленно (State-driven: поменялся реестр/тема → перерисовка).

use gpui_kit::component::{
	button::{Button, ButtonVariants},
	label::Label,
	switch::Switch,
	Theme, ThemeMode,
	TitleBar,
};
use gpui_kit::component::ActiveTheme as _;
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
	fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme_colors = &cx.theme().colors;
		let (background, foreground, border) =
			(theme_colors.background, theme_colors.foreground, theme_colors.border);

		let view = cx.entity();

		// Быстрый тумблер светлой/тёмной темы поверх точного выбора.
		let view_switch = view.clone();
		let dark_switch = Switch::new("dark-mode")
			.checked(self.dark)
			.on_click(move |checked, _window, cx| {
				let mode = if *checked { ThemeMode::Dark } else { ThemeMode::Light };
				tracing::info!("[ui.settings] режим темы: {mode:?}");
				view_switch.update(cx, |s, s_cx| {
					s.dark = *checked;
					Theme::change(mode, None, s_cx);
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
					.child(div().text_color(border).child("Тема оформления (стандартные наборы gpui-kit)"))
					.child(
						div()
							.id("themes-list")
							.flex_1()
							.overflow_y_scroll()
							.child(grid),
					),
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
