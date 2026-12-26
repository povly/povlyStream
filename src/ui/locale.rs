//! Локализация интерфейса: en — по умолчанию, ru — перевод (rust-i18n).
//! Обе локали вшиты в бинарь макросом `i18n!` (main.rs). Выбор хранится в
//! `<config_dir>/povly-stream/language.json` и применяется на лету:
//! `set_locale` + refresh всех открытых окон (переключатель в шапке).

use std::path::PathBuf;

use gpui_kit::App;
use gpui_kit::component::button::Button;
use rust_i18n::t;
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
	// Ф3.3: толерантное чтение через config::read_json (файла нет —
	// тихо дефолт en, битый JSON — WARN и дефолт en).
	let Some(pref) =
		crate::infrastructure::config::read_json::<LanguagePreference>(&path, "ui.locale")
	else {
		return; // дефолт en
	};
	rust_i18n::set_locale(&pref.language);
	refresh_locale_cache(&pref.language);
	tracing::info!("[ui.locale] язык восстановлен: {}", pref.language);
}

/// Применить язык на лету: set_locale + refresh всех окон + сохранение.
pub fn apply(lang: &str, cx: &mut App) {
	rust_i18n::set_locale(lang);
	refresh_locale_cache(lang);
	save(lang);
	refresh_all_windows(cx);
	tracing::info!("[ui.locale] язык применён: {lang}");
}

/// Переключить на другой поддерживаемый язык (кнопка в шапке).
pub fn toggle(cx: &mut App) {
	let target = if current() == "ru" { "en" } else { "ru" };
	apply(target, cx);
}

/// Ф4.6: refresh всех открытых окон — единый паттерн перерисовки после
/// глобальных изменений (язык, настройки чата, сервер/порт оверлея).
pub fn refresh_all_windows(cx: &mut App) {
	for handle in cx.windows() {
		let _ = handle.update(cx, |_, window, _| window.refresh());
	}
}

/// Ф4.6: кнопка «EN⇄RU» для шапок окон (главное, настройки, подключение):
/// метка — язык, на который переключит клик; клик — locale::toggle
/// (set_locale + refresh всех окон). Бывшие 3 копии в
/// ui/main.rs, ui/settings.rs и ui/connect.rs.
pub fn locale_toggle_button() -> Button {
	let current_lang = current();
	Button::new("locale-toggle")
		.label(if current_lang == "ru" { "EN" } else { "RU" })
		.tooltip(if current_lang == "ru" {
			t!("main.tooltip.locale_switch_to_en")
		} else {
			t!("main.tooltip.locale_switch_to_ru")
		})
		.on_click(|_, _window, cx| {
			toggle(cx);
		})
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
	// Ф3.2: атомарная запись (tmp + rename) — прежний fs::write при
	// обрыве оставлял обрезанный language.json, деградировавший на
	// следующем старте до дефолтного en.
	if let Err(err) = crate::infrastructure::config::write_json_atomic(
		&path,
		&LanguagePreference {
			language: lang.to_owned(),
		},
		"ui.locale",
	) {
		tracing::warn!("[ui.locale] запись {}: {err}", path.display());
	} else {
		tracing::debug!("[ui.locale] выбор языка сохранён: {lang}");
	}
}
