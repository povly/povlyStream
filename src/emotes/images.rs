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

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::emotes::models::Provider;

/// Предохранитель памяти: не тянуть гигантские картинки.
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;

/// Дисковый кеш картинок: каталог + HTTP-клиент + множество in-flight.
pub struct ImageCache {
	root: PathBuf,
	http: reqwest::Client,
	in_flight: Mutex<HashSet<String>>,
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
		self.in_flight
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.insert(url.to_owned());
		false
	}

	pub fn mark_done(&self, url: &str) {
		self.in_flight
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.remove(url);
	}

	/// Скачать и атомно положить на место (temp → rename: обрыв не оставит
	/// битый файл под финальным именем). Вызывается из tokio-задачи —
	/// reqwest требует tokio-контекст.
	pub async fn download(&self, url: &str, path: PathBuf) -> anyhow::Result<()> {
		let response = self.http.get(url).send().await?.error_for_status()?;
		let bytes = response.bytes().await?;
		if bytes.len() > MAX_IMAGE_BYTES {
			anyhow::bail!(
				"картинка {} байт превышает лимит {MAX_IMAGE_BYTES}",
				bytes.len()
			);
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
}
