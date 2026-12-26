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
	Author, Badge, BadgeImage, BadgeKind, ChatEvent, ChatMessage, NativeEmote, Platform,
	ReplyContext,
};
use crate::chat::transport::{ChatTransport, TransportError};

/// REST-база публичного API VK Видео Live.
const API_BASE: &str = "https://api.live.vkvideo.ru/v1";
/// WS-эндпоинт чата (Centrifugo, протокол v2).
const WS_URL: &str = "wss://pubsub.live.vkvideo.ru/connection/websocket?cf_protocol_version=v2";
/// VK сверяет Origin с доменом веб-клиента.
const ORIGIN: &str = "https://live.vkvideo.ru";
/// Браузерный UA — без него REST отвечает 403 на части хостов (эмпирика
/// Kick). Осознанное отличие от общего `BROWSER_UA` (Ф4.3): X11-вариант
/// Chromium подделывает «рабочий стол Linux», а не Windows-браузер;
/// на 403-поведение VK с общим UA не проверялось — НЕ менять без пробы.
/// Ф4.7: транспорт ходит через общий браузерный клиент (HttpGlobal),
/// поэтому X11-UA выставляется на каждом REST-запросе явно.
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

/// Таймаут одного кадра в хендшейке (B3): молчащий сервер больше не
/// вешает подключение навсегда (образец — kick).
const HANDSHAKE_FRAME_TIMEOUT: Duration = Duration::from_secs(15);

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
	/// B4: публикации, пришедшие до ack подписки; раздаёт насос.
	pending: VecDeque<serde_json::Value>,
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
	/// Своя сборка клиента с X11-браузерным UA и таймаутом (паттерн
	/// порта; прод — with_client, Ф4.7). Инфаллибельный (Task 12):
	/// при неудаче сборки клиент транспорт уходит в состояние ошибки
	/// вместо паники в tokio-задаче связи.
	#[allow(dead_code)]
	pub fn new() -> Self {
		match crate::infrastructure::http::client_builder()
			.user_agent(BROWSER_UA)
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

	/// Клиент снаружи (Ф4.7): общий браузерный клиент из HttpGlobal.
	/// X11-UA (Ф4.3) выставляется на каждом REST-запросе — значение
	/// не подменяется общим клиентом.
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

	/// Откат пометки дедупа (репорт 2026-12-24): id помечается до разбора
	/// payload, и упавший разбор без отката «съедает» id — следом приходящая
	/// реплика той же реплики в другом формате отбрасывается как «дубликат»,
	/// сообщение теряется целиком. Откат даёт реплике второй шанс.
	///
	/// Вызывается только на serde-ошибке разбора: осознанная отбраковка
	/// маппингом (приватные, пустой текст) остаётся липкой — реплика в другом
	/// формате не должна воскрешать спрятанное сообщение.
	fn seen_forget(&mut self, id: &str) {
		if let Some(pos) = self.seen_ids.iter().position(|seen| seen == id) {
			self.seen_ids.remove(pos);
		}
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
			// Ф4.3/Ф4.7: X11-браузерный UA — на каждом REST-запросе
			// (клиент общий, UA не подменяется).
			.header("User-Agent", BROWSER_UA)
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
			// Ф4.3/Ф4.7: X11-браузерный UA — на каждом REST-запросе.
			.header("User-Agent", BROWSER_UA)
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
	) -> Result<(WsSink, WsStream, VecDeque<serde_json::Value>), TransportError> {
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
		let mut pending: VecDeque<serde_json::Value> = VecDeque::new();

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
		wait_method_reply(
			&mut sink,
			&mut stream,
			1,
			&mut pending,
			HANDSHAKE_FRAME_TIMEOUT,
		)
		.await?;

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
		wait_method_reply(
			&mut sink,
			&mut stream,
			2,
			&mut pending,
			HANDSHAKE_FRAME_TIMEOUT,
		)
		.await?;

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
		if let Err(err) = wait_method_reply(
			&mut sink,
			&mut stream,
			3,
			&mut pending,
			HANDSHAKE_FRAME_TIMEOUT,
		)
		.await
		{
			// channel-info публичен, но его отсутствие не должно валить чат.
			tracing::warn!("[vk.connect] подписка channel-info не подтверждена (чат живёт): {err}");
		}

		tracing::info!(ws_channel = %ws_channel, "[vk.connect] подписки public-chat + channel-info отправлены");
		Ok((sink, stream, pending))
	}

	/// Разбор кадра события (`push.pub.data`) → `ChatEvent`; `None` — кадр
	/// не стал событием (служебный, дубликат, отбраковка). Вынесено из
	/// `next_event` для юнит-тестов дедупа v1+v8 без живого WS.
	fn handle_event(&mut self, event: &serde_json::Value, slug: &str) -> Option<ChatEvent> {
		let Some(event_type) = event.get("type").and_then(|v| v.as_str()) else {
			tracing::debug!(frame = %event, "[vk.transport] событие без type — пропущено");
			return None;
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
						Ok(data) => match map_message(&data, slug) {
							Ok(chat_event) => {
								tracing::debug!("[vk.transport] сообщение чата");
								return Some(chat_event);
							}
							Err(reason) => {
								tracing::debug!(%reason, "[vk.transport] сообщение отбраковано")
							}
						},
						Err(err) => {
							// Репорт 2026-12-24 («не все сообщения приходят»):
							// дедуп пометил id до разбора, и упавший v1-парсинг
							// без отката «съедал» id — v8-реплика той же реплики
							// уходила как «дубликат», сообщение терялось целиком.
							// Откат даёт реплике второй шанс; кадр в WARN —
							// диагностика смены контракта.
							self.seen_forget(&id);
							tracing::warn!(
								%err,
								frame = %event,
								"[vk.transport] v1-сообщение не разобрано — смена контракта?"
							)
						}
					}
				}
				None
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
						Ok(data) => match map_message_v8(&data, slug) {
							Ok(chat_event) => {
								tracing::debug!("[vk.transport] сообщение чата (v8)");
								return Some(chat_event);
							}
							Err(reason) => {
								tracing::debug!(%reason, "[vk.transport] v8-сообщение отбраковано")
							}
						},
						Err(err) => {
							// Репорт 2026-12-24: откат пометки дедупа — v1-реплика
							// получит шанс; кадр в WARN — диагностика контракта.
							self.seen_forget(&id);
							tracing::warn!(
								%err,
								frame = %event,
								"[vk.transport] v8-сообщение не разобрано — смена контракта?"
							)
						}
					}
				}
				None
			}
			// Task 14: статус стрима из фида channel-info — live + зрители.
			"stream_online_status" => map_stream_status(event, slug),
			"stream_start"
			| "stream_end"
			| "cp_reward_demand"
			| "stream_like_counter"
			| "stream_slot_like_counter"
			| "stream_slot_online_status"
			| "actions_journal_new_event"
			// Служебные события чата (репорт 2026-12-24): бан/таймаут
			// зрителя и очистка сообщений модератором — известные
			// события, не смена контракта (WARN спамил при каждом бане).
			| "chat_ban"
			| "clean_chat_messages" => {
				tracing::debug!(
					event = event_type,
					"[vk.transport] событие вне MVP VK — пропущено"
				);
				None
			}
			other => {
				tracing::warn!(
					event = other,
					"[vk.transport] неизвестное событие — смена контракта?"
				);
				None
			}
		}
	}
}

/// Читает кадры до ответа метода с данным `id`; `{}` — pong.
/// Публикации до ack (чат публикует раньше подтверждения подписки)
/// буферизуются в `pending` (B4) — раньше выбрасывались. Кадр читается
/// с таймаутом (B3): молчащий сервер даёт Err вместо вечного
/// «подключается…». Ответ с `error` — смена контракта: Connection-ошибка.
async fn wait_method_reply<Si, St>(
	sink: &mut Si,
	stream: &mut St,
	id: u64,
	pending: &mut VecDeque<serde_json::Value>,
	frame_timeout: Duration,
) -> Result<(), TransportError>
where
	Si: futures::Sink<WsMessage> + Unpin,
	St: futures::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
	loop {
		let frame = match tokio::time::timeout(frame_timeout, stream.next()).await {
			Ok(Some(frame)) => frame,
			Ok(None) => {
				tracing::error!("[vk.connect] поток WS закрыт до ответа метода {id}");
				return Err(TransportError::Connection(format!(
					"ws: поток закрыт до ответа {id}"
				)));
			}
			Err(_elapsed) => {
				tracing::error!(
					id,
					timeout = ?frame_timeout,
					"[vk.connect] таймаут кадра в хендшейке"
				);
				return Err(TransportError::Connection(format!(
					"ws: таймаут ответа {id}"
				)));
			}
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
		// B4: публикация до нужного ответа — в буфер; раздача после
		// подписки, в насосе. Раньше кадр выбрасывался.
		if value.pointer("/push/pub").is_some() {
			tracing::debug!(
				buffered = pending.len() + 1,
				"[vk.connect] публикация до ack — отложена"
			);
			pending.push_back(value);
			continue;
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
		/// UUID смайла — уникальный ключ дискового кеша картинок (имя может
		/// совпасть у разных каналов, uuid — нет).
		#[serde(default)]
		id: Option<String>,
		/// Прямые URL картинки: small/medium/large = 28/56/112 px —
		/// официальные требования VK Play Live (1x/2x/3x; смена
		/// 2026-12-24: рендер строки брал только small — мыло на HiDPI).
		#[serde(rename = "smallUrl", default)]
		small_url: Option<String>,
		#[serde(rename = "mediumUrl", default)]
		medium_url: Option<String>,
		#[serde(rename = "largeUrl", default)]
		large_url: Option<String>,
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
	/// Родительское сообщение удалено (репорт 2026-12-24): цитата ответа
	/// рисуется «сообщение удалено».
	#[serde(rename = "isDeleted", default)]
	is_deleted: bool,
	/// Ответ на другое сообщение (реплай, запрос 2026-12-24): полный
	/// payload родителя той же формы `{id, author, data[], isDeleted…}`;
	/// у обычных сообщений — null/отсутствует.
	#[serde(default)]
	parent: Option<serde_json::Value>,
}

/// Бейдж автора VK (запрос 2026-12-24 «иконки перед ником»): старый
/// контракт `{"type": "moderator"}`; новый — индиго-значки веб-чата
/// `{id, name, smallUrl/mediumUrl/largeUrl}` (v1, плоско) и
/// `{id, name, image: {smallUrl/mediumUrl/largeUrl}}` (v8, вложено).
/// Lenient: старые поля опциональны, неизвестные отбрасываются.
#[derive(Debug, Deserialize, Default)]
struct VkBadge {
	#[serde(default, rename = "type")]
	kind: String,
	#[serde(default)]
	name: Option<String>,
	#[serde(default, rename = "smallUrl")]
	small_url: Option<String>,
	#[serde(default, rename = "mediumUrl")]
	medium_url: Option<String>,
	#[serde(default, rename = "largeUrl")]
	large_url: Option<String>,
	#[serde(default)]
	image: Option<VkImage>,
}

/// Тройка URL картинки (v8 вложена в `image`; v1 — плоские поля).
#[derive(Debug, Deserialize, Default, Clone)]
struct VkImage {
	#[serde(default, rename = "smallUrl")]
	small_url: Option<String>,
	#[serde(default, rename = "mediumUrl")]
	medium_url: Option<String>,
	#[serde(default, rename = "largeUrl")]
	large_url: Option<String>,
}

impl VkImage {
	/// Внешний вид: строке чата нужен medium (56px при 18px рендере,
	/// чётко на HiDPI; как у смайлов VK).
	fn best(&self) -> Option<&String> {
		self.medium_url
			.as_ref()
			.or(self.large_url.as_ref())
			.or(self.small_url.as_ref())
			.filter(|url| !url.trim().is_empty())
	}
}

impl VkBadge {
	/// Картинка бейджа в единой форме: плоские URL (v1) или вложенные (v8).
	fn image_combined(&self) -> Option<VkImage> {
		let flat = VkImage {
			small_url: self.small_url.clone(),
			medium_url: self.medium_url.clone(),
			large_url: self.large_url.clone(),
		};
		if flat.best().is_some() {
			Some(flat)
		} else {
			self.image.clone()
		}
	}
}

/// Роль автора VK (смена контракта 2026-12-24): была строкой
/// (`"owner"`, `"moderator"` — наблюдение 2026-12-21), стала объектом —
/// v1 `{name, priority, urls…}`, v8 `{title, priority, image, …}`.
/// Untagged-парсинг обеих форм: имя роли — `name` | `title` | сама строка;
/// иконка роли — для значков перед ником (запрос 2026-12-24).
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum VkRole {
	Str(String),
	Obj {
		#[serde(default)]
		name: Option<String>,
		#[serde(default)]
		title: Option<String>,
		#[serde(default, rename = "smallUrl")]
		small_url: Option<String>,
		#[serde(default, rename = "mediumUrl")]
		medium_url: Option<String>,
		#[serde(default, rename = "largeUrl")]
		large_url: Option<String>,
		#[serde(default)]
		image: Option<VkImage>,
	},
}

impl VkRole {
	/// Имя роли для бейджа; `None` — форма без имени (не маппится).
	fn name(&self) -> Option<&str> {
		match self {
			VkRole::Str(name) => Some(name.as_str()),
			VkRole::Obj { name, title, .. } => name.as_deref().or(title.as_deref()),
		}
	}

	/// Картинка роли, если есть (v1 — плоские URL, v8 — вложенные).
	fn image(&self) -> Option<VkImage> {
		match self {
			VkRole::Str(_) => None,
			VkRole::Obj {
				small_url,
				medium_url,
				large_url,
				image,
				..
			} => {
				let flat = VkImage {
					small_url: small_url.clone(),
					medium_url: medium_url.clone(),
					large_url: large_url.clone(),
				};
				if flat.best().is_some() {
					Some(flat)
				} else {
					image.clone()
				}
			}
		}
	}
}

/// Роли автора VK (запрос 2026-12-21 + значки 2026-12-24): бейджи
/// события (`badges[]`) и роли (`roles[]`) → доменные `Badge` с
/// картинками (иконки перед ником, как в веб-чате VK). Порядок VK —
/// бейджи, затем роли; дубликаты имён убираются с сохранением порядка,
/// пустые имена отбраковываются. Старый контракт — `badges[].type`
/// («moderator») и роли-строки («owner»); новый — `name`/`title` +
/// URL картинки. Незнакомые — `Other(имя)` с картинкой или иконкой.
fn vk_badges(badges: &[VkBadge], roles: &[VkRole]) -> Vec<Badge> {
	let mut out: Vec<Badge> = Vec::new();
	let mut seen: Vec<String> = Vec::new();

	for badge in badges {
		// Старый контракт: type — каноническое имя набора; новый: name.
		let title = badge.name.clone().unwrap_or_else(|| badge.kind.clone());
		let kind = match badge.kind.as_str() {
			"owner" => BadgeKind::Broadcaster,
			"moderator" => BadgeKind::Moderator,
			"subscriber" => BadgeKind::Subscriber,
			"vip" => BadgeKind::Vip,
			_ => BadgeKind::Other(title.clone()),
		};
		let image = badge_image(badge.image_combined().as_ref(), &title);
		push_badge(&mut out, &mut seen, &title, kind, image);
	}

	for role in roles {
		let Some(name) = role.name() else {
			continue;
		};
		let kind = match name {
			"owner" => BadgeKind::Broadcaster,
			"moderator" => BadgeKind::Moderator,
			"subscriber" => BadgeKind::Subscriber,
			"vip" => BadgeKind::Vip,
			other => BadgeKind::Other(other.to_owned()),
		};
		let image = badge_image(role.image().as_ref(), name);
		push_badge(&mut out, &mut seen, name, kind, image);
	}

	out
}

/// Пуш бейджа с дедупом по имени (порядок сохраняется); пустые имена — пропуск.
fn push_badge(
	out: &mut Vec<Badge>,
	seen: &mut Vec<String>,
	name: &str,
	kind: BadgeKind,
	image: Option<BadgeImage>,
) {
	if name.is_empty() || seen.iter().any(|s| s == name) {
		return;
	}
	seen.push(name.to_owned());
	let mut badge = Badge::of_kind(kind);
	badge.image = image;
	out.push(badge);
}

/// Картинка бейджа (medium → large → small) с тултипом-именем; URL нет —
/// `None` (рендер возьмёт иконку роли по типу).
fn badge_image(image: Option<&VkImage>, title: &str) -> Option<BadgeImage> {
	let url = image.and_then(VkImage::best)?.clone();
	if url.trim().is_empty() {
		return None;
	}
	Some(BadgeImage {
		cache_id: crate::chat::models::badge_cache_id(&url),
		url,
		title: title.to_owned(),
	})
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
	/// Роли (смена контракта 2026-12-24: строки → объекты с `name`).
	#[serde(default)]
	roles: Vec<VkRole>,
	/// Владелец канала (2026-12-24: признак owner переехал из roles в булево поле).
	#[serde(default, rename = "isOwner")]
	is_owner: bool,
	/// Модератор чата (2026-12-24: moderator переехал из roles в булевы поля).
	#[serde(default, rename = "isChatModerator")]
	is_chat_moderator: bool,
	/// Модератор канала (второй булев признак модерации).
	#[serde(default, rename = "isChannelModerator")]
	is_channel_moderator: bool,
}

impl VkUser {
	fn author(&self) -> Author {
		// Модерация (2026-12-24): owner/moderator больше не приходят ролями-
		// строками — читаем булевы поля автора как псевдо-роли; кастомные
		// роли канала (объекты с name) идут следом.
		let mut roles = Vec::with_capacity(self.roles.len() + 2);
		if self.is_owner {
			roles.push(VkRole::Str("owner".to_owned()));
		}
		if self.is_chat_moderator || self.is_channel_moderator {
			roles.push(VkRole::Str("moderator".to_owned()));
		}
		roles.extend(self.roles.iter().cloned());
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
			badges: vk_badges(&self.badges, &roles),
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
			VkBlock::Smile {
				name,
				id,
				small_url,
				medium_url,
				large_url,
			} => {
				let start = text.chars().count();
				text.push(':');
				text.push_str(name);
				text.push(':');
				let end = text.chars().count();
				// Task VK-смайлы (2026-12-19): смайл — нативная аннотация с
				// прямым URL через общий ImageCache-пайплайн. Смена
				// 2026-12-24: все три масштаба (small/medium/large = 1x/2x/3x)
				// — строка рендерится из medium, тултип из large; ключ кеша —
				// uuid смайла, не имя (имя может совпасть у разных каналов).
				if let Ok(mut annotation) =
					NativeEmote::new(id.clone().unwrap_or_else(|| name.clone()), start, end)
				{
					if let Some(url) = small_url {
						annotation = annotation.with_url(url.clone());
					}
					if let Some(url) = medium_url {
						annotation = annotation.with_url_at(2, url.clone());
					}
					if let Some(url) = large_url {
						annotation = annotation.with_url_at(3, url.clone());
					}
					if !annotation.urls.is_empty() {
						emotes.push(annotation);
					}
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
	// Платформенный id (репорт 2026-12-24): клик по цитате находит
	// родителя в истории; удалений у VK нет — сCLEARMSG не конфликтует.
	if let Some(id) = data.id {
		message = message.with_id(id.to_string());
	}
	// Ответ на сообщение (запрос 2026-12-24): цитата родителя над текстом.
	if let Some(reply) = data.parent.as_ref().and_then(map_reply_v1) {
		message = message.with_reply(Some(reply));
	}
	if !emotes.is_empty() {
		message = message.with_native_emotes(emotes);
	}
	Ok(ChatEvent::Message(message))
}

/// Цитата ответа из v1-`parent` (форма совпадает с `message`; репорт
/// 2026-12-24 «не видно, что это ответ»): автор + текст родителя,
/// удалённый родитель — маркер deleted. Родитель без id/автора — None.
fn map_reply_v1(parent: &serde_json::Value) -> Option<ReplyContext> {
	let data: VkMessageData = serde_json::from_value(parent.clone()).ok()?;
	data.id?;
	let author = data.author.author();
	let nick = if author.login.is_empty() {
		author.display
	} else {
		author.login
	};
	if data.is_deleted {
		return Some(
			ReplyContext::new(nick, String::new(), true)
				.with_parent_id(data.id.unwrap_or_default().to_string()),
		);
	}
	if nick.is_empty() {
		return None;
	}
	let text = render_blocks(&data.data).0;
	Some(
		ReplyContext::new(nick, text, false)
			.with_parent_id(data.id.unwrap_or_default().to_string()),
	)
}

/// Цитата ответа из v8-`parent` (форма совпадает с
/// `chatMessageSend.message`).
fn map_reply_v8(parent: &serde_json::Value) -> Option<ReplyContext> {
	let message: VkMessageV8 = serde_json::from_value(parent.clone()).ok()?;
	let author = message.author.as_ref().map(|a| a.author());
	let nick = author
		.map(|a| {
			if a.login.is_empty() {
				a.display
			} else {
				a.login
			}
		})
		.unwrap_or_default();
	if nick.is_empty() {
		return None;
	}
	Some(
		ReplyContext::new(nick, v8_plain_text(&message), false)
			.with_parent_id(message.id.clone().unwrap_or_default()),
	)
}

/// Плоский текст v8-блоков для цитаты (текст + имена смайлов).
fn v8_plain_text(message: &VkMessageV8) -> String {
	let mut text = String::new();
	for block in &message.text_data {
		if let Some(payload) = &block.text {
			text.push_str(&decode_content(&payload.content));
		} else if let Some(smile) = &block.smile {
			let name = smile
				.name
				.clone()
				.or_else(|| smile.full_name.clone())
				.or_else(|| smile.base_name.clone())
				.unwrap_or_default();
			text.push(':');
			text.push_str(&name);
			text.push(':');
		}
	}
	text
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
	/// Ответ на другое сообщение (реплай, запрос 2026-12-24): payload
	/// родителя той же формы, что `chatMessageSend.message`.
	#[serde(default)]
	parent: Option<serde_json::Value>,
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
	/// Роли (смена контракта 2026-12-24: строки → объекты с `title`).
	#[serde(default)]
	roles: Vec<VkRole>,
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
/// Смена контракта 2026-12-24: код смайла теперь в `fullName`/`baseName`
/// (поля `name` нет), URL — small/medium/large (28/56/112 px = 1x/2x/3x);
/// анимированные смайлы идут webp (`format`).
#[derive(Debug, Deserialize, Default)]
struct VkBlockV8Smile {
	#[serde(default)]
	id: Option<String>,
	#[serde(default)]
	name: Option<String>,
	#[serde(default, rename = "baseName")]
	base_name: Option<String>,
	#[serde(default, rename = "fullName")]
	full_name: Option<String>,
	#[serde(default, rename = "smallUrl")]
	small_url: Option<String>,
	#[serde(default, rename = "mediumUrl")]
	medium_url: Option<String>,
	#[serde(default, rename = "largeUrl")]
	large_url: Option<String>,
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
			// Task VK-смайлы: форма полей lenient — код в name|fullName|baseName
			// (смена 2026-12-24: v8 шлёт baseName/fullName, поля name нет),
			// URL — small/medium/large = 1x/2x/3x, ключ кеша — uuid смайла.
			let name = smile
				.name
				.clone()
				.or_else(|| smile.full_name.clone())
				.or_else(|| smile.base_name.clone())
				.unwrap_or_default();
			let start = text.chars().count();
			text.push(':');
			text.push_str(&name);
			text.push(':');
			let end = text.chars().count();
			if !name.is_empty()
				&& let Ok(mut annotation) =
					NativeEmote::new(smile.id.clone().unwrap_or_else(|| name.clone()), start, end)
			{
				if let Some(url) = smile.small_url.as_ref().or(smile.url.as_ref()) {
					annotation = annotation.with_url(url.clone());
				}
				if let Some(url) = &smile.medium_url {
					annotation = annotation.with_url_at(2, url.clone());
				}
				if let Some(url) = &smile.large_url {
					annotation = annotation.with_url_at(3, url.clone());
				}
				if !annotation.urls.is_empty() {
					emotes.push(annotation);
				}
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
	// Платформенный id (репорт 2026-12-24): клик по цитате находит
	// родителя в истории.
	if let Some(id) = message.id.clone() {
		chat_message = chat_message.with_id(id);
	}
	// Ответ на сообщение (запрос 2026-12-24): цитата родителя над текстом.
	if let Some(reply) = message.parent.as_ref().and_then(map_reply_v8) {
		chat_message = chat_message.with_reply(Some(reply));
	}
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
		let (sink, stream, pending) = Self::open_and_subscribe(token, &ws_channel).await?;

		self.connected = Some(Connected {
			slug: slug.clone(),
			sink,
			stream,
			pending,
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

			// B4: раздача публикаций, отложенных до ack подписки.
			if let Some(frame) = state.pending.pop_front() {
				if let Some(event) = frame.pointer("/push/pub/data") {
					if let Some(chat_event) = self.handle_event(event, &slug) {
						return Some(chat_event);
					}
				} else {
					tracing::debug!("[vk.transport] отложенный кадр без push.pub.data — пропущен");
				}
				continue;
			}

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
			if let Some(chat_event) = self.handle_event(event, &slug) {
				return Some(chat_event);
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const CHAT_MESSAGE: &str = include_str!("tests/fixtures/vk-chat-message.json");
	const CHAT_MESSAGE_ROLES_OBJECT: &str =
		include_str!("tests/fixtures/vk-chat-message-roles-object.json");
	const PRIVATE: &str = include_str!("tests/fixtures/vk-chat-private.json");
	const UNKNOWN_BLOCK: &str = include_str!("tests/fixtures/vk-chat-unknown-block.json");

	/// Транспорт без соединения — для юнит-тестов дедупа/разбора.
	fn empty_transport() -> VkChatTransport {
		VkChatTransport {
			http: None,
			init_error: None,
			connected: None,
			seen_ids: VecDeque::new(),
		}
	}

	#[test]
	fn vk_badges_maps_owner_moderator_and_unknown_with_dedup() {
		// Роли 2026-12-21: owner → Broadcaster, незнакомое — Other;
		// дубликат moderator из badges и roles остаётся один раз.
		let badges = vk_badges(
			&[
				VkBadge {
					kind: "moderator".to_owned(),
					..Default::default()
				},
				VkBadge {
					kind: String::new(),
					..Default::default()
				},
			],
			&[
				VkRole::Str("owner".to_owned()),
				VkRole::Str("moderator".to_owned()),
			],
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
				..Default::default()
			}],
			&[],
		);
		assert_eq!(
			unknown,
			vec![Badge::of_kind(BadgeKind::Other("sub_gifter".to_owned()))]
		);
	}

	#[test]
	fn vk_badges_maps_role_objects_from_both_contracts() {
		// Репорт 2026-12-24 (смена контракта): роли — объекты; имя в `name`
		// (v1) или `title` (v8); без имени — не маппится. Строки работают как
		// раньше (старый контракт).
		let roles = vk_badges(
			&[],
			&[
				VkRole::Obj {
					name: Some("Умница".to_owned()),
					title: None,
					small_url: None,
					medium_url: None,
					large_url: None,
					image: None,
				},
				VkRole::Obj {
					name: None,
					title: Some("Extra Олд Канала".to_owned()),
					small_url: None,
					medium_url: None,
					large_url: None,
					image: None,
				},
				VkRole::Obj {
					name: None,
					title: None,
					small_url: None,
					medium_url: None,
					large_url: None,
					image: None,
				},
				VkRole::Str("moderator".to_owned()),
			],
		);
		assert_eq!(
			roles,
			vec![
				Badge::of_kind(BadgeKind::Other("Умница".to_owned())),
				Badge::of_kind(BadgeKind::Other("Extra Олд Канала".to_owned())),
				Badge::of_kind(BadgeKind::Moderator),
			]
		);
	}

	#[test]
	fn vk_badges_map_images_from_both_contracts() {
		// Значки перед ником (запрос 2026-12-24): картинка бейджа v1 —
		// плоские URL, роли v8 — вложенные `image`; medium приоритетнее.
		let badges = vk_badges(
			&[VkBadge {
				kind: String::new(),
				name: Some("Рядовой".to_owned()),
				small_url: Some(
					"https://images.live.vkvideo.ru/badge/b1/icon/size/small".to_owned(),
				),
				medium_url: Some(
					"https://images.live.vkvideo.ru/badge/b1/icon/size/medium".to_owned(),
				),
				large_url: None,
				image: None,
			}],
			&[VkRole::Obj {
				name: None,
				title: Some("Умница".to_owned()),
				small_url: None,
				medium_url: None,
				large_url: None,
				image: Some(VkImage {
					small_url: Some(
						"https://images.live.vkvideo.ru/role/r1/icon/size/small".to_owned(),
					),
					medium_url: None,
					large_url: Some(
						"https://images.live.vkvideo.ru/role/r1/icon/size/large".to_owned(),
					),
				}),
			}],
		);
		assert_eq!(badges.len(), 2);
		let badge_image = badges[0].image.as_ref().expect("бейдж с картинкой");
		assert_eq!(
			badge_image.url, "https://images.live.vkvideo.ru/badge/b1/icon/size/medium",
			"medium для строки чата"
		);
		assert_eq!(badge_image.title, "Рядовой");
		let role_image = badges[1].image.as_ref().expect("роль с картинкой");
		assert_eq!(
			role_image.url, "https://images.live.vkvideo.ru/role/r1/icon/size/large",
			"medium нет — large"
		);
		assert_eq!(role_image.title, "Умница");
		assert_eq!(
			badges[0].kind,
			BadgeKind::Other("Рядовой".to_owned()),
			"новый контракт без type — Other с именем"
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
			native[0].url_at(1),
			Some("https://static.vkplay.ru/smile/s.png")
		);
		assert_eq!((native[0].start, native[0].end), (7, 12));
	}

	#[test]
	fn vk_message_smile_carries_all_scale_urls() {
		// Смена 2026-12-24 («смайлы VK мыльные»): смайл несёт small/medium/large
		// = 28/56/112 px (1x/2x/3x); ключ дискового кеша — uuid смайла.
		let data: VkMessageData = serde_json::from_value(serde_json::json!({
			"id": 42u64,
			"author": { "id": 1, "nick": "viewer", "name": "viewer" },
			"data": [
				{ "type": "text", "content": "привет " },
				{
					"type": "smile",
					"id": "8161352c-d2e0-42dd-aef6-1fb8a0602e64",
					"name": "inveyBaHaHa",
					"smallUrl": "https://images.live.vkvideo.ru/smile/x/icon/size/small?change_time=1",
					"mediumUrl": "https://images.live.vkvideo.ru/smile/x/icon/size/medium?change_time=1",
					"largeUrl": "https://images.live.vkvideo.ru/smile/x/icon/size/large?change_time=1",
					"isAnimated": false,
					"imageFormat": "png"
				}
			],
			"isPrivate": false,
		}))
		.expect("payload разбирается");
		let event = map_message(&data, "jove").expect("сообщение маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		assert_eq!(message.text(), "привет :inveyBaHaHa:");
		let native = message.emotes();
		assert_eq!(native.len(), 1, "смайл стал нативной аннотацией");
		assert_eq!(
			native[0].id, "8161352c-d2e0-42dd-aef6-1fb8a0602e64",
			"ключ кеша — uuid"
		);
		assert_eq!(
			native[0].url_at(1),
			Some("https://images.live.vkvideo.ru/smile/x/icon/size/small?change_time=1")
		);
		assert_eq!(
			native[0].url_at(2),
			Some("https://images.live.vkvideo.ru/smile/x/icon/size/medium?change_time=1")
		);
		assert_eq!(
			native[0].url_at(3),
			Some("https://images.live.vkvideo.ru/smile/x/icon/size/large?change_time=1")
		);
	}

	#[test]
	fn vk_message_v8_smile_maps_full_name_and_scales() {
		// Смена контракта 2026-12-24: v8-смайл — код в fullName/baseName
		// (поля name нет), URL — small/medium/large; анимированные — webp.
		let rich = serde_json::json!({
			"type": "message_v8",
			"data": {
				"chatMessageSend": {
					"message": {
						"id": "v8-smile",
						"author": { "id": 7, "nick": "viewer7" },
						"textData": [
							{ "text": { "content": "[\"го \",\"unstyled\",[]]" } },
							{
								"smile": {
									"id": "aaf32396-b636-442a-beff-2f4dd1ddaddf",
									"baseName": "S40",
									"fullName": "buynS40",
									"smallUrl": "https://images.live.vkvideo.ru/smile/y/icon/size/small",
									"mediumUrl": "https://images.live.vkvideo.ru/smile/y/icon/size/medium",
									"largeUrl": "https://images.live.vkvideo.ru/smile/y/icon/size/large",
									"isAnimated": true,
									"format": "webp"
								}
							}
						]
					}
				}
			}
		});
		let data: VkMessageV8Data = serde_json::from_value(rich).expect("v8-смайл разбирается");
		let event = map_message_v8(&data, "c1ymba").expect("v8 маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		assert_eq!(message.text(), "го :buynS40:", "код смайла — fullName");
		let native = message.emotes();
		assert_eq!(native.len(), 1);
		assert_eq!(native[0].id, "aaf32396-b636-442a-beff-2f4dd1ddaddf");
		assert_eq!(
			native[0].url_at(2),
			Some("https://images.live.vkvideo.ru/smile/y/icon/size/medium")
		);
		assert_eq!(
			native[0].url_at(3),
			Some("https://images.live.vkvideo.ru/smile/y/icon/size/large")
		);
	}

	#[test]
	fn vk_message_reply_maps_parent_quote() {
		// Репорт 2026-12-24 («не видно, что это ответ на кого-то»): v1-ответ
		// несёт `parent` — автор + текст родителя уходят в цитату над текстом.
		let data: VkMessageData = serde_json::from_value(serde_json::json!({
			"id": 753222640u64,
			"author": { "id": 2, "nick": "viewer2", "name": "viewer2" },
			"data": [{ "type": "text", "content": "у меня только 1" }],
			"isPrivate": false,
			"parent": {
				"id": 753222500u64,
				"author": { "id": 3, "nick": "WoW___", "name": "WoW___" },
				"data": [{ "type": "text", "content": "не знаю, у меня все баны за дело" }],
				"isDeleted": false,
			},
		}))
		.expect("payload разбирается");
		let event = map_message(&data, "jove").expect("сообщение маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		let reply = message.reply().expect("реплай распознан");
		assert_eq!(reply.author, "WoW___");
		assert_eq!(reply.text, "не знаю, у меня все баны за дело");
		assert!(!reply.deleted, "родитель жив — текст цитаты");
		assert_eq!(
			reply.parent_id.as_deref(),
			Some("753222500"),
			"id родителя — клик скроллит к нему"
		);
	}

	#[test]
	fn vk_message_deleted_parent_marks_quote() {
		// Удалённый родитель — цитата «сообщение удалено» (маркер deleted;
		// текст локализует UI, как в веб-чате VK).
		let data: VkMessageData = serde_json::from_value(serde_json::json!({
			"id": 753222800u64,
			"author": { "id": 2, "nick": "viewer2", "name": "viewer2" },
			"data": [{ "type": "text", "content": "ответ" }],
			"isPrivate": false,
			"parent": {
				"id": 753222700u64,
				"author": { "id": 3, "nick": "WoW___", "name": "WoW___" },
				"data": [],
				"isDeleted": true,
			},
		}))
		.expect("payload разбирается");
		let event = map_message(&data, "jove").expect("сообщение маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		let reply = message.reply().expect("реплай распознан");
		assert!(reply.deleted, "удалённый родитель — маркер deleted");
		assert!(reply.text.is_empty());
	}

	#[test]
	fn vk_message_without_parent_has_no_quote() {
		// parent: null / без id — обычное сообщение без цитаты.
		let data: VkMessageData = serde_json::from_value(serde_json::json!({
			"id": 753222900u64,
			"author": { "id": 2, "nick": "viewer2", "name": "viewer2" },
			"data": [{ "type": "text", "content": "обычное" }],
			"isPrivate": false,
			"parent": null,
		}))
		.expect("payload разбирается");
		let event = map_message(&data, "jove").expect("сообщение маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		assert!(message.reply().is_none(), "parent null — не реплай");
	}

	#[test]
	fn vk_message_v8_reply_maps_parent_quote() {
		// v8-ответ: parent формы chatMessageSend.message; код смайла в
		// цитате — fullName.
		let data: VkMessageV8Data = serde_json::from_value(serde_json::json!({
			"type": "message_v8",
			"data": {
				"chatMessageSend": {
					"message": {
						"id": "v8-reply",
						"author": { "id": 7, "nick": "viewer7" },
						"textData": [{ "text": { "content": "[\"+1\",\"unstyled\",[]]" } }],
						"parent": {
							"id": "753221765",
							"author": { "id": 9, "nick": "WoW___" },
							"textData": [
								{ "text": { "content": "[\"го \",\"unstyled\",[]]" } },
								{ "smile": { "id": "s1", "baseName": "S40", "fullName": "buynS40" } }
							]
						}
					}
				}
			}
		}))
		.expect("v8 разбирается");
		let event = map_message_v8(&data, "jove").expect("v8 маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		let reply = message.reply().expect("реплай распознан");
		assert_eq!(reply.author, "WoW___");
		assert_eq!(reply.text, "го :buynS40:", "код смайла в цитате — fullName");
		assert!(!reply.deleted);
		assert_eq!(
			reply.parent_id.as_deref(),
			Some("753221765"),
			"id родителя — клик скроллит к нему"
		);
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
	fn vk_message_with_role_objects_maps_moderation_and_roles() {
		// Репорт 2026-12-24 (смена контракта, «не все сообщения приходят»):
		// роли — объекты {name, …}, owner/moderator — булевы поля автора.
		// Сообщение разбирается; owner → Broadcaster, кастомные роли → Other.
		let data = data_of(CHAT_MESSAGE_ROLES_OBJECT);
		let event = map_message(&data, "jove").expect("сообщение с ролями-объектами маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		assert_eq!(message.text(), "привет из новых ролей");
		assert_eq!(message.author().login, "bratishkinOFF");
		let badges = &message.author().badges;
		assert_eq!(
			badges
				.iter()
				.map(|badge| badge.kind.clone())
				.collect::<Vec<_>>(),
			vec![
				BadgeKind::Other("Маршал".to_owned()),
				BadgeKind::Broadcaster,
				BadgeKind::Other("Умница".to_owned()),
				BadgeKind::Other("Олд Канала".to_owned()),
			],
			"порядок VK web — бейджи события, затем owner (булево поле) и роли"
		);
		let marshal_image = badges[0].image.as_ref().expect("бейдж Маршал с картинкой");
		assert_eq!(
			marshal_image.url, "https://images.live.vkvideo.ru/badge/badge-1/icon/size/medium",
			"иконка значка — medium (2x)"
		);
		assert_eq!(marshal_image.title, "Маршал");
	}

	#[test]
	fn vk_message_v8_with_role_objects_maps_badges() {
		// Смена контракта 2026-12-24: роли v8 — объекты {title, priority, image…}.
		let rich = serde_json::json!({
			"type": "message_v8",
			"data": {
				"chatMessageSend": {
					"message": {
						"id": "v8-roles",
						"author": {
							"id": 9,
							"nick": "viewer9",
							"roles": [
								{
									"id": "role-1",
									"title": "Extra Олд Канала",
									"priority": 18,
									"image": {
										"smallUrl": "https://images.live.vkvideo.ru/role/role-1/icon/size/small",
										"mediumUrl": "https://images.live.vkvideo.ru/role/role-1/icon/size/medium",
										"largeUrl": "https://images.live.vkvideo.ru/role/role-1/icon/size/large"
									},
									"channelId": 0
								}
							]
						},
						"textData": [{"text": {"content": "[\"привет\",\"unstyled\",[]]"}}]
					}
				}
			}
		});
		let data: VkMessageV8Data = serde_json::from_value(rich).expect("роли-объекты разбираются");
		let event = map_message_v8(&data, "c1ymba").expect("v8 маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		assert_eq!(message.text(), "привет");
		let role_image = message.author().badges[0]
			.image
			.as_ref()
			.expect("роль с картинкой (v8 — вложенное image)");
		assert_eq!(
			role_image.url,
			"https://images.live.vkvideo.ru/role/role-1/icon/size/medium"
		);
		assert_eq!(role_image.title, "Extra Олд Канала");
		assert_eq!(
			message.author().badges[0].kind,
			BadgeKind::Other("Extra Олд Канала".to_owned())
		);
	}

	#[test]
	fn seen_ids_dedupe_v1_v8() {
		// Репорт 2026-12-19: одна реплика приходит дважды (v1 + v8);
		// повторный id отбрасывается, новый — проходит.
		let mut transport = empty_transport();
		assert!(transport.seen_new("748753820"));
		assert!(!transport.seen_new("748753820"), "дубликат отброшен");
		assert!(transport.seen_new("777"));
	}

	#[test]
	fn seen_forget_rolls_back_poisoned_id() {
		// Репорт 2026-12-24: упавший разбор откатывает пометку дедупа.
		let mut transport = empty_transport();
		assert!(transport.seen_new("753200090"));
		transport.seen_forget("753200090");
		assert!(
			transport.seen_new("753200090"),
			"после отката id снова считается новым"
		);
	}

	#[test]
	fn handle_event_broken_v1_lets_v8_twin_through() {
		// Репорт 2026-12-24 («не все сообщения приходят»): дедуп помечает id до
		// разбора; v1-кадр со сменившимся контрактом (content — объект) падал
		// на serde, id оставался «съеденным» — и v8-реплика той же реплики
		// уходила как «дубликат». Сообщение терялось целиком.
		let mut transport = empty_transport();
		let v1 = serde_json::json!({
			"type": "message",
			"data": {
				"id": 753200090u64,
				"author": { "id": 1, "nick": "viewer", "name": "viewer" },
				"data": [{ "type": "text", "content": { "новая": "форма" } }],
				"isPrivate": false,
			},
		});
		assert!(
			transport.handle_event(&v1, "jove").is_none(),
			"v1 со сменённым контрактом не разбирается"
		);
		let v8 = serde_json::json!({
			"type": "message_v8",
			"data": {
				"chatMessageSend": {
					"message": {
						"id": "753200090",
						"author": { "id": 1, "nick": "viewer" },
						"textData": [{ "text": { "content": "[\"привет\",\"unstyled\",[]]" } }]
					}
				}
			}
		});
		let event = transport
			.handle_event(&v8, "jove")
			.expect("v8-реплика проходит после сломанного v1");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		assert_eq!(message.text(), "привет");
	}

	#[test]
	fn handle_event_broken_v8_lets_v1_twin_through() {
		// Симметричный случай: упавший v8 откатывает id — v1-реплика проходит.
		let mut transport = empty_transport();
		let v8 = serde_json::json!({
			"type": "message_v8",
			"data": {
				"chatMessageSend": {
					"message": {
						"id": "753200100",
						"author": { "id": 1, "nick": "viewer" },
						"textData": [{ "text": { "content": { "новая": "форма" } } }]
					}
				}
			}
		});
		assert!(transport.handle_event(&v8, "jove").is_none());
		let v1 = serde_json::json!({
			"type": "message",
			"data": {
				"id": 753200100u64,
				"author": { "id": 1, "nick": "viewer", "name": "viewer" },
				"data": [{ "type": "text", "content": "привет" }],
				"isPrivate": false,
			},
		});
		let event = transport
			.handle_event(&v1, "jove")
			.expect("v1-реплика проходит после сломанного v8");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		assert_eq!(message.text(), "привет");
	}

	#[test]
	fn handle_event_private_v1_keeps_v8_twin_hidden() {
		// Липкость осознанной отбраковки: приватное v1 спрятано маппингом —
		// откат дедупа только на serde-ошибке, v8-реплика не воскрешает его.
		let mut transport = empty_transport();
		let v1_private = serde_json::json!({
			"type": "message",
			"data": {
				"id": 753200200u64,
				"author": { "id": 1, "nick": "viewer", "name": "viewer" },
				"data": [{ "type": "text", "content": "секрет" }],
				"isPrivate": true,
			},
		});
		assert!(transport.handle_event(&v1_private, "jove").is_none());
		let v8 = serde_json::json!({
			"type": "message_v8",
			"data": {
				"chatMessageSend": {
					"message": {
						"id": "753200200",
						"author": { "id": 1, "nick": "viewer" },
						"textData": [{ "text": { "content": "секрет" } }]
					}
				}
			}
		});
		assert!(
			transport.handle_event(&v8, "jove").is_none(),
			"приватное не воскрешается v8-репликой"
		);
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

	/// Пустая раковина: в тестах хендшейка пинги не ходят, кадры никуда
	/// не отправляются — достаточна no-op реализация Sink.
	struct NullSink;
	impl futures::Sink<WsMessage> for NullSink {
		type Error = tokio_tungstenite::tungstenite::Error;

		fn poll_ready(
			self: std::pin::Pin<&mut Self>,
			_: &mut std::task::Context<'_>,
		) -> std::task::Poll<Result<(), Self::Error>> {
			std::task::Poll::Ready(Ok(()))
		}
		fn start_send(self: std::pin::Pin<&mut Self>, _: WsMessage) -> Result<(), Self::Error> {
			Ok(())
		}
		fn poll_flush(
			self: std::pin::Pin<&mut Self>,
			_: &mut std::task::Context<'_>,
		) -> std::task::Poll<Result<(), Self::Error>> {
			std::task::Poll::Ready(Ok(()))
		}
		fn poll_close(
			self: std::pin::Pin<&mut Self>,
			_: &mut std::task::Context<'_>,
		) -> std::task::Poll<Result<(), Self::Error>> {
			std::task::Poll::Ready(Ok(()))
		}
	}

	#[tokio::test]
	async fn publications_before_reply_are_buffered() {
		// B4: публикация чата между subscribe и его ack не теряется —
		// буферизуется и раздаётся насосом после подписки.
		let publication = serde_json::json!({
			"push": {
				"pub": {
					"channel": "public-chat:123",
					"data": {
						"type": "message",
						"id": "42",
						"author": { "id": 1, "nick": "viewer" },
						"textData": [{ "text": { "content": "до ack" } }]
					}
				}
			}
		})
		.to_string();
		let reply = serde_json::json!({ "id": 2, "subscribe": {} }).to_string();
		let mut stream = futures::stream::iter(vec![
			Ok(WsMessage::text(publication)),
			Ok(WsMessage::text(reply)),
		]);
		let mut pending: VecDeque<serde_json::Value> = VecDeque::new();
		let mut sink = NullSink;

		wait_method_reply(
			&mut sink,
			&mut stream,
			2,
			&mut pending,
			Duration::from_secs(1),
		)
		.await
		.expect("ack подписки");

		assert_eq!(pending.len(), 1, "публикация до ack — в буфере");
		let event = pending.front().expect("буфер не пуст");
		assert_eq!(
			event
				.pointer("/push/pub/data/type")
				.and_then(|v| v.as_str()),
			Some("message"),
			"буфер хранит целый кадр — насос достанет push.pub/data"
		);
	}

	#[tokio::test]
	async fn silent_handshake_times_out() {
		// B3: молчащий сокет в хендшейке — Err за таймаут, а не вечное
		// «подключается…» (реконнект хаба не срабатывал).
		let mut stream =
			futures::stream::pending::<Result<WsMessage, tokio_tungstenite::tungstenite::Error>>();
		let mut pending: VecDeque<serde_json::Value> = VecDeque::new();
		let mut sink = NullSink;
		let started = std::time::Instant::now();

		let err = wait_method_reply(
			&mut sink,
			&mut stream,
			1,
			&mut pending,
			Duration::from_millis(50),
		)
		.await
		.unwrap_err();
		assert!(matches!(err, TransportError::Connection(_)));
		assert!(started.elapsed() < Duration::from_secs(2), "не висим");
		assert!(pending.is_empty(), "молчание ничего не буферизует");
	}
}
