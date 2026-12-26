//! `GoodGameChatTransport` — адаптер порта `ChatTransport` на WS v2
//! GoodGame (чтение гостем; сверено живыми пробами 2026-12-25 —
//! `docs/research/goodgame-chat-api.md`).
//!
//! Подключение: REST `getchannelstatus?id={key}` → числовой `channel_id`
//! → `wss://chat-1.goodgame.ru/chat2/` → `welcome` (protocolVersion 2) →
//! `join {channel_id}` → `success_join` (`channel_key` — каноническое имя).
//!
//! Обслуживание: сервер сам присылает `channel_counters` регулярно —
//! клиентского ping нет; кадры засчитываются как активность. Тишина
//! дольше [`INACTIVITY_TIMEOUT`] — watchdog обрывает связь
//! (`next_event → None` → хаб переподключает с backoff, контракт порта).
//! `join` несуществующего id платформа НЕ отклоняет (проба) — валидация
//! канала на REST-резолве (`api.rs`, пустой `<root/>`).
//!
//! Реконнект с backoff — на стороне хаба: обрыв WS → `None` → хаб
//! пересоздаёт транспорт из фабрики.
//!
//! Логирование: `[gg.connect]` INFO фазы подключения; DEBUG события
//! (тип кадра); ERROR обрывы; WARN смена контракта (неизвестный кадр).

use std::collections::VecDeque;
use std::time::Duration;

use async_trait::async_trait;
use futures::{SinkExt, StreamExt};
use serde_json::json;
use tokio_tungstenite::{
	connect_async,
	tungstenite::{Message as WsMessage, client::IntoClientRequest, http::HeaderValue},
};

use crate::chat::models::{Author, Badge, BadgeImage, BadgeKind, ChatEvent, ChatMessage, Platform};
use crate::chat::transport::{ChatTransport, TransportError};
use crate::goodgame::api::{GoodGameApi, GoodGameError};
use crate::goodgame::models::{Frame, GgJoinData, GgMessageData};

/// WS-эндпоинт чата GoodGame (v2; v1 `chat.goodgame.ru/chat/websocket` — deprecated).
const WS_URL: &str = "wss://chat-1.goodgame.ru/chat2/";
/// Браузерный UA для WS-handshake (эмпирика kick/vk).
// Ф4.3: единая браузерная UA — реэкспорт из infrastructure::http.
use crate::infrastructure::http::BROWSER_UA;
/// Таймаут ожидания кадра в хендшейке (welcome/join).
const HANDSHAKE_FRAME_TIMEOUT: Duration = Duration::from_secs(15);

/// B9: таймаут WS-подключения — зависание DNS/TLS не подвешивает
/// «подключается…» без backoff-тика.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Watchdog неактивности: сервер присылает `channel_counters` регулярно
/// (проба 2026-12-25); тишина дольше порога — соединение мёртвое.
const INACTIVITY_TIMEOUT: Duration = Duration::from_secs(90);

/// Половинка WS для отправки (join/unjoin/pong) после `split()`.
type WsSink = futures::stream::SplitSink<
	tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
	WsMessage,
>;

/// Половинка WS для чтения.
type WsStream = futures::stream::SplitStream<
	tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
>;

/// Исход чтения кадра с watchdog.
enum FrameOrTimeout {
	Frame(Result<WsMessage, tokio_tungstenite::tungstenite::Error>),
	/// Поток закрыт сервером.
	Closed,
	/// Тишина дольше порога — соединение мёртвое.
	Timeout,
}

/// Чтение следующего кадра WS с watchdog неактивности.
async fn next_frame_with_watchdog<S>(stream: &mut S, timeout: Duration) -> FrameOrTimeout
where
	S: futures::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
	match tokio::time::timeout(timeout, stream.next()).await {
		Ok(Some(frame)) => FrameOrTimeout::Frame(frame),
		Ok(None) => FrameOrTimeout::Closed,
		Err(_elapsed) => {
			tracing::warn!(
				"[gg.transport] нет кадров {timeout:?} — watchdog неактивности, обрываем связь"
			);
			FrameOrTimeout::Timeout
		}
	}
}

/// Подключённое состояние.
struct Connected {
	/// Имя канала, как ввёл пользователь (нормализованное) — ключ сообщений.
	key: String,
	/// Канонический ключ из `success_join` (`channel_key`).
	channel_key: String,
	/// Числовой id канала (join).
	channel_id: u64,
	sink: WsSink,
	stream: WsStream,
	/// События, прилетевшие между `join` и `success_join` (handshake).
	pending: VecDeque<ChatEvent>,
}

/// Транспорт GoodGame.
pub struct GoodGameChatTransport {
	api: Option<GoodGameApi>,
	/// Ошибка сборки REST-клиента: connect() сразу даёт Err (Task 12).
	init_error: Option<TransportError>,
	connected: Option<Connected>,
}

impl GoodGameChatTransport {
	/// Новый транспорт со своей сборкой REST-клиента (паттерн порта;
	/// прод — with_api + GoodGameApi::with_client, Ф4.7).
	#[allow(dead_code)]
	pub fn new() -> Self {
		match GoodGameApi::new() {
			Ok(api) => {
				tracing::debug!("[gg.transport] транспорт создан");
				Self {
					api: Some(api),
					init_error: None,
					connected: None,
				}
			}
			Err(err) => {
				tracing::error!("[gg.transport] REST-клиент не собран — состояние ошибки: {err}");
				Self {
					api: None,
					init_error: Some(TransportError::Connection(format!("api client: {err}"))),
					connected: None,
				}
			}
		}
	}

	/// API снаружи (Ф4.7): прод-фабрика передаёт GoodGameApi на общем
	/// браузерном HTTP-клиенте (HttpGlobal); тесты — свою сборку.
	pub fn with_api(api: GoodGameApi) -> Self {
		tracing::debug!("[gg.transport] транспорт создан (внешний API)");
		Self {
			api: Some(api),
			init_error: None,
			connected: None,
		}
	}

	/// Нормализация ввода: `Miker` | `goodgame.ru/Miker` |
	/// `https://goodgame.ru/Miker` → `Miker`. Домен без схемы
	/// распознаётся по точке до первого `/` (лучше VK-образца).
	fn normalize_input(raw: &str) -> String {
		let trimmed = raw.trim();
		let mut rest = trimmed;
		if let Some(scheme_end) = trimmed.find("://") {
			rest = &trimmed[scheme_end + 3..];
		}
		if let Some((maybe_host, path)) = rest.split_once('/')
			&& maybe_host.contains('.')
			&& !path.is_empty()
		{
			rest = path;
		}
		rest.split('/').next().unwrap_or(rest).trim().to_owned()
	}

	/// Хендшейк: `welcome` → `join` → `success_join`. Сообщения, прилетевшие
	/// до подтверждения, копятся в `pending` (не теряются).
	async fn handshake(
		key: &str,
		channel_id: u64,
		sink: &mut WsSink,
		stream: &mut WsStream,
	) -> Result<(String, VecDeque<ChatEvent>), TransportError> {
		// 1. welcome: сверяем версию протокола (не 2 — WARN, продолжаем).
		loop {
			let frame = tokio::time::timeout(HANDSHAKE_FRAME_TIMEOUT, stream.next())
				.await
				.map_err(|_| {
					tracing::warn!(
						"[gg.transport] welcome не пришёл за {HANDSHAKE_FRAME_TIMEOUT:?}"
					);
					TransportError::Connection("welcome timeout".to_owned())
				})?;
			match frame {
				Some(Ok(WsMessage::Text(text))) => {
					let Some(parsed) = Frame::parse(&text) else {
						tracing::debug!("[gg.transport] мусорный кадр до welcome — скип");
						continue;
					};
					match parsed.kind.as_str() {
						"welcome" => {
							let version = parsed.data.get("protocolVersion");
							tracing::debug!(
								version = ?version,
								"[gg.transport] welcome"
							);
							break;
						}
						other => {
							tracing::debug!("[gg.transport] кадр `{other}` до welcome — скип");
						}
					}
				}
				Some(Ok(_)) => continue,
				Some(Err(err)) => {
					return Err(TransportError::Connection(format!("welcome: {err}")));
				}
				None => {
					return Err(TransportError::Connection(
						"ws закрыт до welcome".to_owned(),
					));
				}
			}
		}

		// 2. join по числовому id.
		let join = json!({
			"type": "join",
			"data": {"channel_id": channel_id.to_string(), "hidden": 0, "mobile": false, "reload": false},
		});
		sink.send(WsMessage::text(join.to_string()))
			.await
			.map_err(|err| {
				tracing::error!("[gg.transport] join не отправился: {err}");
				TransportError::Connection(format!("join: {err}"))
			})?;

		// 3. success_join; сообщения до подтверждения — в pending.
		let mut pending: VecDeque<ChatEvent> = VecDeque::new();
		loop {
			let frame = tokio::time::timeout(HANDSHAKE_FRAME_TIMEOUT, stream.next())
				.await
				.map_err(|_| {
					tracing::warn!(
						"[gg.transport] success_join не пришёл за {HANDSHAKE_FRAME_TIMEOUT:?}"
					);
					TransportError::Connection("join timeout".to_owned())
				})?;
			match frame {
				Some(Ok(WsMessage::Text(text))) => {
					let Some(parsed) = Frame::parse(&text) else {
						continue;
					};
					match parsed.kind.as_str() {
						"success_join" => {
							let data: GgJoinData = serde_json::from_value(parsed.data.clone())
								.map_err(|err| {
									tracing::warn!(
										"[gg.transport] success_join не разобран (смена контракта?): {err}"
									);
									TransportError::Connection(format!("success_join: {err}"))
								})?;
							let channel_name = data.channel_name.clone();
							let channel_key =
								data.channel_key.unwrap_or_else(|| channel_id.to_string());
							tracing::debug!(
								channel_key = %channel_key,
								channel_name = ?channel_name,
								"[gg.transport] success_join"
							);
							// B10: pending-события мапились с key (ввод
							// пользователя) — ремап на канонический
							// channel_key, иначе строки расщепляются.
							return Ok((
								channel_key.clone(),
								remap_pending_channel(pending, &channel_key),
							));
						}
						"message" => {
							if let Some(event) = map_message(parsed.data, key) {
								pending.push_back(event);
							}
						}
						other => {
							tracing::debug!("[gg.transport] кадр `{other}` в хендшейке — скип");
						}
					}
				}
				Some(Ok(WsMessage::Ping(payload))) => {
					let _ = sink.send(WsMessage::Pong(payload)).await;
				}
				Some(Ok(_)) => continue,
				Some(Err(err)) => {
					return Err(TransportError::Connection(format!("join: {err}")));
				}
				None => {
					return Err(TransportError::Connection(
						"ws закрыт до success_join".to_owned(),
					));
				}
			}
		}
	}

	/// Открыть WS с браузерным UA (Origin GG не проверяет — проба 2026-12-25).
	async fn open_ws() -> Result<(WsSink, WsStream), TransportError> {
		// Request::builder() вручную даёт запрос без Sec-WebSocket-Key
		// (урок VK: «Missing sec-websocket-key») — через IntoClientRequest.
		let mut request = WS_URL
			.into_client_request()
			.map_err(|err| TransportError::Connection(format!("ws request: {err}")))?;
		request
			.headers_mut()
			.insert("User-Agent", HeaderValue::from_static(BROWSER_UA));
		// B9: подключение под таймаутом — зависание DNS/TLS даёт Err.
		let (ws, _) = tokio::time::timeout(CONNECT_TIMEOUT, connect_async(request))
			.await
			.map_err(|_| {
				tracing::error!("[gg.connect] таймаут WS-подключения ({CONNECT_TIMEOUT:?})");
				TransportError::Connection("ws: таймаут подключения".to_owned())
			})?
			.map_err(|err| {
				tracing::error!("[gg.connect] WS не открылся: {err}");
				TransportError::Connection(format!("ws: {err}"))
			})?;
		Ok(ws.split())
	}
}

impl Default for GoodGameChatTransport {
	fn default() -> Self {
		Self::new()
	}
}

/// Палитра имён `color` v2 (v2 отдаёт имена, не hex — ресёрч §4).
pub(crate) fn status_color(name: &str) -> Option<&'static str> {
	match name {
		"premium" => Some("#F0B232"),
		"moderator" => Some("#43B85B"),
		"streamer" => Some("#FE4B4B"),
		"staff" => Some("#0058DC"),
		"admin" => Some("#CB0505"),
		_ => None,
	}
}

/// Цвет автора: hex в кадре → как есть; имя статуса → палитра; фолбэк — права.
pub(crate) fn author_color(color_field: Option<&str>, rights: u32) -> Option<String> {
	if let Some(hex) = color_field.filter(|c| c.starts_with('#')) {
		return Some(hex.to_owned());
	}
	if let Some(name) = color_field
		&& let Some(hex) = status_color(name)
	{
		return Some(hex.to_owned());
	}
	match rights {
		10..=19 => Some("#43B85B".to_owned()),
		20..=29 => Some("#FE4B4B".to_owned()),
		30..=49 => Some("#0058DC".to_owned()),
		50..=u32::MAX => Some("#CB0505".to_owned()),
		_ => None,
	}
}

/// Бейджи автора из полей кадра: права + премиум + стафф (ресёрч §4).
pub(crate) fn author_badges(message: &GgMessageData) -> Vec<Badge> {
	let mut badges = Vec::new();
	if message.staff.0 {
		badges.push(Badge::of_kind(BadgeKind::Other("staff".to_owned())));
	}
	match message.user_rights {
		10..=19 => badges.push(Badge::of_kind(BadgeKind::Moderator)),
		20..=29 => badges.push(Badge::of_kind(BadgeKind::Broadcaster)),
		30..=49 => badges.push(Badge::of_kind(BadgeKind::Moderator)),
		50..=u32::MAX => badges.push(Badge::of_kind(BadgeKind::Other("admin".to_owned()))),
		_ => {}
	}
	if message.premium.0 {
		badges.push(Badge::of_kind(BadgeKind::Other("premium".to_owned())));
	}
	badges
}

/// Супер-статусы (поле `icon` кадра = класс веб-чата) → SVG-файл
/// GG (монохромные маски 24px, живая проба 2026-12-25: все 200 OK).
/// ggplus — шрифтовой глиф (SVG нет) — не маппится.
const ICON_FILES: &[(&str, &str)] = &[
	("top1", "Hero24px.svg"),
	("star", "StarFull24px.svg"),
	("moderator", "Sword24px.svg"),
	("staff", "Wrench24px.svg"),
	("helper", "Helper24px.svg"),
	("diamond", "Dimond24px.svg"),
	("crown", "Crown24px.svg"),
	("undead", "Skull24px.svg"),
	("cup", "Cup24px.svg"),
	("coin", "Donut24px.svg"),
	("eagle", "Eagle24px.svg"),
	("phone", "Phone24px.svg"),
	("ios", "Apple24px.svg"),
	("android", "Android24px.svg"),
	("lawyer", "Lawyer24px.svg"),
	("mushroom", "Mushroom24px.svg"),
	("cherry", "Cherry24px.svg"),
	("fire", "Fire24px.svg"),
	("retroghost", "RetroGhost24px.svg"),
	("tank", "Tank24px.svg"),
	("win", "Win24px.svg"),
	("invader", "Invader24px.svg"),
];

/// Человеческие названия супер-статусов (тултипы GG; извлечено из DOM —
/// top1 «Супер-статус», star «Премиум зритель» — остальное best-effort).
fn icon_title(icon: &str) -> &'static str {
	match icon {
		"top1" => "Супер-статус",
		"star" => "Премиум зритель",
		"moderator" => "Модератор",
		"staff" => "Стафф GoodGame",
		"helper" => "Помощник",
		"crown" => "Владелец статуса",
		"ggplus" => "GG Plus",
		_ => "",
	}
}

/// Супер-статус (поле `icon`) → бейдж с SVG-маской GG. Неизвестные
/// иконки — без картинки (DEBUG).
fn status_badge(icon: &str) -> Option<Badge> {
	let file = ICON_FILES
		.iter()
		.find(|(name, _)| *name == icon)
		.map(|(_, file)| *file)?;
	Some(Badge {
		kind: BadgeKind::Other(format!("gg-{icon}")),
		version: None,
		months: None,
		image: Some(BadgeImage {
			cache_id: crate::chat::models::badge_cache_id(&format!(
				"https://goodgame.ru/images/chat-svg-icons/{file}"
			)),
			url: format!("https://goodgame.ru/images/chat-svg-icons/{file}"),
			title: icon_title(icon).to_owned(),
		}),
	})
}

/// Канальный премиум → цветной PNG GG (запрос-находка пользователя:
/// `icon-star type-N` + `/files/icons/<channel_id>-<tier>-48.png`,
/// тултип «Премиум зритель»; проба 2026-12-25: 200 image/png).
/// tier — уровень поддержки канала из `paymentsAll`; арта может не быть
/// для части уровней (404) — негативный кеш картинок это переваривает.
fn channel_premium_badge(channel_id: &str, message: &GgMessageData) -> Option<Badge> {
	if channel_id.is_empty() || !message.premiums.iter().any(|c| c == channel_id) {
		return None;
	}
	let tier = message.payments_all.get(channel_id).copied().unwrap_or(0);
	if tier == 0 {
		return None;
	}
	Some(Badge {
		kind: BadgeKind::Other("premium".to_owned()),
		version: Some(tier.to_string()),
		months: None,
		image: Some(BadgeImage {
			cache_id: crate::chat::models::badge_cache_id(&format!(
				"https://goodgame.ru/files/icons/{channel_id}-{tier}-48.png"
			)),
			url: format!("https://goodgame.ru/files/icons/{channel_id}-{tier}-48.png"),
			title: "Премиум зритель".to_owned(),
		}),
	})
}

/// Кадр `message` → `ChatEvent::Message`; пустой текст — отбраковка
/// модели (DEBUG, не ошибка).
pub(crate) fn map_message(data: serde_json::Value, channel_key: &str) -> Option<ChatEvent> {
	let message: GgMessageData = match serde_json::from_value(data) {
		Ok(parsed) => parsed,
		Err(err) => {
			tracing::warn!("[gg.transport] message не разобран (смена контракта?): {err}");
			return None;
		}
	};
	if message.text.trim().is_empty() {
		tracing::debug!("[gg.transport] message с пустым текстом — скип");
		return None;
	}
	let mut badges = author_badges(&message);
	// Супер-статус (поле icon) и канальный премиум (PNG) — сверх прав.
	if let Some(icon) = message.icon.as_deref()
		&& let Some(badge) = status_badge(icon)
	{
		badges.push(badge);
	}
	if let Some(badge) = channel_premium_badge(&message.channel_id, &message) {
		badges.push(badge);
	}
	let author = Author {
		id: message.user_id.to_string(),
		login: message.user_name.to_lowercase(),
		display: message.user_name.clone(),
		badges,
		color: author_color(message.color.as_deref(), message.user_rights),
	};
	let chat_message =
		match ChatMessage::new(Platform::GoodGame, channel_key, author, &message.text) {
			Ok(msg) => msg,
			Err(err) => {
				tracing::debug!("[gg.transport] message отбракован моделью: {err}");
				return None;
			}
		};
	let chat_message = chat_message
		.with_id(message.message_id.0.clone())
		.with_channel_id(message.channel_id.clone());
	Some(ChatEvent::Message(chat_message))
}

/// B10: ремап pending-событий хендшейка на канонический `channel_key`.
/// Они мапились с `key` (ввод пользователя), а после success_join всё
/// идёт с каноническим — расхождение расщепляло строки между
/// вкладками/фильтрами.
fn remap_pending_channel(pending: VecDeque<ChatEvent>, channel_key: &str) -> VecDeque<ChatEvent> {
	pending
		.into_iter()
		.map(|event| match event {
			ChatEvent::Message(message) => {
				ChatEvent::Message(message.with_channel(channel_key.to_owned()))
			}
			other => other,
		})
		.collect()
}

#[async_trait]
impl ChatTransport for GoodGameChatTransport {
	async fn connect(&mut self, channel: &str) -> Result<(), TransportError> {
		if let Some(err) = &self.init_error {
			return Err(TransportError::Connection(err.to_string()));
		}
		if self.connected.is_some() {
			return Err(TransportError::AlreadyConnected(channel.to_owned()));
		}
		tracing::info!(channel = %channel, "[gg.connect] запрос подключения");

		let key = Self::normalize_input(channel);
		if key.is_empty() {
			return Err(TransportError::Connection(
				"пустой канал после нормализации".to_owned(),
			));
		}
		let api = self
			.api
			.as_ref()
			.ok_or_else(|| TransportError::NotConnected)?;
		let channel_id = api.resolve_channel(&key).await.map_err(|err| match err {
			GoodGameError::ChannelNotFound(_) => {
				TransportError::Connection(format!("канал не найден: {key}"))
			}
			other => TransportError::Connection(other.to_string()),
		})?;

		let (mut sink, mut stream) = Self::open_ws().await?;
		let (channel_key, pending) =
			Self::handshake(&key, channel_id, &mut sink, &mut stream).await?;

		self.connected = Some(Connected {
			key,
			channel_key,
			channel_id,
			sink,
			stream,
			pending,
		});
		tracing::info!("[gg.connect] подключено (чтение гостем)");
		Ok(())
	}

	async fn disconnect(&mut self) -> Result<(), TransportError> {
		if let Some(mut state) = self.connected.take() {
			tracing::info!(key = %state.key, "[gg.connect] отключение");
			// Явный unjoin + WS Close — штатный обрыв вместо RST (Task 11 VK).
			let unjoin =
				json!({"type": "unjoin", "data": {"channel_id": state.channel_id.to_string()}});
			let _ = state.sink.send(WsMessage::text(unjoin.to_string())).await;
			let _ = state.sink.send(WsMessage::Close(None)).await;
		}
		Ok(())
	}

	async fn send(&mut self, text: &str) -> Result<(), TransportError> {
		tracing::debug!(len = text.len(), "[gg.transport] send вызван");
		// Гость readonly; отправка требует auth (OAuth2) — фаза авторизации.
		tracing::error!("[gg.transport] отправка не поддерживается до фазы авторизации");
		let _ = text;
		Err(TransportError::Unsupported)
	}

	async fn next_event(&mut self) -> Option<ChatEvent> {
		loop {
			// Сначала pending из хендшейка — порядок сохраняется.
			if let Some(state) = self.connected.as_mut()
				&& let Some(event) = state.pending.pop_front()
			{
				return Some(event);
			}
			let state = self.connected.as_mut()?;

			// H7: клоны key/channel_key сняты с каждого WS-кадра —
			// borrow в ветках, owned-строка только где действительно
			// нужна (System-событие).
			match next_frame_with_watchdog(&mut state.stream, INACTIVITY_TIMEOUT).await {
				FrameOrTimeout::Frame(Ok(WsMessage::Text(text))) => {
					let Some(parsed) = Frame::parse(&text) else {
						tracing::debug!("[gg.transport] мусорный кадр — скип");
						continue;
					};
					match parsed.kind.as_str() {
						"message" => {
							if let Some(event) = map_message(parsed.data, &state.channel_key) {
								return Some(event);
							}
						}
						"error" => {
							let text = parsed
								.data
								.get("errorMsg")
								.and_then(|v| v.as_str())
								.unwrap_or("неизвестная ошибка платформы")
								.to_owned();
							tracing::warn!("[gg.transport] error от платформы: {text}");
							return Some(ChatEvent::System {
								platform: Platform::GoodGame,
								channel: state.key.clone(),
								text,
								accent: false,
							});
						}
						"channel_counters" => {
							// keepalive: активность засчитана самим фактом кадра.
							tracing::trace!("[gg.transport] channel_counters — живой");
						}
						"success_join" | "unjoin" | "update_rights" => {
							tracing::debug!("[gg.transport] кадр `{}` — скип", parsed.kind);
						}
						unknown => {
							tracing::warn!(
								"[gg.transport] неизвестный кадр `{unknown}` — смена контракта?"
							);
						}
					}
				}
				FrameOrTimeout::Frame(Ok(WsMessage::Ping(payload))) => {
					let _ = state.sink.send(WsMessage::Pong(payload)).await;
				}
				FrameOrTimeout::Frame(Ok(WsMessage::Close(reason))) => {
					tracing::info!(
						?reason,
						"[gg.transport] ws закрыт сервером — поток завершён"
					);
					self.connected = None;
					return None;
				}
				FrameOrTimeout::Frame(Ok(_)) => {
					tracing::debug!("[gg.transport] нетекстовый кадр — скип");
				}
				FrameOrTimeout::Frame(Err(err)) => {
					tracing::error!("[gg.transport] ошибка чтения ws: {err}");
					self.connected = None;
					return None;
				}
				// Watchdog/закрытие: контракт порта — None (хаб переподключит).
				FrameOrTimeout::Closed => {
					tracing::info!("[gg.transport] поток закрыт — реконнект на хабе");
					self.connected = None;
					return None;
				}
				FrameOrTimeout::Timeout => {
					self.connected = None;
					return None;
				}
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::GoodGameChatTransport;
	use super::{author_badges, author_color, map_message, remap_pending_channel};
	use crate::chat::models::{BadgeKind, ChatEvent, Platform};
	use crate::goodgame::models::Frame;
	use std::collections::VecDeque;

	#[test]
	fn normalize_input_strips_url_and_trims() {
		assert_eq!(GoodGameChatTransport::normalize_input("  Miker  "), "Miker");
		assert_eq!(
			GoodGameChatTransport::normalize_input("https://goodgame.ru/Miker"),
			"Miker"
		);
		assert_eq!(
			GoodGameChatTransport::normalize_input("goodgame.ru/Miker"),
			"Miker"
		);
	}

	#[test]
	fn color_maps_names_and_rights() {
		assert_eq!(author_color(Some("#AABBCC"), 0).as_deref(), Some("#AABBCC"));
		assert_eq!(author_color(Some("premium"), 0).as_deref(), Some("#F0B232"));
		assert_eq!(
			author_color(Some("moderator"), 0).as_deref(),
			Some("#43B85B")
		);
		assert_eq!(author_color(None, 10).as_deref(), Some("#43B85B"));
		assert_eq!(author_color(None, 20).as_deref(), Some("#FE4B4B"));
		assert_eq!(author_color(None, 0), None);
	}

	#[test]
	fn badges_map_rights_premium_staff() {
		let fixture = include_str!("tests/fixtures/message.json");
		let frame = Frame::parse(fixture).expect("фикстура разобрана");
		let message: crate::goodgame::models::GgMessageData =
			serde_json::from_value(frame.data).expect("data разобран");
		let badges = author_badges(&message);
		assert!(
			badges
				.iter()
				.any(|b| b.kind == BadgeKind::Other("premium".to_owned()))
		);
		assert!(badges.iter().all(|b| b.kind != BadgeKind::Moderator));
	}

	#[test]
	fn message_status_fixture_maps_premium_and_status_badges() {
		let fixture = include_str!("tests/fixtures/message-status.json");
		let frame = Frame::parse(fixture).expect("фикстура разобрана");
		let event = map_message(frame.data, "KinoZALL").expect("событие собрано");
		let crate::chat::models::ChatEvent::Message(message) = event else {
			panic!("ожидалось Message");
		};
		let badges = message.author().badges.clone();

		// Супер-статус top1 → SVG-маска GG + тултип.
		let status = badges
			.iter()
			.find(|b| b.kind == crate::chat::models::BadgeKind::Other("gg-top1".to_owned()))
			.expect("super-status badge");
		let image = status.image.as_ref().expect("есть картинка");
		assert_eq!(
			image.url,
			"https://goodgame.ru/images/chat-svg-icons/Hero24px.svg"
		);
		assert_eq!(image.title, "Супер-статус");

		// Канальный премиум: premiums содержит channel_id, tier=2 → PNG.
		let premium = badges
			.iter()
			.find(|b| b.kind == crate::chat::models::BadgeKind::Other("premium".to_owned()))
			.expect("premium badge");
		let image = premium.image.as_ref().expect("есть картинка");
		assert_eq!(image.url, "https://goodgame.ru/files/icons/221231-2-48.png");
		assert_eq!(image.title, "Премиум зритель");
		assert_eq!(premium.version.as_deref(), Some("2"), "tier в версии");
	}

	#[test]
	fn pending_events_remap_to_canonical_channel() {
		// B10: pending хендшейка мапился с key («miker»), после
		// success_join всё идёт с каноническим channel_key («Miker») —
		// без ремапа строки расщеплялись по вкладкам/фильтрам.
		let fixture = include_str!("tests/fixtures/message.json");
		let frame = Frame::parse(fixture).expect("фикстура разобрана");
		let event = map_message(frame.data, "miker").expect("событие собрано");
		let ChatEvent::Message(message) = &event else {
			panic!("ожидали Message");
		};
		assert_eq!(message.channel(), "miker", "мапилось с ввода пользователя");

		let remapped = remap_pending_channel(VecDeque::from(vec![event]), "Miker");
		let ChatEvent::Message(message) = &remapped[0] else {
			panic!("ожидали Message");
		};
		assert_eq!(message.channel(), "Miker", "канал канонизирован");
		assert_eq!(
			message.id(),
			Some("1798201897326"),
			"остальные поля не тронуты"
		);
	}

	#[test]
	fn message_fixture_maps_to_chat_event() {
		let fixture = include_str!("tests/fixtures/message.json");
		let frame = Frame::parse(fixture).expect("фикстура разобрана");
		let event = map_message(frame.data, "KinoZALL").expect("событие собрано");
		let crate::chat::models::ChatEvent::Message(message) = event else {
			panic!("ожидалось Message");
		};
		assert_eq!(message.platform(), Platform::GoodGame);
		assert_eq!(message.channel(), "KinoZALL");
		assert_eq!(message.author().login, "bems_");
		assert_eq!(message.text(), "ну по факту");
		assert_eq!(message.id(), Some("1798201897326"));
	}
}
