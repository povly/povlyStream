//! `VkChatTransport` — адаптер порта `ChatTransport` на Centrifugo-WS
//! VK Видео Live (сверено живыми пробами 2026-12-19; протокол —
//! `docs/research/vk-live-chat-api.md`).
//!
//! Подключение: `GET /v1/blog/<channel>` → `publicWebSocketChannel` →
//! `GET /v1/ws/connect` (анонимный токен) → `wss://pubsub.live.vkvideo.ru/...`
//! → `connect{token}` → `subscribe "public-chat:<id>"` (без токена).
//! События: `push.pub.data.type == "message"` → `ChatEvent::Message`;
//! служебные типы — DEBUG; неизвестные — WARN «смена контракта».
//!
//! Ping/pong Centrifugo — пустые кадры `{}` в обе стороны.
//!
//! Реконнект с backoff — на стороне хаба: обрыв WS → `next_event →
//! None` → хаб пересоздаёт транспорт (контракт порта).
//!
//! Логирование (требования Task 25): `[vk.connect]` INFO статус; DEBUG
//! события (тип); ERROR обрывы; WARN смена контракта.

use std::collections::VecDeque;
use std::time::Duration;

use async_trait::async_trait;
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio_tungstenite::{
	connect_async,
	tungstenite::{Message as WsMessage, client::IntoClientRequest, http::HeaderValue},
};

use crate::chat::models::{
	Author, Badge, BadgeKind, ChatEvent, ChatMessage, NativeEmote, Platform,
};
use crate::chat::transport::{ChatTransport, TransportError};

/// REST-база публичного API VK Видео Live.
const API_BASE: &str = "https://api.live.vkvideo.ru/v1";
/// WS-эндпоинт чата (Centrifugo, протокол v2).
const WS_URL: &str = "wss://pubsub.live.vkvideo.ru/connection/websocket?cf_protocol_version=v2";
/// VK сверяет Origin с доменом веб-клиента.
const ORIGIN: &str = "https://live.vkvideo.ru";
/// Браузерный UA — без него REST отвечает 403 на части хостов (эмпирика Kick).
const BROWSER_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Половинка WS для отправки (connect/subscribe/pong) после `split()`.
type WsSink = futures::stream::SplitSink<
	tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
	WsMessage,
>;

/// Половинка WS для чтения.
type WsStream = futures::stream::SplitStream<
	tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
>;

/// Watchdog неактивности (Task 3): Centrifugo пингует пустыми кадрами
/// регулярно; тишина 90 c подряд — соединение считается мёртвым
/// (NAT timeout, тихий обрыв): обрываем связь, хаб переподключит
/// с backoff.
const INACTIVITY_TIMEOUT: Duration = Duration::from_secs(90);

/// Исход чтения кадра с watchdog (Task 3).
enum FrameOrTimeout {
	Frame(Result<WsMessage, tokio_tungstenite::tungstenite::Error>),
	/// Поток закрыт сервером.
	Closed,
	/// Тишина дольше порога — соединение мёртвое.
	Timeout,
}

/// Чтение следующего кадра WS с watchdog неактивности (Task 3):
/// тишина дольше timeout — не блокируемся навсегда.
async fn next_frame_with_watchdog<S>(stream: &mut S, timeout: Duration) -> FrameOrTimeout
where
	S: futures::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
	match tokio::time::timeout(timeout, stream.next()).await {
		Ok(Some(frame)) => FrameOrTimeout::Frame(frame),
		Ok(None) => FrameOrTimeout::Closed,
		Err(_elapsed) => {
			tracing::warn!(
				"[vk.transport] нет кадров {timeout:?} — watchdog неактивности, обрываем связь"
			);
			FrameOrTimeout::Timeout
		}
	}
}

/// Подключённое состояние.
struct Connected {
	/// Slug канала (= channel_id сообщений, как ввёл пользователь).
	slug: String,
	sink: WsSink,
	stream: WsStream,
}

/// Лимит памяти дедупликации: последних N id сообщений.
const SEEN_IDS_CAP: usize = 512;

/// Транспорт VK Видео Live (Centrifugo v2, анонимно).
pub struct VkChatTransport {
	http: Option<reqwest::Client>,
	/// Ошибка сборки клиента (Task 12): connect() сразу даёт Err.
	init_error: Option<TransportError>,
	connected: Option<Connected>,
	/// Недавно виденные id сообщений: платформа шлёт одну реплику в
	/// двух форматах (v1 `message` + v8 `message_v8`) — вторую отбрасываем
	/// (репорт 2026-12-19: дубликаты в UI).
	seen_ids: VecDeque<String>,
}

impl VkChatTransport {
	/// Клиент с браузерным UA и таймаутом на REST-запросы. Инфаллибельный
	/// (Task 12): при неудаче сборки клиент транспорт уходит в состояние
	/// ошибки вместо паники в tokio-задаче связи.
	pub fn new() -> Self {
		match reqwest::Client::builder()
			.user_agent(BROWSER_UA)
			.timeout(Duration::from_secs(15))
			.build()
		{
			Ok(http) => {
				tracing::debug!("[vk.transport] транспорт создан");
				Self {
					http: Some(http),
					init_error: None,
					connected: None,
					seen_ids: VecDeque::new(),
				}
			}
			Err(err) => {
				tracing::error!(
					"[vk.transport] клиент не собран — транспорт в состоянии ошибки: {err}"
				);
				Self {
					http: None,
					init_error: Some(TransportError::Connection(format!("client: {err}"))),
					connected: None,
					seen_ids: VecDeque::new(),
				}
			}
		}
	}

	/// Клиент снаружи (переиспользование общего из Composition Root).
	/// Контракт Task 25 (по образцу youtube/kick); фабрика использует `new()`.
	#[allow(dead_code)]
	pub fn with_client(http: reqwest::Client) -> Self {
		tracing::debug!("[vk.transport] транспорт создан (общий HTTP-клиент)");
		Self {
			http: Some(http),
			init_error: None,
			connected: None,
			seen_ids: VecDeque::new(),
		}
	}

	/// Дедупликация v1+v8: true — id виден впервые; false — дубликат.
	fn seen_new(&mut self, id: &str) -> bool {
		if self.seen_ids.iter().any(|seen| seen == id) {
			return false;
		}
		self.seen_ids.push_back(id.to_owned());
		while self.seen_ids.len() > SEEN_IDS_CAP {
			self.seen_ids.pop_front();
		}
		true
	}

	/// Нормализация ввода: `povly` | `https://live.vkplay.ru/povly/` |
	/// `https://live.vkvideo.ru/povly` | `https://vkplay.live/povly` → `povly`.
	fn normalize_input(raw: &str) -> String {
		let trimmed = raw.trim();
		let after_host = match trimmed.find("://") {
			Some(scheme_end) => trimmed[scheme_end + 3..]
				.split_once('/')
				.map(|(_, path)| path),
			None => None,
		};
		let slug = after_host.unwrap_or(trimmed);
		slug.split('/').next().unwrap_or(slug).trim().to_owned()
	}

	/// `publicWebSocketChannel` из блога канала — хвост после `:`.
	async fn blog_ws_channel(&self, slug: &str) -> Result<String, TransportError> {
		let http = self
			.http
			.as_ref()
			.expect("http-клиент есть при отсутствии init_error");
		let url = format!("{API_BASE}/blog/{slug}");
		let response = http
			.get(&url)
			.header("Origin", ORIGIN)
			.header("Referer", format!("{ORIGIN}/{slug}/"))
			.send()
			.await
			.map_err(|err| {
				tracing::error!(%err, "[vk.connect] блог канала не получен");
				TransportError::Connection(format!("blog: {err}"))
			})?;
		let status = response.status();
		if !status.is_success() {
			tracing::error!(status = %status, "[vk.connect] блог канала: HTTP-ошибка (нет канала?)");
			return Err(TransportError::Connection(format!("blog: HTTP {status}")));
		}
		let value: serde_json::Value = response.json().await.map_err(|err| {
			tracing::error!(%err, "[vk.connect] блог канала: не JSON");
			TransportError::Connection(format!("blog: {err}"))
		})?;
		let raw = value
			.get("publicWebSocketChannel")
			.and_then(|v| v.as_str())
			.ok_or_else(|| {
				tracing::warn!(
					"[vk.connect] publicWebSocketChannel отсутствует — смена контракта?"
				);
				TransportError::Connection("blog: нет publicWebSocketChannel".to_owned())
			})?;
		let id = raw.split(':').next_back().unwrap_or_default().to_owned();
		if id.is_empty() {
			return Err(TransportError::Connection(
				"blog: пустой publicWebSocketChannel".to_owned(),
			));
		}
		Ok(id)
	}

	/// Анонимный токен connect-кадра из `/ws/connect`.
	async fn ws_connect_token(&self) -> Result<String, TransportError> {
		let http = self
			.http
			.as_ref()
			.expect("http-клиент есть при отсутствии init_error");
		let url = format!("{API_BASE}/ws/connect");
		let response = http
			.get(&url)
			.header("Origin", ORIGIN)
			.send()
			.await
			.map_err(|err| {
				tracing::error!(%err, "[vk.connect] ws-токен не получен");
				TransportError::Connection(format!("ws/connect: {err}"))
			})?;
		let status = response.status();
		if !status.is_success() {
			tracing::error!(status = %status, "[vk.connect] ws-токен: HTTP-ошибка");
			return Err(TransportError::Connection(format!(
				"ws/connect: HTTP {status}"
			)));
		}
		let value: serde_json::Value = response.json().await.map_err(|err| {
			tracing::error!(%err, "[vk.connect] ws-токен: не JSON");
			TransportError::Connection(format!("ws/connect: {err}"))
		})?;
		let token = value
			.get("token")
			.and_then(|v| v.as_str())
			.unwrap_or_default()
			.to_owned();
		if token.is_empty() {
			tracing::warn!("[vk.connect] пустой ws-токен — смена контракта?");
		}
		Ok(token)
	}

	/// Открыть WS с Origin-заголовком и выполнить handshake Centrifugo:
	/// connect (id 1) → subscribe `public-chat:<id>` (id 2).
	async fn open_and_subscribe(
		token: String,
		ws_channel: &str,
	) -> Result<(WsSink, WsStream), TransportError> {
		// Ключевой момент: Request::builder() вручную даёт запрос БЕЗ
		// Sec-WebSocket-Key (tungstenite генерирует его только при
		// конвертации из URI) → «Missing, duplicated or incorrect header
		// sec-websocket-key». Собираем через IntoClientRequest.
		let mut request = WS_URL
			.into_client_request()
			.map_err(|err| TransportError::Connection(format!("ws request: {err}")))?;
		request
			.headers_mut()
			.insert("Origin", HeaderValue::from_static(ORIGIN));
		request
			.headers_mut()
			.insert("User-Agent", HeaderValue::from_static(BROWSER_UA));
		let (ws, _) = connect_async(request).await.map_err(|err| {
			tracing::error!("[vk.connect] WS не открылся: {err}");
			TransportError::Connection(format!("ws: {err}"))
		})?;
		let (mut sink, mut stream) = ws.split();

		let connect_frame = serde_json::json!({
			"connect": {"token": token, "name": "js"},
			"id": 1,
		});
		sink.send(WsMessage::text(connect_frame.to_string()))
			.await
			.map_err(|err| {
				tracing::error!("[vk.connect] connect-кадр не отправился: {err}");
				TransportError::Connection(format!("ws connect: {err}"))
			})?;

		// Ждём ответ connect (id 1), попутно отвечая на ping {} → {}.
		wait_method_reply(&mut sink, &mut stream, 1).await?;

		let subscribe = serde_json::json!({
			"subscribe": {"channel": format!("public-chat:{ws_channel}")},
			"id": 2,
		});
		sink.send(WsMessage::text(subscribe.to_string()))
			.await
			.map_err(|err| {
				tracing::error!("[vk.connect] subscribe не отправился: {err}");
				TransportError::Connection(format!("ws subscribe: {err}"))
			})?;
		wait_method_reply(&mut sink, &mut stream, 2).await?;

		// Task 14: публичный фид статуса стрима (stream_online_status:
		// isOnline, viewers) — источник live-статуса вкладки.
		let subscribe_info = serde_json::json!({
			"subscribe": {"channel": format!("channel-info:{ws_channel}")},
			"id": 3,
		});
		sink.send(WsMessage::text(subscribe_info.to_string()))
			.await
			.map_err(|err| {
				tracing::error!("[vk.connect] subscribe channel-info не отправился: {err}");
				TransportError::Connection(format!("ws subscribe: {err}"))
			})?;
		if let Err(err) = wait_method_reply(&mut sink, &mut stream, 3).await {
			// channel-info публичен, но его отсутствие не должно валить чат.
			tracing::warn!("[vk.connect] подписка channel-info не подтверждена (чат живёт): {err}");
		}

		tracing::info!(ws_channel = %ws_channel, "[vk.connect] подписки public-chat + channel-info отправлены");
		Ok((sink, stream))
	}
}

/// Читает кадры до ответа метода с данным `id`; `{}` — pong.
/// Ответ с `error` — смена контракта/отказ: Connection-ошибка.
async fn wait_method_reply(
	sink: &mut WsSink,
	stream: &mut WsStream,
	id: u64,
) -> Result<(), TransportError> {
	loop {
		let Some(frame) = stream.next().await else {
			tracing::error!("[vk.connect] поток WS закрыт до ответа метода {id}");
			return Err(TransportError::Connection(format!(
				"ws: поток закрыт до ответа {id}"
			)));
		};
		let WsMessage::Text(text) = frame.map_err(|err| {
			tracing::error!("[vk.connect] обрыв WS при ожидании ответа {id}: {err}");
			TransportError::Connection(format!("ws: {err}"))
		})?
		else {
			continue;
		};
		if text.trim() == "{}" {
			// Centrifugo ping — отвечаем пустым кадром.
			let _ = sink.send(WsMessage::text("{}".to_owned())).await;
			continue;
		}
		let value: serde_json::Value = serde_json::from_str(&text)
			.map_err(|err| TransportError::Connection(format!("ws json: {err}")))?;
		if value.get("id").and_then(|v| v.as_u64()) == Some(id) {
			if value.get("error").is_some() {
				tracing::warn!(
					id,
					reply = %text,
					"[vk.connect] метод отклонён сервером — смена контракта?"
				);
				return Err(TransportError::Connection(format!(
					"ws: метод {id} отклонён"
				)));
			}
			return Ok(());
		}
		tracing::debug!(frame = %text, "[vk.connect] кадр до нужного ответа — пропущен");
	}
}

/// Блоки сообщения VK.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum VkBlock {
	Text {
		#[serde(default)]
		content: String,
	},
	Smile {
		#[serde(default)]
		name: String,
		/// Прямой URL картинки (Task VK-смайлы 2026-12-19): рендерим как
		/// нативный смайл через общий ImageCache-пайплайн.
		#[serde(rename = "smallUrl", default)]
		small_url: Option<String>,
	},
	Mention {
		#[serde(default)]
		nick: Option<String>,
		#[serde(default)]
		display_name: Option<String>,
		#[serde(default)]
		name: Option<String>,
	},
	Link {
		#[serde(default)]
		content: String,
		#[serde(default)]
		url: String,
	},
	#[serde(other)]
	Other,
}

/// `data` события `message`.
#[derive(Debug, Deserialize, Default)]
struct VkMessageData {
	/// ID сообщения (дедуп v1+v8, репорт 2026-12-19): парсится, дедуп
	/// идёт по текстовому ключу v8/v1 — поле контракта.
	#[allow(dead_code)]
	#[serde(default)]
	id: Option<u64>,
	#[serde(default)]
	author: VkUser,
	#[serde(default)]
	data: Vec<VkBlock>,
	#[serde(rename = "isPrivate", default)]
	is_private: bool,
}

/// Бейдж автора VK: форма `{"type": "moderator"}` — lenient (поля
/// могут отсутствовать; наблюдение Task 23).
#[derive(Debug, Deserialize, Default)]
struct VkBadge {
	#[serde(default, rename = "type")]
	kind: String,
}

/// Роли автора VK (запрос 2026-12-21): бейджи события (`badges[].type`)
/// плюс роли (`roles[]`) маппятся в доменные `BadgeKind`; дубликаты
/// между источниками убираются с сохранением порядка, пустые строки
/// отбраковываются. Незнакомые роли — `Other` (иконка с сырым именем).
fn vk_badges(badges: &[VkBadge], roles: &[String]) -> Vec<Badge> {
	let mut kinds: Vec<&str> = Vec::new();
	for name in badges
		.iter()
		.map(|badge| badge.kind.as_str())
		.chain(roles.iter().map(String::as_str))
	{
		if !name.is_empty() && !kinds.contains(&name) {
			kinds.push(name);
		}
	}
	kinds
		.into_iter()
		.map(|name| {
			Badge::of_kind(match name {
				"owner" => BadgeKind::Broadcaster,
				"moderator" => BadgeKind::Moderator,
				"subscriber" => BadgeKind::Subscriber,
				"vip" => BadgeKind::Vip,
				other => BadgeKind::Other(other.to_owned()),
			})
		})
		.collect()
}

/// Автор сообщения VK.
#[derive(Debug, Deserialize, Default)]
struct VkUser {
	#[serde(default)]
	id: u64,
	#[serde(default, rename = "displayName")]
	display_name: String,
	#[serde(default)]
	nick: String,
	#[serde(default)]
	name: String,
	#[serde(default)]
	badges: Vec<VkBadge>,
	#[serde(default)]
	roles: Vec<String>,
}

impl VkUser {
	fn author(&self) -> Author {
		Author {
			id: self.id.to_string(),
			login: if self.nick.is_empty() {
				self.name.clone()
			} else {
				self.nick.clone()
			},
			display: if self.display_name.is_empty() {
				self.nick.clone()
			} else {
				self.display_name.clone()
			},
			badges: vk_badges(&self.badges, &self.roles),
			color: None,
		}
	}
}

/// Контент блока VK приходит строкой двух форм: плоский текст (старые
/// события) и JSON-массив-строка `["текст","unstyled",[]]` (наблюдение
/// 2026-12-19). Разворачиваем массив в текст; кривая строка — как есть.
fn decode_content(content: &str) -> String {
	let trimmed = content.trim();
	if trimmed.starts_with('[')
		&& let Ok(serde_json::Value::Array(parts)) =
			serde_json::from_str::<serde_json::Value>(trimmed)
		&& let Some(serde_json::Value::String(text)) = parts.first()
	{
		return text.clone();
	}
	content.to_owned()
}

/// Рендер блоков в плоский текст: smile → `:name:` + NativeEmote с
/// прямым URL (Task VK-смайлы 2026-12-19) — картинка через общий
/// ImageCache-пайплайн; mention → `@ник`. Позиции — в символах.
fn render_blocks(blocks: &[VkBlock]) -> (String, Vec<NativeEmote>) {
	let mut text = String::new();
	let mut emotes = Vec::new();
	for block in blocks {
		match block {
			VkBlock::Text { content } => text.push_str(&decode_content(content)),
			VkBlock::Smile { name, small_url } => {
				let start = text.chars().count();
				text.push(':');
				text.push_str(name);
				text.push(':');
				let end = text.chars().count();
				if let Some(url) = small_url
					&& let Ok(annotation) = NativeEmote::new(name.clone(), start, end)
				{
					emotes.push(annotation.with_url(url.clone()));
				}
			}
			VkBlock::Mention {
				nick,
				display_name,
				name,
			} => {
				text.push('@');
				let who = nick
					.as_deref()
					.or(display_name.as_deref())
					.or(name.as_deref())
					.unwrap_or_default();
				text.push_str(who);
			}
			VkBlock::Link { content, url } => {
				if content.is_empty() {
					text.push_str(url);
				} else {
					text.push_str(&decode_content(content));
				}
			}
			VkBlock::Other => {
				tracing::debug!("[vk.transport] неизвестный блок сообщения — пропущен");
			}
		}
	}
	(text, emotes)
}

/// Разбор кадра события `message` → `ChatEvent::Message`.
fn map_message(data: &VkMessageData, slug: &str) -> Result<ChatEvent, String> {
	if data.is_private {
		return Err("приватное сообщение — пропущено".to_owned());
	}
	let (text, emotes) = render_blocks(&data.data);
	let mut message = ChatMessage::new(Platform::VkLive, slug, data.author.author(), &text)
		.map_err(|err| format!("модель отбраковала сообщение: {err}"))?;
	if !emotes.is_empty() {
		message = message.with_native_emotes(emotes);
	}
	Ok(ChatEvent::Message(message))
}

/// Событие `message_v8` (новый формат, наблюдение 2026-12-19):
/// payload лежит под полем `data`.
#[derive(Debug, Deserialize, Default)]
struct VkMessageV8Data {
	#[serde(default)]
	data: Option<VkChatMessageSendEnvelope>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct VkChatMessageSendEnvelope {
	#[serde(default)]
	chat_message_send: Option<VkChatMessageSendBody>,
}

#[derive(Debug, Deserialize, Default)]
struct VkChatMessageSendBody {
	#[serde(default)]
	message: Option<VkMessageV8>,
}

#[derive(Debug, Deserialize, Default)]
struct VkMessageV8 {
	/// ID сообщения (дедуп v1+v8): парсится, дедуп идёт по связке форм.
	#[allow(dead_code)]
	#[serde(default)]
	id: Option<String>,
	#[serde(default)]
	author: Option<VkMessageV8Author>,
	#[serde(default, rename = "textData")]
	text_data: Vec<VkBlockV8>,
}

#[derive(Debug, Deserialize, Default)]
struct VkMessageV8Author {
	#[serde(default)]
	id: Option<u64>,
	#[serde(default)]
	nick: Option<String>,
	#[serde(default)]
	display_name: Option<String>,
	/// Цвет ника (RGB-число, наблюдение Task 23: `16744448` = 0xFF8000).
	#[serde(default, rename = "nickColor")]
	nick_color: Option<u64>,
	#[serde(default)]
	badges: Vec<VkBadge>,
	#[serde(default)]
	roles: Vec<String>,
}

/// Блок `message_v8`: тип блока — имя ключа-обёртки (`text`, `smile`,
/// `link`...), payload внутри. Поля смайла — lenient (форма контракта
/// не зафиксирована фикстурой).
#[derive(Debug, Deserialize, Default)]
struct VkBlockV8 {
	#[serde(default)]
	text: Option<VkBlockV8Text>,
	#[serde(default)]
	smile: Option<VkBlockV8Smile>,
}

/// Смайл в v8-блоке: имя + URL картинки (варианты полей — lenient).
#[derive(Debug, Deserialize, Default)]
struct VkBlockV8Smile {
	#[serde(default)]
	name: Option<String>,
	#[serde(default, rename = "smallUrl")]
	small_url: Option<String>,
	#[serde(default)]
	url: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct VkBlockV8Text {
	#[serde(default)]
	content: String,
}

impl VkMessageV8Author {
	fn author(&self) -> Author {
		let display = self
			.display_name
			.clone()
			.or_else(|| self.nick.clone())
			.unwrap_or_default();
		let login = self.nick.clone().unwrap_or_else(|| display.clone());
		Author {
			id: self.id.map(|v| v.to_string()).unwrap_or_default(),
			login,
			display,
			badges: vk_badges(&self.badges, &self.roles),
			// Цвет ника VK (запрос 2026-12-21): RGB-число → "#RRGGBB";
			// рендер подгоняет контраст под тему.
			color: self.nick_color.map(|color| format!("#{color:06X}")),
		}
	}
}

/// Разбор кадра события `message_v8` → `ChatEvent::Message`.
fn map_message_v8(data: &VkMessageV8Data, slug: &str) -> Result<ChatEvent, String> {
	let message = data
		.data
		.as_ref()
		.and_then(|envelope| envelope.chat_message_send.as_ref())
		.and_then(|body| body.message.as_ref())
		.ok_or_else(|| "message_v8 без chatMessageSend.message".to_owned())?;
	let mut text = String::new();
	let mut emotes = Vec::new();
	for block in &message.text_data {
		if let Some(payload) = &block.text {
			text.push_str(&decode_content(&payload.content));
		} else if let Some(smile) = &block.smile {
			// Task VK-смайлы: форма полей lenient — name + smallUrl/url.
			let name = smile.name.clone().unwrap_or_default();
			let start = text.chars().count();
			text.push(':');
			text.push_str(&name);
			text.push(':');
			let end = text.chars().count();
			if let Some(url) = smile.small_url.as_ref().or(smile.url.as_ref())
				&& !name.is_empty()
				&& let Ok(annotation) = NativeEmote::new(name.clone(), start, end)
			{
				emotes.push(annotation.with_url(url.clone()));
			}
		} else {
			tracing::debug!("[vk.transport] message_v8: блок пропущен");
		}
	}
	let author = message
		.author
		.as_ref()
		.map(|a| a.author())
		.unwrap_or_else(|| Author {
			id: String::new(),
			login: "vk".to_owned(),
			display: String::new(),
			badges: Vec::new(),
			color: None,
		});
	let mut chat_message = ChatMessage::new(Platform::VkLive, slug, author, &text)
		.map_err(|err| format!("модель отбраковала v8-сообщение: {err}"))?;
	if !emotes.is_empty() {
		chat_message = chat_message.with_native_emotes(emotes);
	}
	Ok(ChatEvent::Message(chat_message))
}
/// Статус стрима (`stream_online_status`, Task 14): live + зрители.
/// Payload прямо в event или в вложенном data (контракт VK расширяется)
/// — читаем lenient из обоих мест. `None` — нет `isOnline` (смена
/// контракта, WARN).
fn map_stream_status(event: &serde_json::Value, slug: &str) -> Option<ChatEvent> {
	let payload = event.get("data").unwrap_or(event);
	let Some(live) = payload.get("isOnline").and_then(|v| v.as_bool()) else {
		tracing::warn!("[vk.transport] stream_online_status без isOnline — смена контракта?");
		return None;
	};
	let viewers = payload.get("viewers").and_then(|v| v.as_u64());
	tracing::info!(
		slug = %slug,
		live,
		viewers = ?viewers,
		"[vk.transport] статус стрима"
	);
	Some(ChatEvent::PlatformStatus {
		platform: Platform::VkLive,
		channel: slug.to_owned(),
		live,
		viewers,
	})
}

#[async_trait]
impl ChatTransport for VkChatTransport {
	async fn connect(&mut self, channel: &str) -> Result<(), TransportError> {
		// Task 12: ошибка сборки клиента — Err, не паника.
		if let Some(err) = &self.init_error {
			return Err(TransportError::Connection(err.to_string()));
		}
		if self.connected.is_some() {
			return Err(TransportError::AlreadyConnected(channel.to_owned()));
		}
		tracing::info!(channel = %channel, "[vk.connect] запрос подключения");

		let slug = Self::normalize_input(channel);
		if slug.is_empty() {
			return Err(TransportError::Connection(
				"пустой канал после нормализации".to_owned(),
			));
		}
		let ws_channel = self.blog_ws_channel(&slug).await?;
		let token = self.ws_connect_token().await?;
		let (sink, stream) = Self::open_and_subscribe(token, &ws_channel).await?;

		self.connected = Some(Connected {
			slug: slug.clone(),
			sink,
			stream,
		});
		tracing::info!(slug = %slug, "[vk.connect] подключено (чтение анонимно)");
		Ok(())
	}

	async fn disconnect(&mut self) -> Result<(), TransportError> {
		if let Some(mut state) = self.connected.take() {
			tracing::info!(slug = %state.slug, "[vk.connect] отключение");
			// Task 11: явный WS Close — штатный обрыв вместо RST.
			let _ = state.sink.send(WsMessage::Close(None)).await;
		}
		Ok(())
	}

	async fn send(&mut self, text: &str) -> Result<(), TransportError> {
		tracing::debug!(len = text.len(), "[vk.transport] send вызван");
		// Future: отправка требует пользовательский токен VK — вне MVP.
		tracing::error!("[vk.transport] отправка не поддерживается до фазы авторизации");
		Err(TransportError::Unsupported)
	}

	async fn next_event(&mut self) -> Option<ChatEvent> {
		loop {
			let state = self.connected.as_mut()?;
			// Локальная копия slug: seen_new (&mut self) в arm'ах дедупа не
			// должен пересекаться с заимствованием state.
			let slug = state.slug.clone();

			// Task 3: watchdog неактивности — тишина дольше порога считается
			// мёртвым соединением; обрыв вернёт None → хаб переподключит с backoff.
			let message =
				match next_frame_with_watchdog(&mut state.stream, INACTIVITY_TIMEOUT).await {
					FrameOrTimeout::Frame(Ok(message)) => message,
					FrameOrTimeout::Frame(Err(err)) => {
						tracing::error!("[vk.transport] обрыв WS: {err}");
						self.connected = None;
						return None;
					}
					FrameOrTimeout::Closed => {
						tracing::warn!("[vk.transport] поток WS закрыт");
						self.connected = None;
						return None;
					}
					FrameOrTimeout::Timeout => {
						self.connected = None;
						return None;
					}
				};
			let WsMessage::Text(text) = message else {
				continue;
			};
			if text.trim() == "{}" {
				// Ping Centrifugo — отвечаем пустым кадром.
				if let Err(err) = state.sink.send(WsMessage::text("{}".to_owned())).await {
					tracing::error!("[vk.transport] pong не отправился: {err}");
					self.connected = None;
					return None;
				}
				continue;
			}
			let value: serde_json::Value = match serde_json::from_str(&text) {
				Ok(value) => value,
				Err(err) => {
					tracing::debug!(%err, "[vk.transport] кадр не JSON — пропущен");
					continue;
				}
			};

			// Ответ метода (id) после handshake — служебное.
			if value.get("id").is_some() {
				if value.get("error").is_some() {
					tracing::warn!(frame = %text, "[vk.transport] ошибка метода — смена контракта?");
				} else {
					tracing::debug!("[vk.transport] ответ метода — пропущен");
				}
				continue;
			}

			// Кадр события: push.pub.data.
			let Some(event) = value.pointer("/push/pub/data") else {
				tracing::debug!(frame = %text, "[vk.transport] кадр без push.pub.data — пропущен");
				continue;
			};
			let Some(event_type) = event.get("type").and_then(|v| v.as_str()) else {
				tracing::debug!(frame = %text, "[vk.transport] событие без type — пропущено");
				continue;
			};
			match event_type {
				// payload завёрнут в поле data: {type, data:{author, data:[blocks], isPrivate}}
				// (наблюдение 2026-12-19, живой лог) — распаковываем.
				"message" => {
					let payload = event.get("data").cloned().unwrap_or_default();
					// Дедуп v1+v8 (репорт 2026-12-19): одна реплика приходит
					// дважды в разных форматах — вторую копию отбрасываем.
					let id = payload
						.get("id")
						.map(|v| match v {
							serde_json::Value::Number(n) => n.to_string(),
							serde_json::Value::String(s) => s.clone(),
							_ => String::new(),
						})
						.unwrap_or_default();
					if !id.is_empty() && !self.seen_new(&id) {
						tracing::debug!(id = %id, "[vk.transport] дубликат v1 — пропущен");
					} else {
						match serde_json::from_value::<VkMessageData>(payload) {
							Ok(data) => match map_message(&data, &slug) {
								Ok(chat_event) => {
									tracing::debug!("[vk.transport] сообщение чата");
									return Some(chat_event);
								}
								Err(reason) => {
									tracing::debug!(%reason, "[vk.transport] сообщение отбраковано")
								}
							},
							Err(err) => {
								tracing::warn!(
									%err,
									"[vk.transport] v1-сообщение не разобрано — смена контракта?"
								)
							}
						}
					}
				}
				"message_v8" => {
					// Дедуп v1+v8: id из chatMessageSend.message.id.
					let id = event
						.pointer("/data/chatMessageSend/message/id")
						.map(|v| match v {
							serde_json::Value::Number(n) => n.to_string(),
							serde_json::Value::String(s) => s.clone(),
							_ => String::new(),
						})
						.unwrap_or_default();
					if !id.is_empty() && !self.seen_new(&id) {
						tracing::debug!(id = %id, "[vk.transport] дубликат v8 — пропущен");
					} else {
						match serde_json::from_value::<VkMessageV8Data>(event.clone()) {
							Ok(data) => match map_message_v8(&data, &slug) {
								Ok(chat_event) => {
									tracing::debug!("[vk.transport] сообщение чата (v8)");
									return Some(chat_event);
								}
								Err(reason) => {
									tracing::debug!(%reason, "[vk.transport] v8-сообщение отбраковано")
								}
							},
							Err(err) => {
								tracing::warn!(
									%err,
									"[vk.transport] v8-сообщение не разобрано — смена контракта?"
								)
							}
						}
					}
				}
				// Task 14: статус стрима из фида channel-info — live + зрители.
				"stream_online_status" => {
					if let Some(chat_event) = map_stream_status(event, &slug) {
						return Some(chat_event);
					}
				}
				"stream_start"
				| "stream_end"
				| "cp_reward_demand"
				| "stream_like_counter"
				| "stream_slot_like_counter"
				| "stream_slot_online_status"
				| "actions_journal_new_event" => {
					tracing::debug!(
						event = event_type,
						"[vk.transport] событие вне MVP VK — пропущено"
					);
				}
				other => {
					tracing::warn!(
						event = other,
						"[vk.transport] неизвестное событие — смена контракта?"
					);
				}
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const CHAT_MESSAGE: &str = include_str!("tests/fixtures/vk-chat-message.json");
	const PRIVATE: &str = include_str!("tests/fixtures/vk-chat-private.json");
	const UNKNOWN_BLOCK: &str = include_str!("tests/fixtures/vk-chat-unknown-block.json");

	#[test]
	fn vk_badges_maps_owner_moderator_and_unknown_with_dedup() {
		// Роли 2026-12-21: owner → Broadcaster, незнакомое — Other;
		// дубликат moderator из badges и roles остаётся один раз.
		let badges = vk_badges(
			&[
				VkBadge {
					kind: "moderator".to_owned(),
				},
				VkBadge {
					kind: String::new(),
				},
			],
			&["owner".to_owned(), "moderator".to_owned()],
		);
		assert_eq!(
			badges,
			vec![
				Badge::of_kind(BadgeKind::Moderator),
				Badge::of_kind(BadgeKind::Broadcaster),
			]
		);

		let unknown = vk_badges(
			&[VkBadge {
				kind: "sub_gifter".to_owned(),
			}],
			&[],
		);
		assert_eq!(
			unknown,
			vec![Badge::of_kind(BadgeKind::Other("sub_gifter".to_owned()))]
		);
	}

	fn data_of(raw: &str) -> VkMessageData {
		serde_json::from_str(raw).expect("фикстура валидна")
	}

	#[test]
	fn vk_message_maps_blocks_and_author() {
		let data = data_of(CHAT_MESSAGE);
		let event = map_message(&data, "bratishkinoff").expect("сообщение маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		assert_eq!(message.channel(), "bratishkinoff");
		assert_eq!(message.text(), "Привет :kek: @povly сайт");
		let author = message.author();
		assert_eq!(author.id, "10120474");
		assert_eq!(author.display, "bratishkinOFF");
		assert_eq!(author.login, "bratishkinOFF");

		// Task VK-смайлы: :kek: → картинка по smallUrl (позиции в символах).
		let native = message.emotes();
		assert_eq!(native.len(), 1, "смайл стал нативной аннотацией");
		assert_eq!(
			native[0].url.as_deref(),
			Some("https://static.vkplay.ru/smile/s.png")
		);
		assert_eq!((native[0].start, native[0].end), (7, 12));
	}

	#[test]
	fn vk_message_v8_maps_text_data() {
		let raw = include_str!("tests/fixtures/vk-chat-message-v8.json");
		let data: VkMessageV8Data = serde_json::from_str(raw).expect("фикстура валидна");
		let event = map_message_v8(&data, "c1ymba").expect("v8-сообщение маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		// content — JSON-массив-строка: разворачивается в плоский текст.
		assert_eq!(message.text(), "много лет");
		let author = message.author();
		assert_eq!(author.id, "0");
		assert_eq!(author.display, "Viewer1");
		assert_eq!(message.platform(), Platform::VkLive);
	}

	#[test]
	fn vk_message_v8_tolerates_nick_color_badges_roles() {
		// Task 23 (пробел парсера): VK присылает nickColor/badges/roles —
		// позитив: их наличие не ломает разбор (поля пока не читаются);
		// негатив: их отсутствие даёт дефолтного автора без паники.
		let rich = serde_json::json!({
			"type": "message_v8",
			"data": {
				"chatMessageSend": {
					"message": {
						"id": "v8-1",
						"author": {
							"id": 7,
							"nick": "viewer7",
							"nickColor": 16744448,
							"badges": [{"type": "moderator"}],
							"roles": ["moderator"]
						},
						"textData": [{"text": {"content": "привет"}}]
					}
				}
			}
		});
		let data: VkMessageV8Data = serde_json::from_value(rich).expect("поля VK разбираются");
		let event = map_message_v8(&data, "c1ymba").expect("v8 маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		assert_eq!(message.author().login, "viewer7");
		assert_eq!(message.author().display, "viewer7");
		assert_eq!(
			message.author().color,
			Some("#FF8000".to_owned()),
			"nickColor читается как #RRGGBB"
		);
		assert_eq!(
			message.author().badges,
			vec![Badge::of_kind(BadgeKind::Moderator)],
			"бейджи и роли VK маппятся в доменные роли без дубликатов"
		);

		// Негатив: автора нет вовсе — дефолтный Author, без паники.
		let bare = serde_json::json!({
			"type": "message_v8",
			"data": {
				"chatMessageSend": {
					"message": {
						"textData": [{"text": {"content": "без автора"}}]
					}
				}
			}
		});
		let data: VkMessageV8Data = serde_json::from_value(bare).expect("минимальный payload");
		let event = map_message_v8(&data, "c1ymba").expect("v8 без автора маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		assert_eq!(message.author().display, "", "нет автора → пустой display");
	}

	#[test]
	fn vk_stream_status_maps_flat_payload() {
		// Task 16: фид channel-info — isOnline/viewers прямо в event.
		let event = serde_json::json!({
			"type": "stream_online_status",
			"isOnline": true,
			"viewers": 1234,
		});
		let ChatEvent::PlatformStatus {
			platform,
			channel,
			live,
			viewers,
		} = map_stream_status(&event, "bratishkinoff").expect("статус маппится")
		else {
			panic!("ожидали PlatformStatus");
		};
		assert_eq!(platform, Platform::VkLive);
		assert_eq!(channel, "bratishkinoff");
		assert!(live);
		assert_eq!(viewers, Some(1234));
	}

	#[test]
	fn vk_stream_status_maps_nested_payload() {
		// Контракт расширяется: поля внутри data.
		let event = serde_json::json!({
			"type": "stream_online_status",
			"data": { "isOnline": false },
		});
		let ChatEvent::PlatformStatus { live, viewers, .. } =
			map_stream_status(&event, "c1ymba").expect("статус маппится")
		else {
			panic!("ожидали PlatformStatus");
		};
		assert!(!live);
		assert_eq!(viewers, None);
	}

	#[test]
	fn vk_stream_status_without_isonline_is_rejected() {
		// Нет isOnline — смена контракта: None (WARN), не мусорное событие.
		let event = serde_json::json!({ "type": "stream_online_status" });
		assert!(map_stream_status(&event, "vk").is_none());
	}

	#[test]
	fn vk_private_message_is_rejected() {
		let data = data_of(PRIVATE);
		assert!(map_message(&data, "bratishkinoff").is_err());
	}

	#[test]
	fn vk_unknown_block_is_skipped() {
		let data = data_of(UNKNOWN_BLOCK);
		let event = map_message(&data, "vk").expect("сообщение маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		// ChatMessage::new тримит текст — хвостовой пробел блока отбрасывается.
		assert_eq!(message.text(), "текст с");
	}

	#[test]
	fn seen_ids_dedupe_v1_v8() {
		// Репорт 2026-12-19: одна реплика приходит дважды (v1 + v8);
		// повторный id отбрасывается, новый — проходит.
		let mut transport = VkChatTransport {
			http: None,
			init_error: None,
			connected: None,
			seen_ids: VecDeque::new(),
		};
		assert!(transport.seen_new("748753820"));
		assert!(!transport.seen_new("748753820"), "дубликат отброшен");
		assert!(transport.seen_new("777"));
	}

	#[test]
	fn init_error_is_reported_without_panic() {
		// Task 12: неудачная сборка клиента — состояние ошибки, не паника:
		// connect даёт Err, next_event завершает поток (None).
		let mut transport = VkChatTransport {
			http: None,
			init_error: Some(TransportError::Connection("тест-сборки".to_owned())),
			connected: None,
			seen_ids: VecDeque::new(),
		};
		let err = futures::executor::block_on(transport.connect("chan")).unwrap_err();
		assert!(matches!(err, TransportError::Connection(_)));

		assert!(futures::executor::block_on(transport.next_event()).is_none());
	}

	#[tokio::test]
	async fn watchdog_fires_on_silent_connection() {
		// Task 3: молчащее соединение (NAT timeout, тихий обрыв) не
		// блокирует чтение навсегда — таймаут даёт Timeout.
		let mut stream =
			futures::stream::pending::<Result<WsMessage, tokio_tungstenite::tungstenite::Error>>();
		let started = std::time::Instant::now();
		assert!(matches!(
			next_frame_with_watchdog(&mut stream, Duration::from_millis(50)).await,
			FrameOrTimeout::Timeout
		));
		assert!(started.elapsed() >= Duration::from_millis(45));
	}

	#[tokio::test]
	async fn watchdog_passes_frames_and_closed() {
		// Живой поток: кадры проходят, закрытие — Closed, не Timeout.
		let mut stream = futures::stream::iter(vec![Ok(WsMessage::text("{}"))]);
		assert!(matches!(
			next_frame_with_watchdog(&mut stream, Duration::from_secs(1)).await,
			FrameOrTimeout::Frame(_)
		));
		assert!(matches!(
			next_frame_with_watchdog(&mut stream, Duration::from_secs(1)).await,
			FrameOrTimeout::Closed
		));
	}
}
