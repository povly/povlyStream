//! Доменные модели ядра чата: платформа, автор, сообщение, события.
//!
//! Rich-модели по ARCHITECTURE.md: инварианты (валидация) живут внутри
//! моделей, а не в сервисах или вьюхах. Модуль не знает о платформенных
//! SDK — адаптеры (`twitch/`, `youtube/`, `kick/`, `vk/`) маппят свои
//! данные в эти типы. Поля `ChatMessage` приватные — доступ через
//! геттеры, чтобы состояние нельзя было испортить снаружи.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use thiserror::Error;

/// Максимальная длина сообщения — по самому строгому лимиту платформ
/// (Twitch: 500 символов). YouTube/Kick/VK укладываются в него.
pub const MAX_MESSAGE_LEN: usize = 500;

/// Ошибки валидации доменной модели сообщения.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum MessageError {
	#[error("empty message text")]
	Empty,
	#[error("message too long: {0} chars (limit {MAX_MESSAGE_LEN})")]
	TooLong(usize),
	#[error("unknown platform: {0}")]
	UnknownPlatform(String),
	#[error("invalid emote position: {start}..{end}")]
	BadRange { start: usize, end: usize },
}

/// Платформа мультичата. Доменный ключ: UI-enum (`ui/platforms.rs`)
/// остаётся ключом отображения и маппится в этот 1:1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
	Twitch,
	YouTube,
	Kick,
	VkLive,
	GoodGame,
}

impl Platform {
	/// Отображаемое имя платформы (логи, системные сообщения).
	pub fn label(self) -> &'static str {
		match self {
			Self::Twitch => "Twitch",
			Self::YouTube => "YouTube",
			Self::Kick => "Kick",
			Self::VkLive => "VkLive",
			Self::GoodGame => "GoodGame",
		}
	}

	/// Стабильный слаг платформы (id элементов UI, ключи оверлея) —
	/// статическая строка: без аллокаций на кадр.
	pub fn slug(self) -> &'static str {
		match self {
			Self::Twitch => "twitch",
			Self::YouTube => "youtube",
			Self::Kick => "kick",
			Self::VkLive => "vk",
			Self::GoodGame => "goodgame",
		}
	}
}

/// C-CONV-METHODS: разбор текстового идентификатора (конфиг, CLI,
/// адаптеры) — стандартный [`FromStr`] вместо метода `from_label`.
/// Неизвестный идентификатор — [`MessageError::UnknownPlatform`].
impl FromStr for Platform {
	type Err = MessageError;

	fn from_str(label: &str) -> Result<Self, Self::Err> {
		let normalized = label.trim().to_ascii_lowercase();
		match normalized.as_str() {
			"twitch" => Ok(Self::Twitch),
			"youtube" | "yt" => Ok(Self::YouTube),
			"kick" => Ok(Self::Kick),
			"vklive" | "vk" | "vkplay" | "vk video" => Ok(Self::VkLive),
			"goodgame" | "gg" => Ok(Self::GoodGame),
			other => Err(MessageError::UnknownPlatform(other.to_owned())),
		}
	}
}

/// C-CONV-METHODS: `Display` = отображаемое имя ([`Platform::label`]).
/// Сам `label()` остаётся: UI и локализация требуют `&'static str` без
/// форматировщика.
impl fmt::Display for Platform {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.label())
	}
}

/// Тип бейджа (модератор, стример и т.п.). Конкретные наборы
/// платформ маппятся сюда адаптерами; незнакомые — `Other`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BadgeKind {
	Broadcaster,
	Moderator,
	Subscriber,
	Vip,
	Other(String),
}

impl BadgeKind {
	/// Имя набора бейджей платформы (`set_id` Helix = имя тега IRC):
	/// у известных типов оно каноническое, `Other` несёт имя сам.
	pub fn set_name(&self) -> &str {
		match self {
			Self::Broadcaster => "broadcaster",
			Self::Moderator => "moderator",
			Self::Subscriber => "subscriber",
			Self::Vip => "vip",
			Self::Other(name) => name,
		}
	}
}

/// C-CONV-METHODS: `Display` = каноническое имя набора
/// ([`BadgeKind::set_name`]) — метки для логов не собираются вручную.
/// Строки в `Other(...)` кладут адаптеры как данные платформы
/// (`gg-{icon}`, `level-{N}`) — это payload, а не форматирование.
impl fmt::Display for BadgeKind {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.set_name())
	}
}

/// Бейдж автора: тип + версия из тега платформы (тиры сабов 1–24 у
/// Twitch, Task 18) + картинка с тултипом, когда набор разрешён по
/// кешу бейджей ([`resolve_badge_image`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Badge {
	pub kind: BadgeKind,
	/// Версия из тега (`subscriber/12` → `Some("12")`); платформы
	/// без версий — `None`. У Twitch это версия КАРТИНКИ бейджа,
	/// не месяцы (см. [`Badge::months`]).
	pub version: Option<String>,
	/// Накопленные месяцы подписки (Twitch `badge-info=subscriber/N`;
	/// семантика из доков IRC: `badges` — версия картинки, `badge-info`
	/// — месяцы, они расходятся). Тултип показывает именно это; `None` —
	/// платформа не отдаёт (YouTube/Kick берут месяцы из версии).
	pub months: Option<u64>,
	/// Картинка + тултип (Task 18): `None` — набор не загружен или
	/// неизвестен платформе.
	pub image: Option<BadgeImage>,
}

impl Badge {
	/// Бейдж без версии, месяцев и картинки (адаптеры без версий, тесты).
	pub fn of_kind(kind: BadgeKind) -> Self {
		Self {
			kind,
			version: None,
			months: None,
			image: None,
		}
	}
}

/// Разобранное на части сообщение (H7): `state::apply` переносит
/// поля во вьюху move'ом — раньше клонировал ~6–8 значений
/// (badges.clone, to_vec). Поля [`ChatMessage`] приватные — разборка
/// односторонним [`From<ChatMessage>`].
#[derive(Debug)]
pub struct MessageParts {
	pub platform: Platform,
	pub channel: String,
	pub channel_id: Option<String>,
	pub author_id: String,
	pub author_login: String,
	pub author_display: String,
	pub color: Option<String>,
	pub text: String,
	pub emotes: Vec<NativeEmote>,
	pub badges: Vec<Badge>,
	pub highlights: Vec<MessageHighlight>,
	pub id: Option<String>,
	pub reply: Option<ReplyContext>,
}

/// H7: разборка owned-сообщения на части для вью-модели состояния
/// (state::apply move'ом вместо клонов). Конверсия односторонняя по
/// C-CONV-TRAITS: обратный `From<MessageParts> for ChatMessage` не
/// делать — он обходил бы инварианты `ChatMessage::new` (валидация
/// текста).
impl From<ChatMessage> for MessageParts {
	fn from(m: ChatMessage) -> Self {
		let ChatMessage {
			platform,
			channel,
			channel_id,
			author,
			text,
			emotes,
			id,
			highlights,
			reply,
		} = m;
		Self {
			platform,
			channel,
			channel_id,
			author_id: author.id,
			author_login: author.login,
			author_display: author.display,
			color: author.color,
			text,
			emotes,
			badges: author.badges,
			highlights,
			id,
			reply,
		}
	}
}

/// "#RRGGBB" → u32 для `rgb(...)`; невалидные значения → None
/// (fallback на дефолтный цвет).
pub(crate) fn parse_hex_color(hex: &str) -> Option<u32> {
	let raw = hex.strip_prefix('#')?;
	if raw.len() != 6 {
		return None;
	}
	u32::from_str_radix(raw, 16).ok()
}

/// Стабильный id файла кеша из URL бейджа: uuid-подобный сегмент пути
/// (Twitch `…/badges/v1/<uuid>/2` — предпоследний; VK
/// `…/badge/<uuid>/icon/size/medium?change_time=N` — uuid глубже, query
/// отсекается — репорт 2026-12-24: без этого все VK-бейджи делили один
/// файл кеша `size-2x.png`). Неожиданный формат — FNV-хэш URL
/// (детерминированный между запусками). H7: считается один раз при
/// создании `BadgeImage`, не на каждый бейдж на каждый кадр.
pub(crate) fn badge_cache_id(url: &str) -> String {
	// Query (VK `?change_time=…`) не участвует ни в сегментах, ни в хэше.
	let path = url.split('?').next().unwrap_or(url);
	let looks_like_uuid = |segment: &str| {
		segment.len() == 36 && segment.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
	};
	if let Some(candidate) = path.rsplit('/').find(|segment| looks_like_uuid(segment)) {
		return candidate.to_owned();
	}
	// Ф4.8-репорт → фикс 2026-12-26: фолбэк «предпоследний сегмент»
	// давал коллизии — Kick `…/chat/badges/56_<uuid>.png` схлопывался в
	// «badges», сабы `…/conversion/original-fullsize.png` — в
	// «conversion»: все уровневые/саб-бейджи делили ОДИН кеш-файл и
	// перед ником рисовалась картинка первого скачанного бейджа (при
	// ховере — прямой URL, поэтому там было правильно). Теперь — хэш
	// URL: уникально и детерминированно.
	format!("badge-{:x}", fnv1a(url))
}

/// FNV-1a 64: стабильный хэш для имён файлов кеша.
pub(crate) fn fnv1a(value: &str) -> u64 {
	let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
	for byte in value.as_bytes() {
		hash ^= u64::from(*byte);
		hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
	}
	hash
}

/// Картинка бейджа с тултипом (Task 18).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadgeImage {
	/// Прямой URL (масштаб 2x — рендер-масштаб строки чата).
	pub url: String,
	/// Тултип платформы («Subscriber (Tier 1)» и т.п.).
	pub title: String,
	/// H7: id файла кеша из URL — считается при создании.
	pub cache_id: String,
}

/// Версия бейджа в наборе платформы (элемент `versions` Helix).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadgeVersion {
	/// Идентификатор версии («1»–«24» у тиров сабов Twitch).
	pub id: String,
	/// URL картинки (масштаб 2x).
	pub url: String,
	/// Тултип («Subscriber (Tier 1)», «Moderator»).
	pub title: String,
}

/// Набор бейджей платформы (`set_id` + версии; Task 18).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadgeSet {
	pub set_id: String,
	pub versions: Vec<BadgeVersion>,
}

impl BadgeSet {
	/// Версия по id (чистый lookup — резолв и тесты).
	pub fn version(&self, id: &str) -> Option<&BadgeVersion> {
		self.versions.iter().find(|version| version.id == id)
	}
}

/// Резолв картинки бейджа по наборам платформы (Task 18): канальные
/// наборы перекрывают глобальные; точная версия (тиры сабов 1–24),
/// иначе первая версия набора. `None` — набор неизвестен.
pub fn resolve_badge_image(
	channel_sets: &[BadgeSet],
	global_sets: &[BadgeSet],
	set_name: &str,
	version: &str,
) -> Option<BadgeImage> {
	let find = |sets: &[BadgeSet]| {
		sets.iter()
			.find(|set| set.set_id == set_name)
			.and_then(|set| {
				let entry = set.version(version).or_else(|| set.versions.first())?;
				Some(BadgeImage {
					cache_id: badge_cache_id(&entry.url),
					url: entry.url.clone(),
					title: entry.title.clone(),
				})
			})
	};
	find(channel_sets).or_else(|| find(global_sets))
}

/// Первое число в форматированной сумме («500,00 ₽» → 500.0; «$5.00»
/// → 5.0): цифры до конца числа, разделитель — точка. Тысячные пробелы
/// обрывают разбор — lenient, для цвета акцента хватает.
fn superchat_parse_amount(amount: &str) -> Option<f64> {
	let mut digits = String::new();
	let mut started = false;
	for c in amount.chars() {
		if c.is_ascii_digit() {
			digits.push(c);
			started = true;
		} else if started && (c == ',' || c == '.') {
			digits.push('.');
		} else if started {
			break;
		}
	}
	digits.parse::<f64>().ok()
}

/// Цвет акцента суперчата по уровням YouTube (Task 20). YouTube задаёт
/// пороги в USD, а innertube отдаёт сумму только форматированной
/// строкой платформы — приводим к примерному USD-эквиваленту (₽→÷90,
/// ₺→÷35, остальное как есть; приближение достаточно для акцента).
/// Таблица: <2 blue, <5 light blue, <10 green, <20 yellow, <50 orange,
/// <100 magenta, иначе red.
pub fn superchat_color(amount_text: &str) -> u32 {
	let usd = superchat_parse_amount(amount_text).unwrap_or(0.0)
		* if amount_text.contains('₽') || amount_text.contains("RUB") {
			1.0 / 90.0
		} else if amount_text.contains('₺') || amount_text.contains("TRY") {
			1.0 / 35.0
		} else {
			1.0
		};
	match usd {
		u if u < 2.0 => 0x1E_88_E5,
		u if u < 5.0 => 0x00_AC_C1,
		u if u < 10.0 => 0x43_A0_47,
		u if u < 20.0 => 0xF9_A8_25,
		u if u < 50.0 => 0xFB_8C_00,
		u if u < 100.0 => 0xC2_18_5B,
		_ => 0xE5_39_35,
	}
}

/// Автор сообщения.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Author {
	/// Идентификатор на платформе (у каждой свои форматы).
	pub id: String,
	/// Логин (ник в нижнем регистре, если платформа его различает).
	pub login: String,
	/// Отображаемое имя (может отличаться регистром/юникодом от логина).
	pub display: String,
	pub badges: Vec<Badge>,
	/// Цвет ника платформы (hex-строка вида "#FF0000"), если есть.
	pub color: Option<String>,
}

impl Author {
	/// Имя для отображения в чате: display, иначе login.
	pub fn display_name(&self) -> &str {
		if self.display.is_empty() {
			&self.login
		} else {
			&self.display
		}
	}

	/// Бизнес-правило на модели: автор — модератор канала (тесты и
	/// рендер бейджей текстом — фаза авторизации).
	#[allow(dead_code)]
	pub fn is_moderator(&self) -> bool {
		self.badges.iter().any(|b| b.kind == BadgeKind::Moderator)
	}
}

/// Заметное событие сообщения (запрос 2026-12-21): highlight-фича
/// чата Twitch (`first-msg=1`, `returning-chatter`, тег `bits`) и
/// локальная детекция первого сообщения для всех платформ. UI
/// подсвечивает строку и рисует плашку справа наверху.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageHighlight {
	/// Первое сообщение зрителя в канале (Twitch-тег `first-msg=1`
	/// или первый автор этой сессии).
	FirstMessage,
	/// Зритель вернулся после паузы (Twitch-тег `returning-chatter`).
	ReturningChatter,
	/// Сообщение с чиром — сколько битсов отправлено (Twitch `bits`).
	Cheer { bits: u64 },
	/// Активация награды за баллы канала (Twitch-тег `custom-reward-id`,
	/// запрос 2026-12-22). В IRC приходят только награды с текстом
	/// зрителя; название награды IRC не содержит — лишь UUID, поэтому
	/// плашка локализованная («Награда»), без имени.
	Reward,
}

/// Позиционная аннотация родного смайла платформы: диапазон символов
/// `[start, end)` в тексте сообщения + идентификатор для CDN платформы
/// (Twitch передаёт их в теге `emotes`; картинка без токена —
/// `static-cdn.jtvnw.net/emoticons/v2/<id>/default/dark/<n>.0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeEmote {
	pub id: String,
	pub start: usize,
	pub end: usize,
	/// Прямые URL картинки по масштабам (`1x..=3x`): платформы без
	/// CDN-шаблона отдают ссылку в событии (YouTube emoji-runs, Kick
	/// `files.kick.com`, VK — small/medium/large = 28/56/112 px,
	/// официальные требования VK Play Live; смена 2026-12-24 —
	/// «смайлы VK мыльные»: рендер строки берёт 2x, тултип — лучший).
	/// Пусто — URL собирает токенизатор по шаблону платформы (Twitch).
	/// Решение 2026-12-18: смайлы в сообщениях всех платформ.
	pub urls: BTreeMap<u8, String>,
}

impl NativeEmote {
	/// Создание с валидацией: id не пустой, `start < end` (DEBUG-лог
	/// количества — у [`ChatMessage::with_native_emotes`], WARN отбраковки
	/// здесь — требования логирования Task 15.1). URL — [`Self::with_url`]
	/// и [`Self::with_url_at`].
	pub fn new(id: impl Into<String>, start: usize, end: usize) -> Result<Self, MessageError> {
		let id = id.into();
		if id.trim().is_empty() {
			tracing::warn!("[chat.models] аннотация смайла отбракована: пустой id");
			return Err(MessageError::BadRange { start, end });
		}
		if start >= end {
			tracing::warn!(
				id = %id,
				start,
				end,
				"[chat.models] аннотация смайла отбракована: битая позиция"
			);
			return Err(MessageError::BadRange { start, end });
		}
		Ok(Self {
			id,
			start,
			end,
			urls: BTreeMap::new(),
		})
	}

	/// Прямой URL картинки 1x (builder): URL-шаблона платформы нет —
	/// ссылку даёт само событие (YouTube emoji-runs, Kick `emotes[]`).
	pub fn with_url(mut self, url: impl Into<String>) -> Self {
		self.urls.insert(1, url.into());
		self
	}

	/// URL конкретного масштаба (builder): VK отдаёт small/medium/large —
	/// 28/56/112 px. Масштаб вне `1..=4` — WARN и пропуск (смайл не
	/// разваливается на текст из-за одного кривого URL).
	pub fn with_url_at(mut self, scale: u8, url: impl Into<String>) -> Self {
		if !(1..=4).contains(&scale) {
			tracing::warn!(
				id = %self.id,
				scale,
				"[chat.models] URL масштаба отбракован: недопустимый масштаб"
			);
			return self;
		}
		self.urls.insert(scale, url.into());
		self
	}

	/// URL конкретного масштаба, если задан.
	#[cfg(test)]
	pub fn url_at(&self, scale: u8) -> Option<&str> {
		self.urls.get(&scale).map(String::as_str)
	}
}

/// Цитата ответа (реплай) на другое сообщение (запрос 2026-12-24:
/// «в VK не видно, что это ответ на кого-то — как на твиче»): строка
/// цитаты рисуется приглушённо над текстом ответа, как в VK веб-чате.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyContext {
	/// Ник автора цитируемого сообщения.
	pub author: String,
	/// Текст цитируемого сообщения (укорочен до [`REPLY_QUOTE_MAX`]
	/// символов); пустой, если родитель удалён.
	pub text: String,
	/// Родительское сообщение удалено модератором (`parent.isDeleted`) —
	/// цитата рисуется локализованным «Сообщение удалено».
	pub deleted: bool,
	/// id родительского сообщения (запрос 2026-12-24): клик по цитате
	/// скроллит чат к родителю и подсвечивает его; `None` — не найти.
	pub parent_id: Option<String>,
}

/// Максимальная длина текста цитаты (символы): VK веб-чат укорачивает
/// реплай-цитату; длинный родитель не должен раздувать строку чата.
pub const REPLY_QUOTE_MAX: usize = 120;

impl ReplyContext {
	/// Создание с обрезкой текста до [`REPLY_QUOTE_MAX`] символов
	/// (граница символов, не байт — кириллица/эмодзи не ломаются).
	pub fn new(author: impl Into<String>, text: impl Into<String>, deleted: bool) -> Self {
		let text: String = text.into().chars().take(REPLY_QUOTE_MAX).collect();
		Self {
			author: author.into(),
			text,
			deleted,
			parent_id: None,
		}
	}

	/// id родительского сообщения (builder): клик по цитате скроллит чат
	/// к родителю и подсвечивает его.
	pub fn with_parent_id(mut self, id: impl Into<String>) -> Self {
		self.parent_id = Some(id.into());
		self
	}
}

/// Сообщение чата. Создаётся только через [`ChatMessage::new`] —
/// конструктор валидирует инварианты (ARCHITECTURE.md, Rich-модели).
#[derive(Debug, Clone)]
pub struct ChatMessage {
	platform: Platform,
	channel: String,
	/// Платформенный id канала (Twitch user id) — ключ канальных наборов
	/// смайлов (Task 15.7); `None`, если платформа его не отдала.
	channel_id: Option<String>,
	author: Author,
	text: String,
	/// Родные смайлы платформы (позиции в тексте); пусто, если адаптер
	/// не передал аннотации.
	emotes: Vec<NativeEmote>,
	/// Платформенный id сообщения (Twitch msg-id, Kick uuid) — ключ
	/// реальных удалений (Task 17). `None` — платформа не отдала.
	id: Option<String>,
	/// Заметные события сообщения (запрос 2026-12-21) — подсветка и
	/// плашки UI; пусто у обычных строк.
	highlights: Vec<MessageHighlight>,
	/// Цитата ответа (VK `parent`, запрос 2026-12-24); `None` — обычное
	/// сообщение.
	reply: Option<ReplyContext>,
}

impl ChatMessage {
	/// Создание с валидацией: текст не пустой и не длиннее лимита.
	///
	/// Отбраковка логируется с причиной [`MessageError`] (требования
	/// логирования задачи); создание — DEBUG с платформой и длиной.
	pub fn new(
		platform: Platform,
		channel: impl Into<String>,
		author: Author,
		text: impl Into<String>,
	) -> Result<Self, MessageError> {
		let trimmed = text.into().trim().to_owned();

		if trimmed.is_empty() {
			tracing::warn!("[chat.models] сообщение отбраковано: пустой текст");
			return Err(MessageError::Empty);
		}

		let len = trimmed.chars().count();
		if len > MAX_MESSAGE_LEN {
			tracing::warn!(
				"[chat.models] сообщение отбраковано: {len} символов > {MAX_MESSAGE_LEN}"
			);
			return Err(MessageError::TooLong(len));
		}

		let message = Self {
			platform,
			channel: channel.into(),
			channel_id: None,
			author,
			text: trimmed,
			emotes: Vec::new(),
			id: None,
			highlights: Vec::new(),
			reply: None,
		};

		tracing::debug!(
			platform = platform.label(),
			channel = %message.channel,
			len,
			"[chat.models] сообщение создано"
		);

		Ok(message)
	}

	pub fn platform(&self) -> Platform {
		self.platform
	}

	pub fn channel(&self) -> &str {
		&self.channel
	}

	/// Платформенный id канала (Twitch user id), если платформа его отдала.
	pub fn channel_id(&self) -> Option<&str> {
		self.channel_id.as_deref()
	}

	/// Платформенный id канала (builder; Twitch-транспорт передаёт
	/// `channel_id` из Privmsg — Task 15.7).
	pub fn with_channel_id(mut self, channel_id: impl Into<String>) -> Self {
		self.channel_id = Some(channel_id.into());
		self
	}

	/// Канонизация канала (builder; B10 — ремап pending-сообщений GG
	/// на `channel_key` из success_join).
	pub fn with_channel(mut self, channel: impl Into<String>) -> Self {
		self.channel = channel.into();
		self
	}

	// H7: bin-потребители переехали в state::apply (move через
	// From<MessageParts>); аксессоры остаются для тестов адаптеров.
	#[cfg_attr(not(test), allow(dead_code))]
	pub fn author(&self) -> &Author {
		&self.author
	}

	pub fn text(&self) -> &str {
		&self.text
	}

	/// Родные смайлы платформы с позициями в тексте (может быть пусто).
	#[cfg_attr(not(test), allow(dead_code))]
	pub fn emotes(&self) -> &[NativeEmote] {
		&self.emotes
	}

	/// Платформенный id сообщения (Task 17): Twitch `msg-id`, Kick uuid.
	pub fn id(&self) -> Option<&str> {
		self.id.as_deref()
	}

	/// Платформенный id сообщения (builder, Task 17 — удаления).
	pub fn with_id(mut self, id: impl Into<String>) -> Self {
		self.id = Some(id.into());
		self
	}

	/// Заметные события сообщения: подсветка и плашки UI (запрос
	/// 2026-12-21; Twitch-теги — адаптер, локальная детекция — state).
	#[cfg_attr(not(test), allow(dead_code))]
	pub fn highlights(&self) -> &[MessageHighlight] {
		&self.highlights
	}

	/// Заметные события сообщения (builder).
	pub fn with_highlights(mut self, highlights: Vec<MessageHighlight>) -> Self {
		self.highlights = highlights;
		self
	}

	/// Цитата ответа (builder; запрос 2026-12-24). `None` — не реплай.
	pub fn with_reply(mut self, reply: Option<ReplyContext>) -> Self {
		self.reply = reply;
		self
	}

	/// Цитата ответа, если сообщение — реплай.
	#[cfg_attr(not(test), allow(dead_code))]
	pub fn reply(&self) -> Option<&ReplyContext> {
		self.reply.as_ref()
	}

	/// Позиционные аннотации родных смайлов (builder). Twitch-транспорт
	/// переносит сюда разобранный тег `emotes` (Task 15.1).
	pub fn with_native_emotes(mut self, emotes: Vec<NativeEmote>) -> Self {
		tracing::debug!(
			count = emotes.len(),
			"[chat.models] позиционные смайлы приложены к сообщению"
		);
		self.emotes = emotes;
		self
	}
}

/// Событие чата: нормализованный поток из всех платформ для хаба и UI.
#[derive(Debug, Clone)]
pub enum ChatEvent {
	Message(ChatMessage),
	/// Системное сообщение платформы (суперчат, подписка, notice и т.п.).
	System {
		platform: Platform,
		channel: String,
		text: String,
		/// Акцент (Task 19): заметные события фида (подарки, награды,
		/// пины Kick) рисуются цветом платформы, обычные — серым.
		accent: bool,
	},
	Connected {
		platform: Platform,
		channel: String,
	},
	Disconnected {
		platform: Platform,
		channel: String,
	},
	/// Модератор/платформа удалил сообщение (Task 17): Twitch `CLEARMSG`
	/// (target-msg-id), Kick `MessageDeletedEvent`. Состояние убирает
	/// сообщение из истории по (platform, message_id).
	MessageDeleted {
		platform: Platform,
		/// Канал удаления — часть контракта события (тесты фиксируют);
		/// состояние пока удаляет только по (platform, message_id).
		#[allow(dead_code)]
		channel: String,
		message_id: String,
	},
	/// Статус стрима платформы (Task 14): live вкл/выкл + зрители, если
	/// платформа отдаёт. Источники: Kick `channel.<id>` (StreamerIsLive/
	/// StopStreamBroadcast), VK `channel-info:<id>` (stream_online_status).
	PlatformStatus {
		platform: Platform,
		/// Канал статуса — часть контракта события (тесты фиксируют);
		/// состояние пишет live-измерение по индексу платформы.
		#[allow(dead_code)]
		channel: String,
		live: bool,
		viewers: Option<u64>,
	},
	/// Суперчат/суперстикер (Task 20): структурированная сумма с цветом
	/// уровня YouTube вместо плоской системной строки. `color` — акцент
	/// уровня 0xRRGGBB ([`superchat_color`]); `text` может быть пустым
	/// (стикер без сообщения).
	SuperChat {
		platform: Platform,
		channel: String,
		author: Author,
		/// Сумма строкой платформы («500,00 ₽») — рендер-плашка.
		amount: String,
		text: String,
		color: u32,
	},
	/// Терминальный сигнал транспорта: стрим платформы завершён самой
	/// платформой (YouTube отдал пустой `continuations`) — переподключение
	/// не требуется. Транспорт отдаёт `Ended` перед закрытием потока
	/// (`None`); хаб завершает связь без перезапуска, состояние показывает
	/// причину отключения системной строкой.
	Ended {
		platform: Platform,
		channel: String,
	},
}

#[cfg(test)]
mod tests {
	use super::*;

	fn author() -> Author {
		Author {
			id: "123".to_owned(),
			login: "viewer".to_owned(),
			display: "Viewer".to_owned(),
			badges: vec![Badge::of_kind(BadgeKind::Moderator)],
			color: Some("#FF0000".to_owned()),
		}
	}

	#[test]
	fn native_emote_carries_scale_urls() {
		// Смена 2026-12-24 («смайлы VK мыльные»): VK отдаёт small/medium/large
		// = 28/56/112 px; аннотация хранит масштабы 1x/2x/3x.
		let emote = NativeEmote::new("smile-uuid", 0, 5)
			.unwrap()
			.with_url("https://images.live.vkvideo.ru/smile/x/icon/size/small")
			.with_url_at(2, "https://images.live.vkvideo.ru/smile/x/icon/size/medium")
			.with_url_at(3, "https://images.live.vkvideo.ru/smile/x/icon/size/large");
		assert_eq!(
			emote.url_at(1),
			Some("https://images.live.vkvideo.ru/smile/x/icon/size/small")
		);
		assert_eq!(
			emote.url_at(2),
			Some("https://images.live.vkvideo.ru/smile/x/icon/size/medium")
		);
		assert_eq!(
			emote.url_at(3),
			Some("https://images.live.vkvideo.ru/smile/x/icon/size/large")
		);
		assert_eq!(emote.url_at(4), None, "масштаб не задан — None");
	}

	#[test]
	fn native_emote_invalid_scale_is_skipped() {
		// Масштаб вне 1..=4 — WARN и пропуск: один кривой URL не разваливает
		// смайл в текст при разборе сегмента (Emote::new отбраковал бы всё).
		let emote = NativeEmote::new("smile-uuid", 0, 5)
			.unwrap()
			.with_url("https://cdn.test/s.png")
			.with_url_at(0, "https://cdn.test/zero.png")
			.with_url_at(9, "https://cdn.test/nine.png");
		assert_eq!(emote.urls.len(), 1, "кривые масштабы не попали в карту");
		assert_eq!(emote.url_at(1), Some("https://cdn.test/s.png"));
	}

	#[test]
	fn highlights_builder_and_getter_roundtrip() {
		// Запрос 2026-12-21: заметные события (плашки UI) живут в домене.
		let message = ChatMessage::new(Platform::Twitch, "povly", author(), "привет")
			.unwrap()
			.with_highlights(vec![
				MessageHighlight::FirstMessage,
				MessageHighlight::Cheer { bits: 100 },
			]);
		assert_eq!(
			message.highlights(),
			[
				MessageHighlight::FirstMessage,
				MessageHighlight::Cheer { bits: 100 }
			]
		);

		let plain = ChatMessage::new(Platform::Kick, "kick", author(), "обычное").unwrap();
		assert_eq!(plain.highlights(), [] as [MessageHighlight; 0]);
	}

	#[test]
	fn valid_message_passes_invariants() {
		let message =
			ChatMessage::new(Platform::Twitch, "povly", author(), "  привет мир  ").unwrap();

		assert_eq!(message.platform(), Platform::Twitch);
		assert_eq!(message.channel(), "povly");
		assert_eq!(message.text(), "привет мир");
		assert_eq!(message.author().display_name(), "Viewer");
		assert!(message.author().is_moderator());
	}

	#[test]
	fn empty_text_is_rejected() {
		let err = ChatMessage::new(Platform::Kick, "kickchannel", author(), "").unwrap_err();
		assert_eq!(err, MessageError::Empty);

		let err = ChatMessage::new(Platform::Kick, "kickchannel", author(), "   ").unwrap_err();
		assert_eq!(err, MessageError::Empty);
	}

	#[test]
	fn message_length_boundary() {
		let ok = ChatMessage::new(
			Platform::Twitch,
			"povly",
			author(),
			"а".repeat(MAX_MESSAGE_LEN),
		);
		assert!(ok.is_ok(), "ровно {MAX_MESSAGE_LEN} символов — валидно");

		let err = ChatMessage::new(
			Platform::Twitch,
			"povly",
			author(),
			"а".repeat(MAX_MESSAGE_LEN + 1),
		)
		.unwrap_err();
		assert_eq!(err, MessageError::TooLong(MAX_MESSAGE_LEN + 1));
	}

	#[test]
	fn unicode_counts_chars_not_bytes() {
		// 500 кириллических символов = 1000 байт в UTF-8: лимит должен
		// считаться по символам, иначе валидные кириллические сообщения
		// отбраковывались бы ошибочно.
		let ok = ChatMessage::new(Platform::VkLive, "vkchannel", author(), "ж".repeat(500));
		assert!(
			ok.is_ok(),
			"500 кириллических символов (1000 байт) — валидно"
		);

		let err =
			ChatMessage::new(Platform::VkLive, "vkchannel", author(), "ж".repeat(501)).unwrap_err();
		assert_eq!(err, MessageError::TooLong(501));
	}

	#[test]
	fn platform_from_str_is_case_and_trim_tolerant() {
		assert_eq!("twitch".parse::<Platform>().unwrap(), Platform::Twitch);
		assert_eq!("  YouTube ".parse::<Platform>().unwrap(), Platform::YouTube);
		assert_eq!("yt".parse::<Platform>().unwrap(), Platform::YouTube);
		assert_eq!("Kick".parse::<Platform>().unwrap(), Platform::Kick);
		assert_eq!("vk".parse::<Platform>().unwrap(), Platform::VkLive);
		assert_eq!("VKPlay".parse::<Platform>().unwrap(), Platform::VkLive);

		let err = "discord".parse::<Platform>().unwrap_err();
		assert_eq!(err, MessageError::UnknownPlatform("discord".to_owned()));
	}

	#[test]
	fn author_display_falls_back_to_login() {
		let mut no_display = author();
		no_display.display.clear();
		assert_eq!(no_display.display_name(), "viewer");
	}

	fn set(id: &str, versions: &[(&str, &str)]) -> BadgeSet {
		BadgeSet {
			set_id: id.to_owned(),
			versions: versions
				.iter()
				.map(|(version, title)| BadgeVersion {
					id: (*version).to_owned(),
					url: format!("https://cdn/{id}/{version}/2"),
					title: (*title).to_owned(),
				})
				.collect(),
		}
	}

	#[test]
	fn resolve_badge_image_prefers_channel_over_global() {
		// Task 18: канальный набор перекрывает глобальный (другой URL).
		let channel = vec![set("subscriber", &[("12", "Канальный саб 12 мес")])];
		let global = vec![set("subscriber", &[("12", "Subscriber (Tier 1)")])];

		let image =
			resolve_badge_image(&channel, &global, "subscriber", "12").expect("версия разрешена");
		assert_eq!(image.title, "Канальный саб 12 мес");
		assert_eq!(image.url, "https://cdn/subscriber/12/2");
	}

	#[test]
	fn resolve_badge_image_exact_version_then_first_fallback() {
		// Точная версия (тиры сабов 1–24) — находится по id.
		let global = vec![set(
			"subscriber",
			&[("1", "Tier 1"), ("12", "Tier 2"), ("24", "Tier 3")],
		)];
		let image =
			resolve_badge_image(&[], &global, "subscriber", "24").expect("версия 24 найдена");
		assert_eq!(image.title, "Tier 3");

		// Версии нет в наборе — деградация на первую версию набора.
		let image = resolve_badge_image(&[], &global, "subscriber", "99")
			.expect("набор есть — первая версия");
		assert_eq!(image.title, "Tier 1");

		// Набора нет вовсе — None.
		assert!(resolve_badge_image(&[], &global, "hype-train", "1").is_none());
	}
}
