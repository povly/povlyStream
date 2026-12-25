//! Доменные модели модуля смайлов: провайдер, область, смайл, набор.
//!
//! Rich-модели по ARCHITECTURE.md: инварианты (валидация) живут внутри
//! моделей, а не в провайдерах или UI. Модели — чистые данные без
//! HTTP/CDN-зависимостей (serde — только для сериализации дискового
//! кеша): адаптеры провайдеров (`bttv.rs`, `seventv.rs`, `ffz.rs`)
//! маппят свои JSON-ответы в эти типы.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Границы масштабов картинок смайлов — объединение поддержек
/// провайдеров: BTTV 1x–3x, 7TV 1x–4x, FFZ 1x/2x/4x.
const MIN_SCALE: u8 = 1;
const MAX_SCALE: u8 = 4;

/// Ошибки модуля смайлов: валидация моделей, файлы кеша, провайдеры.
#[derive(Debug, Error)]
pub enum EmoteError {
	#[error("empty emote code")]
	EmptyCode,
	#[error("empty emote id")]
	EmptyId,
	#[error("no image size available")]
	NoSizes,
	#[error("invalid scale {0} (allowed {MIN_SCALE}..={MAX_SCALE})")]
	InvalidScale(u8),
	#[error("empty image URL (scale {0}x)")]
	EmptyUrl(u8),
	#[error("filesystem error: {0}")]
	Io(#[from] std::io::Error),
	#[error("cache serialization error: {0}")]
	Serialization(#[from] serde_json::Error),
	#[error("emote provider error: {0}")]
	Provider(String),
	#[error("HTTP error: {0}")]
	Http(#[from] reqwest::Error),
	#[error("image too large: {0} bytes")]
	TooLarge(u64),
}

/// Провайдер кастомных смайлов. Ключ кеша и логов; вариант `SevenTv`
/// не может начинаться с цифры, поэтому словом.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Provider {
	/// Родные смайлы Twitch: позиции из тега `emotes` IRC-сообщения,
	/// картинки с CDN платформы — без REST-провайдера и кеша наборов
	/// (Task 15.1).
	Twitch,
	Bttv,
	SevenTv,
	Ffz,
	/// Родные смайлы GoodGame: `global.json` (общие + канальные),
	/// png/gif по полям img/img_big/img_gif (план goodgame-chat,
	/// Task B1). Ключ канального набора — числовой channel_id GG.
	GoodGame,
	/// Платформенные эмодзи с прямым URL (YouTube runs, Kick emotes) —
	/// без REST-провайдера; URL приходит в аннотации сообщения
	/// (решение пользователя 2026-12-18: «смайлики в сообщениях»).
	Native,
}

impl Provider {
	/// Слаг провайдера: имя каталога дискового кеша и метка логов.
	pub fn slug(self) -> &'static str {
		match self {
			Self::Twitch => "twitch",
			Self::Bttv => "bttv",
			Self::SevenTv => "7tv",
			Self::Ffz => "ffz",
			Self::GoodGame => "goodgame",
			Self::Native => "native",
		}
	}
}

/// Область набора смайлов: глобальный провайдерский или канальный.
/// Ключ канала — Twitch user id: по нему адресуют канальные наборы
/// все три провайдера (см. `docs/integrations.md` §7).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EmoteScope {
	Global,
	Channel(String),
}

impl EmoteScope {
	/// Метка области для логов: `global` / `channel:<id>`.
	pub fn label(&self) -> String {
		match self {
			Self::Global => "global".to_owned(),
			Self::Channel(id) => format!("channel:{id}"),
		}
	}

	/// Имя файла набора внутри каталога провайдера (без расширения).
	/// Идентификатор приходит от внешних API — ограничиваем символы,
	/// чтобы имя оставалось валидным путём на любой ОС.
	pub fn file_stem(&self) -> String {
		match self {
			Self::Global => "global".to_owned(),
			Self::Channel(id) => {
				let safe: String = id
					.chars()
					.map(|c| {
						if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
							c
						} else {
							'_'
						}
					})
					.collect();
				format!("channel-{safe}")
			}
		}
	}
}

/// Кастомный смайл. Создаётся только через [`Emote::new`] — конструктор
/// валидирует инварианты; поля приватные, доступ через геттеры.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Emote {
	provider: Provider,
	/// Идентификатор у провайдера (часть CDN-URL, ключ инвалидации).
	id: String,
	/// Код в чате, например `pajaDank` (регистр значим).
	code: String,
	/// Карта «масштаб → URL» (1x..4x), упорядочена по масштабу.
	urls: BTreeMap<u8, String>,
}

impl Emote {
	/// Создание с валидацией: код и id не пустые, есть хотя бы один
	/// размер с URL, масштабы в диапазоне 1..=4.
	///
	/// Отбраковка логируется с причиной [`EmoteError`]; создание —
	/// DEBUG с провайдером, кодом и числом размеров (требования
	/// логирования задачи).
	pub fn new(
		provider: Provider,
		id: impl Into<String>,
		code: impl Into<String>,
		urls: impl IntoIterator<Item = (u8, String)>,
	) -> Result<Self, EmoteError> {
		let id = id.into();
		let code = code.into();

		if code.trim().is_empty() {
			tracing::warn!("[emotes.models] смайл отбракован: пустой код");
			return Err(EmoteError::EmptyCode);
		}
		if id.trim().is_empty() {
			tracing::warn!(code = %code, "[emotes.models] смайл отбракован: пустой id");
			return Err(EmoteError::EmptyId);
		}

		let mut map = BTreeMap::new();
		for (scale, url) in urls {
			if !(MIN_SCALE..=MAX_SCALE).contains(&scale) {
				tracing::warn!(
					code = %code,
					scale,
					"[emotes.models] смайл отбракован: недопустимый масштаб"
				);
				return Err(EmoteError::InvalidScale(scale));
			}
			if url.trim().is_empty() {
				tracing::warn!(
					code = %code,
					scale,
					"[emotes.models] смайл отбракован: пустой URL"
				);
				return Err(EmoteError::EmptyUrl(scale));
			}
			map.insert(scale, url);
		}
		if map.is_empty() {
			tracing::warn!(code = %code, "[emotes.models] смайл отбракован: нет ни одного размера");
			return Err(EmoteError::NoSizes);
		}

		let emote = Self {
			provider,
			id,
			code,
			urls: map,
		};

		tracing::debug!(
			provider = emote.provider.slug(),
			code = %emote.code,
			sizes = emote.urls.len(),
			"[emotes.models] смайл создан"
		);

		Ok(emote)
	}

	pub fn provider(&self) -> Provider {
		self.provider
	}

	pub fn id(&self) -> &str {
		&self.id
	}

	pub fn code(&self) -> &str {
		&self.code
	}

	/// URL картинки для конкретного масштаба, если провайдер его отдаёт.
	pub fn url(&self, scale: u8) -> Option<&str> {
		self.urls.get(&scale).map(String::as_str)
	}

	/// URL самого крупного доступного масштаба (лучшее качество).
	pub fn best_url(&self) -> Option<&str> {
		self.urls.values().next_back().map(String::as_str)
	}

	/// Доступные масштабы по возрастанию (токенизатор берёт best_url;
	/// масштабы пригодятся превью — фаза авторизации).
	#[allow(dead_code)]
	pub fn scales(&self) -> impl Iterator<Item = u8> + '_ {
		self.urls.keys().copied()
	}
}

/// Набор смайлов одного провайдера: глобальный или канальный.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmoteSet {
	scope: EmoteScope,
	emotes: Vec<Emote>,
}

impl EmoteSet {
	/// Новый набор. Пустой набор допустим — у канала может не быть
	/// кастомных смайлов, это не ошибка.
	pub fn new(scope: EmoteScope, emotes: Vec<Emote>) -> Self {
		tracing::debug!(
			scope = %scope.label(),
			count = emotes.len(),
			"[emotes.models] набор смайлов собран"
		);
		Self { scope, emotes }
	}

	pub fn scope(&self) -> &EmoteScope {
		&self.scope
	}

	pub fn emotes(&self) -> &[Emote] {
		&self.emotes
	}

	pub fn len(&self) -> usize {
		self.emotes.len()
	}

	#[allow(dead_code)]
	pub fn is_empty(&self) -> bool {
		self.emotes.is_empty()
	}

	/// Поиск по коду (регистр значим — так у всех трёх провайдеров).
	#[allow(dead_code)]
	pub fn find(&self, code: &str) -> Option<&Emote> {
		self.emotes.iter().find(|emote| emote.code() == code)
	}
}
