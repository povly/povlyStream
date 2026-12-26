//! Кеш наборов смайлов: память + диск (`dirs::cache_dir()`).
//!
//! Двухуровневый кеш по плану (Requirements Reconciliation, §6
//! `docs/integrations.md`): чтение — сначала память, затем диск;
//! запись — в оба уровня, диск — best effort (недоступная файловая
//! система деградирует кеш до памяти, но не ломает чат). Записи
//! устаревают по TTL; инвалидация — точечная, по провайдеру и полная.
//!
//! Файловые операции синхронные, но маленькие — как и все методы кеша
//! вызывать из фоновых tokio-задач, не из render() (ARCHITECTURE.md).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::emotes::models::{EmoteError, EmoteScope, EmoteSet, Provider};

/// TTL набора по умолчанию: смайлы меняются редко, суток достаточно
/// (точечная инвалидация — по событиям провайдера, будущая фаза).
pub const DEFAULT_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// Верхняя граница записей памяти (Task 9): посещённых каналов ×
/// провайдеров; при превышении вытесняются старейшие по времени
/// загрузки (приближённый LRU — без касаний при get).
const MAX_MEMORY_ENTRIES: usize = 1024;

/// Ключ кеша: провайдер × область.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
	provider: Provider,
	scope: EmoteScope,
}

/// Запись в памяти: набор + момент загрузки (для TTL).
struct MemoryEntry {
	loaded_at: Instant,
	set: EmoteSet,
}

/// Версия дискового формата. Поднимается при изменении **содержимого**
/// наборов, чтобы старые записи отбрасывались, а не обслуживались
/// (2026-12-25 → v2: коды смайлов GoodGame обёрнуты в двоеточия
/// «:имя:» — записи v1 с голыми кодами рисовали «: смайлик :»).
const DISK_FORMAT: u32 = 2;

/// Конверт дискового формата: версия + время загрузки (unix, секунды) + набор.
#[derive(Serialize, Deserialize)]
struct CachedSet {
	/// Отсутствует в записях v1 — default даёт 0, не равный DISK_FORMAT → промах.
	#[serde(default)]
	format: u32,
	fetched_at_unix: u64,
	set: EmoteSet,
}

/// Двухуровневый кеш наборов смайлов.
pub struct EmoteCache {
	ttl: Duration,
	/// Корень дискового кеша; `None` — `cache_dir()` недоступен,
	/// работает только память (деградация, не ошибка).
	disk_root: Option<PathBuf>,
	memory: Mutex<HashMap<CacheKey, MemoryEntry>>,
	/// Лимит записей памяти (Task 9; инъекция для тестов).
	max_entries: usize,
}

impl Default for EmoteCache {
	fn default() -> Self {
		Self::new()
	}
}

impl EmoteCache {
	/// Кеш с TTL по умолчанию и диском в `<cache_dir()/povly-stream/emotes>`.
	pub fn new() -> Self {
		let disk_root = crate::infrastructure::paths::cache_dir().map(|dir| dir.join("emotes"));
		match &disk_root {
			Some(root) => tracing::debug!(
				root = %root.display(),
				"[emotes.cache] кеш создан (память + диск)"
			),
			None => tracing::warn!("[emotes.cache] cache_dir() недоступен — кеш только в памяти"),
		}
		Self {
			ttl: DEFAULT_TTL,
			disk_root,
			memory: Mutex::new(HashMap::new()),
			max_entries: MAX_MEMORY_ENTRIES,
		}
	}

	/// Переопределить TTL (например, `Duration::ZERO` — всё сразу
	/// считается устаревшим). Инъекция для тестов.
	#[allow(dead_code)]
	pub fn with_ttl(mut self, ttl: Duration) -> Self {
		self.ttl = ttl;
		self
	}

	/// Переопределить корень дискового кеша (тесты, нестандартные
	/// расположения). Инъекция для тестов.
	#[allow(dead_code)]
	pub fn with_root(mut self, root: PathBuf) -> Self {
		self.disk_root = Some(root);
		self
	}

	/// Переопределить лимит записей памяти (тесты Task 9).
	#[cfg(test)]
	fn with_max_entries(mut self, max_entries: usize) -> Self {
		self.max_entries = max_entries;
		self
	}

	/// Число наборов, удерживаемых памятью (Ф5.3, живая диагностика
	/// окна настроек): короткий lock без клонов наборов — безопасно
	/// дёргать из render(). Декодированные кадры картинок живут в
	/// движке gpui (см. docs/emotes.md §11), здесь — метаданные наборов.
	pub fn memory_entries(&self) -> usize {
		self.lock_memory().len()
	}

	/// Гетеры конфигурации (диагностика/тесты инъекций).
	#[allow(dead_code)]
	pub fn ttl(&self) -> Duration {
		self.ttl
	}

	#[allow(dead_code)]
	pub fn root(&self) -> Option<&Path> {
		self.disk_root.as_deref()
	}

	/// Взять набор из кеша: память → диск. `None` — промах или устарел.
	pub fn get(&self, provider: Provider, scope: &EmoteScope) -> Option<EmoteSet> {
		let key = CacheKey {
			provider,
			scope: scope.clone(),
		};

		if let Some(entry) = self.lock_memory().get(&key) {
			if entry.loaded_at.elapsed() < self.ttl {
				tracing::debug!(
					provider = provider.slug(),
					scope = %scope.label(),
					"[emotes.cache] попадание (память)"
				);
				return Some(entry.set.clone());
			}
			tracing::debug!(
				provider = provider.slug(),
				scope = %scope.label(),
				"[emotes.cache] запись в памяти устарела"
			);
		}

		if let Some(set) = self.get_from_disk(provider, scope) {
			self.lock_memory().insert(
				key,
				MemoryEntry {
					loaded_at: Instant::now(),
					set: set.clone(),
				},
			);
			self.enforce_memory_cap();
			return Some(set);
		}

		tracing::debug!(
			provider = provider.slug(),
			scope = %scope.label(),
			"[emotes.cache] промах кеша"
		);
		None
	}

	/// Сохранить набор: память + диск (best effort).
	pub fn put(&self, provider: Provider, set: &EmoteSet) {
		let key = CacheKey {
			provider,
			scope: set.scope().clone(),
		};
		self.lock_memory().insert(
			key,
			MemoryEntry {
				loaded_at: Instant::now(),
				set: set.clone(),
			},
		);
		tracing::debug!(
			provider = provider.slug(),
			scope = %set.scope().label(),
			count = set.len(),
			"[emotes.cache] набор сохранён в память"
		);
		self.enforce_memory_cap();

		let Some(root) = &self.disk_root else {
			return;
		};
		let path = self.set_path(root, provider, set.scope());
		let cached = CachedSet {
			format: DISK_FORMAT,
			fetched_at_unix: unix_now(),
			set: set.clone(),
		};
		let write = || -> Result<(), EmoteError> {
			if let Some(parent) = path.parent() {
				fs::create_dir_all(parent)?;
			}
			let raw = serde_json::to_string(&cached)?;
			fs::write(&path, raw)?;
			Ok(())
		};
		match write() {
			Ok(()) => {
				tracing::debug!(path = %path.display(), "[emotes.cache] набор сохранён на диск")
			}
			Err(err) => tracing::warn!(
				path = %path.display(),
				%err,
				"[emotes.cache] не удалось записать файл кеша — работаем без диска"
			),
		}
	}

	/// Точечная инвалидация: убрать набор из памяти и с диска
	/// (обновление наборов — фаза авторизации/бот-фич).
	#[allow(dead_code)]
	pub fn invalidate(&self, provider: Provider, scope: &EmoteScope) {
		let key = CacheKey {
			provider,
			scope: scope.clone(),
		};
		if self.lock_memory().remove(&key).is_some() {
			tracing::debug!(
				provider = provider.slug(),
				scope = %scope.label(),
				"[emotes.cache] набор удалён из памяти"
			);
		}

		let Some(root) = &self.disk_root else {
			return;
		};
		let path = self.set_path(root, provider, scope);
		match fs::remove_file(&path) {
			Ok(()) => tracing::debug!(path = %path.display(), "[emotes.cache] файл кеша удалён"),
			Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
			Err(err) => tracing::warn!(
				path = %path.display(),
				%err,
				"[emotes.cache] не удалось удалить файл кеша"
			),
		}
	}

	/// Инвалидация всех наборов провайдера (память + его каталог на
	/// диске; обновление наборов — фаза авторизации/бот-фич).
	#[allow(dead_code)]
	pub fn invalidate_provider(&self, provider: Provider) {
		let mut removed = 0usize;
		self.lock_memory().retain(|key, _| {
			if key.provider == provider {
				removed += 1;
				false
			} else {
				true
			}
		});
		tracing::debug!(
			provider = provider.slug(),
			removed,
			"[emotes.cache] наборы провайдера удалены из памяти"
		);

		let Some(root) = &self.disk_root else {
			return;
		};
		let dir = root.join(provider.slug());
		match fs::remove_dir_all(&dir) {
			Ok(()) => tracing::debug!(
				dir = %dir.display(),
				"[emotes.cache] каталог провайдера удалён с диска"
			),
			Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
			Err(err) => tracing::warn!(
				dir = %dir.display(),
				%err,
				"[emotes.cache] не удалось удалить каталог провайдера"
			),
		}
	}

	/// Полная очистка кеша (память + весь дисковый каталог;
	/// «сбросить кеш смайлов» в настройках — будущие фазы).
	#[allow(dead_code)]
	pub fn clear(&self) {
		let mut memory = self.lock_memory();
		let count = memory.len();
		memory.clear();
		drop(memory);
		tracing::debug!(count, "[emotes.cache] память очищена");

		let Some(root) = &self.disk_root else {
			return;
		};
		match fs::remove_dir_all(root) {
			Ok(()) => {
				tracing::debug!(root = %root.display(), "[emotes.cache] дисковый кеш удалён")
			}
			Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
			Err(err) => tracing::warn!(
				root = %root.display(),
				%err,
				"[emotes.cache] не удалось очистить дисковый кеш"
			),
		}
	}

	/// Чтение с диска с проверкой TTL. Ошибки чтения — не ошибки
	/// вызывающего кода: кеш просто считается пустым (WARN/DEBUG).
	fn get_from_disk(&self, provider: Provider, scope: &EmoteScope) -> Option<EmoteSet> {
		let root = self.disk_root.as_ref()?;
		let path = self.set_path(root, provider, scope);

		let raw = match fs::read_to_string(&path) {
			Ok(raw) => raw,
			// Файла ещё нет — штатный промах.
			Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
			Err(err) => {
				tracing::warn!(
					path = %path.display(),
					%err,
					"[emotes.cache] не удалось прочитать файл кеша"
				);
				return None;
			}
		};

		let cached: CachedSet = match serde_json::from_str(&raw) {
			Ok(cached) => cached,
			Err(err) => {
				tracing::warn!(
					path = %path.display(),
					%err,
					"[emotes.cache] повреждённый/чужой-формат файл кеша — пропущен и удалён"
				);
				// Кеш перегенерируемый: битый файл (обрыв записи, чужой
				// формат, запись v1 без конверта) — мусор, а не данные.
				let _ = fs::remove_file(&path);
				return None;
			}
		};

		if cached.format != DISK_FORMAT {
			// Запись старого формата (v1 и ниже) — содержимое наборов могло
			// измениться: считаем промахом и убираем файл, чтобы мусор не копился.
			tracing::debug!(
				path = %path.display(),
				format = cached.format,
				"[emotes.cache] устаревший формат записи — отброшен"
			);
			let _ = fs::remove_file(&path);
			return None;
		}

		if unix_now().saturating_sub(cached.fetched_at_unix) >= self.ttl.as_secs() {
			tracing::debug!(path = %path.display(), "[emotes.cache] дисковая запись устарела");
			return None;
		}

		tracing::debug!(
			provider = provider.slug(),
			scope = %scope.label(),
			"[emotes.cache] попадание (диск)"
		);
		if matches!(scope, EmoteScope::Channel(_)) {
			tracing::info!(
				provider = provider.slug(),
				scope = %scope.label(),
				count = cached.set.len(),
				"[emotes.cache] набор канала загружен из дискового кеша"
			);
		}
		Some(cached.set)
	}

	/// Файл набора: `<root>/<provider-slug>/<scope>.json`.
	fn set_path(&self, root: &Path, provider: Provider, scope: &EmoteScope) -> PathBuf {
		root.join(provider.slug())
			.join(format!("{}.json", scope.file_stem()))
	}

	/// Блокировка карты памяти с устойчивостью к отравлению: паника в
	/// чужом коде не должна навсегда ломать кеш.
	fn lock_memory(&self) -> MutexGuard<'_, HashMap<CacheKey, MemoryEntry>> {
		self.memory.lock().unwrap_or_else(PoisonError::into_inner)
	}

	/// Вытеснение по лимиту записей памяти (Task 9): старейшие по
	/// времени загрузки удаляются первыми.
	fn enforce_memory_cap(&self) {
		let mut memory = self.lock_memory();
		if memory.len() <= self.max_entries {
			return;
		}
		let mut by_age: Vec<(CacheKey, Instant)> = memory
			.iter()
			.map(|(key, entry)| (key.clone(), entry.loaded_at))
			.collect();
		by_age.sort_by_key(|(_, loaded_at)| *loaded_at);
		let excess = memory.len() - self.max_entries;
		let mut removed = 0usize;
		for (key, _) in by_age.into_iter().take(excess) {
			if memory.remove(&key).is_some() {
				removed += 1;
			}
		}
		tracing::info!(
			removed,
			cap = self.max_entries,
			"[emotes.cache] память вытеснена по лимиту: удалено {removed} записей"
		);
	}
}

/// Текущее время в секундах от UNIX epoch; `0`, если системные часы
/// некорректны (запись просто сразу устареет — безопасная деградация).
fn unix_now() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|d| d.as_secs())
		.unwrap_or(0)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::emotes::models::Emote;
	use std::path::PathBuf;

	fn test_set() -> EmoteSet {
		let emote = Emote::new(
			Provider::Bttv,
			"id-1",
			"testEmote",
			[(1, "https://cdn.test/1.png".to_owned())],
		)
		.expect("тестовый смайл валиден");
		EmoteSet::new(EmoteScope::Global, vec![emote])
	}

	/// Уникальный временный каталог на тест (без внешних крейтов).
	fn temp_root(tag: &str) -> PathBuf {
		let nanos = SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.map(|d| d.as_nanos())
			.unwrap_or(0);
		std::env::temp_dir().join(format!(
			"povly-cache-test-{}-{tag}-{nanos}",
			std::process::id()
		))
	}

	fn expected_path(root: &Path, provider: Provider, scope: &EmoteScope) -> PathBuf {
		root.join(provider.slug())
			.join(format!("{}.json", scope.file_stem()))
	}

	#[test]
	fn memory_roundtrip_hit() {
		let cache = EmoteCache::new().with_root(temp_root("mem"));
		cache.put(Provider::Bttv, &test_set());

		let hit = cache.get(Provider::Bttv, &EmoteScope::Global);
		assert!(hit.is_some(), "put → get должен быть попаданием");
		assert_eq!(hit.unwrap().len(), 1);
	}

	#[test]
	fn disk_roundtrip_across_cache_instances() {
		let root = temp_root("disk");
		{
			let cache = EmoteCache::new().with_root(root.clone());
			cache.put(Provider::Bttv, &test_set());
		} // инстанс с памятью уничтожен — остаётся только диск

		let fresh = EmoteCache::new().with_root(root.clone());
		let hit = fresh.get(Provider::Bttv, &EmoteScope::Global);
		assert!(hit.is_some(), "набор должен читаться с диска новым кешем");
		assert!(expected_path(&root, Provider::Bttv, &EmoteScope::Global).exists());

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn ttl_zero_marks_entry_stale() {
		let root = temp_root("ttl");
		let cache = EmoteCache::new()
			.with_root(root.clone())
			.with_ttl(Duration::ZERO);
		cache.put(Provider::Bttv, &test_set());

		assert!(
			cache.get(Provider::Bttv, &EmoteScope::Global).is_none(),
			"TTL=0 — запись сразу устарела"
		);

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn invalidate_removes_memory_and_disk() {
		let root = temp_root("invalidate");
		let cache = EmoteCache::new().with_root(root.clone());
		cache.put(Provider::Bttv, &test_set());
		cache.invalidate(Provider::Bttv, &EmoteScope::Global);

		assert!(cache.get(Provider::Bttv, &EmoteScope::Global).is_none());
		assert!(!expected_path(&root, Provider::Bttv, &EmoteScope::Global).exists());

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn old_format_disk_entry_is_a_miss() {
		// Запись v1 (без конверта-версии, голый EmoteSet) — содержимое
		// наборов могло измениться: промах + файл убран (план goodgame-chat:
		// коды GG сменились на «:имя:» — старый кеш рисовал «: смайлик :»).
		let root = temp_root("old-format");
		let path = expected_path(&root, Provider::GoodGame, &EmoteScope::Global);
		if let Some(parent) = path.parent() {
			fs::create_dir_all(parent).expect("каталог кеша создан");
		}
		let legacy = serde_json::to_string(&test_set()).expect("v1-набор сериализован");
		fs::write(&path, legacy).expect("v1-файл записан");

		let cache = EmoteCache::new().with_root(root.clone());
		assert!(
			cache.get(Provider::GoodGame, &EmoteScope::Global).is_none(),
			"запись без версии формата — промах"
		);
		assert!(!path.exists(), "устаревший файл удалён");

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn corrupted_file_is_treated_as_miss() {
		let root = temp_root("corrupt");
		let cache = EmoteCache::new().with_root(root.clone());
		let path = expected_path(&root, Provider::Bttv, &EmoteScope::Global);
		fs::create_dir_all(path.parent().unwrap()).unwrap();
		fs::write(&path, "{ не-json ]").unwrap();

		assert!(
			cache.get(Provider::Bttv, &EmoteScope::Global).is_none(),
			"повреждённый файл — штатный промах, не паника"
		);

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn clear_removes_memory_and_disk() {
		let root = temp_root("clear");
		let cache = EmoteCache::new().with_root(root.clone());
		cache.put(Provider::Bttv, &test_set());
		cache.clear();

		assert!(cache.get(Provider::Bttv, &EmoteScope::Global).is_none());
		assert!(!root.exists());

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn memory_cap_evicts_oldest_entries() {
		// Task 9: превышение лимита записей вытесняет старейшие по
		// времени загрузки, лимит соблюдается.
		let root = temp_root("cap");
		let cache = EmoteCache::new()
			.with_root(root.clone())
			.with_max_entries(2);
		let set_for = |code: &str| {
			let emote = Emote::new(
				Provider::Bttv,
				format!("id-{code}"),
				code,
				[(1, "https://cdn.test/x.png".to_owned())],
			)
			.expect("тестовый смайл валиден");
			EmoteSet::new(EmoteScope::Channel(code.to_owned()), vec![emote])
		};
		cache.put(Provider::Bttv, &set_for("a"));
		std::thread::sleep(Duration::from_millis(5));
		cache.put(Provider::Bttv, &set_for("b"));
		std::thread::sleep(Duration::from_millis(5));
		cache.put(Provider::Bttv, &set_for("c"));
		std::thread::sleep(Duration::from_millis(5));
		cache.put(Provider::Bttv, &set_for("d"));

		let memory = cache.lock_memory();
		assert_eq!(memory.len(), 2, "лимит записей соблюдён");
		let scopes: Vec<String> = memory
			.keys()
			.map(|key| match &key.scope {
				EmoteScope::Channel(s) => s.clone(),
				EmoteScope::Global => "global".to_owned(),
			})
			.collect();
		assert!(scopes.contains(&"c".to_owned()), "свежие живы: {scopes:?}");
		assert!(scopes.contains(&"d".to_owned()), "свежие живы: {scopes:?}");
		assert!(!scopes.contains(&"a".to_owned()), "старейшая вытеснена");
		assert!(
			!scopes.contains(&"b".to_owned()),
			"вторая старейшая вытеснена"
		);
		drop(memory);

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn channel_scope_file_stem_is_sanitized() {
		// '/', пробел и '?' превращаются в '_'.
		let scope = EmoteScope::Channel("a/b c?".to_owned());
		assert_eq!(scope.file_stem(), "channel-a_b_c_");
		assert_eq!(EmoteScope::Global.file_stem(), "global");
	}
}
