//! Ф3.1: генерик-хелперы JSON-конфигов — единая точка чтения и записи
//! (`language.json`, `connections.json`, `chat.json`, `theme.json`,
//! `logging.json`, `overlay.json`, пользовательские пресеты).
//!
//! Семантика чтения ([`read_json`], план Ф3.3): файла нет — `None` и DEBUG
//! (штатный первый запуск, без шума); битый JSON или IO-ошибка чтения —
//! WARN с ошибкой и `None` (tolerant): конфиг пользователя не роняет
//! запуск, вызывающий берёт дефолт.
//!
//! Семантика записи ([`write_json_atomic`], план Ф3.2): сериализация в
//! pretty-JSON → временный файл `<path>.tmp` → `std::fs::rename` в
//! целевой путь. Переименование в пределах одного каталога атомарно на
//! всех поддерживаемых ОС, поэтому параллельный читатель (страница
//! оверлея в OBS, второй инстанс приложения) никогда не видит полфайла:
//! прежний `std::fs::write` при обрыве оставлял обрезанный JSON, который
//! при следующем старте деградировал до дефолтов.

use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Толерантное чтение JSON-конфига. `None` — «значений нет»: файла нет
/// (DEBUG, штатный первый запуск), JSON не разобрался или файл не
/// читается (WARN с ошибкой). Ф3.3: замена копиям паттерна
/// `read_to_string` → `from_str` → дефолт по всем конфиг-файлам.
pub(crate) fn read_json<T: DeserializeOwned>(path: &Path, tag: &str) -> Option<T> {
	let body = match std::fs::read_to_string(path) {
		Ok(body) => body,
		Err(err) if err.kind() == io::ErrorKind::NotFound => {
			tracing::debug!(
				"[{tag}] файл {} отсутствует — значения по умолчанию (штатный первый запуск)",
				path.display()
			);
			return None;
		}
		Err(err) => {
			tracing::warn!("[{tag}] чтение {}: {err}", path.display());
			return None;
		}
	};
	match serde_json::from_str(&body) {
		Ok(value) => Some(value),
		Err(err) => {
			tracing::warn!("[{tag}] разбор {}: {err}", path.display());
			None
		}
	}
}

/// Атомарная запись JSON-конфига: `serde_json::to_string_pretty` →
/// `<path>.tmp` → `std::fs::rename` в целевой путь. Хвостовой `\n`
/// сохраняет байт-в-байт формат прежних записей (`body + "\n"`).
/// Ошибка (сериализация, tmp-запись, rename) возвращается вызывающему:
/// целевой файл при этом не тронут, tmp-мусор убран.
pub(crate) fn write_json_atomic<T: Serialize>(path: &Path, value: &T, tag: &str) -> io::Result<()> {
	let body = serde_json::to_string_pretty(value).map_err(|err| {
		tracing::error!("[{tag}] сериализация {}: {err}", path.display());
		io::Error::new(io::ErrorKind::InvalidData, err)
	})?;
	let mut tmp_name = path.as_os_str().to_os_string();
	tmp_name.push(".tmp");
	let tmp = PathBuf::from(tmp_name);

	if let Err(err) = std::fs::write(&tmp, body + "\n").and_then(|()| std::fs::rename(&tmp, path)) {
		// Обрыв на tmp-шаге целевой файл не трогает: убрать мусор и
		// отдать ошибку (путь в логе) вызывающему.
		let _ = std::fs::remove_file(&tmp);
		tracing::error!("[{tag}] запись {}: {err}", path.display());
		return Err(err);
	}
	tracing::debug!("[{tag}] записан атомарно: {}", path.display());
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde::Deserialize;
	use std::path::PathBuf;

	#[derive(Debug, PartialEq, Serialize, Deserialize)]
	struct Sample {
		name: String,
		count: u32,
	}

	/// Уникальный подкаталог на тест: параллельные прогоны не спорят.
	fn temp_config_dir(tag: &str) -> PathBuf {
		let dir =
			std::env::temp_dir().join(format!("povly-config-test-{tag}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("временный каталог создан");
		dir
	}

	#[test]
	fn write_creates_file_and_tmp_is_removed() {
		// Ф3.1: запись → файл существует, содержимое читается обратно,
		// временный <path>.tmp удалён (переименован в целевой путь).
		let dir = temp_config_dir("roundtrip");
		let path = dir.join("config.json");
		let value = Sample {
			name: "тёмная".to_owned(),
			count: 7,
		};

		write_json_atomic(&path, &value, "config.test").expect("запись успешна");

		assert!(path.exists(), "целевой файл создан");
		assert!(!dir.join("config.json.tmp").exists(), ".tmp удалён");
		let parsed: Sample = read_json(&path, "config.test").expect("файл разобран");
		assert_eq!(parsed, value, "содержимое пережило запись/чтение");
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn read_missing_file_is_none() {
		// Нет файла — None без паники (штатный первый запуск).
		let dir = temp_config_dir("missing");
		assert_eq!(
			read_json::<Sample>(&dir.join("absent.json"), "config.test"),
			None
		);
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn read_corrupt_json_is_none() {
		// Битый JSON — WARN + None, не паника.
		let dir = temp_config_dir("corrupt");
		let path = dir.join("config.json");
		std::fs::write(&path, "{ not json").expect("битый файл записан");
		assert_eq!(read_json::<Sample>(&path, "config.test"), None);
		let _ = std::fs::remove_dir_all(&dir);
	}
}
