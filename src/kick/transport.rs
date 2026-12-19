//! `KickChatTransport` — адаптер порта `ChatTransport` на Pusher-WS
//! (Task 23; контракт — `docs/integrations.md` §4).
//!
//! Подключение: REST `/api/v2/channels/<slug>` → `chatroom.id` →
//! `wss://ws-us2.pusher.com/app/<ключ>` → `pusher:connection_established`
//! → `pusher:subscribe` (auth пустой, channel `chatrooms.<id>.v2`).
//! События: `App\Events\ChatMessageEvent` / `DeleteMessageEvent` /
//! `SubscriptionEvent` — JSON прилетает строкой в поле `data`.
//!
//! Обслуживание Pusher: `pusher:ping` → `pusher:pong` (единственное
//! исходящее после подписки); прочие служебные события — DEBUG.
//!
//! Реконнект с backoff — на стороне хаба: обрыв WS → `next_event →
//! None` → хаб пересоздаёт транспорт (см. модуль).
//!
//! Логирование (требования Task 23): `[kick.connect]` INFO статус WS +
//! chatroom id; DEBUG входящие события (тип); WARN смена контракта/
//! неизвестные события; ERROR обрывы.

use std::time::Duration;

use async_trait::async_trait;
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio_tungstenite::{connect_async, tungstenite::Message as WsMessage};

use crate::chat::models::{Author, ChatEvent, ChatMessage, NativeEmote, Platform};
use crate::chat::transport::{ChatTransport, TransportError};
use crate::kick::api::{KickApi, KickError};
/// Публичный Pusher-ключ Kick (зашит в их веб-клиенте, docs §4).
const PUSHER_URL: &str = "wss://ws-us2.pusher.com/app/32cbd69e4b950bf97679?protocol=7&client=js&version=8.4.0-rc2&flash=false";

/// Половинка WS для отправки (pong/subscribe) после `split()`.
type WsSink = futures::stream::SplitSink<
	tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
	WsMessage,
>;

/// Половинка WS для чтения.
type WsStream = futures::stream::SplitStream<
	tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
>;

/// Подключённое состояние.
struct Connected {
	slug: String,
	chatroom_id: u64,
	sink: WsSink,
	stream: WsStream,
}

/// Транспорт Kick.
pub struct KickChatTransport {
	api: KickApi,
	connected: Option<Connected>,
}

impl KickChatTransport {
	pub fn new() -> Self {
		tracing::debug!("[kick.transport] транспорт создан");
		Self {
			api: KickApi::new(),
			connected: None,
		}
	}

	pub fn with_api(api: KickApi) -> Self {
		tracing::debug!("[kick.transport] транспорт создан (общий KickApi)");
		Self {
			api,
			connected: None,
		}
	}
}

/// Конверт Pusher: событие + данные.
/// `data` приходит ДВУМЯ формами: строкой с JSON внутри (события App\Events)
/// и готовым объектом (connection_established у Kick) — нормализуем в Value.
#[derive(Debug, Deserialize)]
struct PusherEnvelope {
	event: String,
	#[serde(default)]
	data: serde_json::Value,
}

/// `data` `ChatMessageEvent`.
#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct ChatMessageData {
	#[serde(default)]
	pub content: String,
	#[serde(default)]
	pub sender: Option<Sender>,
	/// Родные эмодзи Kick: позиция в тексте + id (картинка
	/// `files.kick.com/emotes/<id>/fullimage`).
	#[serde(default)]
	pub emotes: Vec<KickEmote>,
}

/// Эмодзи в сообщении Kick.
#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct KickEmote {
	#[serde(default)]
	pub position: usize,
	#[serde(default)]
	pub id: String,
	#[serde(default)]
	pub name: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct Sender {
	#[serde(default)]
	pub id: u64,
	#[serde(default)]
	pub username: String,
	#[serde(default)]
	pub identity: Option<Identity>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct Identity {
	/// Цвет ника («#RRGGBB») — попадает в доменную модель автора.
	#[serde(default)]
	pub color: Option<String>,
}

/// `data` `DeleteMessageEvent`.
#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct DeleteMessageData {
	#[serde(default)]
	pub message: Option<MessageRef>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct MessageRef {
	#[serde(default)]
	pub id: String,
}

/// `data` `SubscriptionEvent`.
#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct SubscriptionData {
	#[serde(default)]
	pub username: String,
	#[serde(default)]
	pub months: Option<u64>,
}

/// Разбор конверта Pusher (тесты Task 24). Строковые `data` (JSON внутри
/// строки) нормализуются в Value; кривая строка — ошибка разбора.
pub(crate) fn classify_envelope(
	text: &str,
) -> Result<(String, serde_json::Value), crate::kick::api::KickError> {
	let envelope: PusherEnvelope = serde_json::from_str(text)
		.map_err(|err| crate::kick::api::KickError::Parse(format!("pusher-конверт: {err}")))?;

	let data = match envelope.data {
		serde_json::Value::String(inner) => serde_json::from_str::<serde_json::Value>(&inner)
			.map_err(|err| {
				crate::kick::api::KickError::Parse(format!("data-строка: {err}"))
			})?,
		other => other,
	};
	Ok((envelope.event, data))
}

/// Разбор сообщения чата → доменное событие (тесты Task 24).
pub(crate) fn map_message(
	data: &serde_json::Value,
	slug: &str,
	chatroom_id: u64,
) -> Result<ChatEvent, crate::kick::api::KickError> {
	let payload: ChatMessageData = serde_json::from_value(data.clone())
		.map_err(|err| crate::kick::api::KickError::Parse(format!("ChatMessageEvent: {err}")))?;

	let sender = payload.sender.unwrap_or_default();
	let identity_color = sender.identity.and_then(|identity| identity.color);

	let author = Author {
		id: sender.id.to_string(),
		login: sender.username.to_lowercase(),
		display: sender.username,
		badges: Vec::new(),
		color: identity_color,
	};

	// Родные эмодзи Kick: позиция → аннотация с прямым URL картинки
	// (рендер как у Twitch-нативов, решение пользователя 2026-12-18).
	let native: Vec<NativeEmote> = payload
		.emotes
		.iter()
		.filter_map(|emote| {
			let end = emote.position.checked_add(emote.name.chars().count())?;
			NativeEmote::new(emote.id.clone(), emote.position, end)
				.ok()
				.map(|annotation| {
					annotation
						.with_url(format!("https://files.kick.com/emotes/{}/fullimage", emote.id))
				})
		})
		.collect();

	let message = ChatMessage::new(Platform::Kick, slug, author, payload.content)
		.map_err(|err| crate::kick::api::KickError::Parse(format!("модель: {err}")))?
		.with_channel_id(chatroom_id.to_string())
		.with_native_emotes(native);

	Ok(ChatEvent::Message(message))
}

/// Разбор удаления → системное событие.
pub(crate) fn map_delete(
	data: &serde_json::Value,
	slug: &str,
) -> Result<ChatEvent, crate::kick::api::KickError> {
	let payload: DeleteMessageData = serde_json::from_value(data.clone())
		.map_err(|err| crate::kick::api::KickError::Parse(format!("DeleteMessageEvent: {err}")))?;
	let id = payload.message.map(|message| message.id).unwrap_or_default();
	Ok(ChatEvent::System {
		platform: Platform::Kick,
		channel: slug.to_owned(),
		text: format!("удалено сообщение ({id})"),
	})
}

/// Разбор подписки → системное событие.
pub(crate) fn map_subscription(
	data: &serde_json::Value,
	slug: &str,
) -> Result<ChatEvent, crate::kick::api::KickError> {
	let payload: SubscriptionData = serde_json::from_value(data.clone())
		.map_err(|err| crate::kick::api::KickError::Parse(format!("SubscriptionEvent: {err}")))?;
	let text = match payload.months {
		Some(months) => format!("{}: подписка на {months} мес.", payload.username),
		None => format!("{}: подписка", payload.username),
	};
	Ok(ChatEvent::System {
		platform: Platform::Kick,
		channel: slug.to_owned(),
		text,
	})
}

#[async_trait]
impl ChatTransport for KickChatTransport {
	async fn connect(&mut self, channel: &str) -> Result<(), TransportError> {
		if self.connected.is_some() {
			return Err(TransportError::AlreadyConnected(channel.to_owned()));
		}
		tracing::info!(channel = %channel, "[kick.connect] запрос подключения");

		let slug = channel.trim().to_lowercase();
		let chatroom_id = self
			.api
			.chatroom_id(&slug)
			.await
			.map_err(|err| {
				tracing::error!("[kick.connect] chatroom_id не получен: {err}");
				TransportError::Connection(err.to_string())
			})?;

		let (ws, _) = connect_async(PUSHER_URL)
			.await
			.map_err(|err| {
				tracing::error!("[kick.connect] WS не открылся: {err}");
				TransportError::Connection(format!("pusher: {err}"))
			})?;
		let (mut sink, mut stream) = ws.split();

		// Ждём pusher:connection_established (первое содержательное событие).
		let established = loop {
			let Some(frame) = stream.next().await else {
				return Err(TransportError::Connection(
					"pusher: поток закрыт до connection_established".to_owned(),
				));
			};
			let WsMessage::Text(text) = frame.map_err(|err| {
				TransportError::Connection(format!("pusher: {err}"))
			})? else {
				continue;
			};
			let (event, data) = classify_envelope(&text).map_err(|err| {
				TransportError::Connection(err.to_string())
			})?;
			match event.as_str() {
				"pusher:connection_established" => break data,
				"pusher:ping" => {
					let _ = sink.send(WsMessage::text(r#"{"event":"pusher:pong","data":{}}"#)).await;
				}
				other => {
					tracing::debug!(event = other, "[kick.connect] событие до established — пропущено");
				}
			}
		};
		let _ = established; // connection_id/таймауты на MVP не нужны

		let subscribe = serde_json::json!({
			"event": "pusher:subscribe",
			"data": {"auth": "", "channel": format!("chatrooms.{chatroom_id}.v2")},
		});
		sink.send(WsMessage::text(subscribe.to_string()))
			.await
			.map_err(|err| {
				tracing::error!("[kick.connect] subscribe не отправился: {err}");
				TransportError::Connection(format!("pusher subscribe: {err}"))
			})?;

		tracing::info!(
			chatroom_id,
			slug = %slug,
			"[kick.connect] подписка на chatrooms отправлена"
		);
		self.connected = Some(Connected {
			slug: slug.clone(),
			chatroom_id,
			sink,
			stream,
		});
		Ok(())
	}

	async fn disconnect(&mut self) -> Result<(), TransportError> {
		if let Some(state) = self.connected.take() {
			tracing::info!(slug = %state.slug, "[kick.connect] отключение");
			// Закрытие каналов split() при дропе закроет WS; явный Close
			// не обязателен — хаб пересоздаёт транспорт при необходимости.
		}
		Ok(())
	}

	async fn send(&mut self, text: &str) -> Result<(), TransportError> {
		tracing::debug!(len = text.len(), "[kick.transport] send вызван");
		// Future: отправка через официальный API (OAuth) — вне MVP.
		tracing::error!("[kick.transport] отправка не поддерживается до фазы авторизации");
		Err(TransportError::Unsupported)
	}

	async fn next_event(&mut self) -> Option<ChatEvent> {
		loop {
			let Some(state) = self.connected.as_mut() else {
				return None;
			};

			let frame = match state.stream.next().await {
				Some(frame) => frame,
				None => {
					tracing::warn!("[kick.transport] поток WS закрыт");
					self.connected = None;
					return None;
				}
			};

			let message = match frame {
				Ok(message) => message,
				Err(err) => {
					tracing::error!("[kick.transport] обрыв WS: {err}");
					self.connected = None;
					return None;
				}
			};
			// Binary/Ping/Pong от Pusher не встречаются — пропускаем.
			let WsMessage::Text(text) = message else {
				continue;
			};

			let (event, data) = match classify_envelope(&text) {
				Ok(parsed) => parsed,
				Err(err) => {
					tracing::warn!("[kick.transport] конверт не разобран: {err}");
					continue;
				}
			};

			match event.as_str() {
				"App\\Events\\ChatMessageEvent" => match map_message(&data, &state.slug, state.chatroom_id) {
					Ok(chat_event) => {
						tracing::debug!("[kick.transport] сообщение чата");
						return Some(chat_event);
					}
					Err(err) => tracing::warn!("[kick.transport] сообщение отбраковано: {err}"),
				},
				"App\\Events\\DeleteMessageEvent" => match map_delete(&data, &state.slug) {
					Ok(chat_event) => return Some(chat_event),
					Err(err) => tracing::warn!("[kick.transport] удаление не разобрано: {err}"),
				},
				"App\\Events\\SubscriptionEvent" => match map_subscription(&data, &state.slug) {
					Ok(chat_event) => return Some(chat_event),
					Err(err) => tracing::warn!("[kick.transport] подписка не разобрана: {err}"),
				},
				"pusher:ping" => {
					// Единственное разрешённое исходящее — pong.
					if let Err(err) = state
						.sink
						.send(WsMessage::text(r#"{"event":"pusher:pong","data":{}}"#))
						.await
					{
						tracing::error!("[kick.transport] pong не отправился: {err}");
						self.connected = None;
						return None;
					}
				}
				"pusher:pong" | "pusher:activity" => {
					tracing::debug!("[kick.transport] служебное событие {event}");
				}
				"pusher:connection_established" => {
					tracing::debug!("[kick.transport] повторный connection_established — пропущен");
				}
				other => {
					tracing::warn!(event = other, "[kick.transport] неизвестное событие — смена контракта?");
				}
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const CHAT_MESSAGE: &str = include_str!("tests/fixtures/kick-chat-message.json");
	const DELETE: &str = include_str!("tests/fixtures/kick-delete.json");
	const SUBSCRIPTION: &str = include_str!("tests/fixtures/kick-subscription.json");

	fn data_value(raw: &str) -> serde_json::Value {
		serde_json::from_str(raw).expect("фикстура валидна")
	}

	fn unwrap_message(event: &ChatEvent) -> (&str, &str, &crate::chat::models::Author) {
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		(message.channel(), message.text(), message.author())
	}

	#[test]
	fn envelope_event_and_data_extracted() {
		let raw = r#"{"event":"App\\Events\\ChatMessageEvent","channel":"chatrooms.410517.v2","data":"{\"content\":\"привет\",\"sender\":{\"id\":9,\"username\":\"Вася\"}}"}"#;
		let (event, data) = classify_envelope(raw).expect("конверт разбирается");
		assert!(event.contains("ChatMessageEvent"), "{event}");
		assert!(data["content"] == "привет", "{data}");

		// Форма 2 (наблюдение 2026-12-18 у Kick): data — готовый объект
		// (connection_established), а не строка.
		let raw_obj = r#"{"event":"pusher:connection_established","data":{"activity_timeout":30,"connection_id":"abc"}}"#;
		let (event_obj, data_obj) = classify_envelope(raw_obj).expect("конверт разбирается");
		assert_eq!(event_obj, "pusher:connection_established");
		assert_eq!(data_obj["connection_id"], "abc");
	}

	#[test]
	fn chat_message_maps_author_color_channel_id_and_native_emotes() {
		let event = map_message(&data_value(CHAT_MESSAGE), "xqc", 410_517).expect("событие");
		let (channel, text, author) = unwrap_message(&event);

		assert_eq!(channel, "xqc");
		assert_eq!(text, "emoteCool привет из кика");
		assert_eq!(author.display, "Вася");
		assert_eq!(author.login, "вася");
		assert_eq!(author.id, "9");
		assert_eq!(author.color.as_deref(), Some("#53FC18"));

		let ChatEvent::Message(message) = &event else { unreachable!() };
		assert_eq!(message.platform(), Platform::Kick);
		assert_eq!(message.channel_id(), Some("410517"));

		// Родные эмодзи: позиция + прямой URL картинки.
		let native = message.emotes();
		assert_eq!(native.len(), 1);
		assert_eq!((native[0].start, native[0].end), (0, 9));
		assert_eq!(
			native[0].url.as_deref(),
			Some("https://files.kick.com/emotes/emote-abc/fullimage")
		);
	}

	#[test]
	fn delete_maps_to_system_with_id() {
		let event = map_delete(&data_value(DELETE), "xqc").expect("событие");
		let text = system_text(&event);
		assert!(text.contains("удалено сообщение"), "{text}");
	}

	#[test]
	fn subscription_maps_months() {
		let event = map_subscription(&data_value(SUBSCRIPTION), "xqc").expect("событие");
		let text = system_text(&event);
		assert!(text.contains("подписка на 3 мес"), "{text}");
	}

	fn system_text(event: &ChatEvent) -> String {
		let ChatEvent::System { text, platform, .. } = event else {
			panic!("ожидали System");
		};
		assert_eq!(*platform, Platform::Kick);
		text.clone()
	}

	#[tokio::test]
	async fn send_is_unsupported_in_read_only_mvp() {
		let mut transport = KickChatTransport::with_api(KickApi::new());
		let err = transport.send("привет").await.unwrap_err();
		assert!(matches!(err, TransportError::Unsupported));
	}

	/// Сетевой пробник НОВОГО сокета Kick (websockets.kick.com) —
	/// проверка: пускает ли WAF WS-handshake и работает ли centrifuge-
	/// connect со статическим клиент-токеном. Запуск вручную:
	/// `cargo test kick_ws_probe -- --ignored --nocapture`
	#[test]
	#[ignore]
	fn kick_ws_probe() {
		let rt = tokio::runtime::Runtime::new().expect("runtime");
		rt.block_on(async {
			use tokio_tungstenite::tungstenite::http::Request;

			let url = "wss://websockets.kick.com/viewer/v1/connect";
			// Sec-WebSocket-Key — 16 случайных байт в base64 (RFC 6455);
			// для пробника фикс-значение достаточно.
			let request = Request::builder()
				.uri(url)
				.header("Host", "websockets.kick.com")
				.header("Connection", "Upgrade")
				.header("Upgrade", "websocket")
				.header("Sec-WebSocket-Version", "13")
				.header("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")
				.header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
				.header("Origin", "https://kick.com")
				.header("X-Client-Token", "e1393935a959b4020a4491574f6490129f678acdaa92760471263db43487f823")
				.body(())
				.expect("request builder");

			println!("PROBE: handshake {url}");
			let (ws, response) = match tokio_tungstenite::connect_async(request).await {
				Ok(result) => result,
				Err(err) => {
					println!("PROBE FAIL: handshake: {err}");
					return;
				}
			};
			println!(
				"PROBE OK: handshake принят, HTTP {}",
				response.status()
			);

			let (mut sink, mut stream) = ws.split();

			// Centrifugo connect со статическим клиент-токеном из бандла.
			let connect_msg = serde_json::json!({
				"connect": {
					"token": "e1393935a959b4020a4491574f6490129f678acdaa92760471263db43487f823",
					"name": "povly-stream",
					"version": "0.1.0",
				}
			});
			sink.send(WsMessage::text(connect_msg.to_string())).await.expect("send connect");

			// Читаем 6 секунд: connect-ответ → подписка на chatroom → пуш.
			let deadline = std::time::Instant::now() + Duration::from_secs(6);
			let mut subscribed = false;
			while std::time::Instant::now() < deadline {
				let Ok(Some(Ok(frame))) =
					tokio::time::timeout(Duration::from_millis(500), stream.next()).await
				else {
					continue;
				};
				let WsMessage::Text(text) = frame else { continue };
				let preview: String = text.chars().take(220).collect();
				println!("FRAME: {preview}");

				// Подписка после успешного connect (id 1 от сервера).
				if !subscribed && text.contains("\"connect\"") {
					subscribed = true;
					let subscribe = serde_json::json!({
						"subscribe": {"channel": "chatrooms.48852622.v2"}
					});
					sink.send(WsMessage::text(subscribe.to_string())).await.expect("send subscribe");
					println!("PROBE: подписка chatrooms.48852622.v2 отправлена");
				}
			}
			println!("PROBE DONE");
		});
	}

	/// Сетевой пробник кластеров Pusher (ключ Kick сменил кластер —
	/// наблюдение 2026-12-18). Запуск вручную:
	/// `cargo test pusher_cluster_probe -- --ignored --nocapture`
	#[test]
	#[ignore]
	fn pusher_cluster_probe() {
		let key = "32cbd69e4b950bf97679";
		let urls = [
			"wss://ws-us2.pusher.com",
			"wss://ws.pusher.com",
			"wss://ws-mt1.pusher.com",
			"wss://ws-eu.pusher.com",
			"wss://ws-ap1.pusher.com",
			"wss://ws-ap2.pusher.com",
			"wss://ws-sa1.pusher.com",
		];
		let rt = tokio::runtime::Runtime::new().expect("runtime");
		for base in urls {
			for suffix in ["", "?cluster=mt1", "?cluster=eu", "?cluster=us2"] {
				let url = format!("{base}/app/{key}{suffix}");
				let outcome = rt.block_on(async {
					match tokio_tungstenite::connect_async(&url).await {
						Ok((mut ws, _)) => {
							let first = tokio::time::timeout(
								std::time::Duration::from_secs(3),
								ws.next(),
							)
							.await;
							match first {
								Ok(Some(Ok(WsMessage::Text(text)))) => {
									format!("OPEN + {}", text.chars().take(80).collect::<String>())
								}
								Ok(Some(Ok(_))) => "OPEN + нетекстовый кадр".to_owned(),
								Ok(Some(Err(err))) => format!("OPEN + ошибка чтения: {err}"),
								Ok(None) => "OPEN + закрыт без кадров".to_owned(),
								Err(_) => "OPEN + таймаут чтения".to_owned(),
							}
						}
						Err(err) => match err {
							tokio_tungstenite::tungstenite::Error::Http(response) => format!(
								"HTTP {} {}",
								response.status(),
								String::from_utf8_lossy(response.body().as_deref().unwrap_or_default())
									.chars()
									.take(60)
									.collect::<String>()
							),
							other => format!("ошибка подключения: {other}"),
						},
					}
				});
				println!("{url} → {outcome}");
			}
		}
	}
}
