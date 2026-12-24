//! Настройки чата (запрос 2026-12-22): размер текста сообщений.
//! Хранятся в `<config_dir>/povly-stream/chat.json` по образцу
//! `theme.json`/`language.json`: файла нет — дефолты, битый JSON — warn
//! + дефолты (предпочтения пользователя не роняют запуск). Файловые
//! операции выделены в функции от пути (`read_from`/`write_to`), чтобы
//! юнит-тесты работали во временном каталоге, не трогая конфиг. Ники
//! для упоминаний не настраиваются вручную (фидбек 2026-12-22) —
//! выводятся из подключённых Twitch-каналов ([`chat_render_prefs`]).

use std::path::Path;

use gpui_kit::{App, Entity, Global};
use serde::{Deserialize, Serialize};

use crate::state::StateGlobal;

const PREFERENCE_FILE: &str = "chat.json";

/// GPUI-глобал настроек чата: доступ из любой точки UI, регистрируется
/// в Composition Root (`app::run`). Решение 2026-12-22: отдельный глобал,
/// а не поле `AppState` — ARCHITECTURE.md запрещает тиражировать
/// исключение state→ui (как `ui::platforms`) без обсуждения. Мутации —
/// только через `entity.update`; после смены — refresh всех окон
/// (паттерн `locale::apply`).
pub struct ChatPrefsGlobal {
	pub prefs: Entity<ChatPrefs>,
}

impl Global for ChatPrefsGlobal {}

/// Размер текста сообщений чата (запрос 2026-12-22).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ChatTextSize {
	/// Крупнее дефолта — читаемость на стрим-мониторе.
	Small,
	/// Дефолт окна.
	#[default]
	Normal,
	/// Крупный — для дистанции до экрана.
	Large,
}

impl ChatTextSize {
	/// Размер текста тела сообщения в px. Normal = 16.0 — дефолт окна
	/// gpui (`rem_size`), сохраняет текущий вид; значения сверяются
	/// визуально при ручном тесте (план, Task 20).
	pub fn px(self) -> f32 {
		match self {
			ChatTextSize::Small => 13.0,
			ChatTextSize::Normal => 16.0,
			ChatTextSize::Large => 19.0,
		}
	}

	/// Все значения по возрастанию — перебор в UI настроек.
	pub const ALL: [ChatTextSize; 3] = [
		ChatTextSize::Small,
		ChatTextSize::Normal,
		ChatTextSize::Large,
	];
}

/// Настройки чата, живущие в `chat.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChatPrefs {
	/// Размер текста сообщений.
	#[serde(default)]
	pub text_size: ChatTextSize,
	/// Скрывать ботов (запрос 2026-12-24): строки авторов с «bot» в
	/// логине/имени (nightbot, streamelements, …) не показываются в чате.
	#[serde(default)]
	pub hide_bots: bool,
}

fn preference_path() -> Option<std::path::PathBuf> {
	dirs::config_dir().map(|dir| dir.join("povly-stream").join(PREFERENCE_FILE))
}

/// Толерантное чтение из файла: нет файла — дефолты (тихо, первый запуск),
/// битый JSON — warn + дефолты.
fn read_from(path: &Path) -> ChatPrefs {
	let Ok(body) = std::fs::read_to_string(path) else {
		return ChatPrefs::default();
	};
	match serde_json::from_str::<ChatPrefs>(&body) {
		Ok(prefs) => {
			tracing::info!(
				"[ui.prefs] настройки чата загружены: size={:?}",
				prefs.text_size
			);
			prefs
		}
		Err(err) => {
			tracing::warn!(
				"[ui.prefs] разбор {}: {err} — настройки по умолчанию",
				path.display()
			);
			ChatPrefs::default()
		}
	}
}

/// Запись в файл с созданием каталога; ошибки логируются, не паникуют.
fn write_to(path: &Path, prefs: &ChatPrefs) {
	if let Some(dir) = path.parent()
		&& let Err(err) = std::fs::create_dir_all(dir)
	{
		tracing::warn!("[ui.prefs] каталог конфига {}: {err}", dir.display());
		return;
	}
	let body = match serde_json::to_string_pretty(prefs) {
		Ok(json) => json,
		Err(err) => {
			tracing::warn!("[ui.prefs] сериализация настроек чата: {err}");
			return;
		}
	};
	match std::fs::write(path, body + "\n") {
		Ok(()) => tracing::debug!("[ui.prefs] настройки чата сохранены: {}", path.display()),
		Err(err) => tracing::warn!("[ui.prefs] запись {}: {err}", path.display()),
	}
}

/// Загрузить настройки чата при старте (Composition Root).
pub fn load() -> ChatPrefs {
	let Some(path) = preference_path() else {
		tracing::debug!("[ui.prefs] config_dir недоступен — настройки чата по умолчанию");
		return ChatPrefs::default();
	};
	read_from(&path)
}

/// Сохранить настройки чата (после изменения в окне настроек).
pub fn save(prefs: &ChatPrefs) {
	let Some(path) = preference_path() else {
		tracing::debug!("[ui.prefs] config_dir недоступен — настройки чата не сохраняются");
		return;
	};
	write_to(&path, prefs);
}

/// Снимок настроек чата, нужных рендеру строки сообщения (запрос
/// 2026-12-22): ники для упоминаний и размер текста. Копия делается
/// один раз на строку/окно — render остаётся чистой функцией от
/// снапшотов.
#[derive(Debug, Clone)]
pub struct ChatRenderPrefs {
	/// Логины подключённых Twitch-каналов (фидбек 2026-12-22: «свой
	/// ник» = логин канала, упоминания @логин подсвечиваются
	/// автоматически, ручная настройка не нужна). Пусто — выключено.
	pub mention_nicks: Vec<String>,
	/// Размер текста тела сообщения в px.
	pub text_px: f32,
	/// Скрывать ботов (запрос 2026-12-24): строки с «bot» в логине/имени.
	pub hide_bots: bool,
}

impl Default for ChatRenderPrefs {
	fn default() -> Self {
		Self {
			mention_nicks: Vec::new(),
			text_px: ChatTextSize::default().px(),
			hide_bots: false,
		}
	}
}

/// Снять настройки чата для рендера (только чтение — безопасно в
/// render): размер текста из глобала настроек, ники упоминаний —
/// логины подключённых Twitch-каналов из состояния. Глобал не
/// зарегистрирован — дефолты.
pub fn chat_render_prefs(cx: &App) -> ChatRenderPrefs {
	let mut prefs = cx
		.try_global::<ChatPrefsGlobal>()
		.map(|global| ChatRenderPrefs {
			mention_nicks: Vec::new(),
			text_px: global.prefs.read(cx).text_size.px(),
			hide_bots: global.prefs.read(cx).hide_bots,
		})
		.unwrap_or_default();
	if let Some(state) = cx.try_global::<StateGlobal>() {
		prefs.mention_nicks = state.state.read(cx).twitch_channel_logins();
	}
	prefs
}

/// Применить изменение настроек чата из UI (запрос 2026-12-22):
/// `entity.update` (мутация состояния — только так, ARCHITECTURE.md),
/// сохранение в chat.json, refresh всех окон (паттерн `locale::apply` —
/// перерисовка чата без подписок) и лог изменения.
pub fn update_global(cx: &mut App, change: impl FnOnce(&mut ChatPrefs)) {
	let entity = cx
		.try_global::<ChatPrefsGlobal>()
		.map(|global| global.prefs.clone());
	let Some(entity) = entity else {
		tracing::warn!("[ui.prefs] ChatPrefsGlobal не зарегистрирован — изменение пропущено");
		return;
	};
	entity.update(cx, |prefs, _| {
		change(prefs);
		tracing::info!(
			"[ui.prefs] настройки чата изменены: size={:?}",
			prefs.text_size
		);
	});
	let snapshot = entity.read(cx).clone();
	save(&snapshot);
	for handle in cx.windows() {
		let _ = handle.update(cx, |_, window, _| window.refresh());
	}
}

#[cfg(test)]
mod tests {
	use super::{ChatPrefs, ChatTextSize, read_from, write_to};
	use std::path::PathBuf;

	/// Уникальный временный файл на тест: параллельные тесты не спорят.
	fn temp_prefs_path(tag: &str) -> PathBuf {
		let dir = std::env::temp_dir().join(format!("povly-prefs-test-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("временный каталог создан");
		dir.join(format!("{tag}.json"))
	}

	#[test]
	fn save_load_roundtrip_keeps_size() {
		// Запрос 2026-12-22: размер текста переживает запись/чтение.
		let path = temp_prefs_path("roundtrip");
		let prefs = ChatPrefs {
			text_size: ChatTextSize::Large,
			hide_bots: false,
		};
		write_to(&path, &prefs);
		let loaded = read_from(&path);
		assert_eq!(loaded, prefs, "roundtrip chat.json");
		let _ = std::fs::remove_file(&path);
	}

	#[test]
	fn corrupt_json_falls_back_to_defaults() {
		// Запрос 2026-12-22: битый chat.json — дефолты и warn, не паника.
		let path = temp_prefs_path("corrupt");
		std::fs::write(&path, "{ not json").expect("битый файл записан");
		let loaded = read_from(&path);
		assert_eq!(loaded, ChatPrefs::default(), "битый JSON → дефолты");
		assert_eq!(loaded.text_size, ChatTextSize::Normal);
		let _ = std::fs::remove_file(&path);
	}

	#[test]
	fn missing_file_is_quiet_default() {
		// Первого запуска файл ещё нет — дефолты без warn.
		let path = temp_prefs_path("missing-does-not-exist");
		let _ = std::fs::remove_file(&path);
		assert_eq!(read_from(&path), ChatPrefs::default());
	}

	#[test]
	fn text_size_px_grows_with_setting() {
		// Запрос 2026-12-22: размеры различимы и растут вместе с настройкой.
		assert!(ChatTextSize::Small.px() < ChatTextSize::Normal.px());
		assert!(ChatTextSize::Normal.px() < ChatTextSize::Large.px());
	}
}
