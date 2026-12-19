//! Темы gpui-kit: список доступных и применение по имени.
//!
//! Стандартные наборы грузятся из каталога `themes/` проекта через
//! `ThemeRegistry::watch_dir` (см. `app/mod.rs`); поверх них в реестре
//! всегда есть встроенные «Default»/«Default Light»/«Default Dark».

use gpui_kit::App;
use gpui_kit::component::{Theme, ThemeRegistry};

/// Отсортированный список имён тем, зарегистрированных в реестре.
pub fn available_themes(cx: &App) -> Vec<String> {
	let mut names: Vec<String> = ThemeRegistry::global(cx)
		.themes()
		.keys()
		.map(|name| name.to_string())
		.collect();
	names.sort();
	tracing::debug!(count = names.len(), "[ui.theme] доступно тем");
	names
}

/// Применить тему по имени. `false` — тема не найдена в реестре.
pub fn apply_theme(name: &str, cx: &mut App) -> bool {
	if let Some(config) = ThemeRegistry::global(cx).themes().get(name).cloned() {
		tracing::info!("[ui.theme] применение темы: {name}");
		Theme::update(cx, |current| current.apply_config(&config));
		true
	} else {
		tracing::warn!("[ui.theme] тема не найдена в реестре: {name}");
		false
	}
}
