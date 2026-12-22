//! Локализация интерфейса: en — по умолчанию, ru — перевод (rust-i18n).
//! Обе локали вшиты в бинарь макросом `i18n!` (main.rs). Выбор хранится в
//! `<config_dir>/povly-stream/language.json` и применяется на лету:
//! `set_locale` + refresh всех открытых окон (переключатель в шапке).

use std::path::PathBuf;

use gpui_kit::App;
use serde::{Deserialize, Serialize};

const PREFERENCE_FILE: &str = "language.json";

/// Языки интерфейса: en — дефолт, ru — перевод.
pub const DEFAULT_LOCALE: &str = "en";
pub const SUPPORTED: [&str; 2] = ["en", "ru"];

#[derive(Serialize, Deserialize)]
struct LanguagePreference {
	#[serde(default = "default_language")]
	language: String,
}

fn default_language() -> String {
	DEFAULT_LOCALE.to_owned()
}

fn preference_path() -> Option<PathBuf> {
	dirs::config_dir().map(|dir| dir.join("povly-stream").join(PREFERENCE_FILE))
}

/// Текущий язык интерфейса (локаль rust-i18n).
pub fn current() -> String {
	rust_i18n::locale().to_string()
}

/// Восстановить сохранённый язык при старте (до открытия окон).
pub fn restore() {
	let Some(path) = preference_path() else {
		tracing::debug!("[ui.locale] config_dir недоступен — остаёмся на en");
		return;
	};
	let Ok(body) = std::fs::read_to_string(&path) else {
		return; // файла нет — дефолт en
	};
	match serde_json::from_str::<LanguagePreference>(&body) {
		Ok(pref) => {
			rust_i18n::set_locale(&pref.language);
			tracing::info!("[ui.locale] язык восстановлен: {}", pref.language);
		}
		Err(err) => tracing::warn!("[ui.locale] разбор language.json: {err}"),
	}
}

/// Применить язык на лету: set_locale + refresh всех окон + сохранение.
pub fn apply(lang: &str, cx: &mut App) {
	rust_i18n::set_locale(lang);
	save(lang);
	for handle in cx.windows() {
		let _ = handle.update(cx, |_, window, _| window.refresh());
	}
	tracing::info!("[ui.locale] язык применён: {lang}");
}

/// Переключить на другой поддерживаемый язык (кнопка в шапке).
pub fn toggle(cx: &mut App) {
	let target = if current() == "ru" { "en" } else { "ru" };
	apply(target, cx);
}

fn save(lang: &str) {
	let Some(path) = preference_path() else {
		tracing::debug!("[ui.locale] config_dir недоступен — язык не сохраняется");
		return;
	};
	if let Some(dir) = path.parent()
		&& let Err(err) = std::fs::create_dir_all(dir)
	{
		tracing::warn!("[ui.locale] каталог конфига {}: {err}", dir.display());
		return;
	}
	let body = match serde_json::to_string_pretty(&LanguagePreference {
		language: lang.to_owned(),
	}) {
		Ok(json) => json,
		Err(err) => {
			tracing::warn!("[ui.locale] сериализация выбора языка: {err}");
			return;
		}
	};
	match std::fs::write(&path, body + "\n") {
		Ok(()) => tracing::debug!("[ui.locale] выбор языка сохранён: {lang}"),
		Err(err) => tracing::warn!("[ui.locale] запись {}: {err}", path.display()),
	}
}
