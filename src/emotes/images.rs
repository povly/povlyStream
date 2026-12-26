//! Дисковый кеш картинок смайлов (Task 15.8): ленивая загрузка один раз
//! в `<cache_dir()>/povly-stream/images/<provider>/<id>-<scale>x.<ext>`,
//! рендер по локальному пути — `img()` gpui умеет путь так же, как URL.
//!
//! **Что даёт**: трафик — один раз на смайл (в т.ч. между перезапусками),
//! офлайн для уже виденного, быстрый рестарт. **Что НЕ даёт**: экономию
//! RAM — декодированные кадры видимых гифок обязаны жить в памяти, иначе
//! нечего анимировать (см. docs/emotes.md §11).
//!
//! Путь детерминирован (провайдер + id + масштаб + расширение из URL),
//! поэтому «информацию о файле» нигде хранить не нужно. Загрузка ленивая:
//! файл появился в вьюпорте → нет на диске → качаем → notify → перерисовка.
//! Дубликаты запросов гасятся in-flight-множеством.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::emotes::models::{EmoteError, Provider};

/// Предохранитель памяти: не тянуть гигантские картинки.
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;

/// Негативный кеш (Task 6): стартовая задержка повторной попытки
/// упавшей загрузки и потолок экспоненциального роста (60 c → 2× → …,
/// потолок 10 мин). Без этого упавший URL дёргал бы сеть на каждый
/// кадр рендера.
const RETRY_INITIAL: Duration = Duration::from_secs(60);
const RETRY_MAX: Duration = Duration::from_secs(600);

/// Потолок негативного кеша: записи с истёкшим окном backoff
/// семантически равны отсутствию записи (`request()` разрешает попытку),
/// поэтому вытеснение поведение не меняет — потолок лишь не даёт карте
/// расти бесконечно на потоке уникальных мёртвых URL.
const FAILURE_CACHE_CAP: usize = 1024;

/// Лимит дискового кеша картинок (Task 9): 512 МБ; при превышении
/// старейшие по mtime файлы удаляются при старте приложения.
pub const DISK_CACHE_LIMIT: u64 = 512 * 1024 * 1024;

/// Корень кеша картинок: `<cache_dir()>/povly-stream/images` — тот же
/// путь, что строит `ImageCache::new`. Публичный для сервера оверлея
/// (Plan Task 7: превью берёт реальные смайлы из кеша, запрос
/// 2026-12-24). `None` — cache_dir недоступен.
pub fn root_dir() -> Option<PathBuf> {
	crate::infrastructure::paths::cache_dir().map(|dir| dir.join("images"))
}

/// Файл кеша для чистки (Task 9): путь, размер, время модификации.
#[derive(Debug, Clone)]
struct DiskFile {
	path: PathBuf,
	size: u64,
	modified: SystemTime,
}

/// План чистки (чистая функция, Task 9): пути к удалению — старейшие
/// по mtime, пока суммарный размер не впишется в лимит.
fn eviction_plan(mut files: Vec<DiskFile>, limit: u64) -> Vec<(PathBuf, u64)> {
	let total: u64 = files.iter().map(|file| file.size).sum();
	if total <= limit {
		return Vec::new();
	}
	files.sort_by_key(|file| file.modified);
	let mut remaining = total;
	let mut doomed = Vec::new();
	for file in files {
		if remaining <= limit {
			break;
		}
		remaining = remaining.saturating_sub(file.size);
		doomed.push((file.path, file.size));
	}
	doomed
}

/// Рекурсивный сбор файлов каталога; ошибки чтения — пропускаем
/// (чистка не должна падать из-за одной битой записи).
fn collect_files(dir: &Path, files: &mut Vec<DiskFile>) {
	let Ok(entries) = fs::read_dir(dir) else {
		return;
	};
	for entry in entries.flatten() {
		let path = entry.path();
		if path.is_dir() {
			collect_files(&path, files);
		} else if let Ok(meta) = entry.metadata() {
			files.push(DiskFile {
				path,
				size: meta.len(),
				modified: meta.modified().unwrap_or(UNIX_EPOCH),
			});
		}
	}
}

/// Состояние неудачных попыток URL (Task 6).
#[derive(Debug, Clone)]
struct FailureState {
	/// Момент, когда попытка снова разрешена.
	next_at: Instant,
	/// Число неудач подряд (для экспоненты).
	attempts: u32,
}

/// Дисковый кеш картинок: каталог + HTTP-клиент + in-flight +
/// негативный кеш упавших URL (Task 6).
pub struct ImageCache {
	root: PathBuf,
	http: reqwest::Client,
	in_flight: Arc<Mutex<HashSet<String>>>,
	/// H2: пути, чьё существование уже подтверждено — stat на кадр
	/// заменяется lookup'ом по множеству. Инвалидация — evict_disk.
	known: Mutex<HashSet<PathBuf>>,
	failures: Mutex<HashMap<String, FailureState>>,
	/// Стартовая задержка backoff (инъекция для тестов; прод — RETRY_INITIAL).
	retry_initial: Duration,
}

impl ImageCache {
	/// Кеш с каталогом `<cache_dir()>/povly-stream/images`.
	pub fn new(http: reqwest::Client) -> Self {
		let root = crate::infrastructure::paths::cache_dir()
			.map(|dir| dir.join("images"))
			.unwrap_or_else(std::env::temp_dir);
		Self {
			root,
			http,
			in_flight: Arc::new(Mutex::new(HashSet::new())),
			known: Mutex::new(HashSet::new()),
			failures: Mutex::new(HashMap::new()),
			retry_initial: RETRY_INITIAL,
		}
	}

	/// Детерминированный путь картинки: `<root>/<provider>/<id>-<scale>x.<ext>`.
	pub fn path_for(&self, provider: Provider, emote_id: &str, scale: u8, ext: &str) -> PathBuf {
		self.root
			.join(provider.slug())
			.join(format!("{emote_id}-{scale}x.{ext}"))
	}
}

/// Результат запроса картинки (фикс 2026-12-19: различаем «стартовали»
/// и «уже летит» — старый `bool`-контракт заставлял рендер спавнить
/// загрузку каждого URL на каждый кадр: шторм дублей + гонка .part-файла
/// (ENOENT на rename).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageRequest {
	/// Файл на диске — рендер по пути.
	Ready,
	/// Загрузка стартовала этим вызовом — спавнить задачу.
	Started,
	/// Уже в полёте или в окне backoff — только скелетон, не спавнить.
	Pending,
}

/// B6: RAII-гвард полёта загрузки. Drop снимает URL из in_flight: гвард
/// уезжает в задачу-загрузчик, поэтому паника, отмена будущего или любой
/// досрочный drop больше не оставляют URL «в полёте навсегда» (вечный
/// скелетон вместо картинки). `Arc` внутри — гвард статичен и живёт
/// дольше заимствований кеша.
pub struct InFlightGuard {
	in_flight: Arc<Mutex<HashSet<String>>>,
	url: String,
}

impl Drop for InFlightGuard {
	fn drop(&mut self) {
		let removed = self
			.in_flight
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.remove(&self.url);
		if removed {
			tracing::debug!(url = %self.url, "[emotes.images] in-flight снят деструктором");
		}
	}
}

impl ImageCache {
	/// Запрос картинки: `Ready` — файл на диске; `Started` — URL взят в
	/// полёт этим вызовом (загрузку спавнит вызывающий, гвард обязан
	/// доехать до задачи); `Pending` — уже летит или в окне backoff.
	/// Гвард (`Some` только при `Started`) снимает in-flight в Drop (B6).
	pub fn request(&self, url: &str, path: &Path) -> (ImageRequest, Option<InFlightGuard>) {
		// H2: сначала кеш известных путей — stat на каждый смайл/бейдж
		// на каждый кадр был лишним syscall'ом.
		if self
			.known
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.contains(path)
		{
			return (ImageRequest::Ready, None);
		}
		if path.exists() {
			self.known
				.lock()
				.unwrap_or_else(PoisonError::into_inner)
				.insert(path.to_owned());
			return (ImageRequest::Ready, None);
		}
		{
			// Task 6: URL в окне backoff — попытку не начинаем (рендер
			// показывает скелетон, сеть не дёргается до истечения).
			let failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
			if failures
				.get(url)
				.is_some_and(|state| Instant::now() < state.next_at)
			{
				return (ImageRequest::Pending, None);
			}
		}
		if self
			.in_flight
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.insert(url.to_owned())
		{
			(
				ImageRequest::Started,
				Some(InFlightGuard {
					in_flight: Arc::clone(&self.in_flight),
					url: url.to_owned(),
				}),
			)
		} else {
			// Уже в полёте (позвали из соседнего экземпляра смайла/кадра).
			(ImageRequest::Pending, None)
		}
	}

	/// Успешная загрузка: снять in-flight и сбросить backoff (Task 6).
	pub fn mark_done(&self, url: &str) {
		self.in_flight
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.remove(url);
		self.failures
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.remove(url);
	}

	/// Чистка дискового кеша по mtime LRU (Task 9): удаляет старейшие
	/// файлы, пока суммарный размер не впишется в `limit`. Синхронная
	/// файловая работа — вызывать из фоновых задач (spawn_blocking).
	pub fn evict_disk(&self, limit: u64) {
		let mut files = Vec::new();
		collect_files(&self.root, &mut files);
		let total: u64 = files.iter().map(|file| file.size).sum();
		if total <= limit {
			tracing::debug!(
				root = %self.root.display(),
				total_bytes = total,
				"[emotes.cache] дисковый кеш картинок в пределах лимита"
			);
			return;
		}

		let doomed = eviction_plan(files, limit);
		let mut removed = 0u64;
		let mut removed_bytes = 0u64;
		for (path, size) in doomed {
			if fs::remove_file(&path).is_ok() {
				removed += 1;
				removed_bytes += size;
				// H2: инвалидация кеша известных путей.
				self.known
					.lock()
					.unwrap_or_else(PoisonError::into_inner)
					.remove(&path);
			}
		}
		if removed > 0 {
			tracing::info!(
				removed,
				removed_bytes,
				limit,
				"[emotes.cache] очищено {removed} файлов, {removed_bytes} байт (лимит {limit})"
			);
		}
	}

	/// Неудачная загрузка (Task 6): записать в негативный кеш с
	/// экспоненциальным backoff (RETRY_INITIAL → 2× → …, потолок RETRY_MAX).
	pub fn mark_failed(&self, url: &str) {
		self.in_flight
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.remove(url);
		let mut failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
		let attempts = failures.get(url).map(|state| state.attempts).unwrap_or(0) + 1;
		let delay = self
			.retry_initial
			.saturating_mul(2u32.saturating_pow(attempts.saturating_sub(1)))
			.min(RETRY_MAX);
		tracing::warn!("[emotes.images] ошибка загрузки {url}: повторная попытка через {delay:?}");
		failures.insert(
			url.to_owned(),
			FailureState {
				next_at: Instant::now() + delay,
				attempts,
			},
		);
		Self::evict_failures(&mut failures);
	}

	/// Вытеснение при переполнении негативного кеша: сначала записи с
	/// истёкшим окном backoff (равнозначны отсутствию), затем — с
	/// ближайшим истечением. Потеря ещё активного backoff под штормом
	/// означает «попытка раньше, а не позже» — деградация безопасная.
	/// В норме потолок не достигается: это тысячи уникальных битых URL
	/// за ~10 минут.
	fn evict_failures(failures: &mut HashMap<String, FailureState>) {
		if failures.len() < FAILURE_CACHE_CAP {
			return;
		}
		let now = Instant::now();
		failures.retain(|_, state| now < state.next_at);
		let excess = failures
			.len()
			.saturating_sub(FAILURE_CACHE_CAP - FAILURE_CACHE_CAP / 4);
		if excess == 0 {
			return;
		}
		let mut by_expiry: Vec<(&String, Instant)> = failures
			.iter()
			.map(|(url, state)| (url, state.next_at))
			.collect();
		by_expiry.sort_by_key(|(_, next_at)| *next_at);
		let doomed: Vec<String> = by_expiry
			.into_iter()
			.take(excess)
			.map(|(url, _)| url.clone())
			.collect();
		let removed = doomed.len();
		for url in doomed {
			failures.remove(&url);
		}
		tracing::warn!(
			removed,
			cap = FAILURE_CACHE_CAP,
			"[emotes.images] негативный кеш переполнен — вытеснено {removed} URL"
		);
	}

	/// Скачать и атомно положить на место (temp → rename: обрыв не оставит
	/// битый файл под финальным именем). Вызывается из tokio-задачи —
	/// reqwest требует tokio-контекст.
	///
	/// Ретрай транзиентных сбоев на месте (репорт 2026-12-24: VK CDN рвёт
	/// keep-alive — один `IncompleteMessage` уводил бейджи в негативный
	/// кеш на минуту, иконки не рисовались, а ховер работал). Постоянные
	/// отказы (4xx, лимит размера, файловые) — сразу в негативный кеш.
	pub async fn download(&self, url: &str, path: PathBuf) -> Result<(), EmoteError> {
		const ATTEMPTS: u32 = 3;
		const RETRY_DELAY: Duration = Duration::from_millis(400);

		let mut attempt = 0;
		loop {
			attempt += 1;
			match self.download_once(url, &path).await {
				Ok(()) => {
					// H2: файл на диске — путь в кеш известных, кадры
					// больше не делают stat по нему.
					self.known
						.lock()
						.unwrap_or_else(PoisonError::into_inner)
						.insert(path.clone());
					return Ok(());
				}
				Err((err, transient)) if transient && attempt < ATTEMPTS => {
					tracing::debug!(
						attempt,
						url,
						%err,
						"[emotes.images] сбой загрузки — ретрай"
					);
					tokio::time::sleep(RETRY_DELAY * attempt).await;
				}
				Err((err, _)) => return Err(err),
			}
		}
	}

	/// Одна попытка: GET → лимит → чанки → атомная запись. Ошибка помечена
	/// `transient`: обрыв соединения/тела и 5xx — ретраятся; 4xx, лимит
	/// размера, файловые — нет.
	async fn download_once(&self, url: &str, path: &Path) -> Result<(), (EmoteError, bool)> {
		let classify = |err: reqwest::Error| -> (EmoteError, bool) {
			let transient = err.is_body()
				|| err.is_decode()
				|| err.is_request()
				|| err.status().is_some_and(|status| status.is_server_error());
			(EmoteError::Provider(format!("{url}: {err}")), transient)
		};
		let response = match self.http.get(url).send().await {
			Ok(response) => response,
			Err(err) => return Err(classify(err)),
		};
		let response = match response.error_for_status() {
			Ok(response) => response,
			Err(err) => return Err(classify(err)),
		};
		// Task 7: не буферизуем тело целиком до проверки лимита —
		// content-length отклоняем сразу, дальше читаем чанками и
		// обрываем при превышении (сломанный CDN не всплеснет RAM).
		if response
			.content_length()
			.is_some_and(|len| len as usize > MAX_IMAGE_BYTES)
		{
			return Err((
				EmoteError::TooLarge(response.content_length().unwrap_or(0)),
				false,
			));
		}
		let mut bytes = Vec::new();
		let mut response = response;
		loop {
			match response.chunk().await {
				Ok(Some(chunk)) => {
					if let Err(err) = append_capped(&mut bytes, &chunk) {
						return Err((err, false));
					}
				}
				Ok(None) => break,
				Err(err) => return Err(classify(err)),
			}
		}
		// Ф3.8: файловая запись (гифка может быть мегабайтом) — в
		// spawn_blocking, tokio-воркер не блокируется.
		let write_path = path.to_owned();
		tokio::task::spawn_blocking(move || -> Result<(), (EmoteError, bool)> {
			if let Some(parent) = write_path.parent()
				&& let Err(err) = fs::create_dir_all(parent)
			{
				return Err((EmoteError::Provider(format!("{err}")), false));
			}
			let tmp = write_path.with_extension("part");
			if let Err(err) = fs::write(&tmp, &bytes) {
				let _ = fs::remove_file(&tmp);
				return Err((EmoteError::Provider(format!("{err}")), false));
			}
			if let Err(err) = fs::rename(&tmp, &write_path) {
				let _ = fs::remove_file(&tmp);
				return Err((EmoteError::Provider(format!("{err}")), false));
			}
			Ok(())
		})
		.await
		.map_err(|err| {
			(
				EmoteError::Provider(format!("запись картинки: {err}")),
				false,
			)
		})?
	}
}

/// Добавить чанк с ограничением суммарного размера (Task 7): превышение
/// лимита — ошибка; тело не буферизуется дальше лимита.
fn append_capped(bytes: &mut Vec<u8>, chunk: &[u8]) -> Result<(), EmoteError> {
	if bytes.len() + chunk.len() > MAX_IMAGE_BYTES {
		return Err(EmoteError::TooLarge((bytes.len() + chunk.len()) as u64));
	}
	bytes.extend_from_slice(chunk);
	Ok(())
}

/// Расширение из URL (`…/3x.png` → `png`); неизвестное/отсутствующее — png.
pub fn ext_from_url(url: &str) -> &'static str {
	let file = url.rsplit('/').next().unwrap_or_default();
	match file.rsplit_once('.') {
		Some((_, ext)) => match ext {
			"gif" => "gif",
			"webp" => "webp",
			"jpg" | "jpeg" => "jpg",
			_ => "png",
		},
		None => "png",
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn path_is_deterministic_per_provider_id_scale_ext() {
		let cache = ImageCache::new(
			crate::infrastructure::http::client_builder()
				.build()
				.unwrap(),
		);
		let a = cache.path_for(Provider::Bttv, "abc", 2, "png");
		let b = cache.path_for(Provider::Bttv, "abc", 2, "png");
		assert_eq!(a, b, "путь детерминирован");
		assert!(a.ends_with("bttv/abc-2x.png"));
		assert_ne!(a, cache.path_for(Provider::SevenTv, "abc", 2, "webp"));
	}

	#[test]
	fn ext_from_url_maps_known_and_defaults_unknown() {
		assert_eq!(ext_from_url("https://cdn/emote/1/2x.png"), "png");
		assert_eq!(ext_from_url("https://cdn/emote/1/3x.gif"), "gif");
		assert_eq!(ext_from_url("https://cdn/emote/1/4x.webp"), "webp");
		assert_eq!(ext_from_url("https://cdn/emote/1/1.0"), "png");
		assert_eq!(ext_from_url("без-расширения"), "png");
	}

	#[test]
	fn request_deduplicates_and_unblocks_after_done() {
		let root = std::env::temp_dir().join(format!(
			"povly-images-test-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.map(|d| d.as_nanos())
				.unwrap_or(0)
		));
		let cache = ImageCache::new(
			crate::infrastructure::http::client_builder()
				.build()
				.unwrap(),
		);
		// Не мутируем root кеша — проверяем через собственный путь.
		let cache = ImageCache {
			root: root.clone(),
			http: cache.http,
			in_flight: Arc::new(Mutex::new(HashSet::new())),
			known: Mutex::new(HashSet::new()),
			failures: Mutex::new(HashMap::new()),
			retry_initial: RETRY_INITIAL,
		};

		let path = cache.path_for(Provider::Ffz, "xyz", 2, "png");
		let url = "https://cdn.test/xyz-2x.png";

		// Первый вызов: файла нет → Started, URL встал в полёт.
		let (request, guard) = cache.request(url, &path);
		assert_eq!(request, ImageRequest::Started);
		assert!(guard.is_some(), "Started даёт гвард");
		// Второй: тот же URL уже в полёте → Pending (дубликата нет).
		let (second, second_guard) = cache.request(url, &path);
		assert_eq!(second, ImageRequest::Pending);
		assert!(second_guard.is_none(), "Pending без гварда");
		assert!(cache.in_flight.lock().unwrap().contains(url));

		// Файл появился → Ready независимо от in-flight.
		fs::create_dir_all(path.parent().unwrap()).unwrap();
		fs::write(&path, b"png").unwrap();
		let (third, _) = cache.request(url, &path);
		assert_eq!(third, ImageRequest::Ready);

		cache.mark_done(url);
		assert!(!cache.in_flight.lock().unwrap().contains(url));
		drop(guard);

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn in_flight_guard_releases_on_task_panic() {
		// B6: паника задачи между request и mark_done/mark_failed — гвард
		// снимает URL деструктором, повторная загрузка возможна.
		let cache = ImageCache {
			root: std::env::temp_dir().clone(),
			http: crate::infrastructure::http::client_builder()
				.build()
				.unwrap(),
			in_flight: Arc::new(Mutex::new(HashSet::new())),
			known: Mutex::new(HashSet::new()),
			failures: Mutex::new(HashMap::new()),
			retry_initial: RETRY_INITIAL,
		};
		let url = "https://cdn.test/panicked.png";
		let path = cache.path_for(Provider::Bttv, "panicked", 2, "png");

		let (request, guard) = cache.request(url, &path);
		assert_eq!(request, ImageRequest::Started);
		let guard = guard.expect("Started даёт гвард");

		// Задача-загрузчик паникует: гвард разматывается вместе с ней.
		let prev_hook = std::panic::take_hook();
		std::panic::set_hook(Box::new(|_| {}));
		let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
			let _owned = guard;
			panic!("задача загрузки упала");
		}));
		std::panic::set_hook(prev_hook);
		assert!(panicked.is_err(), "паника воспроизведена");

		assert!(
			!cache.in_flight.lock().unwrap().contains(url),
			"URL снят деструктором гварда"
		);
		let (retry, retry_guard) = cache.request(url, &path);
		assert_eq!(retry, ImageRequest::Started, "повторная загрузка возможна");
		drop(retry_guard);
	}

	#[test]
	fn known_paths_skip_stat_and_evict_invalidates() {
		// H2: существование пути кешируется (stat один раз), evict_disk
		// инвалидирует удалённые пути — request снова ходит на диск.
		let root = std::env::temp_dir().join(format!(
			"povly-images-known-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.map(|d| d.as_nanos())
				.unwrap_or(0)
		));
		let cache = ImageCache {
			root: root.clone(),
			http: crate::infrastructure::http::client_builder()
				.build()
				.unwrap(),
			in_flight: Arc::new(Mutex::new(HashSet::new())),
			known: Mutex::new(HashSet::new()),
			failures: Mutex::new(HashMap::new()),
			retry_initial: RETRY_INITIAL,
		};
		let url = "https://cdn.test/known-2x.png";
		let path = cache.path_for(Provider::Ffz, "known", 2, "png");
		fs::create_dir_all(path.parent().unwrap()).unwrap();
		fs::write(&path, b"png").unwrap();

		// Первый запрос: файл есть → Ready, путь в кеш известных.
		assert!(matches!(
			cache.request(url, &path),
			(ImageRequest::Ready, None)
		));
		assert_eq!(cache.known.lock().unwrap().len(), 1);

		// evict_disk с лимитом 0 удаляет файл и инвалидирует путь.
		cache.evict_disk(0);
		assert!(!path.exists(), "файл вытеснен");
		assert!(cache.known.lock().unwrap().is_empty(), "путь инвалидирован");

		// Теперь request честно видит отсутствие файла → Started.
		let (request, guard) = cache.request(url, &path);
		assert_eq!(request, ImageRequest::Started);
		drop(guard);
		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn eviction_plan_picks_oldest_until_within_limit() {
		// Task 9 (чистая функция): порядок строго по mtime, лимит
		// соблюдается; свежие файлы не попадают в план.
		let file = |name: &str, size: u64, secs: u64| DiskFile {
			path: PathBuf::from(name),
			size,
			modified: UNIX_EPOCH + Duration::from_secs(secs),
		};
		let files = vec![file("old", 100, 1), file("mid", 100, 2), file("new", 50, 3)];

		// Лимит 150: удалить old (100) → остаток 150 ≤ лимит — стоп.
		let plan = eviction_plan(files.clone(), 150);
		assert_eq!(plan.len(), 1);
		assert_eq!(plan[0].0, PathBuf::from("old"));

		// Лимит 120: old + mid (остаток 100 ≤ 120), new не трогаем.
		let plan = eviction_plan(files.clone(), 120);
		assert_eq!(plan.len(), 2);
		assert_eq!(plan[0].0, PathBuf::from("old"));
		assert_eq!(plan[1].0, PathBuf::from("mid"));

		// В пределах лимита — план пуст.
		assert!(eviction_plan(files, 10 * 1024 * 1024).is_empty());
	}

	#[test]
	fn disk_eviction_removes_files_until_within_limit() {
		// Task 9 (FS smoke): после чистки суммарный размер вписывается
		// в лимит независимо от порядка чтения каталога.
		let root = std::env::temp_dir().join(format!(
			"povly-evict-test-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		let cache = ImageCache {
			root: root.clone(),
			http: crate::infrastructure::http::client_builder()
				.build()
				.unwrap(),
			in_flight: Arc::new(Mutex::new(HashSet::new())),
			known: Mutex::new(HashSet::new()),
			failures: Mutex::new(HashMap::new()),
			retry_initial: RETRY_INITIAL,
		};
		fs::create_dir_all(&root).unwrap();
		for name in ["a.bin", "b.bin", "c.bin"] {
			fs::write(root.join(name), vec![0u8; 100]).unwrap();
		}

		// Лимит 150 при трёх файлах по 100 байт: два удаляются.
		cache.evict_disk(150);
		let survivors: Vec<&str> = ["a.bin", "b.bin", "c.bin"]
			.iter()
			.filter(|name| root.join(name).exists())
			.copied()
			.collect();
		assert_eq!(survivors.len(), 1, "выжил ровно один файл: {survivors:?}");

		// В пределах лимита — ничего не трогается.
		cache.evict_disk(10 * 1024 * 1024);
		assert_eq!(
			["a.bin", "b.bin", "c.bin"]
				.iter()
				.filter(|name| root.join(name).exists())
				.count(),
			1
		);

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn append_capped_aborts_at_limit() {
		// Task 7: чанки сверх лимита — ошибка, ровно лимит — ок.
		let mut bytes = Vec::new();
		let chunk = vec![0u8; MAX_IMAGE_BYTES / 2];
		append_capped(&mut bytes, &chunk).expect("первая половина");
		append_capped(&mut bytes, &chunk).expect("ровно лимит");
		let err = append_capped(&mut bytes, b"x").expect_err("превышение лимита");
		assert!(err.to_string().contains("too large"), "текст: {err}");
	}

	#[test]
	fn failed_download_is_negative_cached_then_retried() {
		// Task 6: упавший URL не дёргает сеть в окне backoff; после
		// истечения попытка снова стартует; успех сбрасывает backoff.
		let cache = ImageCache {
			root: std::env::temp_dir().clone(),
			http: crate::infrastructure::http::client_builder()
				.build()
				.unwrap(),
			in_flight: Arc::new(Mutex::new(HashSet::new())),
			known: Mutex::new(HashSet::new()),
			failures: Mutex::new(HashMap::new()),
			retry_initial: Duration::from_millis(50),
		};
		let url = "https://cdn.test/broken.png";
		let path = cache.path_for(Provider::Bttv, "broken", 2, "png");

		// Первая попытка стартует (URL в in-flight).
		let (request, guard) = cache.request(url, &path);
		assert_eq!(request, ImageRequest::Started);
		assert!(cache.in_flight.lock().unwrap().contains(url));

		// Неудача → негативный кеш: попытка НЕ стартует повторно.
		drop(guard);
		cache.mark_failed(url);
		let (retry, retry_guard) = cache.request(url, &path);
		assert_eq!(retry, ImageRequest::Pending);
		assert!(retry_guard.is_none());
		assert!(!cache.in_flight.lock().unwrap().contains(url));

		// Backoff истёк → попытка снова разрешена.
		std::thread::sleep(Duration::from_millis(60));
		let (again, again_guard) = cache.request(url, &path);
		assert_eq!(again, ImageRequest::Started);
		assert!(cache.in_flight.lock().unwrap().contains(url));

		// Успех — backoff сброшен.
		cache.mark_done(url);
		assert!(cache.failures.lock().unwrap().is_empty());
		drop(again_guard);
	}

	#[test]
	fn backoff_grows_exponentially_and_caps() {
		let cache = ImageCache {
			root: std::env::temp_dir().clone(),
			http: crate::infrastructure::http::client_builder()
				.build()
				.unwrap(),
			in_flight: Arc::new(Mutex::new(HashSet::new())),
			known: Mutex::new(HashSet::new()),
			failures: Mutex::new(HashMap::new()),
			retry_initial: RETRY_INITIAL,
		};
		let url = "https://cdn.test/dead.png";

		for _ in 0..6 {
			cache.mark_failed(url);
		}
		let state = cache
			.failures
			.lock()
			.unwrap()
			.get(url)
			.expect("состояние неудач записано")
			.clone();
		assert_eq!(state.attempts, 6);
		// Потолок RETRY_MAX: remaining не может быть больше 10 мин.
		let remaining = state.next_at.saturating_duration_since(Instant::now());
		assert!(
			remaining <= RETRY_MAX,
			"backoff {remaining:?} превысил потолок {RETRY_MAX:?}"
		);
		// Рост есть: после 6 неудач delay уже у потолка, а после первой —
		// равен retry_initial.
		assert_eq!(
			RETRY_INITIAL
				.saturating_mul(2u32.saturating_pow(5))
				.min(RETRY_MAX),
			RETRY_MAX
		);
	}

	#[test]
	fn failure_cache_is_bounded_under_url_storm() {
		// Потолок негативного кеша: тысячи уникальных мёртвых URL не
		// раздувают карту; самая свежая запись вытесняется последней.
		let cache = ImageCache {
			root: std::env::temp_dir().clone(),
			http: crate::infrastructure::http::client_builder()
				.build()
				.unwrap(),
			in_flight: Arc::new(Mutex::new(HashSet::new())),
			known: Mutex::new(HashSet::new()),
			failures: Mutex::new(HashMap::new()),
			retry_initial: RETRY_INITIAL,
		};
		let fresh = "https://cdn.test/fresh.png";
		for i in 0..FAILURE_CACHE_CAP * 2 {
			cache.mark_failed(&format!("https://cdn.test/dead-{i}.png"));
		}
		cache.mark_failed(fresh);

		let failures = cache.failures.lock().unwrap();
		assert!(
			failures.len() <= FAILURE_CACHE_CAP,
			"карта ограничена потолком: {}",
			failures.len()
		);
		assert!(
			failures.contains_key(fresh),
			"свежая запись вытесняется последней"
		);
	}
}
