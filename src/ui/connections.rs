//! Сохранённые каналы платформ (запрос 2026-12-24): последний подключённый
//! канал каждой платформы. Хранится в `<config_dir>/povly-stream/connections.json`
//! по образцу `chat.json`/`theme.json`: файла нет — тихо пусто (первый
//! запуск), битый JSON — warn + пусто (сохранённые каналы не роняют запуск).
//! Файловые операции выделены в функции от пути (`read_from`/`write_to`),
//! чтобы юнит-тесты работали во временном каталоге.
//!
//! Зачем: при повторном открытии окна подключения поле «канал» было пустым —
//! ник пропадал, и отключить уже подключённую платформу было нечем
//! (Disconnect берёт ключ из поля ввода). Канал запоминается при подключении
//! и предзаполняет поле при следующем открытии окна и после перезапуска.
//! Подключение — только по кнопке Connect, автоподключения при старте нет
//! (решение 2026-12-24).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::chat::models::Platform;

const CONNECTIONS_FILE: &str = "connections.json";

/// Сохранённые каналы платформ: одно поле на платформу — стабильные ключи
/// JSON, а не строковые метки.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedConnections {
	#[serde(default)]
	pub twitch: Option<String>,
	#[serde(default)]
	pub youtube: Option<String>,
	#[serde(default)]
	pub kick: Option<String>,
	#[serde(default, rename = "vk_live")]
	pub vk_live: Option<String>,
	#[serde(default)]
	pub goodgame: Option<String>,
}

impl SavedConnections {
	/// Канал платформы, если сохранён.
	pub fn channel(&self, platform: Platform) -> Option<&str> {
		match platform {
			Platform::Twitch => self.twitch.as_deref(),
			Platform::YouTube => self.youtube.as_deref(),
			Platform::Kick => self.kick.as_deref(),
			Platform::VkLive => self.vk_live.as_deref(),
			Platform::GoodGame => self.goodgame.as_deref(),
		}
	}

	/// Запомнить канал платформы (последнее подключённое значение).
	fn set_channel(&mut self, platform: Platform, channel: String) {
		match platform {
			Platform::Twitch => self.twitch = Some(channel),
			Platform::YouTube => self.youtube = Some(channel),
			Platform::Kick => self.kick = Some(channel),
			Platform::VkLive => self.vk_live = Some(channel),
			Platform::GoodGame => self.goodgame = Some(channel),
		}
	}
}

fn connections_path() -> Option<std::path::PathBuf> {
	crate::infrastructure::paths::config_dir().map(|dir| dir.join(CONNECTIONS_FILE))
}

/// Толерантное чтение из файла: нет файла — пусто (тихо, первый запуск),
/// битый JSON — warn + пусто.
fn read_from(path: &Path) -> SavedConnections {
	let Ok(body) = std::fs::read_to_string(path) else {
		return SavedConnections::default();
	};
	match serde_json::from_str::<SavedConnections>(&body) {
		Ok(connections) => {
			tracing::info!(
				"[ui.connections] сохранённые каналы загружены: {}",
				path.display()
			);
			connections
		}
		Err(err) => {
			tracing::warn!(
				"[ui.connections] разбор {}: {err} — считаем пустым",
				path.display()
			);
			SavedConnections::default()
		}
	}
}

/// Запись в файл с созданием каталога; ошибки логируются, не паникуют.
fn write_to(path: &Path, connections: &SavedConnections) {
	if let Some(dir) = path.parent()
		&& let Err(err) = std::fs::create_dir_all(dir)
	{
		tracing::warn!("[ui.connections] каталог конфига {}: {err}", dir.display());
		return;
	}
	let body = match serde_json::to_string_pretty(connections) {
		Ok(json) => json,
		Err(err) => {
			tracing::warn!("[ui.connections] сериализация каналов: {err}");
			return;
		}
	};
	match std::fs::write(path, body + "\n") {
		Ok(()) => tracing::debug!("[ui.connections] каналы сохранены: {}", path.display()),
		Err(err) => tracing::warn!("[ui.connections] запись {}: {err}", path.display()),
	}
}

/// Загрузить сохранённые каналы (чтение — при открытии окна подключения).
pub fn load() -> SavedConnections {
	let Some(path) = connections_path() else {
		tracing::debug!("[ui.connections] config_dir недоступен — каналы не загружаются");
		return SavedConnections::default();
	};
	read_from(&path)
}

/// Запомнить канал подключённой платформы (кнопка Connect): канал валиден
/// (непустой), дописывается в существующий файл — остальные платформы не
/// теряются.
pub fn save_channel(platform: Platform, channel: &str) {
	let Some(path) = connections_path() else {
		tracing::debug!("[ui.connections] config_dir недоступен — канал не сохраняется");
		return;
	};
	save_channel_at(&path, platform, channel);
}

/// Вариант от пути: файловые операции тестируемы во временном каталоге
/// (паттерн `preferences.rs`).
fn save_channel_at(path: &Path, platform: Platform, channel: &str) {
	let trimmed = channel.trim();
	if trimmed.is_empty() {
		tracing::debug!(
			"[ui.connections] пустой канал {} — не сохраняется",
			platform.label()
		);
		return;
	}
	let mut connections = read_from(path);
	connections.set_channel(platform, trimmed.to_owned());
	write_to(path, &connections);
}

#[cfg(test)]
mod tests {
	use super::{Platform, SavedConnections, read_from, save_channel_at, write_to};
	use std::path::PathBuf;

	/// Уникальный временный файл на тест: параллельные тесты не спорят.
	fn temp_connections_path(tag: &str) -> PathBuf {
		let dir =
			std::env::temp_dir().join(format!("povly-connections-test-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("временный каталог создан");
		dir.join(format!("{tag}.json"))
	}

	#[test]
	fn save_load_roundtrip_keeps_channels() {
		// Запрос 2026-12-24: канал платформы переживает запись/чтение.
		let path = temp_connections_path("roundtrip");
		let mut saved = SavedConnections::default();
		saved.set_channel(Platform::VkLive, "jove".to_owned());
		saved.set_channel(Platform::Twitch, "povly".to_owned());
		write_to(&path, &saved);
		let loaded = read_from(&path);
		assert_eq!(loaded, saved, "roundtrip connections.json");
		assert_eq!(loaded.channel(Platform::VkLive), Some("jove"));
		assert_eq!(loaded.channel(Platform::Twitch), Some("povly"));
		assert_eq!(loaded.channel(Platform::Kick), None);
		let _ = std::fs::remove_file(&path);
	}

	#[test]
	fn corrupt_json_falls_back_to_empty() {
		// Битый connections.json — пусто и warn, не паника.
		let path = temp_connections_path("corrupt");
		std::fs::write(&path, "{ not json").expect("битый файл записан");
		assert_eq!(read_from(&path), SavedConnections::default());
		let _ = std::fs::remove_file(&path);
	}

	#[test]
	fn missing_file_is_quiet_default() {
		// Первого запуска файл ещё нет — пусто без warn.
		let path = temp_connections_path("missing-does-not-exist");
		let _ = std::fs::remove_file(&path);
		assert_eq!(read_from(&path), SavedConnections::default());
	}

	#[test]
	fn save_channel_preserves_other_platforms() {
		// Запоминание канала одной платформы не затирает сохранённые каналы
		// остальных (read-modify-write, репорт 2026-12-24); пустой канал не
		// пишется вовсе.
		let path = temp_connections_path("preserve");
		let mut saved = SavedConnections::default();
		saved.set_channel(Platform::Twitch, "old_streamer".to_owned());
		write_to(&path, &saved);

		save_channel_at(&path, Platform::Kick, "  grpzdc  ");
		let loaded = read_from(&path);
		assert_eq!(loaded.channel(Platform::Twitch), Some("old_streamer"));
		assert_eq!(
			loaded.channel(Platform::Kick),
			Some("grpzdc"),
			"trim по краям"
		);

		save_channel_at(&path, Platform::YouTube, "   ");
		assert_eq!(
			read_from(&path).channel(Platform::YouTube),
			None,
			"пустой канал не пишется"
		);
		let _ = std::fs::remove_file(&path);
	}
}
