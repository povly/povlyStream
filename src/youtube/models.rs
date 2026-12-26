//! Модели innertube: ytcfg, ответы live_chat, цель подключения.
//!
//! Серде-модели с `#[serde(default)]` по всей доске: YouTube постоянно
//! расширяет ответы, поэтому незнакомые поля отбрасываются, отсутствующие
//! — дефолты (паттерн `emotes/seventv.rs`). Наружу модуль отдаёт только
//! эти типы — JSON-контракты innertube не протекают (`ARCHITECTURE.md`).
//!
//! Логирование (требования Task 1): `[youtube.models]` DEBUG отбраковка
//! неполных записей; WARN неизвестная форма renderer'а.

use std::fmt;
use std::str::FromStr;

use serde::Deserialize;
use thiserror::Error;

use crate::chat::models::{Badge, BadgeKind};

/// Ошибки модуля YouTube (bootstrap + транспорт).
#[derive(Debug, Error)]
pub enum YoutubeError {
	#[error("stream is not live: live_chat not found")]
	LiveChatNotFound,
	#[error("ytInitialData not found in HTML")]
	NoInitialData,
	#[error("ytcfg not found in HTML")]
	NoYtcfg,
	#[error("ytcfg is missing {0}")]
	MissingYtcfgField(&'static str),
	#[error("invalid input: {0}")]
	BadInput(String),
	#[error("page of {size} bytes exceeds the {MAX_HTML_BYTES} limit")]
	TooLarge { size: usize },
	#[error("network error: {0}")]
	Network(String),
	#[error("failed to parse JSON from HTML: {0}")]
	Parse(String),
}

/// Лимит тела HTML-страницы (паттерн `infrastructure/http_client.rs`,
/// Task 15.6): watch-страницы умещаются в единицы МБ.
pub const MAX_HTML_BYTES: usize = 16 * 1024 * 1024;

/// Цель подключения (нормализованный ввод пользователя, Task 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YoutubeTarget {
	/// ID видео (11 символов `[A-Za-z0-9_-]`) — прямая ссылка на стрим.
	VideoId(String),
	/// Хэндл канала без `@` — `/{handle}/live` редиректит на активный стрим.
	Handle(String),
}

/// Валидный ID видео YouTube: ровно 11 символов `[A-Za-z0-9_-]`.
fn is_video_id(candidate: &str) -> bool {
	candidate.len() == 11
		&& candidate
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Нормализация ввода пользователя — обёртка над
/// [`YoutubeTarget::from_str`] с инфаллибельной ошибкой (`Err =
/// Infallible`): транспорт принимает `&str` из UI, контракт не меняется.
pub fn normalize_input(raw: &str) -> YoutubeTarget {
	match raw.parse() {
		Ok(target) => target,
		Err(err) => match err {},
	}
}

/// C-CONV-METHODS: разбор ввода пользователя (таблица комбинаций плана):
/// - URL с `watch?v=` → ID видео (до `&`);
/// - короткая ссылка `youtu.be/<id>` → ID видео;
/// - остальное: ведущий `@` снимается; строка из 11 валидных символов —
///   ID видео, иначе — хэндл канала (YouTube редиректит `/live`).
impl FromStr for YoutubeTarget {
	type Err = std::convert::Infallible;

	fn from_str(raw: &str) -> Result<Self, Self::Err> {
		let trimmed = raw.trim();

		// watch?v=<id>[&…] — до амперсанда или до 11 символов.
		if let Some(position) = trimmed.find("watch?v=") {
			let tail = &trimmed[position + "watch?v=".len()..];
			let id: String = tail
				.split(['&', '#'])
				.next()
				.unwrap_or("")
				.chars()
				.take(11)
				.collect();
			if is_video_id(&id) {
				return Ok(YoutubeTarget::VideoId(id));
			}
		}

		// youtu.be/<id>[?…] — короткая ссылка.
		if let Some(rest) = trimmed
			.strip_prefix("https://youtu.be/")
			.or_else(|| trimmed.strip_prefix("http://youtu.be/"))
		{
			let id: String = rest
				.split(['?', '&', '/'])
				.next()
				.unwrap_or("")
				.chars()
				.take(11)
				.collect();
			if is_video_id(&id) {
				return Ok(YoutubeTarget::VideoId(id));
			}
		}

		// Хэндл: ведущий @ опционален.
		let handle = trimmed.trim_start_matches('@');
		if is_video_id(handle) {
			Ok(YoutubeTarget::VideoId(handle.to_owned()))
		} else {
			Ok(YoutubeTarget::Handle(handle.to_owned()))
		}
	}
}

/// `ytcfg`: конфигурация innertube из `ytcfg.set({...})` watch-страницы.
/// Значение API-ключа никогда не логируется (требования Task 21):
/// `Debug` — ручной, ключ маскируется (см. impl ниже).
#[derive(Clone, Deserialize, Default)]
pub struct Ytcfg {
	#[serde(rename = "INNERTUBE_API_KEY", default)]
	pub api_key: String,
	/// `INNERTUBE_CONTEXT` целиком (client/clientVersion/…): уходит в тело
	/// polling-запроса как есть — у innertube контракт контекста широк.
	#[serde(rename = "INNERTUBE_CONTEXT", default)]
	pub context: serde_json::Value,
}

/// Ручной `Debug` вместо derive: `api_key` — секрет (Task 21), в
/// отладочный вывод не попадает даже при `{:?}` всей структуры.
impl fmt::Debug for Ytcfg {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("Ytcfg")
			.field("api_key", &"<redacted>")
			.field("context", &self.context)
			.finish()
	}
}

impl Ytcfg {
	/// Проверка обязательных полей (в логи — только факт, без значений).
	pub fn validate(&self) -> Result<(), YoutubeError> {
		if self.api_key.is_empty() {
			return Err(YoutubeError::MissingYtcfgField("INNERTUBE_API_KEY"));
		}
		if !self.context.is_object() {
			return Err(YoutubeError::MissingYtcfgField("INNERTUBE_CONTEXT"));
		}
		Ok(())
	}
}

/// Ответ `live_chat/get_live_chat` (Task 22): действия чата + токен
/// следующей страницы с паузой.
///
/// ВАЖНО (урок 2026-12-18): на уровне `continuationContents` лежит
/// **обёртка** `{ "liveChatContinuation": … }` — иерархия должна
/// повторять её точно; пропущенный уровень не даёт ошибки, поля просто
/// молча уходят в дефолты (`#[serde(default)]`), поэтому тесты обязаны
/// проверять наполненность, а не только отсутствие паники.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct LiveChatResponse {
	#[serde(rename = "continuationContents", default)]
	pub continuation_contents: Option<ContinuationContents>,
}

/// Обёртка `continuationContents` вокруг секции чата.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct ContinuationContents {
	#[serde(rename = "liveChatContinuation", default)]
	pub live_chat: Option<LiveChatContinuation>,
}

impl LiveChatResponse {
	/// Секция чата; `None` — невалидный continuation (Task 22: re-bootstrap).
	pub fn chat(&self) -> Option<&LiveChatContinuation> {
		self.continuation_contents.as_ref()?.live_chat.as_ref()
	}
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct LiveChatContinuation {
	/// Действия страницы: каждое разбирается ОТДЕЛЬНО — незнакомая форма
	/// одного действия (смена контракта YouTube) даёт WARN и пропуск, а
	/// не смерть всей страницы с retry/teardown/reconnect-петлёй
	/// (урок 2026-12-22: одно строковое `tooltip` убивало связь).
	#[serde(default, deserialize_with = "lenient_actions")]
	pub actions: Vec<LiveChatAction>,
	#[serde(default)]
	pub continuations: Vec<ContinuationEntry>,
}

/// Разбор `actions[]` поэлементно: живые действия остаются, битое —
/// WARN и пропуск (модель «непонятные события — WARN» как в Kick).
fn lenient_actions<'de, D>(deserializer: D) -> Result<Vec<LiveChatAction>, D::Error>
where
	D: serde::Deserializer<'de>,
{
	let raw: Vec<serde_json::Value> = Vec::deserialize(deserializer)?;
	Ok(raw
		.into_iter()
		.filter_map(
			|value| match serde_json::from_value::<LiveChatAction>(value) {
				Ok(action) => Some(action),
				Err(err) => {
					tracing::warn!(
						%err,
						"[youtube.models] действие чата в незнакомой форме — пропущено"
					);
					None
				}
			},
		)
		.collect())
}

impl LiveChatContinuation {
	/// Токен следующей страницы и пауза в мс (первый непустой элемент).
	/// `None` — пустой `continuations` → конец стрима (Task 22: Disconnected).
	pub fn next(&self) -> Option<(&str, u64)> {
		self.continuations
			.iter()
			.find_map(|entry| entry.token())
			.filter(|token| !token.continuation.is_empty())
			.map(|token| (token.continuation.as_str(), token.timeout_ms))
	}
}

/// Элемент `continuations[]`: YouTube использует разные формы с одним
/// содержимым — разбираем обе знакомые, прочие игнорируем.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct ContinuationEntry {
	#[serde(rename = "timedContinuationData", default)]
	pub timed: Option<ContinuationToken>,
	#[serde(rename = "invalidationContinuationData", default)]
	pub invalidation: Option<ContinuationToken>,
}

impl ContinuationEntry {
	fn token(&self) -> Option<&ContinuationToken> {
		self.timed.as_ref().or(self.invalidation.as_ref())
	}
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ContinuationToken {
	#[serde(default)]
	pub continuation: String,
	#[serde(rename = "timeoutMs", default)]
	pub timeout_ms: u64,
}

/// Действие чата: знакомые формы — текст/суперчат/стикер/мембершип;
/// прочие (удаление, бан и пр.) serde отбрасывает — `LiveChatAction`
/// разберётся в `None`-поля (WARN на месте маппинга, Task 22).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct LiveChatAction {
	#[serde(rename = "addChatItemAction", default)]
	pub add_chat_item: Option<AddChatItemAction>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct AddChatItemAction {
	#[serde(default)]
	pub item: Option<ChatItem>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ChatItem {
	#[serde(rename = "liveChatTextMessageRenderer", default)]
	pub text_message: Option<TextMessageRenderer>,
	/// Выделенная (закреплённая/подсвеченная) форма того же сообщения —
	/// рендер с другим именем, содержимое совпадает (Task 20).
	#[serde(rename = "headerLiveChatTextMessageRenderer", default)]
	pub header_text_message: Option<TextMessageRenderer>,
	#[serde(rename = "liveChatPaidMessageRenderer", default)]
	pub paid_message: Option<PaidMessageRenderer>,
	#[serde(rename = "liveChatPaidStickerRenderer", default)]
	pub paid_sticker: Option<PaidStickerRenderer>,
	#[serde(rename = "liveChatMembershipItemRenderer", default)]
	pub membership: Option<MembershipRenderer>,
}

/// Бейдж автора (Task 20): элемент `authorBadges[]` / `badges[]` —
/// всегда обёртка `liveChatAuthorBadgeRenderer`.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct AuthorBadge {
	#[serde(rename = "liveChatAuthorBadgeRenderer", default)]
	pub renderer: Option<LiveChatAuthorBadgeRenderer>,
}

/// Рендер бейджа автора: иконка с типом + тултип платформы.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct LiveChatAuthorBadgeRenderer {
	#[serde(default)]
	pub icon: Option<BadgeIcon>,
	/// Тултип платформы («Модератор»): парсим, но доменному Badge он
	/// не нужен — текстовый рендер бейджей YouTube (фаза авторизации).
	/// Реальный innertubе шлёт его ПЛОСКОЙ строкой (`"tooltip":"Модератор"`,
	/// проба 2026-12-22) — строгий `SimpleText` здесь ронял разбор всей
	/// страницы и гонял связь по кругу; ленивый разбор принимает обе формы.
	#[allow(dead_code)]
	#[serde(default, deserialize_with = "lenient_text")]
	pub tooltip: Option<String>,
}

/// Ленивый разбор текстового поля innertube: плоская строка — как есть;
/// `{"simpleText": "…"}` / `{"runs": [{"text": "…"}]}` — склеенный текст;
/// `null` / незнакомая форма — `None` (поле не используется доменом,
/// ронять разбор страницы из-за него нельзя).
fn lenient_text<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
	D: serde::Deserializer<'de>,
{
	let value: Option<serde_json::Value> = Option::deserialize(deserializer)?;
	Ok(match value {
		Some(serde_json::Value::String(text)) => Some(text),
		Some(serde_json::Value::Object(map)) => {
			let simple = map
				.get("simpleText")
				.and_then(|v| v.as_str())
				.map(str::to_owned);
			let runs = map
				.get("runs")
				.and_then(|runs| runs.as_array())
				.map(|runs| {
					runs.iter()
						.filter_map(|run| run.get("text").and_then(|text| text.as_str()))
						.collect::<String>()
				});
			if let Some(text) = simple.or(runs) {
				Some(text)
			} else {
				tracing::warn!(
					"[youtube.models] текстовое поле бейджа в незнакомой форме — пропущено"
				);
				None
			}
		}
		// `null` и незнакомые формы — None (поле не используется доменом).
		_ => None,
	})
}

/// Иконка бейджа: `iconType` — MODERATOR/OWNER/MEMBER/VERIFIED и т.п.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct BadgeIcon {
	#[serde(rename = "iconType", default)]
	pub icon_type: String,
}

impl LiveChatAuthorBadgeRenderer {
	/// → доменный бейдж (Task 20): MODERATOR → Moderator, OWNER →
	/// Broadcaster, MEMBER/SPONSOR → sponsor, прочие — Other(нижний
	/// регистр). `None` — иконки нет (текстовый бейдж).
	pub fn to_badge(&self) -> Option<Badge> {
		let icon_type = &self.icon.as_ref()?.icon_type;
		Some(match icon_type.as_str() {
			"MODERATOR" => Badge::of_kind(BadgeKind::Moderator),
			"OWNER" => Badge::of_kind(BadgeKind::Broadcaster),
			"MEMBER" | "SPONSOR" => Badge::of_kind(BadgeKind::Other("sponsor".to_owned())),
			other => Badge::of_kind(BadgeKind::Other(other.to_ascii_lowercase())),
		})
	}
}

/// Бейджи из списка `authorBadges`/`badges`: без иконки — пропускаются.
fn badges_from(list: &[AuthorBadge]) -> Vec<Badge> {
	list.iter()
		.filter_map(|badge| {
			badge
				.renderer
				.as_ref()
				.and_then(LiveChatAuthorBadgeRenderer::to_badge)
		})
		.collect()
}

/// Форма «имя»: `{"simpleText": "…"}`.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct SimpleText {
	#[serde(rename = "simpleText", default)]
	pub simple_text: String,
}

/// Форма «набор отрезков»: `{"runs": [{"text": "…"}]}`.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct Runs {
	#[serde(default)]
	pub runs: Vec<MessageRun>,
}

impl Runs {
	/// Склеенный текст отрезков; эмодзи-runs дают пустой текст —
	/// пропускаются (иконки на MVP не строим, см. Task 22).
	pub fn plain_text(&self) -> String {
		self.runs.iter().map(|run| run.text.as_str()).collect()
	}
}

/// Отрезок сообщения: `text` для текста, `emoji` для платформенного
/// эмодзи с картинкой (рендер — Task 22+, решение пользователя
/// 2026-12-18 «смайлики именно в сообщениях»).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct MessageRun {
	#[serde(default)]
	pub text: String,
	#[serde(default)]
	pub emoji: Option<EmojiRun>,
}

/// Платформенный эмодзи YouTube: id, shortcut и картинка.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct EmojiRun {
	#[serde(rename = "emojiId", default)]
	pub emoji_id: String,
	#[serde(default)]
	pub shortcuts: Vec<String>,
	#[serde(rename = "image", default)]
	pub image: Option<EmojiImage>,
}

impl EmojiRun {
	/// Лучшая (последняя = самая крупная) картинка эмодзи.
	pub fn thumbnail_url(&self) -> Option<String> {
		let url = self.image.as_ref()?.thumbnails.last()?.url.clone();
		if url.is_empty() { None } else { Some(url) }
	}

	/// Текст-заместитель: первый shortcut с двоеточиями, иначе id.
	pub fn placeholder(&self) -> String {
		if let Some(first) = self.shortcuts.first()
			&& !first.is_empty()
		{
			return format!(":{first}:");
		}
		self.emoji_id.clone()
	}
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct EmojiImage {
	#[serde(default)]
	pub thumbnails: Vec<EmojiThumbnail>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct EmojiThumbnail {
	#[serde(default)]
	pub url: String,
}

/// Обычное сообщение (`liveChatTextMessageRenderer`).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct TextMessageRenderer {
	/// Renderer id — платформенный id сообщения (Task 20: ключ будущих
	/// удалений, как msg-id у Twitch).
	#[serde(default)]
	pub id: String,
	#[serde(default)]
	pub message: Runs,
	#[serde(rename = "authorName", default)]
	pub author_name: Option<SimpleText>,
	/// Twitch-аналог channel id не нужен, но id автора пригодится досье.
	#[serde(rename = "authorExternalChannelId", default)]
	pub author_external_channel_id: String,
	/// Бейджи автора (Task 20): `authorBadges[]` основная форма.
	#[serde(rename = "authorBadges", default)]
	pub author_badges: Vec<AuthorBadge>,
	/// Бейджи в header-форме рендерера — `badges[]`.
	#[serde(default)]
	pub badges: Vec<AuthorBadge>,
}

/// Автор для доменной модели: simpleText или пусто (render подставит логин).
impl TextMessageRenderer {
	pub fn author_display(&self) -> String {
		self.author_name
			.as_ref()
			.map_or_default(|name| name.simple_text.clone())
	}

	/// Бейджи автора из обеих форм (Task 20): модератор/спонсор/владелец.
	pub fn all_badges(&self) -> Vec<Badge> {
		let mut badges = badges_from(&self.author_badges);
		badges.extend(badges_from(&self.badges));
		badges
	}
}

/// Автор суперчата — тот же паттерн simpleText.
impl PaidMessageRenderer {
	pub fn author_display(&self) -> String {
		self.author_name
			.as_ref()
			.map_or_default(|name| name.simple_text.clone())
	}
}

/// Автор суперстикера — тот же паттерн simpleText.
impl PaidStickerRenderer {
	pub fn author_display(&self) -> String {
		self.author_name
			.as_ref()
			.map_or_default(|name| name.simple_text.clone())
	}
}

/// Суперчат (`liveChatPaidMessageRenderer`).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct PaidMessageRenderer {
	/// Renderer id сообщения (Task 20): арма будущих удалений
	/// суперчатов; в событие SuperChat пока не протаскивается.
	#[allow(dead_code)]
	#[serde(default)]
	pub id: String,
	#[serde(default)]
	pub message: Option<Runs>,
	#[serde(rename = "authorName", default)]
	pub author_name: Option<SimpleText>,
	/// Сумма покупки строкой («500,00 ₽») — плашка суперчата (Task 20).
	#[serde(rename = "purchaseAmountText", default)]
	pub purchase_amount: Option<SimpleText>,
	/// ID автора канала (Task 20: карточка зрителя для суперчата).
	#[serde(rename = "authorExternalChannelId", default)]
	pub author_external_channel_id: String,
	/// Бейджи автора (Task 20).
	#[serde(rename = "authorBadges", default)]
	pub author_badges: Vec<AuthorBadge>,
}

impl PaidMessageRenderer {
	/// Бейджи автора (Task 20).
	pub fn all_badges(&self) -> Vec<Badge> {
		badges_from(&self.author_badges)
	}
}

/// Суперстикер (`liveChatPaidStickerRenderer`).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct PaidStickerRenderer {
	/// Renderer id сообщения (Task 20): арма будущих удалений
	/// суперстикеров.
	#[allow(dead_code)]
	#[serde(default)]
	pub id: String,
	#[serde(rename = "authorName", default)]
	pub author_name: Option<SimpleText>,
	#[serde(rename = "purchaseAmountText", default)]
	pub purchase_amount: Option<SimpleText>,
	/// ID автора канала (Task 20).
	#[serde(rename = "authorExternalChannelId", default)]
	pub author_external_channel_id: String,
	/// Бейджи автора (Task 20).
	#[serde(rename = "authorBadges", default)]
	pub author_badges: Vec<AuthorBadge>,
}

impl PaidStickerRenderer {
	/// Бейджи автора (Task 20).
	pub fn all_badges(&self) -> Vec<Badge> {
		badges_from(&self.author_badges)
	}
}

/// Мембершип (`liveChatMembershipItemRenderer`): текст события в
/// `headerSubtext` (форма simpleText или runs — берём обе).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct MembershipRenderer {
	#[serde(rename = "authorName", default)]
	pub author_name: Option<SimpleText>,
	#[serde(rename = "headerSubtext", default)]
	pub header_subtext: Option<serde_json::Value>,
}

#[cfg(test)]
mod tests {
	use super::*;

	const CHAT_TEXT: &str = include_str!("tests/fixtures/chat-text.json");
	const CHAT_SUPERCHAT: &str = include_str!("tests/fixtures/chat-superchat.json");
	const CHAT_STICKER: &str = include_str!("tests/fixtures/chat-sticker.json");
	const CHAT_MEMBERSHIP: &str = include_str!("tests/fixtures/chat-membership.json");
	const CHAT_PAGE: &str = include_str!("tests/fixtures/chat-page.json");

	#[test]
	fn input_normalization_table() {
		// Таблица комбинаций плана: 3 валидные формы + крайние случаи.
		assert_eq!(
			normalize_input("dQw4w9WgXcQ"),
			YoutubeTarget::VideoId("dQw4w9WgXcQ".to_owned())
		);
		assert_eq!(
			normalize_input(" https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42s "),
			YoutubeTarget::VideoId("dQw4w9WgXcQ".to_owned())
		);
		assert_eq!(
			normalize_input("https://youtu.be/dQw4w9WgXcQ?si=x"),
			YoutubeTarget::VideoId("dQw4w9WgXcQ".to_owned())
		);
		assert_eq!(
			normalize_input("@povly"),
			YoutubeTarget::Handle("povly".to_owned())
		);
		assert_eq!(
			normalize_input("povly"),
			YoutubeTarget::Handle("povly".to_owned())
		);
		// Не 11 символов → хэндл; ровно 11 валидных → video id.
		assert_eq!(
			normalize_input("povly_stream"),
			YoutubeTarget::Handle("povly_stream".to_owned())
		);
		assert_eq!(
			normalize_input("a_b-c_d_e_f"),
			YoutubeTarget::VideoId("a_b-c_d_e_f".to_owned())
		);
		// Пустой ввод → пустой хэндл (ошибку отдаст bootstrap: /@/live).
		assert_eq!(normalize_input("  "), YoutubeTarget::Handle(String::new()));
		// watch?v= без валидного id → не video id → хэндл-путь.
		assert_eq!(
			normalize_input("youtube.com/watch?v=короткий"),
			YoutubeTarget::Handle("youtube.com/watch?v=короткий".to_owned())
		);
	}

	#[test]
	fn text_message_parses_runs_and_author() {
		let action: LiveChatAction = serde_json::from_str(CHAT_TEXT).expect("фикстура валидна");
		let add = action.add_chat_item.expect("addChatItemAction");
		let item = add.item.expect("item");
		let text = item.text_message.expect("liveChatTextMessageRenderer");

		assert_eq!(text.author_display(), "Иван");
		assert_eq!(text.message.plain_text(), "привет чат :)");
		assert_eq!(text.author_external_channel_id, "UC123");
		// Task 20: renderer id — платформенный id сообщения.
		assert_eq!(text.id, "msg-1");
	}

	#[test]
	fn moderator_badge_tooltip_plain_string_parses() {
		// Реальная форма innertube (проба 2026-12-22, RU-локаль): tooltip —
		// ПЛОСКАЯ строка, не {"simpleText": …}. Раньше это роняло разбор
		// всей страницы → Parse → retry → teardown → петля reconnect
		// («YouTube постоянно переподключается»).
		let raw = r#"{"continuationContents":{"liveChatContinuation":{
			"actions":[{"addChatItemAction":{"item":{"liveChatTextMessageRenderer":{
				"id":"m-1","message":{"runs":[{"text":"привет"}]},
				"authorName":{"simpleText":"Иван"},
				"authorBadges":[
					{"liveChatAuthorBadgeRenderer":{"tooltip":"Модератор","icon":{"iconType":"MODERATOR"}}},
					{"liveChatAuthorBadgeRenderer":{"tooltip":"Владелец","icon":{"iconType":"OWNER"}}}
				]
			}}}}],
			"continuations":[{"timedContinuationData":{"continuation":"cont-x","timeoutMs":8000}}]
		}}}"#;
		let response: LiveChatResponse =
			serde_json::from_str(raw).expect("строковый tooltip не должен ронять разбор страницы");
		let chat = response.chat().expect("секция чата есть");
		let item = chat.actions[0]
			.add_chat_item
			.as_ref()
			.expect("add")
			.item
			.as_ref()
			.expect("item");
		let text = item.text_message.as_ref().expect("renderer");
		let badges = text.all_badges();
		assert_eq!(badges.len(), 2, "оба бейджа смапплены по icon");
		assert_eq!(badges[0].kind, BadgeKind::Moderator);
		assert_eq!(badges[1].kind, BadgeKind::Broadcaster);
	}

	#[test]
	fn tooltip_lenient_edge_forms() {
		// Ленивый разбор tooltip: runs-форма, null, незнакомая форма
		// (число) и отсутствие — всё парсится; маппинг бейджей не ломается.
		let raw = r#"{"addChatItemAction":{"item":{"liveChatTextMessageRenderer":{
			"id":"m-e","authorName":{"simpleText":"А"},
			"authorBadges":[
				{"liveChatAuthorBadgeRenderer":{"tooltip":{"runs":[{"text":"Мод"},{"text":"ератор"}]},"icon":{"iconType":"MODERATOR"}}},
				{"liveChatAuthorBadgeRenderer":{"tooltip":null}},
				{"liveChatAuthorBadgeRenderer":{"tooltip":42}},
				{"liveChatAuthorBadgeRenderer":{"icon":{"iconType":"OWNER"}}}
			]
		}}}}"#;
		let action: LiveChatAction =
			serde_json::from_str(raw).expect("ленивые формы не роняют разбор");
		let item = action.add_chat_item.expect("add").item.expect("item");
		let text = item.text_message.expect("renderer");
		let badges = text.all_badges();
		assert_eq!(
			badges.len(),
			2,
			"runs/null/незнакомая/нет tooltip — не помеха"
		);
		assert_eq!(badges[0].kind, BadgeKind::Moderator);
		assert_eq!(badges[1].kind, BadgeKind::Broadcaster);
	}

	#[test]
	fn unknown_action_shape_is_skipped_not_fatal() {
		// Класс защиты (2026-12-22): одно действие в незнакомой форме —
		// WARN и пропуск, а не смерть всей страницы (reconnect-петля).
		let raw = r#"{"continuationContents":{"liveChatContinuation":{
			"actions":[
				{"addChatItemAction":{"item":{"liveChatTextMessageRenderer":{
					"id":"m-1","message":{"runs":[{"text":"ок"}]},"authorName":{"simpleText":"Иван"}
				}}}},
				{"addChatItemAction":{"item":{"liveChatTextMessageRenderer":{"authorName":"Модератор"}}}},
				{"tombstoneAction":{"marker":{"id":"x"}}}
			],
			"continuations":[{"timedContinuationData":{"continuation":"c","timeoutMs":5000}}]
		}}}"#;
		let response: LiveChatResponse =
			serde_json::from_str(raw).expect("незнакомое действие не роняет страницу");
		let chat = response.chat().expect("секция есть");
		assert_eq!(
			chat.actions.len(),
			2,
			"битое действие отброшено; живое и незнакомое-с-дефолтами остались"
		);
		let item = chat.actions[0]
			.add_chat_item
			.as_ref()
			.expect("add")
			.item
			.as_ref()
			.expect("item");
		let text = item.text_message.as_ref().expect("renderer");
		assert_eq!(text.message.plain_text(), "ок", "живое сообщение дошло");
		assert!(chat.next().is_some(), "токен продолжения жив");
	}

	#[test]
	fn author_badges_parse_and_map_to_domain() {
		// Task 20: headerBadges (модератор/спонсор) → доменные Badge.
		let raw = r#"{"addChatItemAction":{"item":{"liveChatTextMessageRenderer":{
			"id":"m-9","message":{"runs":[{"text":"привет"}]},
			"authorName":{"simpleText":"МодераторНика"},
			"authorBadges":[
				{"liveChatAuthorBadgeRenderer":{"icon":{"iconType":"MODERATOR"},
					"tooltip":{"simpleText":"Модератор"}}},
				{"liveChatAuthorBadgeRenderer":{"icon":{"iconType":"MEMBER"}}},
				{"liveChatAuthorBadgeRenderer":{"tooltip":{"simpleText":"без иконки"}}}
			]}}}}"#;
		let action: LiveChatAction = serde_json::from_str(raw).expect("фикстура валидна");
		let item = action.add_chat_item.expect("add").item.expect("item");
		let text = item.text_message.expect("renderer");

		let badges = text.all_badges();
		assert_eq!(badges.len(), 2, "бейдж без иконки пропущен");
		assert_eq!(badges[0].kind, BadgeKind::Moderator);
		assert_eq!(badges[1].kind, BadgeKind::Other("sponsor".to_owned()));
		assert_eq!(badges[0].version, None, "YouTube без версий тегов");
	}

	#[test]
	fn header_renderer_form_parses_badges_field() {
		// Task 20: headerLiveChatTextMessageRenderer — та же форма другим
		// именем; бейджи в поле `badges`.
		let raw = r#"{"addChatItemAction":{"item":{"headerLiveChatTextMessageRenderer":{
			"id":"m-h","message":{"runs":[{"text":"выделенное"}]},
			"authorName":{"simpleText":"Хедер"},
			"badges":[{"liveChatAuthorBadgeRenderer":{"icon":{"iconType":"OWNER"}}}]
		}}}}"#;
		let action: LiveChatAction = serde_json::from_str(raw).expect("фикстура валидна");
		let item = action.add_chat_item.expect("add").item.expect("item");
		let header = item.header_text_message.expect("header-форма разбирается");
		assert_eq!(header.id, "m-h");
		let badges = header.all_badges();
		assert_eq!(badges.len(), 1);
		assert_eq!(badges[0].kind, BadgeKind::Broadcaster);
	}

	#[test]
	fn superchat_color_tiers_from_fixture_amounts() {
		// Task 20: суммы фикстур → цвета уровней (₽ ≈ /90 → USD).
		use crate::chat::models::superchat_color;
		assert_eq!(superchat_color("500,00 ₽"), 0x43_A0_47);
		assert_eq!(superchat_color("20,00 ₽"), 0x1E_88_E5);
	}

	#[test]
	fn superchat_parses_amount() {
		let action: LiveChatAction = serde_json::from_str(CHAT_SUPERCHAT).expect("фикстура");
		let item = action
			.add_chat_item
			.expect("addChatItemAction")
			.item
			.expect("item");
		let paid = item.paid_message.expect("liveChatPaidMessageRenderer");

		assert_eq!(paid.author_display(), "Щедрый");
		let message = paid.message.as_ref().expect("message");
		assert_eq!(message.plain_text(), "за отличный стрим!");
		assert_eq!(
			paid.purchase_amount.map(|a| a.simple_text),
			Some("500,00 ₽".to_owned())
		);
	}

	#[test]
	fn sticker_and_membership_parse() {
		let sticker: LiveChatAction = serde_json::from_str(CHAT_STICKER).expect("фикстура");
		let sticker_item = sticker.add_chat_item.expect("add").item.expect("item");
		assert!(sticker_item.paid_sticker.is_some(), "стикер разбирается");

		let membership: LiveChatAction = serde_json::from_str(CHAT_MEMBERSHIP).expect("фикстура");
		let member_item = membership.add_chat_item.expect("add").item.expect("item");
		assert!(member_item.membership.is_some(), "мембершип разбирается");
	}

	#[test]
	fn page_response_maps_actions_and_next_token() {
		let response: LiveChatResponse = serde_json::from_str(CHAT_PAGE).expect("фикстура");
		let chat = response
			.chat()
			.expect("continuationContents → liveChatContinuation есть");

		assert_eq!(chat.actions.len(), 1, "одно действие");
		let (token, timeout_ms) = chat.next().expect("токен следующей страницы");
		assert_eq!(token, "cont-next-page");
		assert_eq!(timeout_ms, 8000);
	}

	#[test]
	fn empty_continuations_mean_stream_end() {
		let raw = r#"{"continuationContents":{"liveChatContinuation":{"actions":[],"continuations":[]}}}"#;
		let response: LiveChatResponse = serde_json::from_str(raw).expect("фикстура");
		let chat = response.chat().expect("секция есть");
		assert!(chat.next().is_none(), "пустой continuations → конец стрима");
	}

	#[test]
	fn missing_continuation_contents_means_invalid_token() {
		let raw = r#"{"responseContext":{"serviceTrackingParams":[]}}"#;
		let response: LiveChatResponse = serde_json::from_str(raw).expect("фикстура");
		assert!(
			response.chat().is_none(),
			"нет continuationContents → re-bootstrap (Task 22)"
		);
	}
}
