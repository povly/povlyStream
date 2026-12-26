//! Пресеты тем оверлея: «поставка + каталог пользователя» — перенос
//! паттерна `ui/theme.rs` (Plan Task 3, запрос 2026-12-24 «варианты
//! темы для чата»).
//!
//! Встроенные пресеты вшиты в бинарь (`include_str!` из
//! `assets/overlay/presets/` — тот же файл отдаёт rust-embed по HTTP,
//! единый источник). Bootstrap при старте копирует в каталог
//! пользователя только **отсутствующие** файлы: правки пользователя
//! обновления не затирают (удалить файл → вернётся при следующем
//! старте). Пользовательские пресеты пишутся только в каталог
//! пользователя; при чтении они перекрывают встроенные по имени файла.

use std::path::{Path, PathBuf};

use super::models::{OverlayError, OverlayPreset, OverlayStyle};

/// Встроенные пресеты: `(имя файла, содержимое JSON)`. Дефолтный
/// «Тёмная классика» — пустой стиль: все значения из serde-дефолтов
/// моделей (единая истина с `OverlayStyle::default`).
const BUILTIN_PRESETS: &[(&str, &str)] = &[
	(
		"dark-classic.json",
		include_str!("../../assets/overlay/presets/dark-classic.json"),
	),
	(
		"light.json",
		include_str!("../../assets/overlay/presets/light.json"),
	),
	(
		"neon.json",
		include_str!("../../assets/overlay/presets/neon.json"),
	),
	(
		"compact.json",
		include_str!("../../assets/overlay/presets/compact.json"),
	),
];

/// Каталог пользовательских пресетов:
/// `<config_dir>/povly-stream/overlay/presets`. `None` — config_dir
/// недоступен (нестандартная среда): встроенные пресеты продолжают
/// работать, пользовательские не сохраняются. pub: сервер отдаёт
/// каталог списку/сохранению (Plan Task 6).
pub fn user_presets_dir() -> Option<PathBuf> {
	crate::infrastructure::paths::config_dir().map(|dir| dir.join("overlay").join("presets"))
}

/// Разобрать пресет из JSON (толерантно, урок патча 2026-12-22):
/// незнакомые поля игнорируются, значения вне диапазонов зажимаются
/// санитизацией моделей. Пустое имя — ошибка: пресет без имени нельзя
/// выбрать в редакторе.
pub fn parse_preset(json: &str) -> Result<OverlayPreset, OverlayError> {
	let mut preset: OverlayPreset = serde_json::from_str(json)?;
	if preset.style.sanitize() {
		tracing::warn!(
			"[overlay.presets] значения пресета «{}» вне допустимых — зажаты",
			preset.name
		);
	}
	if preset.name.trim().is_empty() {
		return Err(OverlayError::InvalidStyle("пустое имя пресета".to_owned()));
	}
	Ok(preset)
}

/// Скопировать отсутствующие встроенные пресеты в каталог пользователя.
/// Возвращает число скопированных; существующие файлы (в том числе
/// правленные пользователем) не трогаются.
pub fn bootstrap_presets(user_dir: &Path) -> usize {
	let mut copied = 0;
	for (filename, body) in BUILTIN_PRESETS {
		let target = user_dir.join(filename);
		if target.exists() {
			continue;
		}
		if let Some(parent) = target.parent()
			&& let Err(err) = std::fs::create_dir_all(parent)
		{
			tracing::warn!(
				"[overlay.presets] каталог пресетов {}: {err}",
				parent.display()
			);
			return copied;
		}
		match std::fs::write(&target, body) {
			Ok(()) => {
				tracing::debug!("[overlay.presets] пресет скопирован: {}", target.display());
				copied += 1;
			}
			Err(err) => {
				tracing::warn!("[overlay.presets] запись {}: {err}", target.display());
				return copied;
			}
		}
	}
	if copied > 0 {
		tracing::info!(
			"[overlay.presets] встроенные пресеты установлены: {copied} в {}",
			user_dir.display()
		);
	}
	copied
}

/// Список пресетов для редактора: встроенные + пользовательские;
/// пользовательский файл перекрывает встроенный с тем же именем
/// (правка «Тёмная классика» подхватывается без перезаписи поставки).
/// Битый пользовательский JSON — warn и пропуск, не ошибка списка.
pub fn list_presets(user_dir: &Path) -> Vec<OverlayPreset> {
	let mut presets: Vec<(String, OverlayPreset)> = Vec::new();
	for &(filename, body) in BUILTIN_PRESETS {
		match parse_preset(body) {
			Ok(preset) => presets.push((filename.to_owned(), preset)),
			Err(err) => tracing::warn!("[overlay.presets] встроенный пресет {filename}: {err}"),
		}
	}
	let entries = match std::fs::read_dir(user_dir) {
		Ok(entries) => entries,
		// Каталога ещё нет (bootstrap не запускался) — только встроенные.
		Err(_) => return presets.into_iter().map(|(_, preset)| preset).collect(),
	};
	for entry in entries.flatten() {
		let path = entry.path();
		if path.extension().is_none_or(|ext| ext != "json") {
			continue;
		}
		let Some(filename) = path.file_name().and_then(|name| name.to_str()) else {
			continue;
		};
		let Ok(body) = std::fs::read_to_string(&path) else {
			tracing::warn!("[overlay.presets] чтение {}: недоступен", path.display());
			continue;
		};
		match parse_preset(&body) {
			Ok(preset) => {
				if let Some(slot) = presets.iter_mut().find(|(name, _)| name == filename) {
					slot.1 = preset;
				} else {
					presets.push((filename.to_owned(), preset));
				}
			}
			Err(err) => tracing::warn!(
				"[overlay.presets] пользовательский пресет {}: {err} — пропущен",
				path.display()
			),
		}
	}
	presets.into_iter().map(|(_, preset)| preset).collect()
}

/// Имя файла для нового пользовательского пресета: слаг из имени
/// (алфавитно-цифровые в нижнем регистре сохраняются — кириллица
/// валидна на всех поддерживаемых ОС), прочие символы → дефис;
/// префикс `user-` отделяет от встроенных файлов.
fn preset_filename(name: &str) -> String {
	let mut slug = String::new();
	let mut prev_dash = true;
	for ch in name.to_lowercase().chars() {
		if ch.is_alphanumeric() {
			slug.push(ch);
			prev_dash = false;
		} else if !prev_dash {
			slug.push('-');
			prev_dash = true;
		}
	}
	let slug = slug.trim_matches('-');
	if slug.is_empty() {
		return "user-custom.json".to_owned();
	}
	format!("user-{slug}.json")
}

/// Сохранить пользовательский пресет («Сохранить как пресет» в
/// редакторе). Встроенные файлы не перезаписываются: запись идёт
/// только в каталог пользователя. Файл с тем же слагом перезаписывается
/// осознанно (повторное сохранение под тем же именем).
pub fn save_user_preset(
	user_dir: &Path,
	name: &str,
	style: &OverlayStyle,
) -> Result<PathBuf, OverlayError> {
	if name.trim().is_empty() {
		return Err(OverlayError::InvalidStyle("пустое имя пресета".to_owned()));
	}
	let mut preset = OverlayPreset {
		name: name.trim().to_owned(),
		style: style.clone(),
	};
	preset.style.sanitize();
	let filename = preset_filename(&preset.name);
	let target = user_dir.join(&filename);
	if let Some(parent) = target.parent()
		&& let Err(err) = std::fs::create_dir_all(parent)
	{
		return Err(OverlayError::Io(err));
	}
	// Ф3.2: атомарная запись (tmp + rename) — обрыв не оставляет
	// обрезанный JSON пресета в каталоге пользователя.
	crate::infrastructure::config::write_json_atomic(&target, &preset, "overlay.presets")?;
	tracing::info!(
		"[overlay.presets] пользовательский пресет «{}» сохранён: {}",
		preset.name,
		target.display()
	);
	Ok(target)
}

/// Каталог пресетов пользователя + bootstrap (Composition Root,
/// вызов один раз при старте). Каталог недоступен — только встроенные.
pub fn bootstrap_default_dir() {
	let Some(dir) = user_presets_dir() else {
		tracing::debug!("[overlay.presets] config_dir недоступен — bootstrap пресетов пропущен");
		return;
	};
	bootstrap_presets(&dir);
}

#[cfg(test)]
mod tests {
	use super::{bootstrap_presets, list_presets, parse_preset, preset_filename, save_user_preset};
	use crate::overlay::models::{OverlayStyle, OverlayTheme};
	use std::path::PathBuf;

	fn temp_dir(tag: &str) -> PathBuf {
		let dir = std::env::temp_dir()
			.join(format!("povly-overlay-presets-{}", std::process::id()))
			.join(tag);
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("временный каталог создан");
		dir
	}

	#[test]
	fn builtin_presets_parse_and_are_distinct() {
		// Поставка валидна: 4 пресета, имена непустые и разные.
		let presets = list_presets(&temp_dir("builtin-empty-lookup"));
		assert_eq!(presets.len(), 4, "четыре встроенных пресета");
		let mut names: Vec<_> = presets.iter().map(|p| p.name.clone()).collect();
		names.sort();
		let mut uniq = names.clone();
		uniq.dedup();
		assert_eq!(
			names.len(),
			uniq.len(),
			"имена пресетов уникальны: {names:?}"
		);
		assert!(presets.iter().all(|p| !p.name.trim().is_empty()));
	}

	#[test]
	fn bootstrap_copies_only_missing() {
		// Паттерн theme.rs: первый запуск копирует все, повтор — ничего.
		let dir = temp_dir("bootstrap");
		assert_eq!(bootstrap_presets(&dir), 4, "первый bootstrap копирует все");
		assert_eq!(bootstrap_presets(&dir), 0, "повторный — ничего не копирует");
	}

	#[test]
	fn bootstrap_keeps_user_edits() {
		// Правка пользователя переживает bootstrap (главное свойство
		// «поставка + каталог пользователя»).
		let dir = temp_dir("bootstrap-edits");
		bootstrap_presets(&dir);
		let target = dir.join("neon.json");
		let edited = r#"{"name": "Мой неон", "style": {"font_size_px": 48}}"#;
		std::fs::write(&target, edited).expect("правка записана");
		assert_eq!(bootstrap_presets(&dir), 0, "правленый файл не перезаписан");
		let body = std::fs::read_to_string(&target).expect("файл на месте");
		assert_eq!(body, edited, "содержимое пользователя сохранено");
		let listed = list_presets(&dir);
		let neon = listed
			.iter()
			.find(|p| p.name == "Мой неон")
			.expect("правка видна в списке");
		assert_eq!(neon.style.font_size_px, 48);
	}

	#[test]
	fn user_preset_overrides_builtin_by_filename() {
		// Пользовательский файл с именем встроенного перекрывает его.
		let dir = temp_dir("override");
		bootstrap_presets(&dir);
		std::fs::write(
			dir.join("light.json"),
			r#"{"name": "Светлая (моя)", "style": {"theme": "Light", "font_size_px": 44}}"#,
		)
		.expect("перекрытие записано");
		let listed = list_presets(&dir);
		assert_eq!(listed.len(), 4, "перекрытие не добавляет четвёртый дубль");
		let light = listed
			.iter()
			.find(|p| p.name.starts_with("Светлая"))
			.expect("светлая есть");
		assert_eq!(light.name, "Светлая (моя)");
	}

	#[test]
	fn save_user_preset_roundtrip() {
		// Сохранение → файл в каталоге пользователя → читается списком.
		let dir = temp_dir("save");
		let style = OverlayStyle {
			font_size_px: 44,
			theme: OverlayTheme::Light,
			..OverlayStyle::default()
		};
		let path = save_user_preset(&dir, "Неон мой", &style).expect("пресет сохранён");
		assert!(
			path.file_name()
				.expect("имя файла")
				.to_str()
				.expect("utf-8")
				.starts_with("user-")
		);
		let listed = list_presets(&dir);
		let saved = listed
			.iter()
			.find(|p| p.name == "Неон мой")
			.expect("пресет в списке");
		assert_eq!(saved.style.font_size_px, 44);
		assert_eq!(saved.style.theme, OverlayTheme::Light);
		// Повторное сохранение под тем же именем перезаписывает файл.
		let another = OverlayStyle {
			font_size_px: 20,
			..OverlayStyle::default()
		};
		save_user_preset(&dir, "Неон мой", &another).expect("повторное сохранение");
		let listed = list_presets(&dir);
		assert_eq!(listed.iter().filter(|p| p.name == "Неон мой").count(), 1);
		assert_eq!(
			listed
				.iter()
				.find(|p| p.name == "Неон мой")
				.expect("есть")
				.style
				.font_size_px,
			20
		);
	}

	#[test]
	fn save_rejects_empty_name() {
		let dir = temp_dir("save-empty");
		let err = save_user_preset(&dir, "   ", &OverlayStyle::default());
		assert!(err.is_err(), "пустое имя отклоняется");
	}

	#[test]
	fn parse_preset_sanitizes_and_rejects_empty_name() {
		// Толерантный разбор: зажим значений, ошибка на пустом имени.
		let parsed =
			parse_preset(r#"{"name": "X", "style": {"font_size_px": 5}}"#).expect("валидный");
		assert_eq!(parsed.style.font_size_px, 12);
		assert!(
			parse_preset(r#"{"style": {}}"#).is_err(),
			"без имени — ошибка"
		);
		assert!(parse_preset("{ not json").is_err(), "битый JSON — ошибка");
	}

	#[test]
	fn preset_filename_is_slug() {
		assert_eq!(preset_filename("Неон мой"), "user-неон-мой.json");
		assert_eq!(
			preset_filename("  Dark / Classic! "),
			"user-dark-classic.json"
		);
		assert_eq!(preset_filename("///"), "user-custom.json");
	}
}
