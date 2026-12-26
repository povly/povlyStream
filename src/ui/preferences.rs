//! Настройки чата: фильтр ботов (запрос 2026-12-24). Стилевые настройки
//! (шрифты/размер/тема) — в редакторе оверлея; размер текста окна чата
//! зафиксирован ([`CHAT_TEXT_PX`], решение 2026-12-25 — не дублировать
//! редактор).
//! Хранятся в `<config_dir>/povly-stream/chat.json` по образцу
//! `theme.json`/`language.json`: файла нет — дефолты, битый JSON —
//! warn с дефолтами (предпочтения пользователя не роняют запуск). Файловые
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

/// Фиксированный размер текста окна чата (px). Настройка размера
/// убрана (решение 2026-12-25): стилевое — в редакторе оверлея,
/// дублировать не нужно.
pub const CHAT_TEXT_PX: f32 = 16.0;

/// Дефолт бюджета декодированных кадров смайлов, МБ (Ф5.3). Источник
/// истины — константа движка gpui (vendor-патч image_cache), сюда
/// переносится константной арифметикой, чтобы два места не разъехались.
pub const DEFAULT_IMAGE_CACHE_MB: u32 = (gpui_kit::IMAGE_CACHE_BUDGET_BYTES / 1024 / 1024) as u32;

/// Дефолт лимита дискового кеша картинок, МБ (Ф5.3). Источник истины —
/// [`crate::emotes::images::DISK_CACHE_LIMIT`].
pub const DEFAULT_DISK_CACHE_MB: u32 =
	(crate::emotes::images::DISK_CACHE_LIMIT / 1024 / 1024) as u32;

/// Настройки чата, живущие в `chat.json`. Контейнерный `serde(default)`:
/// в файлах старых версий новых полей нет — подставляются дефолты ниже
/// (константы лимитов, Ф5.3), а не нули.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatPrefs {
	/// Скрывать ботов (запрос 2026-12-24): строки авторов с «bot» в
	/// логине/имени (nightbot, streamelements, …) не показываются в чате.
	#[serde(default)]
	pub hide_bots: bool,
	/// Бюджет декодированных кадров смайлов в памяти движка gpui, МБ
	/// (Ф5.3): при превышении выгружаются давно неиспользуемые картинки
	/// (LRU, vendor-патч image_cache). Ключ camelCase — как в плане.
	#[serde(rename = "imageCacheMb")]
	pub image_cache_mb: u32,
	/// Лимит дискового кеша картинок, МБ (Ф5.3): при превышении
	/// удаляются старейшие файлы по mtime (при старте и смене лимита).
	#[serde(rename = "diskCacheMb")]
	pub disk_cache_mb: u32,
}

impl Default for ChatPrefs {
	/// Дефолты — константы лимитов из кода: пока пользователь не задал
	/// значения, поведение прежнее (96 МБ декодированных кадров, 512 МБ
	/// диск — vendor-патч и `emotes::images` соответственно).
	fn default() -> Self {
		Self {
			hide_bots: false,
			image_cache_mb: DEFAULT_IMAGE_CACHE_MB,
			disk_cache_mb: DEFAULT_DISK_CACHE_MB,
		}
	}
}

fn preference_path() -> Option<std::path::PathBuf> {
	crate::infrastructure::paths::config_dir().map(|dir| dir.join(PREFERENCE_FILE))
}

/// Толерантное чтение из файла: нет файла — дефолты (тихо, первый запуск),
/// битый JSON — warn + дефолты. Ф3.3: разбор через общий
/// `config::read_json` вместо собственной копии паттерна.
fn read_from(path: &Path) -> ChatPrefs {
	match crate::infrastructure::config::read_json::<ChatPrefs>(path, "ui.prefs") {
		Some(prefs) => {
			tracing::info!(
				"[ui.prefs] настройки чата загружены: hide_bots={}, imageCacheMb={}, diskCacheMb={}",
				prefs.hide_bots,
				prefs.image_cache_mb,
				prefs.disk_cache_mb
			);
			prefs
		}
		None => ChatPrefs::default(),
	}
}

/// Запись в файл с созданием каталога; ошибки логируются, не паникуют.
/// Ф3.2: атомарная запись (`config::write_json_atomic`, tmp + rename).
fn write_to(path: &Path, prefs: &ChatPrefs) {
	if let Some(dir) = path.parent()
		&& let Err(err) = std::fs::create_dir_all(dir)
	{
		tracing::warn!("[ui.prefs] каталог конфига {}: {err}", dir.display());
		return;
	}
	if let Err(err) = crate::infrastructure::config::write_json_atomic(path, prefs, "ui.prefs") {
		tracing::warn!("[ui.prefs] запись {}: {err}", path.display());
	} else {
		tracing::debug!("[ui.prefs] настройки чата сохранены: {}", path.display());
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
/// 2026-12-22): ники для упоминаний и размер текста. Снимается один раз
/// на кадр (H1) — render остаётся чистой функцией от снапшотов.
#[derive(Debug, Clone, Default)]
pub struct ChatRenderPrefs {
	/// Логины подключённых Twitch-каналов (фидбек 2026-12-22: «свой
	/// ник» = логин канала, упоминания @логин подсвечиваются
	/// автоматически, ручная настройка не нужна). Пусто — выключено.
	pub mention_nicks: Vec<String>,
	/// Скрывать ботов (запрос 2026-12-24): строки с «bot» в логине/имени.
	pub hide_bots: bool,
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
			"[ui.prefs] настройки чата изменены: hide_bots={}, imageCacheMb={}, diskCacheMb={}",
			prefs.hide_bots,
			prefs.image_cache_mb,
			prefs.disk_cache_mb
		);
	});
	let snapshot = entity.read(cx).clone();
	save(&snapshot);
	crate::ui::locale::refresh_all_windows(cx);
}

/// Применить бюджеты кешей из настроек (Ф5.3): бюджет декодированных
/// кадров движка gpui (vendor-патч image_cache, рантайм-override) и
/// чистка дискового кеша картинок до лимита. Вызывается при старте
/// (`app::run`, Composition Root) и из окна настроек; файловая работа
/// чистки — в `spawn_blocking` (ARCHITECTURE.md: не в render).
/// Значения меньше 1 МБ (ручная правка chat.json) приводятся к 1 —
/// нулевой бюджет немедленно вытеснял бы всё.
pub fn apply_cache_budgets(cx: &mut App, image_cache_mb: u32, disk_cache_mb: u32) {
	let image_bytes = image_cache_mb.max(1) as usize * 1024 * 1024;
	gpui_kit::set_image_cache_budget_bytes(image_bytes);
	tracing::info!(
		image_cache_mb,
		"[ui.prefs] бюджет декодированных кадров движка применён"
	);

	let Some(images) = cx
		.try_global::<crate::app::EmoteGlobal>()
		.map(|global| global.images.clone())
	else {
		return;
	};
	let disk_bytes = disk_cache_mb.max(1) as u64 * 1024 * 1024;
	cx.global::<crate::app::TokioGlobal>()
		.0
		.handle()
		.clone()
		.spawn_blocking(move || images.evict_disk(disk_bytes));
	tracing::debug!(disk_cache_mb, "[ui.prefs] чистка дискового кеша запущена");
}

/// Смена одного бюджета из окна настроек: сохранить через
/// [`update_global`] (chat.json + перерисовка окон) и немедленно
/// применить к кешам ([`apply_cache_budgets`]).
fn set_budget(cx: &mut App, change: impl FnOnce(&mut ChatPrefs)) {
	update_global(cx, change);
	let Some(global) = cx.try_global::<ChatPrefsGlobal>() else {
		return;
	};
	let prefs = global.prefs.read(cx).clone();
	apply_cache_budgets(cx, prefs.image_cache_mb, prefs.disk_cache_mb);
}

/// Бюджет декодированных смайлов из окна настроек (Ф5.3), МБ.
pub fn set_image_cache_budget(cx: &mut App, mb: u32) {
	set_budget(cx, |prefs| prefs.image_cache_mb = mb);
}

/// Лимит дискового кеша картинок из окна настроек (Ф5.3), МБ.
pub fn set_disk_cache_budget(cx: &mut App, mb: u32) {
	set_budget(cx, |prefs| prefs.disk_cache_mb = mb);
}

#[cfg(test)]
mod tests {
	use super::{ChatPrefs, read_from, write_to};
	use std::path::PathBuf;

	/// Уникальный временный файл на тест: параллельные тесты не спорят.
	fn temp_prefs_path(tag: &str) -> PathBuf {
		let dir = std::env::temp_dir().join(format!("povly-prefs-test-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("временный каталог создан");
		dir.join(format!("{tag}.json"))
	}

	#[test]
	fn save_load_roundtrip_keeps_size() {
		// Запрос 2026-12-22: размер текста переживает запись/чтение;
		// Ф5.3: бюджеты кешей тоже переживают roundtrip.
		let path = temp_prefs_path("roundtrip");
		let prefs = ChatPrefs {
			hide_bots: true,
			image_cache_mb: 256,
			disk_cache_mb: 1024,
		};
		write_to(&path, &prefs);
		let loaded = read_from(&path);
		assert_eq!(loaded, prefs, "roundtrip chat.json");
		assert!(loaded.hide_bots, "hide_bots пережил roundtrip");
		assert_eq!(loaded.image_cache_mb, 256, "imageCacheMb пережил roundtrip");
		assert_eq!(loaded.disk_cache_mb, 1024, "diskCacheMb пережил roundtrip");
		let _ = std::fs::remove_file(&path);
	}

	#[test]
	fn budgets_are_camel_case_keys() {
		// Ф5.3: ключи chat.json — camelCase по плану (imageCacheMb,
		// diskCacheMb), чтобы не путались с дефолтными snake_case.
		let json = serde_json::to_string(&ChatPrefs::default()).expect("сериализован");
		assert!(
			json.contains("\"imageCacheMb\""),
			"ключ imageCacheMb: {json}"
		);
		assert!(json.contains("\"diskCacheMb\""), "ключ diskCacheMb: {json}");
		assert!(!json.contains("image_cache_mb"), "нет snake_case: {json}");
	}

	#[test]
	fn old_json_without_budgets_gets_constants() {
		// Ф5.3: chat.json от старой версии без новых полей — дефолты из
		// констант лимитов (96/512), не нули; дефолтное поведение прежнее.
		let path = temp_prefs_path("old-json");
		std::fs::write(&path, r#"{ "hide_bots": true }"#).expect("файл записан");
		let loaded = read_from(&path);
		assert!(loaded.hide_bots);
		assert_eq!(loaded.image_cache_mb, super::DEFAULT_IMAGE_CACHE_MB);
		assert_eq!(loaded.disk_cache_mb, super::DEFAULT_DISK_CACHE_MB);
		assert_eq!(
			super::DEFAULT_IMAGE_CACHE_MB,
			96,
			"дефолт = константа движка"
		);
		assert_eq!(
			super::DEFAULT_DISK_CACHE_MB,
			512,
			"дефолт = DISK_CACHE_LIMIT"
		);
		let _ = std::fs::remove_file(&path);
	}

	#[test]
	fn corrupt_json_falls_back_to_defaults() {
		// Запрос 2026-12-22: битый chat.json — дефолты и warn, не паника.
		let path = temp_prefs_path("corrupt");
		std::fs::write(&path, "{ not json").expect("битый файл записан");
		let loaded = read_from(&path);
		assert_eq!(loaded, ChatPrefs::default(), "битый JSON → дефолты");
		assert!(!loaded.hide_bots);
		let _ = std::fs::remove_file(&path);
	}

	#[test]
	fn missing_file_is_quiet_default() {
		// Первого запуска файл ещё нет — дефолты без warn.
		let path = temp_prefs_path("missing-does-not-exist");
		let _ = std::fs::remove_file(&path);
		assert_eq!(read_from(&path), ChatPrefs::default());
	}
}
