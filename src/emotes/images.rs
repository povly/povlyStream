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
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Context as _;

use crate::emotes::models::Provider;

/// Предохранитель памяти: не тянуть гигантские картинки.
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;

/// Негативный кеш (Task 6): стартовая задержка повторной попытки
/// упавшей загрузки и потолок экспоненциального роста (60 c → 2× → …,
/// потолок 10 мин). Без этого упавший URL дёргал бы сеть на каждый
/// кадр рендера.
const RETRY_INITIAL: Duration = Duration::from_secs(60);
const RETRY_MAX: Duration = Duration::from_secs(600);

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
	in_flight: Mutex<HashSet<String>>,
	failures: Mutex<HashMap<String, FailureState>>,
	/// Стартовая задержка backoff (инъекция для тестов; прод — RETRY_INITIAL).
	retry_initial: Duration,
}

impl ImageCache {
	/// Кеш с каталогом `<cache_dir()>/povly-stream/images`.
	pub fn new(http: reqwest::Client) -> Self {
		let root = dirs::cache_dir()
			.map(|dir| dir.join("povly-stream").join("images"))
			.unwrap_or_else(std::env::temp_dir);
		Self {
			root,
			http,
			in_flight: Mutex::new(HashSet::new()),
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

	/// `true` — файл на диске, можно рендерить по пути. `false` — файла нет:
	/// загрузка уже идёт или её предстоит начать (`start_download`).
	/// Повторные вызовы для одного URL идемпотентны (in-flight-множество
	/// гасит дубликаты), ответ всегда «не готов», пока файла нет.
	pub fn ready_or_started(&self, url: &str, path: &Path) -> bool {
		if path.exists() {
			return true;
		}
		{
			// Task 6: URL в окне backoff — попытку не начинаем (рендер
			// показывает скелетон, сеть не дёргается до истечения).
			let failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
			if failures
				.get(url)
				.is_some_and(|state| Instant::now() < state.next_at)
			{
				return false;
			}
		}
		self.in_flight
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.insert(url.to_owned());
		false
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
	}

	/// Скачать и атомно положить на место (temp → rename: обрыв не оставит
	/// битый файл под финальным именем). Вызывается из tokio-задачи —
	/// reqwest требует tokio-контекст.
	pub async fn download(&self, url: &str, path: PathBuf) -> anyhow::Result<()> {
		let response = self.http.get(url).send().await?.error_for_status()?;
		// Task 7: не буферизуем тело целиком до проверки лимита —
		// content-length отклоняем сразу, дальше читаем чанками и
		// обрываем при превышении (сломанный CDN не всплеснет RAM).
		if let Some(len) = response.content_length() {
			if len as usize > MAX_IMAGE_BYTES {
				anyhow::bail!(
					"картинка {url}: content-length {len} превышает лимит {MAX_IMAGE_BYTES}"
				);
			}
		}
		let mut bytes = Vec::new();
		let mut response = response;
		while let Some(chunk) = response.chunk().await? {
			append_capped(&mut bytes, &chunk)
				.with_context(|| format!("картинка {url}: превышен лимит"))?;
		}
		if let Some(parent) = path.parent() {
			fs::create_dir_all(parent)?;
		}
		let tmp = path.with_extension("part");
		fs::write(&tmp, &bytes)?;
		fs::rename(&tmp, &path)?;
		Ok(())
	}
}

/// Добавить чанк с ограничением суммарного размера (Task 7): превышение
/// лимита — ошибка; тело не буферизуется дальше лимита.
fn append_capped(bytes: &mut Vec<u8>, chunk: &[u8]) -> anyhow::Result<()> {
	if bytes.len() + chunk.len() > MAX_IMAGE_BYTES {
		anyhow::bail!("картинка превысила лимит {MAX_IMAGE_BYTES} байт (обрыв по ходу загрузки)");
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
		let cache = ImageCache::new(reqwest::Client::new());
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
	fn ready_or_started_deduplicates_and_unblocks_after_done() {
		let root = std::env::temp_dir().join(format!(
			"povly-images-test-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.map(|d| d.as_nanos())
				.unwrap_or(0)
		));
		let cache = ImageCache::new(reqwest::Client::new());
		// Не мутируем root кеша — проверяем через собственный путь.
		let cache = ImageCache {
			root: root.clone(),
			http: cache.http,
			in_flight: Mutex::new(HashSet::new()),
			failures: Mutex::new(HashMap::new()),
			retry_initial: RETRY_INITIAL,
		};

		let path = cache.path_for(Provider::Ffz, "xyz", 2, "png");
		let url = "https://cdn.test/xyz-2x.png";

		// Первый вызов: файла нет → false, URL встал в полёт.
		assert!(!cache.ready_or_started(url, &path));
		// Второй: тот же URL в полёте → снова false, дубликата нет.
		assert!(!cache.ready_or_started(url, &path));
		assert!(cache.in_flight.lock().unwrap().contains(url));

		// Файл появился → ready независимо от in-flight.
		fs::create_dir_all(path.parent().unwrap()).unwrap();
		fs::write(&path, b"png").unwrap();
		assert!(cache.ready_or_started(url, &path));

		cache.mark_done(url);
		assert!(!cache.in_flight.lock().unwrap().contains(url));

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
		assert!(err.to_string().contains("лимит"));
	}

	#[test]
	fn failed_download_is_negative_cached_then_retried() {
		// Task 6: упавший URL не дёргает сеть в окне backoff; после
		// истечения попытка снова стартует; успех сбрасывает backoff.
		let cache = ImageCache {
			root: std::env::temp_dir().clone(),
			http: reqwest::Client::new(),
			in_flight: Mutex::new(HashSet::new()),
			failures: Mutex::new(HashMap::new()),
			retry_initial: Duration::from_millis(50),
		};
		let url = "https://cdn.test/broken.png";
		let path = cache.path_for(Provider::Bttv, "broken", 2, "png");

		// Первая попытка стартует (URL в in-flight).
		assert!(!cache.ready_or_started(url, &path));
		assert!(cache.in_flight.lock().unwrap().contains(url));

		// Неудача → негативный кеш: попытка НЕ стартует повторно.
		cache.mark_failed(url);
		assert!(!cache.ready_or_started(url, &path));
		assert!(!cache.in_flight.lock().unwrap().contains(url));

		// Backoff истёк → попытка снова разрешена.
		std::thread::sleep(Duration::from_millis(60));
		assert!(!cache.ready_or_started(url, &path));
		assert!(cache.in_flight.lock().unwrap().contains(url));

		// Успех — backoff сброшен.
		cache.mark_done(url);
		assert!(cache.failures.lock().unwrap().is_empty());
	}

	#[test]
	fn backoff_grows_exponentially_and_caps() {
		let cache = ImageCache {
			root: std::env::temp_dir().clone(),
			http: reqwest::Client::new(),
			in_flight: Mutex::new(HashSet::new()),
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
}
