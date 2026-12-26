//! Файловый IO конфига оверлея: `<config_dir>/povly-stream/overlay.json`
//! (порт, автозапуск сервера, стиль страницы).
//!
//! Паттерн 1-в-1 из `ui/preferences.rs` (как `theme.json`/`chat.json`/
//! `language.json`): файла нет — тихо дефолты (первый запуск), битый
//! JSON — warn + дефолты: предпочтения пользователя не роняют запуск.
//! Файловые операции выделены в функции от пути (`read_from`/`write_to`),
//! чтобы юнит-тесты работали во временном каталоге, не трогая конфиг.

use std::path::Path;

use super::models::OverlayPrefs;

const PREFERENCE_FILE: &str = "overlay.json";

/// Путь конфига оверлея: `<config_dir>/povly-stream/overlay.json`.
/// pub(crate): сервер держит явный путь (Plan Task 6, инъекция в тестах).
pub(crate) fn preference_path() -> Option<std::path::PathBuf> {
	crate::infrastructure::paths::config_dir().map(|dir| dir.join(PREFERENCE_FILE))
}

/// Толерантное чтение из файла: нет файла — дефолты (тихо, первый
/// запуск), битый JSON — warn + дефолты. Успешный разбор дополнительно
/// санитизируется (`OverlayPrefs::sanitize`): зажатые значения
/// логируются моделями, файл на диске не перезаписывается — исправление
/// попадёт в файл при следующем сохранении из настроек/редактора.
fn read_from(path: &Path) -> OverlayPrefs {
	// Ф3.3: разбор через общий `config::read_json` вместо собственной
	// копии паттерна; sanitize и INFO-лог ниже — как раньше.
	let Some(mut prefs) =
		crate::infrastructure::config::read_json::<OverlayPrefs>(path, "overlay.prefs")
	else {
		return OverlayPrefs::default();
	};
	if prefs.sanitize() {
		tracing::warn!(
			"[overlay.prefs] значения в {} вне допустимых — зажаты (запись при следующем сохранении)",
			path.display()
		);
	}
	tracing::info!(
		"[overlay.prefs] конфиг оверлея загружен: порт={}, сервер={}",
		prefs.port,
		if prefs.server_enabled {
			"вкл"
		} else {
			"выкл"
		}
	);
	prefs
}

/// Запись в файл с созданием каталога; ошибки логируются, не паникуют.
/// pub(crate): POST /api/prefs пишет по явному пути (Plan Task 6).
/// Ф3.2: атомарная запись (`config::write_json_atomic`, tmp + rename) —
/// страницу оверлея в OBS читает другой процесс, полфайла недопустим.
pub(crate) fn write_to(path: &Path, prefs: &OverlayPrefs) {
	if let Some(dir) = path.parent()
		&& let Err(err) = std::fs::create_dir_all(dir)
	{
		tracing::warn!("[overlay.prefs] каталог конфига {}: {err}", dir.display());
		return;
	}
	if let Err(err) = crate::infrastructure::config::write_json_atomic(path, prefs, "overlay.prefs")
	{
		tracing::warn!("[overlay.prefs] запись {}: {err}", path.display());
	} else {
		tracing::debug!(
			"[overlay.prefs] конфиг оверлея сохранён: {}",
			path.display()
		);
	}
}

/// Загрузить конфиг оверлея при старте (Composition Root).
pub fn load() -> OverlayPrefs {
	let Some(path) = preference_path() else {
		tracing::debug!("[overlay.prefs] config_dir недоступен — конфиг оверлея по умолчанию");
		return OverlayPrefs::default();
	};
	read_from(&path)
}

/// Сохранить конфиг оверлея (смена порта в настройках, «Сохранить»
/// в редакторе стилей). Ф3.6: запись только при фактическом изменении —
/// `apply_from_global` вызывается и при каждом старте, и перезапись
/// одинакового overlay.json меняла mtime файла без нужды. Сравнение —
/// с «сырым» содержимым файла (до санитизации): sanitize-правки
/// (значения вне диапазонов) попадают на диск, как и раньше.
pub fn save(prefs: &OverlayPrefs) {
	let Some(path) = preference_path() else {
		tracing::debug!("[overlay.prefs] config_dir недоступен — конфиг оверлея не сохраняется");
		return;
	};
	// Ф3.6: файла нет (первый запуск) или он битый — пишем как раньше.
	if crate::infrastructure::config::read_json::<OverlayPrefs>(&path, "overlay.prefs").as_ref()
		== Some(prefs)
	{
		tracing::debug!("[overlay.prefs] конфиг не изменился — запись пропущена");
		return;
	}
	write_to(&path, prefs);
}

#[cfg(test)]
mod tests {
	use super::{OverlayPrefs, preference_path, read_from, write_to};
	use crate::overlay::models::{DEFAULT_PORT, OverlayStyle};
	use std::path::PathBuf;

	/// Уникальный временный файл на тест: параллельные тесты не спорят.
	fn temp_prefs_path(tag: &str) -> PathBuf {
		let dir = std::env::temp_dir().join(format!("povly-overlay-prefs-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("временный каталог создан");
		dir.join(format!("{tag}.json"))
	}

	#[test]
	fn save_load_roundtrip_keeps_values() {
		// Plan Task 2: порт и стиль переживают запись/чтение overlay.json.
		let path = temp_prefs_path("roundtrip");
		let prefs = OverlayPrefs {
			port: 9000,
			server_enabled: false,
			preset_name: String::new(),
			style: OverlayStyle {
				font_size_px: 40,
				theme: crate::overlay::models::OverlayTheme::Light,
				..OverlayStyle::default()
			},
		};
		write_to(&path, &prefs);
		let loaded = read_from(&path);
		assert_eq!(loaded, prefs, "roundtrip overlay.json");
		let _ = std::fs::remove_file(&path);
	}

	#[test]
	fn corrupt_json_falls_back_to_defaults() {
		// Битый overlay.json — дефолты и warn, не паника.
		let path = temp_prefs_path("corrupt");
		std::fs::write(&path, "{ not json").expect("битый файл записан");
		let loaded = read_from(&path);
		assert_eq!(loaded, OverlayPrefs::default(), "битый JSON → дефолты");
		assert_eq!(loaded.port, DEFAULT_PORT);
		let _ = std::fs::remove_file(&path);
	}

	#[test]
	fn missing_file_is_quiet_default() {
		// Первый запуск: файла ещё нет — дефолты без warn.
		let path = temp_prefs_path("missing-does-not-exist");
		let _ = std::fs::remove_file(&path);
		assert_eq!(read_from(&path), OverlayPrefs::default());
	}

	#[test]
	fn loaded_values_are_sanitized() {
		// Значения вне диапазонов из файла зажимаются при загрузке.
		let path = temp_prefs_path("sanitize");
		std::fs::write(&path, "{\"port\": 80, \"style\": {\"font_size_px\": 5}}")
			.expect("конфиг с невалидными значениями записан");
		let loaded = read_from(&path);
		assert_eq!(loaded.port, DEFAULT_PORT, "порт вне диапазона → дефолт");
		assert_eq!(loaded.style.font_size_px, 12, "размер шрифта зажат");
		let _ = std::fs::remove_file(&path);
	}

	#[test]
	fn write_creates_missing_parent_dirs() {
		// Пишем в несуществующий подкаталог — create_dir_all создаёт цепочку.
		let path = temp_prefs_path("nested").join("deep").join("overlay.json");
		write_to(&path, &OverlayPrefs::default());
		assert!(path.exists(), "файл создан вместе с родителями");
		let _ = std::fs::remove_dir_all(
			path.parent()
				.expect("есть родитель")
				.parent()
				.expect("корень"),
		);
	}

	#[test]
	fn preference_path_points_to_overlay_json() {
		// Имя файла — часть контракта (docs/app-guide.md, Task 11).
		let path = preference_path().expect("config_dir доступен в тестовой среде");
		assert!(path.ends_with("povly-stream/overlay.json"), "{path:?}");
	}
}
