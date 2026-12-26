//! EventSub WebSocket-клиент Twitch — статусы «подозрительных» зрителей
//! (Task 18; контракты — `docs/integrations.md` §2.3, схема событий —
//! по типам библиотеки twurple, самой актуальной обёртке Twitch API).
//!
//! Протокол (см. §2.3): подключение `wss://eventsub.wss.twitch.tv/ws`
//! (актуальный URL; старый `eventsub-websockets.twitch.tv` устарел) →
//! первое сообщение `session_welcome` с `session_id` → **10 секунд** на
//! подписки `POST /helix/eventsub/subscriptions` (`transport.session_id`).
//! Далее: `notification` (событие), `keepalive`, `reconnect` (сервер
//! требует переподключение; replay потерянных событий нет), `revocation`,
//! `disconnect`. Наружу можно слать только `pong` — ответ на `ping`.
//! При обрыве — переподключение с backoff и повторная подписка.
//!
//! Подписки (scope `moderator:read:suspicious_users`, version `1`,
//! condition `broadcaster_user_id` + `moderator_user_id`):
//! - `channel.suspicious_user.message` — сообщение помеченного зрителя:
//!   `low_trust_status` (`no_treatment`/`active_monitoring`/`restricted`),
//!   `types` (`manually_added`/`ban_evader`/`banned_in_shared_channel`),
//!   `shared_ban_channel_ids` (список ID каналов общей сети, где зритель
//!   забанен — по нему считается число каналов!), `ban_evasion_evaluation`
//!   (`possible`/`likely`/`unknown`), текст сообщения;
//! - `channel.suspicious_user.update` — смена статуса модератором/Twitch.
//!
//! Это официальный максимум от Twitch: список/число каналов, где зритель
//! забанен **в общей сети shared chat**. Приватная база Chatterino+
//! (eblo.id) недоступна легально — ToS §11 + подпись подлинности клиента.
//!
//! Подписки создаются для каналов, где владелец токена — стример или
//! модератор (`moderator_user_id` — владелец токена, [`HelixClient::me`]);
//! 403 — канал «не наш»: WARN и пропуск.
//!
//! Логирование (требования задачи): `[twitch.eventsub]` INFO статус
//! WS/подписок; DEBUG события (тип, пользователь — без чувствительных
//! данных); ERROR обрывы/реконнект.

use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::sync::mpsc::Sender;
use tokio_tungstenite::{connect_async_with_config, tungstenite::Message as WsMessage};

use crate::twitch::helix::{HelixClient, HelixCredentials, HelixError};

/// Половинка WS-соединения для отправки (после `split()`): конкретный
/// тип вместо generic-bound — `?` требует `From<Sink::Error>`.
type WsSink = futures::stream::SplitSink<
	tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
	WsMessage,
>;

/// Половинка WS-соединения для чтения (после `split()`).
type WsStream = futures::stream::SplitStream<
	tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
>;

/// Актуальный адрес EventSub WebSocket (docs/integrations.md §2.3,
/// проверено 2026-12-11). keepalive 30с — пульс заметить рано.
const EVENTSUB_URL: &str = "wss://eventsub.wss.twitch.tv/ws?keepalive_timeout_seconds=30";
/// Базовый URL Helix (POST подписок).
// Ф4.8: единая константа — реэкспорт из helix.rs.
use crate::twitch::helix::HELIX_BASE;
/// Тип подписки: сообщение помеченного зрителя (несёт `shared_ban_channel_ids`).
const TYPE_MESSAGE: &str = "channel.suspicious_user.message";
/// Тип подписки: смена статуса зрителя.
const TYPE_UPDATE: &str = "channel.suspicious_user.update";
/// Версия обеих подписок.
const SUBSCRIPTION_VERSION: &str = "1";
/// Watchdog неактивности (Task 2): сервер обещает keepalive каждые 30 c
/// (параметр в EVENTSUB_URL); тишина 3 интервала подряд — соединение
/// считается мёртвым (NAT timeout, тихий обрыв): сессия падает и
/// переподключается через backoff.
const INACTIVITY_TIMEOUT: Duration = Duration::from_secs(90);

/// B9: таймаут WS-подключения — зависание DNS/TLS не подвешивает сессию
/// без backoff-тика.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Чтение следующего кадра WS с watchdog неактивности (Task 2):
/// тишина дольше timeout — соединение считается мёртвым. Ok(None) —
/// поток закрыт сервером; Err — WS-ошибка или срабатывание watchdog.
async fn next_frame_with_watchdog<S>(
	stream: &mut S,
	timeout: Duration,
) -> Result<Option<WsMessage>, EventSubError>
where
	S: futures::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
	match tokio::time::timeout(timeout, stream.next()).await {
		Ok(Some(frame)) => frame
			.map(Some)
			.map_err(|err| EventSubError::Ws(format!("{err}"))),
		Ok(None) => Ok(None),
		Err(_elapsed) => {
			tracing::warn!(
				"[twitch.eventsub] нет кадров {timeout:?} — watchdog неактивности, переподключение"
			);
			Err(EventSubError::Ws(format!(
				"нет кадров {timeout:?} — watchdog неактивности (сервер обещает keepalive 30 c)"
			)))
		}
	}
}

/// Ошибки EventSub-модуля.
#[derive(Debug, thiserror::Error)]
pub enum EventSubError {
	#[error("WebSocket error: {0}")]
	Ws(String),
	#[error("subscription {subscription} rejected (HTTP {status}): {body}")]
	Subscribe {
		status: u16,
		subscription: String,
		body: String,
	},
	#[error("failed to parse the EventSub frame: {0}")]
	Parse(String),
}

/// B9: WS-подключение с таймаутом: зависание DNS/TLS даёт Err за
/// предел, а не вечное «подключается…».
async fn connect_ws_with_timeout(
	url: &str,
	timeout: Duration,
) -> Result<(WsSink, WsStream), EventSubError> {
	match tokio::time::timeout(
		timeout,
		connect_async_with_config(url, Some(crate::infrastructure::ws::ws_config()), false),
	)
	.await
	{
		Ok(Ok((ws, _))) => Ok(ws.split()),
		Ok(Err(err)) => Err(EventSubError::Ws(format!("подключение: {err}"))),
		Err(_) => {
			tracing::error!(url, timeout = ?timeout, "[twitch.eventsub] таймаут WS-подключения");
			Err(EventSubError::Ws("таймаут подключения".to_owned()))
		}
	}
}

/// Официальный статус «подозрительного» зрителя — то, что знает Twitch
/// о пользователе в момент его сообщения в нашем канале. Доменное
/// представление данных `channel.suspicious_user.*`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuspiciousStatus {
	/// Twitch user id — ключ в состоянии приложения.
	pub user_id: String,
	pub user_login: String,
	pub user_name: String,
	/// Канал, в котором пришло событие (login).
	pub broadcaster_login: String,
	/// `no_treatment` / `active_monitoring` / `restricted` (строкой —
	/// Twitch может добавить новые значения; карточка показывает как есть).
	pub low_trust_status: String,
	/// Метки: `manually_added` / `ban_evader` / `banned_in_shared_channel`.
	pub types: Vec<String>,
	/// Число каналов общей сети (shared chat), где зритель забанен.
	pub shared_ban_channels: usize,
	/// Оценка бан-евазии Twitch: `possible` / `likely` / `unknown`.
	pub ban_evasion_evaluation: String,
	/// Текст сообщения, при котором пришло событие (для истории карточки).
	pub message_text: Option<String>,
}

/// `payload` кадра WebSocket: содержимое зависит от `message_type` —
/// разбирается в месте (welcome/notification) через serde_json::Value.
#[derive(Debug, Deserialize)]
struct WsFrame {
	metadata: FrameMetadata,
	#[serde(default)]
	payload: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct FrameMetadata {
	message_type: String,
	#[serde(default)]
	message_timestamp: String,
}

/// `payload` `session_welcome`: идентификатор сессии для подписок.
#[derive(Debug, Deserialize)]
struct WelcomePayload {
	session: SessionInfo,
}

#[derive(Debug, Deserialize)]
struct SessionInfo {
	id: String,
}

/// `payload` `notification`: какая подписка сработала + само событие.
#[derive(Debug, Deserialize)]
struct NotificationPayload {
	subscription: SubscriptionInfo,
	#[serde(default)]
	event: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct SubscriptionInfo {
	#[serde(rename = "type")]
	kind: String,
	/// Версия подписки — часть контракта EventSub (логи диагностики —
	/// фаза авторизации).
	#[allow(dead_code)]
	#[serde(default)]
	version: String,
}

/// `payload.event` `channel.suspicious_user.message` (v1).
/// Незнакомые поля serde отбрасывает; отсутствующие — дефолты: Twitch
/// расширяет схему, старые клиенты не должны падать.
#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct SuspiciousMessagePayload {
	#[serde(rename = "broadcaster_user_login", default)]
	pub(crate) broadcaster_login: String,
	#[serde(rename = "user_id", default)]
	pub(crate) user_id: String,
	#[serde(rename = "user_login", default)]
	pub(crate) user_login: String,
	#[serde(rename = "user_name", default)]
	pub(crate) user_name: String,
	#[serde(default)]
	pub(crate) low_trust_status: String,
	/// ID каналов общей сети, где зритель забанен; `null` — таких нет.
	#[serde(rename = "shared_ban_channel_ids", default)]
	pub(crate) shared_ban_channel_ids: Option<Vec<String>>,
	#[serde(default)]
	pub(crate) types: Vec<String>,
	#[serde(rename = "ban_evasion_evaluation", default)]
	pub(crate) ban_evasion_evaluation: String,
	#[serde(default)]
	pub(crate) message: Option<MessageTextPayload>,
}

/// Текст сообщения помеченного зрителя (`payload.event.message`).
#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct MessageTextPayload {
	#[serde(default)]
	pub(crate) text: String,
}

/// `payload.event` `channel.suspicious_user.update` (v1): смена статуса.
#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct SuspiciousUpdatePayload {
	#[serde(rename = "broadcaster_user_login", default)]
	pub(crate) broadcaster_login: String,
	#[serde(rename = "user_id", default)]
	pub(crate) user_id: String,
	#[serde(rename = "user_login", default)]
	pub(crate) user_login: String,
	#[serde(rename = "user_name", default)]
	pub(crate) user_name: String,
	#[serde(default)]
	pub(crate) low_trust_status: String,
}

impl From<SuspiciousMessagePayload> for SuspiciousStatus {
	fn from(payload: SuspiciousMessagePayload) -> Self {
		Self {
			shared_ban_channels: payload.shared_ban_channel_ids.map_or(0, |ids| ids.len()),
			message_text: payload.message.map(|message| message.text),
			user_id: payload.user_id,
			user_login: payload.user_login,
			user_name: payload.user_name,
			broadcaster_login: payload.broadcaster_login,
			low_trust_status: payload.low_trust_status,
			types: payload.types,
			ban_evasion_evaluation: payload.ban_evasion_evaluation,
		}
	}
}

impl From<SuspiciousUpdatePayload> for SuspiciousStatus {
	fn from(payload: SuspiciousUpdatePayload) -> Self {
		Self {
			user_id: payload.user_id,
			user_login: payload.user_login,
			user_name: payload.user_name,
			broadcaster_login: payload.broadcaster_login,
			low_trust_status: payload.low_trust_status,
			types: Vec::new(),
			shared_ban_channels: 0,
			ban_evasion_evaluation: String::new(),
			message_text: None,
		}
	}
}

/// Классификация входящего кадра — чистая функция ради тестов (Task 20).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum IncomingFrame {
	/// `session_welcome` — идентификатор сессии для подписок.
	Welcome(String),
	/// `notification` — тип подписки + событие.
	Notification {
		kind: String,
		event: serde_json::Value,
	},
	/// `reconnect` — сервер требует переподключение (новая сессия).
	Reconnect,
	/// `revocation` — подписка отозвана (scope/модератор lost).
	Revocation,
	/// `keepalive` — пульс.
	Keepalive,
	/// `ping` — обязан ответить `pong` с тем же timestamp.
	Ping {
		timestamp: String,
	},
	/// `disconnect` — сервер закрыл соединение с причиной.
	Disconnect(String),
	Other(String),
}

/// Разобрать текстовый кадр WS в действие. Ошибка — только кривой JSON:
/// незнакомые message_type — `Other` (WARN на месте вызова).
pub(crate) fn classify_frame(text: &str) -> Result<IncomingFrame, EventSubError> {
	let frame: WsFrame =
		serde_json::from_str(text).map_err(|err| EventSubError::Parse(format!("{err}")))?;

	match frame.metadata.message_type.as_str() {
		"session_welcome" => {
			let payload: WelcomePayload = serde_json::from_value(frame.payload)
				.map_err(|err| EventSubError::Parse(format!("session_welcome: {err}")))?;
			Ok(IncomingFrame::Welcome(payload.session.id))
		}
		"notification" => {
			let payload: NotificationPayload = serde_json::from_value(frame.payload)
				.map_err(|err| EventSubError::Parse(format!("notification: {err}")))?;
			Ok(IncomingFrame::Notification {
				kind: payload.subscription.kind,
				event: payload.event,
			})
		}
		"reconnect" => Ok(IncomingFrame::Reconnect),
		"revocation" => Ok(IncomingFrame::Revocation),
		"keepalive" => Ok(IncomingFrame::Keepalive),
		"ping" => Ok(IncomingFrame::Ping {
			timestamp: frame.metadata.message_timestamp,
		}),
		"disconnect" => {
			let reason = frame
				.payload
				.get("disconnect_reason")
				.and_then(|value| value.as_str())
				.unwrap_or("")
				.to_owned();
			Ok(IncomingFrame::Disconnect(reason))
		}
		other => Ok(IncomingFrame::Other(other.to_owned())),
	}
}

/// Разобрать `event` подписки message → доменный статус.
pub(crate) fn parse_message_event(
	event: &serde_json::Value,
) -> Result<SuspiciousStatus, EventSubError> {
	let payload: SuspiciousMessagePayload = serde_json::from_value(event.clone())
		.map_err(|err| EventSubError::Parse(format!("suspicious_user.message: {err}")))?;
	Ok(SuspiciousStatus::from(payload))
}

/// Разобрать `event` подписки update → доменный статус.
pub(crate) fn parse_update_event(
	event: &serde_json::Value,
) -> Result<SuspiciousStatus, EventSubError> {
	let payload: SuspiciousUpdatePayload = serde_json::from_value(event.clone())
		.map_err(|err| EventSubError::Parse(format!("suspicious_user.update: {err}")))?;
	Ok(SuspiciousStatus::from(payload))
}

/// EventSub-клиент: WS-соединение + POST подписок под токеном владельца
/// (`moderator_user_id` = владелец, см. [`HelixClient::me`]).
/// [`EventSubClient::run`] живёт вечно (реконнекты внутри) — спавнить
/// в tokio-задаче; статусы уходят в `mpsc::Sender`.
pub struct EventSubClient {
	http: reqwest::Client,
	credentials: HelixCredentials,
	moderator_id: String,
}

impl EventSubClient {
	/// Клиент поверх общего HTTP и учётных данных; `moderator_id` —
	/// Twitch user id владельца токена ([`HelixClient::me`]).
	pub fn new(http: reqwest::Client, credentials: HelixCredentials, moderator_id: String) -> Self {
		Self {
			http,
			credentials,
			moderator_id,
		}
	}

	/// Вечный цикл: сессия → (обрыв/reconnect) → backoff → снова.
	/// Список каналов (Twitch user id broadcaster'ов) фиксирован на
	/// момент запуска — при подключении новых каналов задача пересоздаётся
	/// точкой выше (MVP; см. примечание в карточке Task 19).
	pub async fn run(&self, broadcaster_ids: Vec<String>, events: Sender<SuspiciousStatus>) {
		let mut backoff_secs = 1u64;
		loop {
			tracing::info!(
				channels = broadcaster_ids.len(),
				"[twitch.eventsub] запуск сессии (keepalive 30с)"
			);
			match self.session(&broadcaster_ids, &events).await {
				Ok(()) => backoff_secs = 1,
				Err(err) => {
					tracing::error!("[twitch.eventsub] сессия упала: {err}");
				}
			}
			tracing::warn!("[twitch.eventsub] переподключение через {backoff_secs}с");
			tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
			backoff_secs = (backoff_secs * 2).min(30);
		}
	}

	/// Одна WS-сессия: welcome → подписки → чтение кадров. `Ok(())` —
	/// сервер попросил reconnect/disconnect либо приёмник событий закрыт.
	async fn session(
		&self,
		broadcaster_ids: &[String],
		events: &Sender<SuspiciousStatus>,
	) -> Result<(), EventSubError> {
		let (mut sink, mut stream) = connect_ws_with_timeout(EVENTSUB_URL, CONNECT_TIMEOUT).await?;
		tracing::debug!("[twitch.eventsub] WS подключён");

		// 1. Ждём welcome (ping по пути отвечаем): 10 секунд на подписки.
		// Watchdog (Task 2): тишина до welcome — мёртвое соединение.
		let session_id = loop {
			let frame = next_frame_with_watchdog(&mut stream, INACTIVITY_TIMEOUT)
				.await?
				.ok_or_else(|| EventSubError::Ws("поток закрыт до welcome".to_owned()))?;
			match frame {
				WsMessage::Text(text) => match classify_frame(&text)? {
					IncomingFrame::Welcome(id) => break id,
					IncomingFrame::Ping { timestamp } => {
						self.pong(&mut sink, &timestamp).await?;
					}
					other => {
						tracing::debug!("[twitch.eventsub] кадр до welcome: {other:?}");
					}
				},
				other => tracing::debug!("[twitch.eventsub] не-текстовый кадр: {other:?}"),
			}
		};
		tracing::info!("[twitch.eventsub] сессия открыта: {session_id}");

		// 2. Подписки на оба типа для каждого канала. 403 — канал «не наш»:
		// WARN и пропускаем (остальные каналы живут).
		for broadcaster_id in broadcaster_ids {
			for sub_type in [TYPE_MESSAGE, TYPE_UPDATE] {
				if let Err(err) = self.subscribe(&session_id, sub_type, broadcaster_id).await {
					tracing::warn!("[twitch.eventsub] подписка пропущена: {err}");
				}
			}
		}

		// 3. Чтение кадров до reconnect/disconnect/закрытия приёмника.
		// Watchdog (Task 2): тишина дольше INACTIVITY_TIMEOUT — Err →
		// сессия падает → run() переподключается с backoff.
		loop {
			let Some(frame) = next_frame_with_watchdog(&mut stream, INACTIVITY_TIMEOUT).await?
			else {
				break;
			};
			let WsMessage::Text(text) = frame else {
				continue;
			};

			match classify_frame(&text)? {
				IncomingFrame::Welcome(id) => {
					tracing::debug!("[twitch.eventsub] повторный welcome: {id}");
				}
				IncomingFrame::Notification { kind, event } => {
					if !self.dispatch_notification(&kind, &event, events).await {
						// B8: приёмник закрыт — сессия больше не нужна:
						// вежливый Close и завершение (как при Reconnect).
						let _ = sink.send(WsMessage::Close(None)).await;
						return Ok(());
					}
				}
				IncomingFrame::Ping { timestamp } => self.pong(&mut sink, &timestamp).await?,
				IncomingFrame::Keepalive => {
					tracing::debug!("[twitch.eventsub] keepalive");
				}
				IncomingFrame::Reconnect => {
					tracing::info!("[twitch.eventsub] сервер просит reconnect — новая сессия");
					// Task 11: штатный Close вместо RST.
					let _ = sink.send(WsMessage::Close(None)).await;
					return Ok(());
				}
				IncomingFrame::Revocation => {
					// Подписки отозваны (например, потерян scope): пересоздадим
					// их в следующей сессии — наружу как обычный разрыв.
					tracing::warn!("[twitch.eventsub] подписка отозвана сервером");
					let _ = sink.send(WsMessage::Close(None)).await;
					return Ok(());
				}
				IncomingFrame::Disconnect(reason) => {
					tracing::warn!("[twitch.eventsub] disconnect: {reason}");
					// Task 11: вежливый Close навстречу закрывающемуся серверу.
					let _ = sink.send(WsMessage::Close(None)).await;
					return Ok(());
				}
				IncomingFrame::Other(kind) => {
					tracing::warn!(kind, "[twitch.eventsub] неизвестный message_type");
				}
			}
		}

		tracing::warn!("[twitch.eventsub] поток WS закрылся");
		Ok(())
	}

	/// Отправка `pong` — единственное разрешённое исходящее сообщение.
	async fn pong(&self, sink: &mut WsSink, timestamp: &str) -> Result<(), EventSubError> {
		let pong = serde_json::json!({
			"metadata": {
				"message_type": "pong",
				"message_timestamp": timestamp,
			},
			"payload": {},
		});
		sink.send(WsMessage::text(pong.to_string()))
			.await
			.map_err(|err| EventSubError::Ws(format!("pong: {err}")))
	}

	/// Маршрутизация `notification` по типу подписки → доменный статус
	/// → в канал событий. Возвращает `false`, если приёмник закрыт —
	/// сессия больше не нужна (B8: раньше это был debug-лог, и мёртвая
	/// WS-сессия с живыми подписками продолжала жить).
	async fn dispatch_notification(
		&self,
		kind: &str,
		event: &serde_json::Value,
		events: &Sender<SuspiciousStatus>,
	) -> bool {
		let parsed = match kind {
			TYPE_MESSAGE => parse_message_event(event),
			TYPE_UPDATE => parse_update_event(event),
			other => {
				tracing::debug!(
					subscription = other,
					"[twitch.eventsub] чужая подписка — пропущена"
				);
				return true;
			}
		};

		let status = match parsed {
			Ok(status) => status,
			Err(err) => {
				tracing::warn!("[twitch.eventsub] событие не разобрано: {err}");
				return true;
			}
		};

		tracing::debug!(
			user = %status.user_login,
			broadcaster = %status.broadcaster_login,
			low_trust = %status.low_trust_status,
			shared_bans = status.shared_ban_channels,
			"[twitch.eventsub] suspicious-событие"
		);

		deliver_status(events, status).await
	}

	/// `POST /helix/eventsub/subscriptions`: websocket-транспорт с
	/// `session_id`. 202 — создана; 409 — уже существует (не ошибка);
	/// 403 — владелец токена не модератор канала.
	async fn subscribe(
		&self,
		session_id: &str,
		sub_type: &str,
		broadcaster_id: &str,
	) -> Result<(), EventSubError> {
		let body = serde_json::json!({
			"type": sub_type,
			"version": SUBSCRIPTION_VERSION,
			"condition": {
				"broadcaster_user_id": broadcaster_id,
				"moderator_user_id": self.moderator_id,
			},
			"transport": {
				"method": "websocket",
				"session_id": session_id,
			},
		});

		let response = self
			.http
			.post(format!("{HELIX_BASE}/helix/eventsub/subscriptions"))
			.header("Client-Id", self.credentials.client_id())
			.header(
				"Authorization",
				format!("Bearer {}", self.credentials.token()),
			)
			.json(&body)
			.send()
			.await
			.map_err(|err| EventSubError::Ws(format!("POST подписки: {err}")))?;

		let status = response.status().as_u16();
		// Task 12: тело ошибки — диагностика 4xx/5xx подписки; не глотаем.
		let text = match response.text().await {
			Ok(text) => text,
			Err(err) => {
				tracing::warn!("[twitch.eventsub] тело ошибки подписки не прочитано: {err}");
				String::new()
			}
		};

		match status {
			// Подписка создана; total_cost из тела не нужен (лимиты считаем грубо).
			202 => {
				tracing::info!(
					subscription = sub_type,
					broadcaster = broadcaster_id,
					"[twitch.eventsub] подписка создана"
				);
				Ok(())
			}
			// Уже есть с прошлой сессии — норма.
			409 => {
				tracing::debug!(
					subscription = sub_type,
					broadcaster = broadcaster_id,
					"[twitch.eventsub] подписка уже существует"
				);
				Ok(())
			}
			// Токен без scope или владелец не модератор канала.
			401 | 403 => {
				let fragment: String = text.chars().take(200).collect();
				tracing::warn!(
					subscription = sub_type,
					broadcaster = broadcaster_id,
					status,
					body = %fragment,
					"[twitch.eventsub] нет прав на подписку (нужен scope moderator:read:suspicious_users и роль модератора)"
				);
				Err(EventSubError::Subscribe {
					status,
					subscription: sub_type.to_owned(),
					body: fragment,
				})
			}
			_ => {
				let fragment: String = text.chars().take(200).collect();
				tracing::error!(
					subscription = sub_type,
					broadcaster = broadcaster_id,
					status,
					body = %fragment,
					"[twitch.eventsub] подписка не создана"
				);
				Err(EventSubError::Subscribe {
					status,
					subscription: sub_type.to_owned(),
					body: fragment,
				})
			}
		}
	}
}

/// Доставка статуса в канал приёмника. `false` — приёмник закрыт:
/// сессия завершается (B8). WARN — смена состояния, полезна для
/// диагностики.
async fn deliver_status(events: &Sender<SuspiciousStatus>, status: SuspiciousStatus) -> bool {
	match events.send(status).await {
		Ok(()) => true,
		Err(err) => {
			tracing::warn!("[twitch.eventsub] приёмник событий закрыт — сессия завершается: {err}");
			false
		}
	}
}

/// Хелпер для точки сборки (Task 19): клиент Helix + id владельца токена
/// одним вызовом. `Err` — токена нет/он невалиден: EventSub недоступен,
/// приложение живёт без него (деградация карточки). Один http-клиент
/// делится между Helix-запросами и WS/POST-задачами EventSub.
pub async fn discover(
	http: reqwest::Client,
	credentials: HelixCredentials,
) -> Result<EventSubClient, HelixError> {
	let helix = HelixClient::with_client(http.clone(), credentials.clone());
	let me = helix.me().await?;
	Ok(EventSubClient::new(http, credentials, me.id))
}

#[cfg(test)]
mod tests {
	use super::*;

	const WELCOME: &str = include_str!("tests/fixtures/eventsub-welcome.json");
	const MESSAGE: &str = include_str!("tests/fixtures/eventsub-notification-suspicious.json");
	const UPDATE: &str = include_str!("tests/fixtures/eventsub-notification-update.json");
	const PING: &str = include_str!("tests/fixtures/eventsub-ping.json");

	#[tokio::test]
	async fn ws_connect_timeout_fires_on_silent_server() {
		// B9: тихий loopback-сервер (TCP принимает, хендшейк не отвечает) —
		// подключение даёт Err за таймаут, не висит навсегда.
		let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("порт");
		let addr = listener.local_addr().expect("addr");
		std::thread::spawn(move || {
			// Принимаем соединение и молчим — WS-хендшейк зависает.
			if let Ok((_socket, _)) = listener.accept() {
				std::thread::sleep(Duration::from_secs(5));
			}
		});
		let started = std::time::Instant::now();
		let result =
			connect_ws_with_timeout(&format!("ws://{addr}/"), Duration::from_millis(300)).await;
		assert!(result.is_err(), "зависание → Err");
		assert!(started.elapsed() < Duration::from_secs(2), "не висим");
	}

	#[test]
	fn welcome_yields_session_id() {
		match classify_frame(WELCOME).expect("welcome разбирается") {
			IncomingFrame::Welcome(id) => assert_eq!(id, "AQoquFH8S1GmQ8EXAMPLE"),
			other => panic!("ожидали Welcome, получено {other:?}"),
		}
	}

	#[test]
	fn ping_carries_timestamp_for_pong() {
		match classify_frame(PING).expect("ping разбирается") {
			IncomingFrame::Ping { timestamp } => {
				assert_eq!(timestamp, "2026-12-18T10:00:35Z");
			}
			other => panic!("ожидали Ping, получено {other:?}"),
		}
	}

	#[test]
	fn lifecycle_frames_are_classified() {
		let reconnect =
			r#"{"metadata":{"message_type":"reconnect","message_timestamp":""},"payload":{}}"#;
		let revocation =
			r#"{"metadata":{"message_type":"revocation","message_timestamp":""},"payload":{}}"#;
		let keepalive =
			r#"{"metadata":{"message_type":"keepalive","message_timestamp":""},"payload":{}}"#;

		assert_eq!(classify_frame(reconnect).unwrap(), IncomingFrame::Reconnect);
		assert_eq!(
			classify_frame(revocation).unwrap(),
			IncomingFrame::Revocation
		);
		assert_eq!(classify_frame(keepalive).unwrap(), IncomingFrame::Keepalive);
	}

	#[test]
	fn suspicious_message_maps_counts_and_types() {
		match classify_frame(MESSAGE).expect("notification разбирается") {
			IncomingFrame::Notification { kind, event } => {
				assert_eq!(kind, TYPE_MESSAGE);
				let status = parse_message_event(&event).expect("event разбирается");

				assert_eq!(status.user_id, "42");
				assert_eq!(status.user_login, "viewer42");
				assert_eq!(status.broadcaster_login, "povly");
				assert_eq!(status.low_trust_status, "active_monitoring");
				// Число каналов = длина shared_ban_channel_ids (запрос
				// пользователя: «получить количество каналов где забанен»).
				assert_eq!(status.shared_ban_channels, 3);
				assert!(status.types.contains(&"ban_evader".to_owned()));
				assert!(
					status
						.types
						.contains(&"banned_in_shared_channel".to_owned())
				);
				assert_eq!(status.ban_evasion_evaluation, "likely");
				assert_eq!(status.message_text.as_deref(), Some("привет чат"));
			}
			other => panic!("ожидали Notification, получено {other:?}"),
		}
	}

	#[tokio::test]
	async fn closed_receiver_signals_session_end() {
		// B8: закрытый приёмник — сигнал завершить сессию (false), а не
		// debug-лог с продолжающейся мёртвой сессией.
		let build_status = || {
			let IncomingFrame::Notification { event, .. } =
				classify_frame(MESSAGE).expect("notification разбирается")
			else {
				panic!("ожидали Notification");
			};
			parse_message_event(&event).expect("event разбирается")
		};

		let (tx, _rx) = tokio::sync::mpsc::channel::<SuspiciousStatus>(8);
		assert!(
			deliver_status(&tx, build_status()).await,
			"живой приёмник → true"
		);

		let (tx, rx) = tokio::sync::mpsc::channel::<SuspiciousStatus>(8);
		drop(rx);
		assert!(
			!deliver_status(&tx, build_status()).await,
			"закрытый приёмник → false"
		);
	}

	#[test]
	fn update_maps_restricted_status_without_message() {
		match classify_frame(UPDATE).expect("notification разбирается") {
			IncomingFrame::Notification { kind, event } => {
				assert_eq!(kind, TYPE_UPDATE);
				let status = parse_update_event(&event).expect("event разбирается");

				assert_eq!(status.low_trust_status, "restricted");
				assert_eq!(status.shared_ban_channels, 0);
				assert_eq!(status.types, Vec::<String>::new());
				assert_eq!(status.message_text, None);
			}
			other => panic!("ожидали Notification, получено {other:?}"),
		}
	}

	#[test]
	fn unknown_message_type_falls_to_other() {
		let raw = r#"{"metadata":{"message_type":"загадка","message_timestamp":""},"payload":{}}"#;
		match classify_frame(raw).expect("кадр разбирается") {
			IncomingFrame::Other(kind) => assert_eq!(kind, "загадка"),
			other => panic!("ожидали Other, получено {other:?}"),
		}
	}

	#[test]
	fn broken_json_is_parse_error() {
		assert!(classify_frame("{битый json").is_err());
	}

	#[tokio::test]
	async fn watchdog_fires_on_silent_connection() {
		// Task 2: соединение, которое молчит (NAT timeout, тихий обрыв),
		// не должно блокировать чтение навсегда.
		let mut stream =
			futures::stream::pending::<Result<WsMessage, tokio_tungstenite::tungstenite::Error>>();
		let started = std::time::Instant::now();
		let err = next_frame_with_watchdog(&mut stream, Duration::from_millis(50))
			.await
			.expect_err("watchdog обязан сработать");
		assert!(err.to_string().contains("watchdog"), "текст ошибки: {err}");
		assert!(started.elapsed() >= Duration::from_millis(45));
	}

	#[tokio::test]
	async fn watchdog_passes_frames_through() {
		// Живой поток: кадры проходят, закрытие — Ok(None), не ошибка.
		let mut stream = futures::stream::iter(vec![Ok(WsMessage::text("{}"))]);
		let frame = next_frame_with_watchdog(&mut stream, Duration::from_secs(1))
			.await
			.expect("кадр должен пройти через watchdog");
		assert!(matches!(frame, Some(WsMessage::Text(_))));

		let frame = next_frame_with_watchdog(&mut stream, Duration::from_secs(1))
			.await
			.expect("закрытие потока — не ошибка");
		assert!(frame.is_none());
	}

	#[test]
	fn missing_fields_use_defaults() {
		// Twitch расширяет схему: событие без дополнительных полей должно
		// разбираться с дефолтами, а не падать.
		let raw = r#"{
			"metadata": {"message_type": "notification", "message_timestamp": ""},
			"payload": {
				"subscription": {"type": "channel.suspicious_user.update"},
				"event": {"user_id": "1", "user_login": "u", "user_name": "U",
					"broadcaster_user_login": "b"}
			}
		}"#;
		match classify_frame(raw).expect("кадр разбирается") {
			IncomingFrame::Notification { kind, event } => {
				assert_eq!(kind, TYPE_UPDATE);
				let status = parse_update_event(&event).expect("event разбирается");
				assert_eq!(status.low_trust_status, "", "нет поля — пустая строка");
			}
			other => panic!("ожидали Notification, получено {other:?}"),
		}
	}
}
