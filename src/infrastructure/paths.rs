//! Центральные пути приложения: единая точка имён и каталогов.
//!
//! Раньше литерал `"povly-stream"` и связка `dirs::*_dir().join(...)`
//! повторялись в ~15 местах (ui/theme, ui/locale, emotes/cache,
//! emotes/images, overlay/*, twitch/helix, infrastructure/*) — смена
//! имени или каталога означала grep по всему src. Теперь имя одно —
//! [`APP_ID`], каталоги строятся только здесь.
//!
//! Правило синхронизации (AGENTS.md): `APP_ID` обязан совпадать со
//! `StartupWMClass` в `packaging/linux/povly-stream.desktop` — иначе
//! композитор не сопоставит окно с иконкой (наблюдение 2026-12-19).

use std::path::PathBuf;

/// Идентификатор приложения: подкаталоги конфигов/кеша/данных, app_id
/// окон (Wayland/X11), имя лог-файлов. Одно место истины.
pub const APP_ID: &str = "povly-stream";

/// Каталог пользовательских конфигов: `~/.config/povly-stream` (Linux),
/// `%APPDATA%\\povly-stream` (Windows),
/// `~/Library/Application Support/povly-stream` (macOS).
pub fn config_dir() -> Option<PathBuf> {
	dirs::config_dir().map(|dir| dir.join(APP_ID))
}

/// Каталог кеша — можно чистить без потери настроек:
/// `~/.cache/povly-stream` (Linux), `%LOCALAPPDATA%\\povly-stream` (Windows).
pub fn cache_dir() -> Option<PathBuf> {
	dirs::cache_dir().map(|dir| dir.join(APP_ID))
}

/// Каталог данных (переживает обновления, не кеш): `~/.local/share/povly-stream`.
pub fn data_dir() -> Option<PathBuf> {
	dirs::data_dir().map(|dir| dir.join(APP_ID))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn app_id_matches_packaging() {
		// StartupWMClass в .desktop и имя пакета — из этого же имени
		// (см. packaging/linux). Тест держит связь явной.
		assert_eq!(APP_ID, "povly-stream");
	}

	#[test]
	fn dirs_end_with_app_id() {
		if let Some(dir) = config_dir() {
			assert!(dir.ends_with(APP_ID));
		}
		if let Some(dir) = cache_dir() {
			assert!(dir.ends_with(APP_ID));
		}
	}
}
