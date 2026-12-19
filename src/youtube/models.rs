//! Модели innertube: ytcfg, ответы live_chat, цель подключения.
//!
//! Серде-модели с `#[serde(default)]` по всей доске: YouTube постоянно
//! расширяет ответы, поэтому незнакомые поля отбрасываются, отсутствующие
//! — дефолты (паттерн `emotes/seventv.rs`). Наружу модуль отдаёт только
//! эти типы — JSON-контракты innertube не протекают (`ARCHITECTURE.md`).
//!
//! Логирование (требования Task 1): `[youtube.models]` DEBUG отбраковка
//! неполных записей; WARN неизвестная форма renderer'а.

use serde::Deserialize;
use thiserror::Error;

/// Ошибки модуля YouTube (bootstrap + транспорт).
#[derive(Debug, Error)]
pub enum YoutubeError {
	#[error("стрим не активен: live_chat не найден")]
	LiveChatNotFound,
	#[error("ytInitialData не найден в HTML")]
	NoInitialData,
	#[error("ytcfg не найден в HTML")]
	NoYtcfg,
	#[error("в ytcfg отсутствует {0}")]
	MissingYtcfgField(&'static str),
	#[error("некорректный ввод: {0}")]
	BadInput(String),
	#[error("страница {size} байт превышает лимит {MAX_HTML_BYTES}")]
	TooLarge {
		size: usize,
	},
	#[error("ошибка сети: {0}")]
	Network(String),
	#[error("не удалось разобрать JSON из HTML: {0}")]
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

/// Нормализация ввода пользователя (таблица комбинаций плана):
/// - URL с `watch?v=` → ID видео (до `&`);
/// - короткая ссылка `youtu.be/<id>` → ID видео;
/// - остальное: ведущий `@` снимается; строка из 11 валидных символов —
///   ID видео, иначе — хэндл канала (YouTube редиректит `/live`).
pub fn normalize_input(raw: &str) -> YoutubeTarget {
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
			return YoutubeTarget::VideoId(id);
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
			return YoutubeTarget::VideoId(id);
		}
	}

	// Хэндл: ведущий @ опционален.
	let handle = trimmed.trim_start_matches('@');
	if is_video_id(handle) {
		YoutubeTarget::VideoId(handle.to_owned())
	} else {
		YoutubeTarget::Handle(handle.to_owned())
	}
}

/// `ytcfg`: конфигурация innertube из `ytcfg.set({...})` watch-страницы.
/// Значение API-ключа никогда не логируется (требования Task 21).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct Ytcfg {
	#[serde(rename = "INNERTUBE_API_KEY", default)]
	pub api_key: String,
	/// `INNERTUBE_CONTEXT` целиком (client/clientVersion/…): уходит в тело
	/// polling-запроса как есть — у innertube контракт контекста широк.
	#[serde(rename = "INNERTUBE_CONTEXT", default)]
	pub context: serde_json::Value,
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
	#[serde(default)]
	pub actions: Vec<LiveChatAction>,
	#[serde(default)]
	pub continuations: Vec<ContinuationEntry>,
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
	#[serde(rename = "liveChatPaidMessageRenderer", default)]
	pub paid_message: Option<PaidMessageRenderer>,
	#[serde(rename = "liveChatPaidStickerRenderer", default)]
	pub paid_sticker: Option<PaidStickerRenderer>,
	#[serde(rename = "liveChatMembershipItemRenderer", default)]
	pub membership: Option<MembershipRenderer>,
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
		if let Some(first) = self.shortcuts.first() {
			if !first.is_empty() {
				return format!(":{first}:");
			}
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
	#[serde(default)]
	pub id: String,
	#[serde(default)]
	pub message: Runs,
	#[serde(rename = "authorName", default)]
	pub author_name: Option<SimpleText>,
	/// Twitch-аналог channel id не нужен, но id автора пригодится досье.
	#[serde(rename = "authorExternalChannelId", default)]
	pub author_external_channel_id: String,
}

/// Автор для доменной модели: simpleText или пусто (render подставит логин).
impl TextMessageRenderer {
	pub fn author_display(&self) -> String {
		self.author_name
			.as_ref()
			.map(|name| name.simple_text.clone())
			.unwrap_or_default()
	}
}

/// Автор суперчата — тот же паттерн simpleText.
impl PaidMessageRenderer {
	pub fn author_display(&self) -> String {
		self.author_name
			.as_ref()
			.map(|name| name.simple_text.clone())
			.unwrap_or_default()
	}
}

/// Автор суперстикера — тот же паттерн simpleText.
impl PaidStickerRenderer {
	pub fn author_display(&self) -> String {
		self.author_name
			.as_ref()
			.map(|name| name.simple_text.clone())
			.unwrap_or_default()
	}
}

/// Суперчат (`liveChatPaidMessageRenderer`).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct PaidMessageRenderer {
	#[serde(default)]
	pub id: String,
	#[serde(default)]
	pub message: Option<Runs>,
	#[serde(rename = "authorName", default)]
	pub author_name: Option<SimpleText>,
	/// Сумма покупки строкой («5,00 ₽») — попадает в системный текст.
	#[serde(rename = "purchaseAmountText", default)]
	pub purchase_amount: Option<SimpleText>,
}

/// Суперстикер (`liveChatPaidStickerRenderer`).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct PaidStickerRenderer {
	#[serde(default)]
	pub id: String,
	#[serde(rename = "authorName", default)]
	pub author_name: Option<SimpleText>,
	#[serde(rename = "purchaseAmountText", default)]
	pub purchase_amount: Option<SimpleText>,
}

/// Мембершип (`liveChatMembershipItemRenderer`): текст события в
/// `headerSubtext` (форма simpleText или runs — берём обе).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct MembershipRenderer {
	#[serde(default)]
	pub id: String,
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
	}

	#[test]
	fn superchat_parses_amount() {
		let action: LiveChatAction = serde_json::from_str(CHAT_SUPERCHAT).expect("фикстура");
		let item = action.add_chat_item.expect("addChatItemAction").item.expect("item");
		let paid = item.paid_message.expect("liveChatPaidMessageRenderer");

		assert_eq!(paid.author_display(), "Щедрый");
		let message = paid.message.as_ref().expect("message");
		assert_eq!(message.plain_text(), "за отличный стрим!");
		assert_eq!(paid.purchase_amount.map(|a| a.simple_text), Some("500,00 ₽".to_owned()));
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
		let chat = response.chat().expect("continuationContents → liveChatContinuation есть");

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
		assert!(response.chat().is_none(), "нет continuationContents → re-bootstrap (Task 22)");
	}
}
