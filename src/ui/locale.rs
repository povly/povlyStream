//! Локализация интерфейса: en — по умолчанию, ru — перевод (rust-i18n).
//! Обе локали вшиты в бинарь макросом `i18n!` (main.rs). Выбор хранится в
//! `<config_dir>/povly-stream/language.json` и применяется на лету:
//! `set_locale` + refresh всех открытых окон (переключатель в шапке).

use std::path::PathBuf;

use gpui_kit::App;
use serde::{Deserialize, Serialize};

const PREFERENCE_FILE: &str = "language.json";

/// Языки интерфейса: en — дефолт, ru — перевод (переключение EN⇄RU).
pub const DEFAULT_LOCALE: &str = "en";

#[derive(Serialize, Deserialize)]
struct LanguagePreference {
	#[serde(default = "default_language")]
	language: String,
}

fn default_language() -> String {
	DEFAULT_LOCALE.to_owned()
}

fn preference_path() -> Option<PathBuf> {
	crate::infrastructure::paths::config_dir().map(|dir| dir.join(PREFERENCE_FILE))
}

/// Текущий язык интерфейса (H7: кешированная &'static str —
/// rust_i18n::locale() аллоцирует String на каждый вызов, а current
/// зовётся из render на каждый кадр). Обновляется в set_locale.
static CURRENT_LOCALE: std::sync::Mutex<&'static str> = std::sync::Mutex::new("en");

pub fn current() -> &'static str {
	*CURRENT_LOCALE
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// После rust_i18n::set_locale — синхронизировать кеш (утечка строки
/// ограничена редкими переключениями EN⇄RU).
fn refresh_locale_cache(lang: &str) {
	let leaked: &'static str = Box::leak(lang.to_owned().into_boxed_str());
	*CURRENT_LOCALE
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner) = leaked;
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
			refresh_locale_cache(&pref.language);
			tracing::info!("[ui.locale] язык восстановлен: {}", pref.language);
		}
		Err(err) => tracing::warn!("[ui.locale] разбор language.json: {err}"),
	}
}

/// Применить язык на лету: set_locale + refresh всех окон + сохранение.
pub fn apply(lang: &str, cx: &mut App) {
	rust_i18n::set_locale(lang);
	refresh_locale_cache(lang);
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
