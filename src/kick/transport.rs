//! `KickChatTransport` — адаптер порта `ChatTransport` на Centrifugo-WS
//! (гостевой протокол без аккаунта; сверка 2026-12-19 —
//! `docs/research/api-notes.md`, канон — `docs/KICK.md` kicksdk).
//!
//! Подключение: REST `/api/v2/channels/<slug>` → `chatroom.id` →
//! `web.kick.com/api/v1/realtime/connection` (WS-URL + provider) →
//! `.../auth/connection` (guest-JWT, ttl 2700 с) → WS c `Origin:
//! https://kick.com` → кадр `connect` → подписка `chatrooms.<id>.v2`.
//!
//! События приходят `push.pub.data = {"event": ..., "data": "<JSON-строка>"}` —
//! вложенный `data` декодируется дважды (наследие Pusher-эпохи).
//!
//! Обслуживание: ping `{}` от сервера (каждые 25 c) → pong `{}`;
//! refresh JWT до истечения (команда `refresh`, новый токен того же
//! client_id); мёртвый сокет — нет кадров дольше `ping + slack`.
//! Коды закрытия: 3000–3499/4000–4499 — реконнект (хаб пересоздаст
//! транспорт), 3500–3999/4500–4999 — терминальные (новый client_id при
//! пересоздании). Непонятные события — WARN, не ошибка.
//!
//! Реконнект с backoff — на стороне хаба: обрыв → `next_event → None` →
//! хаб пересоздаёт транспорт (см. `chat/hub.rs`).
//!
//! Логирование: `[kick.connect]` INFO статусы фаз; DEBUG кадры/события;
//! WARN смена контракта/неизвестные события/терминальные закрытия;
//! ERROR обрывы. JWT в логи не попадает (маска в `realtime.rs`).

use std::collections::VecDeque;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::{SinkExt, StreamExt};
use rust_i18n::t;
use serde::Deserialize;
use tokio_tungstenite::{
	Connector, connect_async_tls_with_config,
	tungstenite::{Message as WsMessage, client::IntoClientRequest, http::HeaderValue},
};

use crate::chat::models::{
	Author, Badge, BadgeImage, BadgeKind, ChatEvent, ChatMessage, NativeEmote, Platform,
};
use crate::chat::transport::{ChatTransport, TransportError};
use crate::kick::api::{KickApi, KickError};
use crate::kick::realtime::{KickRealtimeApi, generate_client_id};

/// Origin веб-клиента Kick: WS-handshake проверяет его (KICK.md §6.1).
const ORIGIN: &str = "https://kick.com";
/// Подписка на основной фид чата.
const CHAT_FEED_SUFFIX: &str = ".v2";
/// Запас до истечения JWT, когда пора рефрешить (сек).
const REFRESH_MARGIN_SECS: u64 = 60;
/// Таймаут ожидания кадра в хендшейке.
const HANDSHAKE_FRAME_TIMEOUT: Duration = Duration::from_secs(15);
/// Верхняя граница ожидания в цикле событий (проверки рефреша/живости).
const EVENT_POLL_CAP: Duration = Duration::from_secs(30);
/// Нет кадров дольше этого — сокет считаем мёртвым (ping 25 + slack 15).
const DEAD_SOCKET_AFTER: Duration = Duration::from_secs(40);

/// Ф4.7: TLS-коннектор native-tls (OpenSSL) — один на процесс. Раньше
/// собирался на каждую попытку connect (реконнекты хаба пересоздают
/// транспорт); `Err` хранит текст первой ошибки (тип ошибки не Clone).
static TLS_CONNECTOR: OnceLock<Result<native_tls::TlsConnector, String>> = OnceLock::new();

/// Половинка WS для отправки (pong/subscribe/refresh) после `split()`.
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
	/// Месяцы подписки → URL картинки саб-бейджа (channel-v2,
	/// запрос 2026-12-21): тег `subscriber` несёт месяцы в count.
	subscriber_badges: std::collections::HashMap<u64, String>,
	/// ID канала broadcaster — если live-фид `channel.<id>` подписан
	/// (Task 14); `None` — канала в ответе API не было / фид отклонён.
	/// Хранится для переподписки фидов (фаза авторизации); live-подписка
	/// уже сделана в connect.
	#[allow(dead_code)]
	channel_id: Option<u64>,
	sink: WsSink,
	stream: WsStream,
	/// Идентификатор клиента — тот же, на который выпущен guest-JWT.
	client_id: String,
	realtime: KickRealtimeApi,
	/// Момент, когда пора рефрешить токен (exp − запас).
	refresh_at: Instant,
	/// Последний принятый кадр — для детекции мёртвого сокета.
	last_activity: Instant,
	/// Счётчик id команд (1 = connect, 2 = subscribe, далее refresh...).
	next_cmd_id: u64,
	/// События, прилетевшие между ack подписки и выходом из `connect`.
	pending: VecDeque<(String, serde_json::Value)>,
}

/// Транспорт Kick.
pub struct KickChatTransport {
	api: KickApi,
	realtime: KickRealtimeApi,
	connected: Option<Connected>,
}

impl KickChatTransport {
	/// Конструктор по умолчанию (свой KickApi; паттерн порта;
	/// прод — with_client, Ф4.7).
	#[allow(dead_code)]
	pub fn new() -> Self {
		tracing::debug!("[kick.transport] транспорт создан (centrifugo)");
		Self {
			api: KickApi::new(),
			realtime: KickRealtimeApi::new(),
			connected: None,
		}
	}

	/// Транспорт с общим KickApi (тесты; прод — with_client, Ф4.7).
	#[allow(dead_code)]
	pub fn with_api(api: KickApi) -> Self {
		tracing::debug!("[kick.transport] транспорт создан (общий KickApi)");
		Self {
			api,
			realtime: KickRealtimeApi::new(),
			connected: None,
		}
	}

	/// Ф4.7: транспорт с внешними API-клиентами — общий KickApi (Ф4.4)
	/// и KickRealtimeApi на общем браузерном HTTP-клиенте (HttpGlobal).
	/// Прод-фабрика (`ui/connect.rs`) использует его.
	pub fn with_client(api: KickApi, realtime: KickRealtimeApi) -> Self {
		tracing::debug!("[kick.transport] транспорт создан (общие API-клиенты)");
		Self {
			api,
			realtime,
			connected: None,
		}
	}
}

/// Разобранный кадр Centrifugo (строка JSON; кадр WS может нести
/// несколько команд — по строке на команду).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CentriFrame {
	/// Пустой кадр `{}` — пинг сервера; отвечать `{}`.
	Ping,
	/// Ответ на команду (id обязателен).
	Reply { id: u64, kind: CentriReply },
	/// Публикация события чата (`push.pub`).
	Pub {
		channel: String,
		event: String,
		data: serde_json::Value,
	},
}

/// Вид ответа на команду.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CentriReply {
	Connect {
		version: Option<String>,
		ping: Option<u64>,
		ttl: Option<u64>,
	},
	SubscribeAck,
	RefreshAck,
	Error {
		code: u64,
		message: String,
	},
	Other,
}

/// `data` `ChatMessageEvent`.
#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct ChatMessageData {
	/// ID сообщения (uuid) — ключ MessageDeleted (Task 17).
	#[serde(default)]
	pub id: Option<String>,
	#[serde(default)]
	pub content: String,
	#[serde(default)]
	pub sender: Option<Sender>,
	/// Родные эмодзи Kick: позиция в тексте + id (картинка
	/// `files.kick.com/emotes/<id>/fullsize`).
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
	/// Классические бейджи `{type, text, count?}` (Pusher-эпоха).
	#[serde(default)]
	pub badges: Vec<KickBadgeClassic>,
	/// Новый формат `badges_v2`; `selected: false` — бейдж скрыт
	/// пользователем (KICK.md §6.2), такие не показываем.
	#[serde(default)]
	pub badges_v2: Vec<KickBadgeV2>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct KickBadgeClassic {
	#[serde(default)]
	pub r#type: String,
	/// Месяцы подписки у тега `subscriber` (картинка — из channel-v2,
	/// запрос 2026-12-21).
	#[serde(default)]
	pub count: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct KickBadgeV2 {
	#[serde(default)]
	pub name: String,
	#[serde(default)]
	pub badge_type: Option<String>,
	#[serde(default)]
	pub selected: Option<bool>,
	/// Месяцы подписки у саб-бейджа (lenient: формат не зафиксирован).
	#[serde(default)]
	pub count: Option<u64>,
	/// Прямая ссылка на картинку канального/глобального бейджа
	/// (KICK.md §6.2: `badges_v2` несёт `image_url` — рендерим сразу,
	/// каталог не нужен; фидбек 2026-12-22 «иконки перед ником не те»).
	#[serde(default)]
	pub image_url: Option<String>,
	/// `metadata {level}` — уровень зрителя (фидбек 2026-12-22).
	/// Картинки у уровня нет: Kick рисует SVG в вебе сам; у нас —
	/// медаль + «Уровень N» в тултипе.
	#[serde(default)]
	pub metadata: Option<KickBadgeMetadata>,
}

/// `metadata` бейджа badges_v2: пока известен только `level`
/// (число или строка — lenient, формат не зафиксирован).
#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct KickBadgeMetadata {
	#[serde(default)]
	pub level: Option<serde_json::Value>,
}

impl KickBadgeV2 {
	/// Уровень зрителя из metadata.level (число или строка).
	fn level(&self) -> Option<u64> {
		let value = self.metadata.as_ref()?.level.as_ref()?;
		value.as_u64().or_else(|| value.as_str()?.parse().ok())
	}
}

/// `data` `MessageDeletedEvent` (Pusher-эпоха: `DeleteMessageEvent`).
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

/// `data` `UserBannedEvent`.
#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct UserBannedData {
	#[serde(default)]
	pub user: Option<BannedUser>,
	#[serde(default)]
	pub permanent: Option<bool>,
	#[serde(default)]
	pub duration: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct BannedUser {
	#[serde(default)]
	pub username: String,
}

/// Тело события может прийти строкой (JSON внутри JSON — наследие
/// Pusher-эпохи) — декодируем повторно; кривую строку оставляем как
/// есть: разбор отбракует с WARN выше по стеку.
fn decode_body(event: String, body: serde_json::Value) -> (String, serde_json::Value) {
	let body = match body {
		serde_json::Value::String(inner) => {
			serde_json::from_str(&inner).unwrap_or(serde_json::Value::String(inner))
		}
		other => other,
	};
	(event, body)
}

/// Разбор кадра Centrifugo: строка может нести несколько JSON-команд
/// (по строке каждая). Битая строка — ошибка разбора.
pub(crate) fn parse_frames(text: &str) -> Vec<Result<CentriFrame, KickError>> {
	text.lines()
		.map(str::trim)
		.filter(|line| !line.is_empty())
		.map(parse_frame_line)
		.collect()
}

fn parse_frame_line(line: &str) -> Result<CentriFrame, KickError> {
	let value: serde_json::Value = serde_json::from_str(line)
		.map_err(|err| KickError::Parse(format!("centrifugo frame: {err}")))?;
	parse_frame_value(value)
}

fn parse_frame_value(value: serde_json::Value) -> Result<CentriFrame, KickError> {
	let Some(obj) = value.as_object() else {
		return Err(KickError::Parse(
			"centrifugo frame is not an object".to_owned(),
		));
	};
	// Пустой объект — пинг сервера.
	if obj.is_empty() {
		return Ok(CentriFrame::Ping);
	}

	// Публикация: push.pub.data = {event, data(строка|объект)}.
	if let Some(push) = obj.get("push").and_then(|p| p.as_object()) {
		let channel = push
			.get("channel")
			.and_then(|c| c.as_str())
			.unwrap_or_default()
			.to_owned();
		let pub_data = push
			.get("pub")
			.and_then(|p| p.as_object())
			.ok_or_else(|| KickError::Parse("push without pub".to_owned()))?;
		let payload = pub_data.get("data").cloned().unwrap_or_default();
		let (event, data) = match payload {
			serde_json::Value::String(inner) => {
				let parsed: serde_json::Value = serde_json::from_str(&inner)
					.map_err(|err| KickError::Parse(format!("pub.data string: {err}")))?;
				// Событие — поле внутри вложенного data.
				let event = parsed
					.get("event")
					.and_then(|e| e.as_str())
					.unwrap_or_default()
					.to_owned();
				decode_body(event, parsed.get("data").cloned().unwrap_or_default())
			}
			other => {
				let event = other
					.get("event")
					.and_then(|e| e.as_str())
					.unwrap_or_default()
					.to_owned();
				decode_body(event, other.get("data").cloned().unwrap_or_default())
			}
		};
		return Ok(CentriFrame::Pub {
			channel,
			event,
			data,
		});
	}

	// Ответ на команду: id + один из ключей.
	if let Some(id) = obj.get("id").and_then(serde_json::Value::as_u64) {
		if let Some(err) = obj.get("error") {
			let code = err
				.get("code")
				.and_then(serde_json::Value::as_u64)
				.unwrap_or(0);
			let message = err
				.get("message")
				.and_then(|m| m.as_str())
				.unwrap_or_default()
				.to_owned();
			return Ok(CentriFrame::Reply {
				id,
				kind: CentriReply::Error { code, message },
			});
		}
		let kind = if let Some(connect) = obj.get("connect").and_then(|c| c.as_object()) {
			CentriReply::Connect {
				version: connect
					.get("version")
					.and_then(|v| v.as_str())
					.map(String::from),
				ping: connect.get("ping").and_then(serde_json::Value::as_u64),
				ttl: connect.get("ttl").and_then(serde_json::Value::as_u64),
			}
		} else if obj.get("subscribe").is_some() {
			CentriReply::SubscribeAck
		} else if obj.get("refresh").is_some() {
			CentriReply::RefreshAck
		} else {
			CentriReply::Other
		};
		return Ok(CentriFrame::Reply { id, kind });
	}

	Ok(CentriFrame::Reply {
		id: 0,
		kind: CentriReply::Other,
	})
}

/// Разбор inline-токенов смайлов `[emote:<id>:<name>]` в content
/// (KICK.md §6.2): токен заменяется именем смайла в тексте, аннотация
/// получает позицию имени в НОВОЙ строке (рендер картинки вместо
/// текста — как в Pusher-эпоху с позициями из `emotes[]`).
fn parse_emote_tokens(content: &str) -> (String, Vec<KickEmote>) {
	let mut text = String::with_capacity(content.len());
	let mut emotes = Vec::new();
	let mut rest = content;
	while let Some(start) = rest.find("[emote:") {
		// Текст до токена.
		text.push_str(&rest[..start]);
		let after_bracket = &rest[start + "[emote:".len()..];
		let Some(end_rel) = after_bracket.find(']') else {
			// Незакрытый токен — не трогаем, это просто текст.
			text.push_str(&rest[start..]);
			return (text, emotes);
		};
		let token_body = &after_bracket[..end_rel];
		// Формат <id>:<name>; name без ']'.
		if let Some((id, name)) = token_body.split_once(':')
			&& !id.is_empty()
			&& !name.is_empty()
			&& !name.contains('[')
		{
			let position = text.chars().count();
			text.push_str(name);
			emotes.push(KickEmote {
				position,
				id: id.to_owned(),
				name: name.to_owned(),
			});
			rest = &after_bracket[end_rel + 1..];
			continue;
		}
		// Не похоже на emote-токен — оставляем как есть.
		text.push_str(&rest[start..=start + "[emote:".len() + end_rel]);
		rest = &after_bracket[end_rel + 1..];
	}
	text.push_str(rest);
	(text, emotes)
}

/// Классические бейджи Kick → доменные (без версий — платформа их
/// не отдаёт; Task 18: картинки у Kick-бейджей не разрешаются).
fn map_badge_classic(kind: &str, count: Option<u64>) -> Badge {
	let kind = match kind {
		"broadcaster" => BadgeKind::Broadcaster,
		"moderator" => BadgeKind::Moderator,
		"subscriber" => BadgeKind::Subscriber,
		"vip" => BadgeKind::Vip,
		other => BadgeKind::Other(other.to_owned()),
	};
	Badge {
		kind,
		// Месяцы подписки у саб-бейджа (картинка — из channel-v2).
		version: count.map(|count| count.to_string()),
		months: count,
		image: None,
	}
}

/// Бейджи автора: `badges_v2` приоритетен (скрытые `selected:false`
/// пропускаются), иначе классические. Саб-бейдж получает картинку
/// канала по месяцам ([`Connected.subscriber_badges`], запрос
/// 2026-12-21).
fn map_badges(
	identity: &Identity,
	subscriber_badges: &std::collections::HashMap<u64, String>,
) -> Vec<Badge> {
	let mut badges: Vec<Badge> = if identity.badges_v2.is_empty() {
		identity
			.badges
			.iter()
			.map(|badge| map_badge_classic(&badge.r#type, badge.count))
			.collect()
	} else {
		identity
			.badges_v2
			.iter()
			.filter(|badge| badge.selected.unwrap_or(true))
			.map(|badge| {
				let kind = badge
					.badge_type
					.as_deref()
					.filter(|t| !t.is_empty())
					.unwrap_or(&badge.name);
				let mut mapped = map_badge_classic(kind, badge.count);
				// Картинка бейджа из tags_v2 (фидбек 2026-12-22): канальные
				// и глобальные бейджи Kick несут готовый `image_url` —
				// рисуем его, каталог (как у Twitch) не нужен.
				if let Some(url) = badge.image_url.as_deref().filter(|url| !url.is_empty()) {
					mapped.image = Some(BadgeImage {
						cache_id: crate::chat::models::badge_cache_id(url),
						url: url.to_owned(),
						title: badge.name.clone(),
					});
				}
				// Уровень зрителя (Ф5.3-репорт): без картинки — медаль «Уровень N» (role_icon_specs); с картинкой — титул «Уровень N».
				if let Some(level) = badge.level() {
					if mapped.image.is_none() {
						mapped.kind = BadgeKind::Other(format!("level-{level}"));
					} else {
						mapped.image = mapped.image.map(|img| BadgeImage {
							title: t!("chat.role.subscriber_level", level = level).to_string(),
							..img
						});
					}
				}
				mapped
			})
			.collect()
	};

	// Репорт 2026-12-26 (дамп): саб-бейдж Kick шлёт ТОЛЬКО в классическом
	// списке badges, badges_v2 его не несёт — дополняем kind'ами, которых
	// в v2-списке нет (иначе саб пропадал).
	for classic_badge in identity
		.badges
		.iter()
		.map(|badge| map_badge_classic(&badge.r#type, badge.count))
	{
		let covered = badges.iter().any(|badge| {
			badge.kind == classic_badge.kind
				|| matches!(
					(&badge.kind, &classic_badge.kind),
					(BadgeKind::Subscriber, BadgeKind::Subscriber)
				)
		});
		if !covered {
			badges.push(classic_badge);
		}
	}
	// Картинки саб-бейджей по месяцам (запрос 2026-12-21): тег несёт
	// месяцы в version, URL — из ответа канала (channel-v2).
	for badge in &mut badges {
		if badge.image.is_some() || badge.kind != BadgeKind::Subscriber {
			continue;
		}
		let Some(months) = badge.version.as_deref().and_then(|v| v.parse::<u64>().ok()) else {
			continue;
		};
		if let Some(url) = subscriber_badges.get(&months) {
			badge.image = Some(BadgeImage {
				cache_id: crate::chat::models::badge_cache_id(url),
				url: url.clone(),
				title: t!("chat.role.subscriber_months", months = months).to_string(),
			});
		}
	}
	badges
}

/// Разбор сообщения чата → доменное событие.
pub(crate) fn map_message(
	data: &serde_json::Value,
	slug: &str,
	chatroom_id: u64,
	subscriber_badges: &std::collections::HashMap<u64, String>,
) -> Result<ChatEvent, KickError> {
	let payload: ChatMessageData = serde_json::from_value(data.clone())
		.map_err(|err| KickError::Parse(format!("ChatMessageEvent: {err}")))?;

	let sender = payload.sender.unwrap_or_default();
	let identity_color = sender
		.identity
		.as_ref()
		.and_then(|identity| identity.color.clone());
	let badges = sender
		.identity
		.as_ref()
		.map_or_default(|identity| map_badges(identity, subscriber_badges));

	let author = Author {
		id: sender.id.to_string(),
		login: sender.username.to_lowercase(),
		display: sender.username,
		badges,
		color: identity_color,
	};

	// Родные эмодзи Kick: инлайн-токены `[emote:<id>:<name>]` в content
	// (Centrifugo-эпоха) или позиции из `emotes[]` (Pusher-эпоха). URL
	// картинки прямой — рендер как у Twitch-нативов (решение 2026-12-18).
	let (content, token_emotes) = parse_emote_tokens(&payload.content);
	let kick_emotes: Vec<KickEmote> = if token_emotes.is_empty() {
		payload.emotes
	} else {
		token_emotes
	};
	let native: Vec<NativeEmote> = kick_emotes
		.iter()
		.filter_map(|emote| {
			let end = emote.position.checked_add(emote.name.chars().count())?;
			NativeEmote::new(emote.id.clone(), emote.position, end)
				.ok()
				.map(|annotation| {
					annotation.with_url(format!(
						"https://files.kick.com/emotes/{}/fullsize",
						emote.id
					))
				})
		})
		.collect();

	let mut message = ChatMessage::new(Platform::Kick, slug, author, content)
		.map_err(|err| KickError::Parse(format!("model: {err}")))?
		.with_channel_id(chatroom_id.to_string())
		.with_native_emotes(native);
	// Task 17: uuid сообщения — ключ MessageDeleted.
	if let Some(id) = payload.id {
		message = message.with_id(id);
	}

	Ok(ChatEvent::Message(message))
}
/// Разбор удаления → реальное удаление из истории (Task 17).
pub(crate) fn map_delete(data: &serde_json::Value, slug: &str) -> Result<ChatEvent, KickError> {
	let payload: DeleteMessageData = serde_json::from_value(data.clone())
		.map_err(|err| KickError::Parse(format!("MessageDeletedEvent: {err}")))?;
	let message_id = payload.message.map_or_default(|message| message.id);
	tracing::debug!(
		message_id = %message_id,
		"[kick.transport] сообщение удалено модератором"
	);
	Ok(ChatEvent::MessageDeleted {
		platform: Platform::Kick,
		channel: slug.to_owned(),
		message_id,
	})
}

/// Разбор подписки → системное событие.
pub(crate) fn map_subscription(
	data: &serde_json::Value,
	slug: &str,
) -> Result<ChatEvent, KickError> {
	let payload: SubscriptionData = serde_json::from_value(data.clone())
		.map_err(|err| KickError::Parse(format!("SubscriptionEvent: {err}")))?;
	let text = match payload.months {
		Some(months) => t!(
			"chat.event.kick_sub_months",
			user = payload.username,
			months = months
		)
		.to_string(),
		None => t!("chat.event.kick_sub", user = payload.username).to_string(),
	};
	Ok(ChatEvent::System {
		platform: Platform::Kick,
		channel: slug.to_owned(),
		text,
		accent: false,
	})
}

/// Разбор бана/таймаута → системное событие.
pub(crate) fn map_banned(data: &serde_json::Value, slug: &str) -> Result<ChatEvent, KickError> {
	let payload: UserBannedData = serde_json::from_value(data.clone())
		.map_err(|err| KickError::Parse(format!("UserBannedEvent: {err}")))?;
	let username = payload.user.map_or_default(|user| user.username);
	let text = match (payload.permanent, payload.duration) {
		(Some(false), Some(minutes)) => t!(
			"chat.event.kick_timeout",
			user = username,
			minutes = minutes
		)
		.to_string(),
		_ => t!("chat.event.kick_ban", user = username).to_string(),
	};
	Ok(ChatEvent::System {
		platform: Platform::Kick,
		channel: slug.to_owned(),
		text,
		accent: false,
	})
}

// ── Фид chatroom_<id>: подарки/награды/пины (Task 19) ──────────────
// Формы payload не зафиксированы (docs/research/api-notes.md §Kick):
// парсинг lenient — типовые поля, неизвестная форма не валидит чат.

/// Строковое поле из нескольких кандидатов: первый непустой.
fn str_field(data: &serde_json::Value, keys: &[&str]) -> Option<String> {
	keys.iter().find_map(|key| {
		data.get(*key)
			.and_then(|v| v.as_str())
			.filter(|s| !s.is_empty())
			.map(String::from)
	})
}

/// Числовое поле из нескольких кандидатов.
fn u64_field(data: &serde_json::Value, keys: &[&str]) -> Option<u64> {
	keys.iter()
		.find_map(|key| data.get(*key).and_then(serde_json::Value::as_u64))
}

/// Имя актора: поле-строка ИЛИ вложенный объект `{username}`.
fn actor_field(data: &serde_json::Value, keys: &[&str]) -> Option<String> {
	keys.iter().find_map(|key| {
		let value = data.get(*key)?;
		match value {
			serde_json::Value::String(s) if !s.is_empty() => Some(s.clone()),
			other => other
				.get("username")
				.and_then(|u| u.as_str())
				.filter(|s| !s.is_empty())
				.map(String::from),
		}
	})
}

/// Подаренные подписки (`GiftedSubscriptionsEvent`): берём
/// `gifted_total`, чанки `chunk_details` игнорируем (api-notes).
pub(crate) fn map_gifted_subscriptions(
	data: &serde_json::Value,
	slug: &str,
) -> Result<ChatEvent, KickError> {
	let total = u64_field(data, &["gifted_total", "gift_count", "count"]);
	let gifter = actor_field(data, &["gifter_username", "username", "sender"]).unwrap_or_default();
	let text = match total {
		Some(n) => t!("chat.event.kick_gifted_subs", gifter = gifter, count = n).to_string(),
		None => t!("chat.event.kick_gifted_subs_unknown", gifter = gifter).to_string(),
	};
	tracing::debug!(slug = %slug, total = ?total, "[kick.transport] подаренные подписки");
	Ok(ChatEvent::System {
		platform: Platform::Kick,
		channel: slug.to_owned(),
		text,
		accent: true,
	})
}

/// Подаренные Kicks (`KicksGifted`, канал-валюта Kick).
pub(crate) fn map_kicks_gifted(
	data: &serde_json::Value,
	slug: &str,
) -> Result<ChatEvent, KickError> {
	let amount = u64_field(data, &["kicks", "amount", "kicks_given", "gift_amount"]);
	let sender = actor_field(
		data,
		&["sender_username", "gifter_username", "username", "sender"],
	)
	.unwrap_or_default();
	let recipient = actor_field(data, &["recipient_username", "recipient", "username"]);
	let text = match (recipient, amount) {
		(Some(recipient), Some(n)) => t!(
			"chat.event.kick_gifted_kicks",
			sender = sender,
			recipient = recipient,
			count = n
		)
		.to_string(),
		(Some(recipient), None) => t!(
			"chat.event.kick_gifted_kicks_no_amount",
			sender = sender,
			recipient = recipient
		)
		.to_string(),
		(None, Some(n)) => t!(
			"chat.event.kick_gifted_kicks_no_recipient",
			sender = sender,
			count = n
		)
		.to_string(),
		(None, None) => t!("chat.event.kick_gifted_kicks_unknown", sender = sender).to_string(),
	};
	tracing::debug!(slug = %slug, amount = ?amount, "[kick.transport] подаренные Kicks");
	Ok(ChatEvent::System {
		platform: Platform::Kick,
		channel: slug.to_owned(),
		text,
		accent: true,
	})
}

/// Активация награды за баллы канала (`RewardRedeemedEvent`).
pub(crate) fn map_reward_redeemed(
	data: &serde_json::Value,
	slug: &str,
) -> Result<ChatEvent, KickError> {
	let user = actor_field(data, &["username", "sender_username", "user"]).unwrap_or_default();
	let reward = str_field(data, &["reward_name", "reward_title", "name", "reward"])
		.unwrap_or_else(|| t!("chat.event.kick_reward_unknown").to_string());
	let text = t!("chat.event.kick_reward", user = user, reward = reward).to_string();
	tracing::debug!(slug = %slug, "[kick.transport] награда активирована");
	Ok(ChatEvent::System {
		platform: Platform::Kick,
		channel: slug.to_owned(),
		text,
		accent: true,
	})
}

/// Закрепление сообщения (`PinnedMessageCreatedEvent`): автор и текст
/// закрепа в типовых полях `message.content` / `message.sender`.
pub(crate) fn map_pinned_created(
	data: &serde_json::Value,
	slug: &str,
) -> Result<ChatEvent, KickError> {
	let message = data.get("message");
	let author = message
		.and_then(|m| actor_field(m, &["sender", "username"]))
		.unwrap_or_default();
	let content = message
		.and_then(|m| str_field(m, &["content"]))
		.unwrap_or_default();
	let text = if content.is_empty() {
		t!("chat.event.kick_pinned").to_string()
	} else if author.is_empty() {
		t!("chat.event.kick_pinned_content", content = content).to_string()
	} else {
		t!(
			"chat.event.kick_pinned_author",
			author = author,
			content = content
		)
		.to_string()
	};
	tracing::debug!(slug = %slug, "[kick.transport] сообщение закреплено");
	Ok(ChatEvent::System {
		platform: Platform::Kick,
		channel: slug.to_owned(),
		text,
		accent: true,
	})
}

/// Снятие закрепа (`PinnedMessageDeletedEvent`).
pub(crate) fn map_pinned_deleted(
	data: &serde_json::Value,
	slug: &str,
) -> Result<ChatEvent, KickError> {
	let _ = data;
	tracing::debug!(slug = %slug, "[kick.transport] закреп снят");
	Ok(ChatEvent::System {
		platform: Platform::Kick,
		channel: slug.to_owned(),
		text: t!("chat.event.kick_unpinned").to_string(),
		accent: true,
	})
}

/// Подписка на фид хендшейка (Ф4.5: единый ack-цикл вместо четырёх):
/// обязательная (fatal — отказ валидит подключение) или лояльная —
/// отказ фида не валидит чат, события этого фида просто не приходят
/// (Task 19). Ping отвечаем, публикации, прилетевшие до ack,
/// буферизуем. `true` — ack получен; `false` — лояльный отказ.
async fn subscribe_feed(
	sink: &mut WsSink,
	stream: &mut WsStream,
	pending: &mut VecDeque<(String, serde_json::Value)>,
	cmd_id: u64,
	channel_name: String,
	tag: &str,
	fatal: bool,
) -> Result<bool, TransportError> {
	tracing::info!(feed = tag, channel = %channel_name, fatal, "[kick.connect] подписка фида");
	let subscribe = serde_json::json!({
		"id": cmd_id,
		"subscribe": { "channel": channel_name }
	});
	sink.send(WsMessage::text(subscribe.to_string()))
		.await
		.map_err(|err| {
			tracing::error!("[kick.connect] subscribe {tag} не отправился: {err}");
			TransportError::Connection(format!("centrifugo subscribe: {err}"))
		})?;
	loop {
		let frame = tokio::time::timeout(HANDSHAKE_FRAME_TIMEOUT, stream.next())
			.await
			.map_err(|_| {
				tracing::error!("[kick.connect] таймаут ack фида {tag}");
				TransportError::Connection("centrifugo: таймаут subscribe".to_owned())
			})?;
		let Some(frame) = frame else {
			return Err(TransportError::Connection(
				"centrifugo: поток закрыт до ack фида".to_owned(),
			));
		};
		let WsMessage::Text(text) =
			frame.map_err(|err| TransportError::Connection(format!("centrifugo: {err}")))?
		else {
			continue;
		};

		let mut settled = false;
		let mut acked = false;
		for parsed in parse_frames(&text) {
			match parsed.map_err(|err| TransportError::Connection(err.to_string()))? {
				CentriFrame::Ping => {
					let _ = sink.send(WsMessage::text("{}")).await;
				}
				CentriFrame::Reply {
					id,
					kind: CentriReply::SubscribeAck,
				} if id == cmd_id => {
					acked = true;
					settled = true;
					tracing::info!(feed = tag, "[kick.connect] фид подтверждён");
				}
				CentriFrame::Reply {
					id,
					kind: CentriReply::Error { code, message },
				} if id == cmd_id => {
					if fatal {
						// Обязательный фид: отказ валидит подключение.
						tracing::error!(
							code,
							%message,
							feed = tag,
							"[kick.connect] подписка отклонена"
						);
						return Err(TransportError::Connection(format!(
							"centrifugo subscribe: {code} {message}"
						)));
					}
					tracing::warn!(code, %message, feed = tag, "[kick.connect] фид отклонён — чат живёт");
					settled = true;
				}
				CentriFrame::Pub { event, data, .. } => {
					pending.push_back((event, data));
				}
				CentriFrame::Reply { .. } => {}
			}
		}
		if settled {
			return Ok(acked);
		}
	}
}

/// Классификация кода закрытия (Centrifugo, KICK.md §6.1): true —
/// терминальное (переподключение «как было» будет отказано снова).
fn close_code_is_terminal(code: Option<u16>) -> bool {
	match code {
		Some(code) => (3500..=3999).contains(&code) || (4500..=4999).contains(&code),
		None => false,
	}
}

#[async_trait]
impl ChatTransport for KickChatTransport {
	async fn connect(&mut self, channel: &str) -> Result<(), TransportError> {
		if self.connected.is_some() {
			return Err(TransportError::AlreadyConnected(channel.to_owned()));
		}
		tracing::info!(channel = %channel, "[kick.connect] запрос подключения");

		let slug = channel.trim().to_lowercase();
		// Task 14: сразу берём и id канала — фид live-статуса channel.<id>;
		// плюс картинки саб-бейджей по месяцам (запрос 2026-12-21).
		let ids = self.api.channel_ids(&slug).await.map_err(|err| {
			tracing::error!("[kick.connect] chatroom_id не получен: {err}");
			TransportError::Connection(err.to_string())
		})?;
		let channel_id = ids.channel_id;
		let chatroom_id = ids.chatroom_id;
		let subscriber_badges = ids.subscriber_badges;

		let client_id = generate_client_id();
		let connection = self
			.realtime
			.resolve_connection(&client_id)
			.await
			.map_err(|err| {
				tracing::error!("[kick.connect] realtime-соединение не получено: {err}");
				TransportError::Connection(err.to_string())
			})?;
		let url = connection.url;

		let token = self.realtime.guest_token(&client_id).await.map_err(|err| {
			tracing::error!("[kick.connect] гостевой токен не получен: {err}");
			TransportError::Connection(err.to_string())
		})?;

		// WS-handshake с Origin веб-клиента (проверка сервера).
		let mut request = url.as_str().into_client_request().map_err(|err| {
			tracing::error!("[kick.connect] WS-request не собран: {err}");
			TransportError::Connection(format!("request: {err}"))
		})?;
		request
			.headers_mut()
			.insert("Origin", HeaderValue::from_static(ORIGIN));
		request.headers_mut().insert(
			"User-Agent",
			HeaderValue::from_static(crate::kick::api::BROWSER_UA),
		);
		// TLS-коннектор native-tls (OpenSSL): rustls-отпечаток Cloudflare
		// режет realtime-сокет после первых кадров (наблюдение 2026-12-19,
		// см. Cargo.toml); curl/python на OpenSSL держат соединение долго.
		// Ф4.7: сборка один раз на процесс (OnceLock), далее клон.
		let tls = TLS_CONNECTOR
			.get_or_init(|| native_tls::TlsConnector::new().map_err(|err| err.to_string()))
			.clone()
			.map_err(|err| {
				tracing::error!("[kick.connect] TLS-коннектор не создан: {err}");
				TransportError::Connection(format!("tls: {err}"))
			})?;
		let (ws, _) = connect_async_tls_with_config(
			request,
			Some(crate::infrastructure::ws::ws_config()),
			false,
			Some(Connector::NativeTls(tls)),
		)
		.await
		.map_err(|err| {
			tracing::error!("[kick.connect] WS не открылся: {err}");
			TransportError::Connection(format!("centrifugo: {err}"))
		})?;
		tracing::info!(url = %url, "[kick.connect] WS открыт (101)");
		let (mut sink, mut stream) = ws.split();

		// connect-кадр (KICK.md §6.1: {"id":1,"connect":{token, name}}).
		let connect_cmd = serde_json::json!({
			"id": 1,
			"connect": { "token": token.token, "name": "js" }
		});
		sink.send(WsMessage::text(connect_cmd.to_string()))
			.await
			.map_err(|err| {
				tracing::error!("[kick.connect] connect не отправился: {err}");
				TransportError::Connection(format!("centrifugo connect: {err}"))
			})?;

		// Ждём ответ connect (id 1); пинги отвечаем; публикации буферизуем.
		let mut pending: VecDeque<(String, serde_json::Value)> = VecDeque::new();
		'wait_connect: loop {
			let frame = tokio::time::timeout(HANDSHAKE_FRAME_TIMEOUT, stream.next())
				.await
				.map_err(|_| {
					tracing::error!("[kick.connect] таймаут ответа connect");
					TransportError::Connection("centrifugo: таймаут connect".to_owned())
				})?;
			let Some(frame) = frame else {
				return Err(TransportError::Connection(
					"centrifugo: поток закрыт в хендшейке".to_owned(),
				));
			};
			let WsMessage::Text(text) =
				frame.map_err(|err| TransportError::Connection(format!("centrifugo: {err}")))?
			else {
				continue;
			};

			for parsed in parse_frames(&text) {
				match parsed.map_err(|err| TransportError::Connection(err.to_string()))? {
					CentriFrame::Ping => {
						let _ = sink.send(WsMessage::text("{}")).await;
					}
					CentriFrame::Reply {
						id: 1,
						kind: CentriReply::Connect { version, ping, ttl },
					} => {
						tracing::info!(
							version = ?version,
							ping = ?ping,
							ttl = ?ttl,
							"[kick.connect] connect-ответ сервера"
						);
						break 'wait_connect;
					}
					CentriFrame::Reply {
						id: 1,
						kind: CentriReply::Error { code, message },
					} => {
						tracing::error!(code, %message, "[kick.connect] connect отклонён");
						return Err(TransportError::Connection(format!(
							"centrifugo connect: {code} {message}"
						)));
					}
					CentriFrame::Pub { event, data, .. } => {
						pending.push_back((event, data));
					}
					CentriFrame::Reply { .. } => {}
				}
			}
		}
		// Подписка на основной фид чата (обязательный: отказ валидит).
		// Ф4.5: счётчик команд вместо ручных +1/+2.
		let mut next_cmd_id = 2u64; // id 1 — connect
		subscribe_feed(
			&mut sink,
			&mut stream,
			&mut pending,
			next_cmd_id,
			format!("chatrooms.{chatroom_id}{CHAT_FEED_SUFFIX}"),
			"chatrooms",
			true,
		)
		.await?;
		next_cmd_id += 1;

		tracing::info!(
			chatroom_id,
			slug = %slug,
			pending = pending.len(),
			"[kick.connect] подписка chatrooms подтверждена"
		);

		// Task 14: фид live-статуса `channel.<id>` — StreamerIsLive /
		// StopStreamBroadcast. Отказ фида не валидит чат: статус просто
		// не приходит (viewers/live вкладки останутся пустыми).
		let mut live_feed_subscribed = false;
		if let Some(channel_id) = channel_id {
			live_feed_subscribed = subscribe_feed(
				&mut sink,
				&mut stream,
				&mut pending,
				next_cmd_id,
				format!("channel.{channel_id}"),
				"channel.<id>",
				false,
			)
			.await?;
			next_cmd_id += 1;
		}

		// Task 19: фид chatroom_<id> — подаренные сабы, награды (события
		// зеркалятся между алиасами; читаем каждый тип с одного фида,
		// docs/research/api-notes.md §Kick). Отказ фида не валидит чат.
		let chatroom_feed_subscribed = subscribe_feed(
			&mut sink,
			&mut stream,
			&mut pending,
			next_cmd_id,
			format!("chatroom_{chatroom_id}"),
			"chatroom_<id>",
			false,
		)
		.await?;
		next_cmd_id += 1;
		tracing::info!(
			chatroom_feed_subscribed,
			"[kick.connect] фид chatroom_<id> обработан"
		);

		// Рефреш за REFRESH_MARGIN_SECS до exp (KICK.md: refresh работает).
		let refresh_in = token
			.seconds_until_expiry()
			.saturating_sub(REFRESH_MARGIN_SECS)
			.max(1);
		self.connected = Some(Connected {
			slug: slug.clone(),
			chatroom_id,
			subscriber_badges,
			channel_id: if live_feed_subscribed {
				channel_id
			} else {
				None
			},
			sink,
			stream,
			client_id,
			realtime: self.realtime.clone(),
			refresh_at: Instant::now() + Duration::from_secs(refresh_in),
			last_activity: Instant::now(),
			next_cmd_id,
			pending,
		});
		Ok(())
	}

	async fn disconnect(&mut self) -> Result<(), TransportError> {
		if let Some(mut state) = self.connected.take() {
			tracing::info!(slug = %state.slug, "[kick.connect] отключение");
			// Task 11: явный WS Close — сервер видит штатный обрыв, а не
			// RST (меньше поводов для WAF-триггеров Kick).
			let _ = state.sink.send(WsMessage::Close(None)).await;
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
		let mut state = self.connected.take()?;
		match pump(&mut state).await {
			Pump::Event(event) => {
				self.connected = Some(state);
				Some(*event)
			}
			Pump::Closed => {
				self.connected = None;
				None
			}
		}
	}
}

/// Результат шага насоса событий.
enum Pump {
	Event(Box<ChatEvent>),
	/// Поток завершён — хаб пересоздаст транспорт.
	Closed,
}

/// Цикл чтения поверх принадлежащего состояния: `Connected` забирается
/// целиком (`take`), чтобы пинги/рефреш не конфликтовали с мутациями
/// `self.connected` из хаба.
async fn pump(state: &mut Connected) -> Pump {
	loop {
		// Буфер хендшейка: сначала раздаём отложенные публикации.
		if let Some((event, data)) = state.pending.pop_front() {
			if let Some(chat_event) = dispatch_event(
				&state.slug,
				state.chatroom_id,
				&event,
				&data,
				&state.subscriber_badges,
			) {
				return Pump::Event(Box::new(chat_event));
			}
			continue;
		}

		// Точечный рефреш JWT: не позже, чем за запас до exp.
		let wait = state
			.refresh_at
			.saturating_duration_since(Instant::now())
			.min(EVENT_POLL_CAP);
		let frame = match tokio::time::timeout(wait, state.stream.next()).await {
			Ok(frame) => frame,
			Err(_elapsed) => {
				// Слот истёк: либо пора рефрешить, либо сокет мёртв.
				if Instant::now() >= state.refresh_at {
					if !refresh_token(state).await {
						return Pump::Closed;
					}
				} else if state.last_activity.elapsed() > DEAD_SOCKET_AFTER {
					tracing::warn!(
						"[kick.transport] нет кадров дольше {DEAD_SOCKET_AFTER:?} — сокет мёртв"
					);
					return Pump::Closed;
				}
				continue;
			}
		};

		let Some(frame) = frame else {
			tracing::warn!("[kick.transport] поток WS закрыт");
			return Pump::Closed;
		};

		state.last_activity = Instant::now();
		let message = match frame {
			Ok(message) => message,
			Err(err) => {
				tracing::error!("[kick.transport] обрыв WS: {err}");
				return Pump::Closed;
			}
		};

		match message {
			WsMessage::Text(text) => {
				// H7: превью кадра собирается только при живом DEBUG —
				// chars().take(160).collect() на каждый кадр не бесплатен.
				if tracing::enabled!(tracing::Level::DEBUG) {
					let preview: String = text.chars().take(160).collect();
					tracing::debug!(bytes = text.len(), frame = %preview, "[kick.transport] кадр получен");
				}
				let frames = parse_frames(&text);
				// Пинги отвечаем сразу — включая хвост кадра: раньше они
				// терялись при досрочном return Pump::Event (B2).
				for parsed in &frames {
					if matches!(parsed, Ok(CentriFrame::Ping))
						&& let Err(err) = state.sink.send(WsMessage::text("{}")).await
					{
						tracing::error!("[kick.transport] pong не отправился: {err}");
						return Pump::Closed;
					}
				}
				if let Some(chat_event) = ingest_publications(
					&state.slug,
					state.chatroom_id,
					&state.subscriber_badges,
					&mut state.pending,
					frames,
				) {
					return Pump::Event(Box::new(chat_event));
				}
			}
			WsMessage::Ping(payload) => {
				tracing::debug!("[kick.transport] WS-ping → pong");
				let _ = state.sink.send(WsMessage::Pong(payload)).await;
			}
			WsMessage::Close(frame) => {
				let code = frame.as_ref().map(|close| close.code);
				let reason = frame
					.as_ref()
					.map_or_default(|close| close.reason.to_string());
				let terminal = close_code_is_terminal(code.map(u16::from));
				tracing::warn!(
					code = ?code,
					terminal,
					reason = %reason,
					"[kick.transport] сервер закрыл соединение"
				);
				// И терминальное, и обычное → Closed: хаб пересоздаст
				// транспорт (новый client_id при терминальном коде).
				return Pump::Closed;
			}
			_ => {}
		}
	}
}

/// Маппинг события чата → доменное; известные-but-не-мапим — DEBUG,
/// неизвестные — WARN (контракт деградирует тихо).
/// Ингест публикаций разобранного кадра: первое событие чата — наружу,
/// последующие Pub — в `pending` (B2: остаток батч-кадра раньше
/// выбрасывался досрочным `return` из цикла; раздача pending идёт с
/// вершины насоса). Пинги обрабатывает вызывающая сторона.
fn ingest_publications(
	slug: &str,
	chatroom_id: u64,
	subscriber_badges: &std::collections::HashMap<u64, String>,
	pending: &mut VecDeque<(String, serde_json::Value)>,
	frames: Vec<Result<CentriFrame, KickError>>,
) -> Option<ChatEvent> {
	let mut first: Option<ChatEvent> = None;
	let mut queued = 0usize;
	for parsed in frames {
		match parsed {
			Ok(CentriFrame::Pub { event, data, .. }) => {
				if first.is_some() {
					pending.push_back((event, data));
					queued += 1;
					continue;
				}
				if let Some(chat_event) =
					dispatch_event(slug, chatroom_id, &event, &data, subscriber_badges)
				{
					first = Some(chat_event);
				}
			}
			Ok(CentriFrame::Reply { id, kind }) => handle_reply(id, kind),
			Ok(CentriFrame::Ping) => {}
			Err(err) => {
				tracing::warn!("[kick.transport] кадр не разобран: {err}");
			}
		}
	}
	if queued > 0 {
		tracing::debug!(
			queued,
			pending_len = pending.len(),
			"[kick.transport] остаток батч-кадра отложен в pending"
		);
	}
	first
}

fn dispatch_event(
	slug: &str,
	chatroom_id: u64,
	event: &str,
	data: &serde_json::Value,
	subscriber_badges: &std::collections::HashMap<u64, String>,
) -> Option<ChatEvent> {
	match event {
		"App\\Events\\ChatMessageEvent" => {
			match map_message(data, slug, chatroom_id, subscriber_badges) {
				Ok(chat_event) => {
					tracing::debug!("[kick.transport] сообщение чата");
					Some(chat_event)
				}
				Err(err) => {
					tracing::warn!("[kick.transport] сообщение отбраковано: {err}");
					None
				}
			}
		}
		// Pusher-эпоха называла DeleteMessageEvent; Centrifugo —
		// MessageDeletedEvent (поддерживаем оба имени).
		"App\\Events\\MessageDeletedEvent" | "App\\Events\\DeleteMessageEvent" => {
			match map_delete(data, slug) {
				Ok(chat_event) => Some(chat_event),
				Err(err) => {
					tracing::warn!("[kick.transport] удаление не разобрано: {err}");
					None
				}
			}
		}
		"App\\Events\\SubscriptionEvent" => match map_subscription(data, slug) {
			Ok(chat_event) => Some(chat_event),
			Err(err) => {
				tracing::warn!("[kick.transport] подписка не разобрана: {err}");
				None
			}
		},
		"App\\Events\\UserBannedEvent" => match map_banned(data, slug) {
			Ok(chat_event) => Some(chat_event),
			Err(err) => {
				tracing::warn!("[kick.transport] бан не разобран: {err}");
				None
			}
		},
		// Task 19: фид chatroom_<id> — подарки/награды/пины; события
		// зеркалятся между алиасами, поэтому поддерживаем и префиксную
		// форму (App\\Events\…), и «голую».
		"GiftedSubscriptionsEvent" | "App\\Events\\GiftedSubscriptionsEvent" => {
			match map_gifted_subscriptions(data, slug) {
				Ok(chat_event) => Some(chat_event),
				Err(err) => {
					tracing::warn!("[kick.transport] подарки не разобраны: {err}");
					None
				}
			}
		}
		"KicksGifted" | "App\\Events\\KicksGifted" => match map_kicks_gifted(data, slug) {
			Ok(chat_event) => Some(chat_event),
			Err(err) => {
				tracing::warn!("[kick.transport] Kicks не разобраны: {err}");
				None
			}
		},
		"RewardRedeemedEvent" | "App\\Events\\RewardRedeemedEvent" => {
			match map_reward_redeemed(data, slug) {
				Ok(chat_event) => Some(chat_event),
				Err(err) => {
					tracing::warn!("[kick.transport] награда не разобрана: {err}");
					None
				}
			}
		}
		"PinnedMessageCreatedEvent" | "App\\Events\\PinnedMessageCreatedEvent" => {
			match map_pinned_created(data, slug) {
				Ok(chat_event) => Some(chat_event),
				Err(err) => {
					tracing::warn!("[kick.transport] закреп не разобран: {err}");
					None
				}
			}
		}
		"PinnedMessageDeletedEvent" | "App\\Events\\PinnedMessageDeletedEvent" => {
			match map_pinned_deleted(data, slug) {
				Ok(chat_event) => Some(chat_event),
				Err(err) => {
					tracing::warn!("[kick.transport] снятие пина не разобрано: {err}");
					None
				}
			}
		}
		// Task 14: live-статус канала (фид channel.<id>). Зрители —
		// lenient: форма payload не зафиксирована, ищем типовые поля.
		"App\\Events\\StreamerIsLive" => {
			let viewers = ["viewers", "viewer_count", "viewersCount"]
				.iter()
				.find_map(|key| data.get(key).and_then(serde_json::Value::as_u64))
				.or_else(|| {
					[
						"/channel/livestream/viewers",
						"/channel/livestream/viewer_count",
					]
					.iter()
					.find_map(|ptr| data.pointer(ptr).and_then(serde_json::Value::as_u64))
				});
			tracing::info!(
				slug = %slug,
				viewers = ?viewers,
				"[kick.transport] стрим начался"
			);
			Some(ChatEvent::PlatformStatus {
				platform: Platform::Kick,
				channel: slug.to_owned(),
				live: true,
				viewers,
			})
		}
		"App\\Events\\StopStreamBroadcast" => {
			tracing::info!(slug = %slug, "[kick.transport] стрим закончился");
			Some(ChatEvent::PlatformStatus {
				platform: Platform::Kick,
				channel: slug.to_owned(),
				live: false,
				viewers: None,
			})
		}
		// Известные события, не попадающие в MVP-маппинг.
		"App\\Events\\UserUnbannedEvent"
		| "App\\Events\\ChatroomClearEvent"
		| "App\\Events\\StreamHostEvent"
		| "App\\Events\\PollUpdateEvent"
		| "App\\Events\\PollDeleteEvent" => {
			tracing::debug!(
				event = event,
				"[kick.transport] служебное событие — пропущено"
			);
			None
		}
		other => {
			tracing::warn!(
				event = other,
				"[kick.transport] неизвестное событие — смена контракта?"
			);
			None
		}
	}
}

/// Ответы на команды в событийном цикле.
fn handle_reply(id: u64, kind: CentriReply) {
	match kind {
		CentriReply::Error { code, message } => {
			// 109 — токен истёк; рефреш будет в свой слот. Прочие — WARN.
			if code == 109 {
				tracing::warn!(id, "[kick.transport] сервер: токен истёк (109)");
			} else {
				tracing::warn!(id, code, %message, "[kick.transport] отказ команды");
			}
		}
		CentriReply::RefreshAck => {
			tracing::debug!(id, "[kick.transport] refresh подтверждён");
		}
		CentriReply::SubscribeAck => {
			tracing::debug!(id, "[kick.transport] повторный ack подписки");
		}
		CentriReply::Connect { .. } => {
			tracing::debug!(id, "[kick.transport] повторный connect-ответ");
		}
		CentriReply::Other => {
			tracing::debug!(id, "[kick.transport] прочий ответ команды");
		}
	}
}

/// Точечный рефреш гостевого токена (тот же client_id). false —
/// рефреш не удался: соединение следует закрыть (хаб пересоздаст).
async fn refresh_token(state: &mut Connected) -> bool {
	let token = match state.realtime.guest_token(&state.client_id).await {
		Ok(token) => token,
		Err(err) => {
			tracing::error!("[kick.transport] рефреш: токен не получен: {err}");
			return false;
		}
	};
	let id = state.next_cmd_id;
	state.next_cmd_id += 1;
	let refresh = serde_json::json!({
		"id": id,
		"refresh": { "token": token.token }
	});
	if let Err(err) = state.sink.send(WsMessage::text(refresh.to_string())).await {
		tracing::error!("[kick.transport] рефреш не отправился: {err}");
		return false;
	}
	let refresh_in = token
		.seconds_until_expiry()
		.saturating_sub(REFRESH_MARGIN_SECS)
		.max(1);
	state.refresh_at = Instant::now() + Duration::from_secs(refresh_in);
	tracing::info!(
		id,
		left = token.seconds_until_expiry(),
		"[kick.transport] refresh отправлен"
	);
	true
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::chat::models::BadgeKind;
	use std::collections::HashMap;

	fn unwrap_message(event: &ChatEvent) -> (&str, &str, &crate::chat::models::Author) {
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		(message.channel(), message.text(), message.author())
	}

	fn system_text(event: &ChatEvent) -> String {
		let ChatEvent::System { text, platform, .. } = event else {
			panic!("ожидали System");
		};
		assert_eq!(*platform, Platform::Kick);
		text.clone()
	}

	#[test]
	fn badges_v2_plus_classic_merge_subscriber() {
		// Репорт 2026-12-26 (дамп): саб только в classic badges, v2 несёт
		// кастомный бейдж и уровень с готовой картинкой. Ожидаем 3 бейджа:
		// кастом (image_url), уровень (image_url + титул «Уровень N»),
		// саб (картинка из каталога канала по месяцам).
		let identity = Identity {
			color: Some("#FFFFFF".to_owned()),
			badges: vec![KickBadgeClassic {
				r#type: "subscriber".to_owned(),
				count: Some(3),
			}],
			badges_v2: vec![
				KickBadgeV2 {
					name: "rs_ags_blade".to_owned(),
					badge_type: Some("global".to_owned()),
					selected: Some(true),
					count: None,
					image_url: Some(
						"https://ext.cdn.kick.com/chat/badges/rs_ags_blade_26f41c3c.png".to_owned(),
					),
					metadata: None,
				},
				KickBadgeV2 {
					name: "level".to_owned(),
					badge_type: Some("global".to_owned()),
					selected: Some(true),
					count: None,
					image_url: Some("https://ext.cdn.kick.com/chat/badges/56_x.png".to_owned()),
					metadata: Some(KickBadgeMetadata {
						level: Some(serde_json::json!(56)),
					}),
				},
			],
		};

		let mut subscriber_badges = HashMap::new();
		subscriber_badges.insert(3, "https://files.kick.com/sub-3.png".to_owned());
		let badges = map_badges(&identity, &subscriber_badges);

		assert_eq!(badges.len(), 3, "кастом + уровень + саб");
		assert!(badges[0].image.is_some(), "кастомный бейдж v2 с картинкой");
		let title = badges[1].image.as_ref().map(|img| img.title.as_str());
		assert!(
			title == Some("Level 56") || title == Some("Уровень 56"),
			"титул уровня человекочитаем: {title:?}"
		);
		assert!(
			matches!(badges[2].kind, BadgeKind::Subscriber),
			"саб из classic"
		);
		assert_eq!(
			badges[2].image.as_ref().map(|img| img.url.as_str()),
			Some("https://files.kick.com/sub-3.png"),
			"картинка саба из каталога по месяцам"
		);
	}

	#[test]
	fn badges_v2_maps_image_url_and_viewer_level() {
		// Фидбек 2026-12-22: канальный бейдж badges_v2 несёт готовый
		// `image_url` — рисуем его без каталога; у уровня зрителя
		// картинки нет — kind `level-N` (медаль + «Уровень N»).
		let identity = Identity {
			color: None,
			badges: Vec::new(),
			badges_v2: vec![
				KickBadgeV2 {
					name: "GoldenK".to_owned(),
					badge_type: None,
					selected: Some(true),
					count: None,
					image_url: Some(
						"https://ext.cdn.kick.com/chat/badges/GoldenK_019f.png".to_owned(),
					),
					metadata: None,
				},
				KickBadgeV2 {
					name: "Level52".to_owned(),
					badge_type: None,
					selected: Some(true),
					count: None,
					image_url: None,
					metadata: Some(KickBadgeMetadata {
						level: Some(serde_json::json!(52)),
					}),
				},
				KickBadgeV2 {
					name: "Скрытый".to_owned(),
					badge_type: None,
					selected: Some(false),
					count: None,
					image_url: Some("https://example/hidden.png".to_owned()),
					metadata: None,
				},
			],
		};

		let badges = map_badges(&identity, &HashMap::new());
		assert_eq!(badges.len(), 2, "selected:false скрыт");

		assert_eq!(
			badges[0]
				.image
				.as_ref()
				.expect("канальный бейдж с картинкой")
				.url,
			"https://ext.cdn.kick.com/chat/badges/GoldenK_019f.png"
		);
		assert!(
			matches!(&badges[1].kind, BadgeKind::Other(name) if name == "level-52"),
			"уровень зрителя → kind level-52, kind: {:?}",
			badges[1].kind
		);
		assert!(badges[1].image.is_none(), "у уровня нет картинки");
	}

	#[test]
	fn batch_frame_with_two_pubs_delivers_both_events() {
		// B2: насос возвращал первое событие и выбрасывал остаток кадра;
		// остаток откладывается в pending и раздаётся на следующем шаге.
		let mk_pub = |id: &str, content: &str| {
			Ok(CentriFrame::Pub {
				channel: "chatrooms.410517".to_owned(),
				event: "App\\Events\\ChatMessageEvent".to_owned(),
				data: serde_json::json!({
					"id": id,
					"chatroom_id": 410_517,
					"content": content,
					"type": "message",
					"sender": {
						"id": 9,
						"username": "tester",
						"identity": {"color": "#53FC18", "badges": []}
					}
				}),
			})
		};

		let frames: Vec<Result<CentriFrame, KickError>> =
			vec![mk_pub("kick-1", "первое"), mk_pub("kick-2", "второе")];
		let mut pending: VecDeque<(String, serde_json::Value)> = VecDeque::new();
		let badges = HashMap::new();

		let first = ingest_publications("xqc", 410_517, &badges, &mut pending, frames)
			.expect("первое событие из кадра");
		let ChatEvent::Message(m1) = &first else {
			panic!("ожидали Message");
		};
		assert_eq!(m1.text(), "первое");
		assert_eq!(pending.len(), 1, "остаток кадра — в pending");

		// Следующий шаг насоса: раздача отложенной публикации.
		let (event, data) = pending.pop_front().expect("отложенная публикация");
		let second =
			dispatch_event("xqc", 410_517, &event, &data, &badges).expect("второе событие");
		let ChatEvent::Message(m2) = second else {
			panic!("ожидали Message");
		};
		assert_eq!(m2.text(), "второе");
	}

	#[test]
	fn kick_subscriber_badge_gets_channel_image() {
		// Запрос 2026-12-21 (автоматизация): тег subscriber несёт месяцы
		// в count; картинка — из channel-v2 канала (subscriber_badges),
		// без ручных каталогов.
		let data = serde_json::json!({
			"id": "kick-1",
			"chatroom_id": 410_517,
			"content": "с саб-бейджем",
			"type": "message",
			"sender": {
				"id": 9,
				"username": "SubViewer",
				"identity": {
					"color": "#53FC18",
					"badges": [{"type": "subscriber", "count": 6}]
				}
			}
		});
		let mut subscriber_badges = std::collections::HashMap::new();
		subscriber_badges.insert(
			6,
			"https://files.kick.com/channel_subscriber_badges/97978/conversion/original-fullsize.png"
				.to_owned(),
		);
		let event = map_message(&data, "xqc", 410_517, &subscriber_badges).expect("событие");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		let image = message
			.author()
			.badges
			.first()
			.and_then(|badge| badge.image.as_ref())
			.expect("картинка саб-бейджа из channel-v2");
		assert!(
			image.url.contains("files.kick.com"),
			"CDN Kick: {}",
			image.url
		);
		assert!(
			image.title.contains('6'),
			"месяцы в тултипе: {}",
			image.title
		);

		// Не-саб без count — остаётся на иконке роли, без картинки.
		let data = serde_json::json!({
			"id": "kick-2",
			"chatroom_id": 410_517,
			"content": "модератор",
			"type": "message",
			"sender": {
				"id": 10,
				"username": "ModViewer",
				"identity": {
					"color": null,
					"badges": [{"type": "moderator"}]
				}
			}
		});
		let event = map_message(&data, "xqc", 410_517, &subscriber_badges).expect("событие");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		assert!(
			message.author().badges[0].image.is_none(),
			"не-саб без картинки не получает изображение"
		);
	}

	#[test]
	fn kick_live_events_map_to_platform_status() {
		// Task 16: фид channel.<id> — StreamerIsLive/StopStreamBroadcast
		// → PlatformStatus (live вкл/выкл), зрителей Kick не отдаёт.
		let on = dispatch_event(
			"xqc",
			668,
			"App\\Events\\StreamerIsLive",
			&serde_json::json!({}),
			&std::collections::HashMap::new(),
		)
		.expect("live-событие маппится");
		let ChatEvent::PlatformStatus {
			platform,
			channel,
			live,
			viewers,
		} = on
		else {
			panic!("ожидали PlatformStatus");
		};
		assert_eq!(platform, Platform::Kick);
		assert_eq!(channel, "xqc");
		assert!(live);
		assert_eq!(viewers, None);

		let off = dispatch_event(
			"xqc",
			668,
			"App\\Events\\StopStreamBroadcast",
			&serde_json::json!({}),
			&std::collections::HashMap::new(),
		)
		.expect("офлайн-событие маппится");
		let ChatEvent::PlatformStatus { live, .. } = off else {
			panic!("ожидали PlatformStatus");
		};
		assert!(!live);

		// Task 14: зрители — lenient из вложенного livestream (форма
		// payload Kick не зафиксирована).
		let on_with_viewers = dispatch_event(
			"xqc",
			668,
			"App\\Events\\StreamerIsLive",
			&serde_json::json!({
				"channel": { "livestream": { "viewer_count": 1500 } }
			}),
			&std::collections::HashMap::new(),
		)
		.expect("live-событие с зрителями маппится");
		let ChatEvent::PlatformStatus { viewers, .. } = on_with_viewers else {
			panic!("ожидали PlatformStatus");
		};
		assert_eq!(viewers, Some(1500));
	}

	#[test]
	fn pub_frame_with_string_data_is_parsed() {
		let raw = r#"{"push":{"channel":"chatrooms.410517.v2","pub":{"data":{"event":"App\\Events\\ChatMessageEvent","data":"{\"content\":\"привет\",\"sender\":{\"id\":9,\"username\":\"Вася\"}}"}}}}"#;
		let mut frames = parse_frames(raw);
		assert_eq!(frames.len(), 1);
		let CentriFrame::Pub {
			channel,
			event,
			data,
		} = frames.remove(0).expect("кадр")
		else {
			panic!("ожидали Pub");
		};
		assert_eq!(channel, "chatrooms.410517.v2");
		assert!(event.contains("ChatMessageEvent"), "{event}");
		assert_eq!(data["content"], "привет");
	}

	#[test]
	fn multiline_frame_yields_multiple_frames() {
		// Несколько команд в одном кадре — по строке (KICK.md §6.1).
		let raw = "{}\n{\"id\":2,\"subscribe\":{}}\n";
		let frames = parse_frames(raw);
		assert_eq!(frames.len(), 2);
		assert_eq!(frames[0].as_ref().expect("ping"), &CentriFrame::Ping);
		assert!(matches!(
			frames[1].as_ref().expect("ack"),
			CentriFrame::Reply {
				id: 2,
				kind: CentriReply::SubscribeAck
			}
		));
	}

	#[test]
	fn connect_reply_carries_ping_and_ttl() {
		let raw = r#"{"id":1,"connect":{"client":"abc","version":"6.9.7 PRO","expires":true,"ttl":2699,"ping":25,"pong":true}}"#;
		let mut frames = parse_frames(raw);
		let CentriFrame::Reply {
			id: 1,
			kind: CentriReply::Connect { version, ping, ttl },
		} = frames.remove(0).expect("кадр")
		else {
			panic!("ожидали Connect");
		};
		assert_eq!(version.as_deref(), Some("6.9.7 PRO"));
		assert_eq!(ping, Some(25));
		assert_eq!(ttl, Some(2699));
	}

	#[test]
	fn error_reply_carries_code_and_message() {
		let raw = r#"{"id":3,"error":{"code":103,"message":"permission denied"}}"#;
		let mut frames = parse_frames(raw);
		let CentriFrame::Reply {
			id: 3,
			kind: CentriReply::Error { code, message },
		} = frames.remove(0).expect("кадр")
		else {
			panic!("ожидали Error");
		};
		assert_eq!(code, 103);
		assert_eq!(message, "permission denied");
	}

	#[test]
	fn chat_message_maps_author_color_badges_and_native_emotes() {
		let data = serde_json::json!({
			"content": "emoteCool привет из кика",
			"sender": {
				"id": 9,
				"username": "Вася",
				"identity": {
					"color": "#53FC18",
					"badges_v2": [
						{"name": "moderator", "badge_type": "moderator", "selected": true},
						{"name": "founder", "badge_type": "founder", "selected": false}
					]
				}
			},
			"emotes": [{"position": 0, "id": "emote-abc", "name": "emoteCool"}]
		});
		let event =
			map_message(&data, "xqc", 410_517, &std::collections::HashMap::new()).expect("событие");
		let (channel, text, author) = unwrap_message(&event);

		assert_eq!(channel, "xqc");
		assert_eq!(text, "emoteCool привет из кика");
		assert_eq!(author.display, "Вася");
		assert_eq!(author.login, "вася");
		assert_eq!(author.id, "9");
		assert_eq!(author.color.as_deref(), Some("#53FC18"));
		assert_eq!(author.badges, vec![Badge::of_kind(BadgeKind::Moderator)]);

		let ChatEvent::Message(message) = &event else {
			unreachable!()
		};
		assert_eq!(message.platform(), Platform::Kick);
		assert_eq!(message.channel_id(), Some("410517"));

		let native = message.emotes();
		assert_eq!(native.len(), 1);
		assert_eq!((native[0].start, native[0].end), (0, 9));
		assert_eq!(
			native[0].url_at(1),
			Some("https://files.kick.com/emotes/emote-abc/fullsize")
		);
	}

	#[test]
	fn classic_badges_map_to_domain() {
		let data = serde_json::json!({
			"content": "привет",
			"sender": {
				"id": 1,
				"username": "viewer",
				"identity": {
					"color": null,
					"badges": [{"type": "moderator"}, {"type": "sub_gifter"}]
				}
			}
		});
		let event =
			map_message(&data, "kick", 1, &std::collections::HashMap::new()).expect("событие");
		let (_, _, author) = unwrap_message(&event);
		assert_eq!(
			author.badges,
			vec![
				Badge::of_kind(BadgeKind::Moderator),
				Badge::of_kind(BadgeKind::Other("sub_gifter".to_owned())),
			]
		);
	}

	#[test]
	fn emote_tokens_replaced_with_positions() {
		let (text, emotes) =
			parse_emote_tokens("[emote:01abc:emoteCool] привет [emote:02def:kekw] из кика");
		assert_eq!(text, "emoteCool привет kekw из кика");
		assert_eq!(emotes.len(), 2);
		assert_eq!(emotes[0].id, "01abc");
		assert_eq!((emotes[0].position, emotes[1].position), (0, 17));
	}

	#[test]
	fn emote_tokens_without_close_bracket_stay_text() {
		let (text, emotes) = parse_emote_tokens("привет [emote:01abc:emoteCool");
		assert_eq!(text, "привет [emote:01abc:emoteCool");
		assert!(emotes.is_empty());
	}

	#[test]
	fn delete_maps_to_message_deleted() {
		// Task 17: MessageDeleted — реальное удаление по uuid, не серый текст.
		let data = serde_json::json!({ "message": { "id": "uuid-777" } });
		let event = map_delete(&data, "draculancs").expect("событие");
		let ChatEvent::MessageDeleted {
			platform,
			channel,
			message_id,
		} = event
		else {
			panic!("ожидали MessageDeleted, получено: {event:?}");
		};
		assert_eq!(platform, Platform::Kick);
		assert_eq!(channel, "draculancs");
		assert_eq!(message_id, "uuid-777");
	}

	#[test]
	fn subscription_maps_months() {
		let data = serde_json::json!({"username": "Вася", "months": 3});
		let event = map_subscription(&data, "xqc").expect("событие");
		assert!(system_text(&event).contains("subscribed (3 mo.)"));
	}

	fn system_parts(event: &ChatEvent) -> (String, bool) {
		let ChatEvent::System { text, accent, .. } = event else {
			panic!("ожидали System");
		};
		(text.clone(), *accent)
	}

	#[test]
	fn feed_events_map_to_accent_systems() {
		// Task 19: подарки/награды/пины → System с акцентом.
		let gifted = serde_json::json!({
			"correlation_id": "c-1",
			"gifter_username": "щедрый",
			"gifted_total": 5,
			"chunk_details": [{"username": "viewer1"}]
		});
		let (text, accent) =
			system_parts(&map_gifted_subscriptions(&gifted, "xqc").expect("событие"));
		assert!(accent, "подарки — акцентные");
		assert!(
			text.contains("щедрый") && text.contains('5'),
			"текст: {text}"
		);

		let kicks = serde_json::json!({
			"sender_username": "spam",
			"recipient_username": "xqc",
			"kicks": 100
		});
		let (text, accent) = system_parts(&map_kicks_gifted(&kicks, "xqc").expect("событие"));
		assert!(accent);
		assert!(
			text.contains("spam") && text.contains("xqc") && text.contains("100"),
			"текст: {text}"
		);

		let reward = serde_json::json!({"username": "viewer", "reward_name": "Wishlist request"});
		let (text, accent) = system_parts(&map_reward_redeemed(&reward, "xqc").expect("событие"));
		assert!(accent);
		assert!(
			text.contains("viewer") && text.contains("Wishlist request"),
			"текст: {text}"
		);

		let pin = serde_json::json!({
			"message": {
				"id": "m-1",
				"content": "правила чата",
				"sender": {"username": "mod_mike"}
			}
		});
		let (text, accent) = system_parts(&map_pinned_created(&pin, "xqc").expect("событие"));
		assert!(accent);
		assert!(
			text.contains("mod_mike") && text.contains("правила чата"),
			"текст: {text}"
		);

		let (text, accent) =
			system_parts(&map_pinned_deleted(&serde_json::json!({}), "xqc").expect("событие"));
		assert!(accent);
		assert!(text.contains("removed"), "текст: {text}");
	}

	#[test]
	fn feed_lenient_on_unknown_shapes() {
		// Формы payload не зафиксированы (api-notes): пустые/чужие поля
		// деградируют в осмысленный текст, не паникуют.
		let (text, accent) = system_parts(
			&map_gifted_subscriptions(&serde_json::json!({}), "xqc").expect("событие"),
		);
		assert!(accent);
		assert!(!text.is_empty(), "текст: {text}");

		let (text, _) = system_parts(
			&map_reward_redeemed(
				&serde_json::json!({"user": {"username": "объект"}, "reward": "простая"}),
				"xqc",
			)
			.expect("событие"),
		);
		assert!(
			text.contains("объект") && text.contains("простая"),
			"текст: {text}"
		);
	}

	#[test]
	fn badges_v2_unknown_type_maps_other_and_hidden_skipped() {
		// Task 23 (пробел парсера): позитив — неизвестный badge_type
		// маппится в Other (не теряется); негатив — скрытый бейдж
		// (selected:false, KICK.md §6.2) исключается из набора.
		let data = serde_json::json!({
			"content": "привет",
			"sender": {
				"id": 2,
				"username": "viewer2",
				"identity": {
					"color": null,
					"badges_v2": [
						{"name": "sub_gifter", "badge_type": "sub_gifter", "selected": true},
						{"name": "founder", "badge_type": "founder", "selected": false}
					]
				}
			}
		});
		let event =
			map_message(&data, "kick", 1, &std::collections::HashMap::new()).expect("событие");
		let (_, _, author) = unwrap_message(&event);
		assert_eq!(
			author.badges,
			vec![Badge::of_kind(BadgeKind::Other("sub_gifter".to_owned()))],
			"unknown → Other, скрытый — пропущен"
		);
	}

	#[test]
	fn ban_maps_timeout_and_permanent() {
		let timeout =
			serde_json::json!({"user": {"username": "Вася"}, "permanent": false, "duration": 5});
		assert!(
			system_text(&map_banned(&timeout, "xqc").expect("событие"))
				.contains("timed out (5 min")
		);

		let permanent = serde_json::json!({"user": {"username": "Вася"}, "permanent": true});
		let text = system_text(&map_banned(&permanent, "xqc").expect("событие"));
		assert!(text.contains("banned") && text.contains("Вася"));
	}

	#[test]
	fn close_codes_classified_by_centrifugo_table() {
		assert!(!close_code_is_terminal(Some(3000)));
		assert!(!close_code_is_terminal(Some(4200)));
		assert!(close_code_is_terminal(Some(3500)));
		assert!(close_code_is_terminal(Some(4500)));
		assert!(!close_code_is_terminal(None));
	}

	#[tokio::test]
	async fn send_is_unsupported_in_read_only_mvp() {
		let mut transport = KickChatTransport::with_api(KickApi::new());
		let err = transport.send("привет").await.unwrap_err();
		assert!(matches!(err, TransportError::Unsupported));
	}

	/// Живой пробник полного гостевого флоу (запуск вручную):
	/// `KICK_PROBE_CHANNEL=<slug> cargo test kick_live_probe -- --ignored --nocapture`
	/// ВАЖНО: next_event НЕ оборачивается в per-call таймаут — дроп
	/// future уносит `state` с открытым сокетом; внешний таймаут на
	/// весь прогон (60 с).
	#[test]
	#[ignore = "живой WS-флоу Kick — запуск только вручную"]
	fn kick_live_probe() {
		let _ = tracing_subscriber::fmt()
			.with_max_level(tracing::Level::DEBUG)
			.try_init();
		let rt = tokio::runtime::Runtime::new().expect("runtime");
		rt.block_on(async {
			let slug = std::env::var("KICK_PROBE_CHANNEL").unwrap_or_else(|_| "xqc".to_owned());
			let mut transport = KickChatTransport::new();
			match transport.connect(&slug).await {
				Ok(()) => println!("PROBE OK: подключено к {slug}"),
				Err(err) => {
					println!("PROBE FAIL: {err}");
					return;
				}
			}
			let probe = async {
				loop {
					if let Some(event) = transport.next_event().await {
						println!("EVENT: {event:?}");
					} else {
						println!("PROBE: поток закрыт");
						return;
					}
				}
			};
			match tokio::time::timeout(Duration::from_secs(60), probe).await {
				Ok(()) => {}
				Err(_) => println!("PROBE DONE (окно 60 с истекло)"),
			}
		});
	}
}
