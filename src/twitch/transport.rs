//! `TwitchIrcTransport` — адаптер порта `ChatTransport` на крейте `twitch-irc`.
//!
//! Один транспорт = одно подключение к одному каналу (контракт порта).
//! MVP — чтение без токена: `ClientConfig::default()` крейта подключается
//! анонимно (ник `justinfan…`). Автопереподключение и rejoin делает сам
//! крейт (connection pool), поэтому ручной backoff здесь не нужен.
//!
//! Будущая фаза авторизации (см. Requirements Reconciliation плана):
//! `ClientConfig::new_simple(RefreshingLoginCredentials::new(...))` —
//! refresh-токен в файле 0600, токены никогда не логируются. Тогда `send`
//! включается через `client.say(...)` вместо `TransportError::Unsupported`.

use async_trait::async_trait;
use rust_i18n::t;
use twitch_irc::message::{
	IRCMessage, RGBColor, ServerMessage, TwitchUserBasics, UserNoticeEvent, UserNoticeMessage,
};
use twitch_irc::{ClientConfig, SecureTCPTransport, TwitchIRCClient};

use crate::chat::models::{
	Author, Badge, BadgeKind, ChatEvent, ChatMessage, MessageHighlight, NativeEmote, Platform,
	ReplyContext,
};
use crate::chat::transport::{ChatTransport, TransportError};

type Client = TwitchIRCClient<SecureTCPTransport, StaticLoginCredentials>;
type Incoming = tokio::sync::mpsc::UnboundedReceiver<ServerMessage>;

use twitch_irc::login::StaticLoginCredentials;

/// Нормализация имени канала: trim, без ведущего `#`, нижний регистр
/// (IRC-логины Twitch всегда в нижнем регистре).
fn normalize_channel(channel: &str) -> String {
	channel.trim().trim_start_matches('#').to_lowercase()
}

/// Бейджи Twitch → доменные `Badge`: тип + версия тега (тиры сабов
/// 1–24, Task 18), незнакомые — `Other(name)`. Картинка/тултип
/// разрешаются позже по кешу наборов (state, Task 18) — здесь `None`.
///
/// Месяцы подписки — из `badge-info` (семантика доков IRC: `badges` —
/// версия КАРТИНКИ бейджа, `badge-info` — накопленные месяцы; они
/// расходятся — фикс 2026-12-22: у 2-месячного подписчика
/// `badges=subscriber/0`, а месяцы только в `badge-info`).
fn map_badges(
	badges: Vec<twitch_irc::message::Badge>,
	badge_info: &[twitch_irc::message::Badge],
) -> Vec<Badge> {
	let sub_months = badge_info
		.iter()
		.find(|info| info.name == "subscriber")
		.and_then(|info| info.version.parse::<u64>().ok());
	badges
		.into_iter()
		.map(|b| Badge {
			months: (b.name == "subscriber").then_some(sub_months).flatten(),
			kind: match b.name.as_str() {
				"broadcaster" => BadgeKind::Broadcaster,
				"moderator" => BadgeKind::Moderator,
				"subscriber" => BadgeKind::Subscriber,
				"vip" => BadgeKind::Vip,
				other => BadgeKind::Other(other.to_owned()),
			},
			version: Some(b.version),
			image: None,
		})
		.collect()
}

/// Цвет ника Twitch (RGB) → hex-строка вида "#FF0000" для доменной модели.
fn color_to_hex(color: RGBColor) -> String {
	format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b)
}

/// Хайлайты чата Twitch (запрос 2026-12-21): теги highlight-фичи
/// (`first-msg=1` — первое сообщение зрителя, `returning-chatter` —
/// вернулся после паузы; у обычных строк значение «0») и чир —
/// готовое поле `bits` крейта. Сырые теги берём из `source`: крейт
/// эту фичу не типизировал.
fn map_highlights(source: &IRCMessage, bits: Option<u64>) -> Vec<MessageHighlight> {
	let tag = |key: &str| {
		source
			.tags
			.0
			.get(key)
			.map(String::as_str)
			.filter(|value| !value.is_empty())
	};

	let mut highlights = Vec::new();
	if tag("first-msg") == Some("1") {
		highlights.push(MessageHighlight::FirstMessage);
	}
	if let Some(days) = tag("returning-chatter")
		&& days != "0"
	{
		tracing::debug!(days, "[twitch.transport] хайлайт: вернувшийся зритель");
		highlights.push(MessageHighlight::ReturningChatter);
	}
	if let Some(bits) = bits.filter(|bits| *bits > 0) {
		highlights.push(MessageHighlight::Cheer { bits });
	}
	// Награда за баллы канала (запрос 2026-12-22): PRIVMSG с тегом
	// `custom-reward-id` — зритель активировал награду с сообщением.
	if tag("custom-reward-id").is_some() {
		tracing::debug!("[twitch.transport] хайлайт: награда за баллы канала");
		highlights.push(MessageHighlight::Reward);
	}
	highlights
}

/// UserNotice → системное событие чата (запрос 2026-12-21): тип
/// события (`msg-id`) и его `msg-param-*` разворачиваются в
/// локализованный акцентный текст — рейды, подписки, подарки,
/// анонсы, ритуалы и бейджи bits раньше приходили серой строкой
/// Twitch (у рейдов она часто пустая). Незнакомые типы — серым
/// текстом Twitch; совсем без текста — пропускаются.
fn usernotice_to_event(n: UserNoticeMessage) -> Option<ChatEvent> {
	let user = n.sender.name.clone();
	let (text, accent) = match &n.event {
		UserNoticeEvent::SubOrResub {
			is_resub,
			cumulative_months,
			sub_plan,
			..
		} => {
			let plan = plan_label(sub_plan);
			if *is_resub {
				let shared = n
					.message_text
					.as_deref()
					.map(str::trim)
					.filter(|text| !text.is_empty());
				match shared {
					Some(message) => (
						t!(
							"chat.event.resub",
							user = user,
							plan = plan,
							months = cumulative_months,
							text = message
						)
						.to_string(),
						true,
					),
					None => (
						t!(
							"chat.event.resub_no_text",
							user = user,
							plan = plan,
							months = cumulative_months
						)
						.to_string(),
						true,
					),
				}
			} else {
				(
					t!(
						"chat.event.sub",
						user = user,
						plan = plan,
						months = cumulative_months
					)
					.to_string(),
					true,
				)
			}
		}
		UserNoticeEvent::Raid { viewer_count, .. } => (
			t!("chat.event.raid", user = user, count = viewer_count).to_string(),
			true,
		),
		UserNoticeEvent::SubGift {
			is_sender_anonymous,
			recipient,
			sub_plan,
			num_gifted_months,
			..
		} => {
			let gifter = if *is_sender_anonymous {
				t!("chat.event.anonymous").to_string()
			} else {
				user.clone()
			};
			let plan = plan_label(sub_plan);
			if *num_gifted_months > 1 {
				(
					t!(
						"chat.event.sub_gift_months",
						gifter = gifter,
						recipient = recipient.name,
						plan = plan,
						months = num_gifted_months
					)
					.to_string(),
					true,
				)
			} else {
				(
					t!(
						"chat.event.sub_gift",
						gifter = gifter,
						recipient = recipient.name,
						plan = plan
					)
					.to_string(),
					true,
				)
			}
		}
		UserNoticeEvent::SubMysteryGift {
			mass_gift_count, ..
		} => (
			t!(
				"chat.event.sub_mystery_gift",
				gifter = user,
				count = mass_gift_count
			)
			.to_string(),
			true,
		),
		UserNoticeEvent::AnonSubMysteryGift {
			mass_gift_count, ..
		} => (
			t!(
				"chat.event.sub_mystery_gift",
				gifter = t!("chat.event.anonymous").to_string(),
				count = mass_gift_count
			)
			.to_string(),
			true,
		),
		UserNoticeEvent::GiftPaidUpgrade { gifter_name, .. } => (
			t!("chat.event.gift_upgrade", user = user, gifter = gifter_name).to_string(),
			true,
		),
		UserNoticeEvent::AnonGiftPaidUpgrade { .. } => (
			t!("chat.event.gift_upgrade_anon", user = user).to_string(),
			true,
		),
		UserNoticeEvent::Ritual { .. } => (t!("chat.event.ritual", user = user).to_string(), true),
		UserNoticeEvent::BitsBadgeTier { threshold } => (
			t!("chat.event.bits_tier", user = user, tier = threshold).to_string(),
			true,
		),
		UserNoticeEvent::Announcement { .. } => {
			match n
				.message_text
				.as_deref()
				.map(str::trim)
				.filter(|text| !text.is_empty())
			{
				Some(message) => (
					t!("chat.event.announcement", user = user, text = message).to_string(),
					true,
				),
				None => {
					tracing::debug!("[twitch.transport] анонс без текста — пропущено");
					return None;
				}
			}
		}
		_ => {
			// Незнакомые msg-id (unraid, rewardgift, primepaidupgrade,
			// …): текст Twitch, если он есть; серым — как раньше.
			if n.system_message.trim().is_empty() {
				tracing::debug!(
					event_id = %n.event_id,
					"[twitch.transport] UserNotice без текста — пропущено"
				);
				return None;
			}
			(n.system_message.clone(), false)
		}
	};

	Some(ChatEvent::System {
		platform: Platform::Twitch,
		channel: n.channel_login,
		text,
		accent,
	})
}

/// План подписки Twitch (`Prime`/`1000`/`2000`/`3000`) → метка.
fn plan_label(sub_plan: &str) -> String {
	match sub_plan {
		"Prime" => t!("chat.event.plan_prime").to_string(),
		"1000" => t!("chat.event.plan_tier", tier = 1).to_string(),
		"2000" => t!("chat.event.plan_tier", tier = 2).to_string(),
		"3000" => t!("chat.event.plan_tier", tier = 3).to_string(),
		other => other.to_owned(),
	}
}

/// Родные смайлы Twitch (тег `emotes`) → позиционные аннотации домена
/// (Task 15.1). Диапазоны twitch-irc отсчитаны от исходного текста,
/// а доменная модель обрезает пробелы по краям — сдвигаем на число
/// ведущих пробелов и отбрасываем уехавшие за край диапазоны.
fn map_native_emotes(raw_text: &str, emotes: &[twitch_irc::message::Emote]) -> Vec<NativeEmote> {
	let shift = raw_text.chars().take_while(|c| c.is_whitespace()).count();
	let trimmed_len = raw_text.trim().chars().count();

	emotes
		.iter()
		.filter_map(|emote| {
			match NativeEmote::new(
				emote.id.clone(),
				emote.char_range.start.saturating_sub(shift),
				emote.char_range.end.saturating_sub(shift).min(trimmed_len),
			) {
				Ok(native) => Some(native),
				Err(err) => {
					tracing::warn!("[twitch.transport] аннотация смайла пропущена: {err}");
					None
				}
			}
		})
		.collect()
}

/// `TwitchUserBasics` + бейджи + цвет → доменный `Author`.
fn author_from_twitch(
	user: &TwitchUserBasics,
	badges: Vec<twitch_irc::message::Badge>,
	badge_info: &[twitch_irc::message::Badge],
	color: Option<RGBColor>,
) -> Author {
	Author {
		id: user.id.clone(),
		login: user.login.clone(),
		display: user.name.clone(),
		badges: map_badges(badges, badge_info),
		color: color.map(color_to_hex),
	}
}

/// Маппинг `ServerMessage` → доменное событие. `None` — сообщение
/// не содержательное для MVP (RoomState/Ping/…) или отбраковано моделью.
fn server_message_to_event(msg: ServerMessage) -> Option<ChatEvent> {
	match msg {
		ServerMessage::Privmsg(m) => {
			// Хайлайты чата Twitch (запрос 2026-12-21): до разбора
			// бейджей — бейджи двигаются в author_from_twitch.
			let highlights = map_highlights(&m.source, m.bits);
			let author = author_from_twitch(&m.sender, m.badges, &m.badge_info, m.name_color);
			let native = map_native_emotes(&m.message_text, &m.emotes);
			let channel_id = m.channel_id.clone();
			// Task 17: id сообщения — ключ CLEARMSG-удалений.
			let message_id = Some(m.message_id.clone());
			// Ответ на сообщение (запрос 2026-12-24 «везде как в VK»):
			// теги reply-parent-* twitch-irc отдаёт готовым ReplyParent —
			// цитата над текстом, как в веб-чате Twitch.
			let reply = m.reply_parent.as_ref().map(|parent| {
				ReplyContext::new(
					parent.reply_parent_user.name.clone(),
					parent.message_text.clone(),
					false,
				)
				.with_parent_id(parent.message_id.clone())
			});
			match ChatMessage::new(Platform::Twitch, m.channel_login, author, m.message_text).map(
				|mut message| {
					message = message
						.with_channel_id(channel_id)
						.with_native_emotes(native)
						.with_highlights(highlights)
						.with_reply(reply);
					if let Some(id) = message_id {
						message = message.with_id(id);
					}
					message
				},
			) {
				Ok(message) => Some(ChatEvent::Message(message)),
				Err(err) => {
					tracing::warn!("[twitch.transport] сообщение отбраковано моделью: {err}");
					None
				}
			}
		}
		// Notice — системные сообщения платформы (лимиты, ошибки команд).
		ServerMessage::Notice(n) => Some(ChatEvent::System {
			platform: Platform::Twitch,
			channel: n.channel_login.unwrap_or_default(),
			text: n.message_text,
			accent: false,
		}),
		// UserNotice — событие пользователя: подписка, рейд, подарки,
		// анонс, ритуал, бейдж bits (см. usernotice_to_event).
		ServerMessage::UserNotice(n) => usernotice_to_event(n),
		ServerMessage::RoomState(_) => {
			tracing::debug!("[twitch.transport] RoomState (настройки канала) — пропущено");
			None
		}
		ServerMessage::Join(_) | ServerMessage::Part(_) => None,
		ServerMessage::Ping(_) | ServerMessage::Pong(_) | ServerMessage::Reconnect(_) => None,
		ServerMessage::UserState(_) | ServerMessage::GlobalUserState(_) => None,
		// Task 17/21: модератор удалил сообщение. twitch-irc 6.2 парсит
		// CLEARMSG в отдельный вариант ClearMsg (не в Generic, как
		// предполагал план): target-msg-id → message_id, сообщение
		// исчезает из истории.
		ServerMessage::ClearMsg(m) => {
			tracing::debug!(
				message_id = %m.message_id,
				"[twitch.transport] CLEARMSG — сообщение удалено"
			);
			Some(ChatEvent::MessageDeleted {
				platform: Platform::Twitch,
				channel: m.channel_login,
				message_id: m.message_id,
			})
		}
		// Служебные ответы IRC при подключении (CAP/001-004/MOTD/NAMES) —
		// известный шум: тихо пропускаем; остальное неизвестное — WARN.
		ref generic @ ServerMessage::Generic(_) => {
			let command = generic.source().command.to_string();
			match command.as_str() {
				"CAP" | "001" | "002" | "003" | "004" | "353" | "366" | "372" | "375" | "376" => {
					tracing::debug!(
						"[twitch.transport] служебное IRC-сообщение {command} — пропущено"
					);
					None
				}
				_ => {
					tracing::warn!(command, "[twitch.transport] непримапленный тип сообщения");
					None
				}
			}
		}
		other => {
			tracing::warn!(kind = ?other, "[twitch.transport] непримапленный тип сообщения");
			None
		}
	}
}

/// Адаптер чата Twitch на крейте `twitch-irc`.
#[derive(Debug)]
pub struct TwitchIrcTransport {
	channel: Option<String>,
	client: Option<Client>,
	incoming: Option<Incoming>,
}

impl TwitchIrcTransport {
	/// Новый неподключённый транспорт.
	pub fn new() -> Self {
		tracing::debug!("[twitch.transport] транспорт создан (режим: анонимный)");
		Self {
			channel: None,
			client: None,
			incoming: None,
		}
	}
}

impl Default for TwitchIrcTransport {
	fn default() -> Self {
		Self::new()
	}
}

#[async_trait]
impl ChatTransport for TwitchIrcTransport {
	async fn connect(&mut self, channel: &str) -> Result<(), TransportError> {
		let channel = normalize_channel(channel);

		if self.client.is_some() {
			return Err(TransportError::AlreadyConnected(
				self.channel.clone().unwrap_or_default(),
			));
		}

		tracing::info!(
			"[twitch.connect] подключение к #{channel} (вход: анонимный, чтение без токена)"
		);

		// Паттерн из доков крейта 6.2 (Getting started): конфиг по умолчанию
		// подключается анонимно; join ошибку даёт только на кривом имени канала.
		let config = ClientConfig::default();
		let (incoming, client) =
			TwitchIRCClient::<SecureTCPTransport, StaticLoginCredentials>::new(config);

		client.join(channel.clone()).map_err(|err| {
			tracing::error!("[twitch.connect] join #{channel} не удался: {err}");
			TransportError::Connection(err.to_string())
		})?;

		self.channel = Some(channel);
		self.client = Some(client);
		self.incoming = Some(incoming);
		Ok(())
	}

	async fn disconnect(&mut self) -> Result<(), TransportError> {
		let (channel, client) = match (self.channel.take(), self.client.take()) {
			(Some(channel), Some(client)) => (channel, client),
			_ => {
				self.incoming = None;
				return Err(TransportError::NotConnected);
			}
		};

		// Закрываем поток чтения первым: recv() после этого отдаст None.
		self.incoming = None;

		// part() синхронный: просто отсылает LEAVE в пул крейта.
		client.part(channel.clone());
		tracing::info!("[twitch.connect] отключено от #{channel}");
		Ok(())
	}

	async fn send(&mut self, text: &str) -> Result<(), TransportError> {
		tracing::debug!(len = text.len(), "[twitch.transport] send вызван");
		// Future (авторизация): self.client.say(channel, text.to_owned()) —
		// требуется OAuth-логин (RefreshingLoginCredentials).
		tracing::error!("[twitch.transport] отправка не поддерживается до фазы авторизации");
		Err(TransportError::Unsupported)
	}

	async fn next_event(&mut self) -> Option<ChatEvent> {
		let incoming = self.incoming.as_mut()?;

		loop {
			match incoming.recv().await {
				Some(msg) => {
					tracing::debug!("[twitch.transport] входящее IRC-сообщение");
					// Непримапленное — читаем поток дальше.
					if let Some(event) = server_message_to_event(msg) {
						return Some(event);
					}
				}
				None => {
					// Пул крейта закрылся (клиент дропнут/не восстановим).
					tracing::warn!("[twitch.transport] поток сообщений закрыт");
					self.client = None;
					self.channel = None;
					self.incoming = None;
					return None;
				}
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::chat::models::{MAX_MESSAGE_LEN, MessageError, MessageHighlight};

	/// Сырая IRC-строка → `ServerMessage` (путь из доков крейта:
	/// `IRCMessage::parse` → `ServerMessage::try_from`). Используется
	/// тестами маппинга без реальной сети (Task 9).
	fn parse_raw(raw: &str) -> ServerMessage {
		use twitch_irc::message::IRCMessage;
		let irc = IRCMessage::parse(raw).expect("строка должна парситься как IRC");
		ServerMessage::try_from(irc).expect("IRC-сообщение должно маппиться в ServerMessage")
	}

	const PRIVMSG_MODERATOR: &str = concat!(
		"@badge-info=;badges=moderator/1,turbo/1;color=#1E90FF;display-name=PovMod;",
		"emotes=;id=abc123;mod=1;room-id=111;subscriber=0;tmi-sent-ts=1700000000000;",
		"turbo=1;user-id=42;user-type=mod ",
		":povmod!povmod@povmod.tmi.twitch.tv PRIVMSG #povly :привет чат :)"
	);

	const PRIVMSG_BROADCASTER: &str = concat!(
		"@badge-info=;badges=broadcaster/1;color=#0000FF;display-name=Povly;",
		"emotes=;id=def456;mod=0;room-id=111;subscriber=0;tmi-sent-ts=1700000001000;",
		"turbo=0;user-id=7;user-type= ",
		":povly!povly@povly.tmi.twitch.tv PRIVMSG #povly :запуск стрима"
	);

	const PRIVMSG_HIGHLIGHTS: &str = concat!(
		"@badge-info=;badges=;first-msg=1;returning-chatter=30;color=#1785FF;",
		"display-name=Newbie;emotes=;id=fff111;mod=0;room-id=111;subscriber=0;",
		"tmi-sent-ts=1700000002000;turbo=0;user-id=99;user-type= ",
		":newbie!newbie@newbie.tmi.twitch.tv PRIVMSG #povly :всем привет"
	);

	const PRIVMSG_CHEER: &str = concat!(
		"@badge-info=;badges=bits/100;bits=100;color=;display-name=Cheerer;",
		"emotes=;id=fff222;mod=0;room-id=111;subscriber=0;tmi-sent-ts=1700000003000;",
		"turbo=0;user-id=100;user-type= ",
		":cheerer!cheerer@cheerer.tmi.twitch.tv PRIVMSG #povly :Cheer100 отлично!"
	);

	const PRIVMSG_REWARD: &str = concat!(
		"@badge-info=;badges=;color=;custom-reward-id=1a2b3c4d-5e6f-7a8b-9c0d-11ee22ff33aa;",
		"display-name=Rewarded;emotes=;id=fff333;mod=0;room-id=111;subscriber=0;",
		"tmi-sent-ts=1700000004000;turbo=0;user-id=101;user-type= ",
		":rewarded!rewarded@rewarded.tmi.twitch.tv PRIVMSG #povly :моя награда!"
	);

	#[test]
	fn privmsg_maps_reward_redemption_highlight() {
		// Запрос 2026-12-22: активация награды за баллы канала — PRIVMSG
		// с тегом `custom-reward-id` получает хайлайт Reward (в IRC
		// приходят только награды с текстом зрителя).
		let event = server_message_to_event(parse_raw(PRIVMSG_REWARD)).expect("Privmsg маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали ChatEvent::Message");
		};
		assert_eq!(
			message.highlights(),
			[MessageHighlight::Reward],
			"награда за баллы — хайлайт Reward"
		);
	}

	#[test]
	fn privmsg_maps_highlight_tags_and_cheer() {
		// Запрос 2026-12-21: highlight-фича Twitch — first-msg/returning
		// из сырых тегов, чир — поле bits крейта; обычная строка без тегов.
		let event =
			server_message_to_event(parse_raw(PRIVMSG_HIGHLIGHTS)).expect("Privmsg маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали ChatEvent::Message");
		};
		assert_eq!(
			message.highlights(),
			[
				MessageHighlight::FirstMessage,
				MessageHighlight::ReturningChatter
			]
		);

		let event = server_message_to_event(parse_raw(PRIVMSG_CHEER)).expect("Privmsg маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали ChatEvent::Message");
		};
		assert_eq!(
			message.highlights(),
			[MessageHighlight::Cheer { bits: 100 }]
		);

		// Обычная строка (модератор без highlight-тегов) — пусто.
		let event =
			server_message_to_event(parse_raw(PRIVMSG_MODERATOR)).expect("Privmsg маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали ChatEvent::Message");
		};
		assert!(message.highlights().is_empty());
	}

	#[test]
	fn privmsg_reply_maps_parent_quote() {
		// Запрос 2026-12-24 («везде как в VK»): теги reply-parent-* —
		// цитата над текстом ответа, клик скроллит к родителю.
		let raw = concat!(
			"@badge-info=;badges=;color=;display-name=LeftSwing;emotes=;",
			"first-msg=0;id=5b4f63a9-776f-4fce-bf3c-d9707f52e32d;mod=0;",
			"reply-parent-display-name=Retoon;reply-parent-msg-body=hello;",
			"reply-parent-msg-id=6b13e51b-7ecb-43b5-ba5b-2bb5288df696;",
			"reply-parent-user-id=37940952;reply-parent-user-login=retoon;",
			"room-id=37940952;subscriber=0;tmi-sent-ts=1673925983585;user-id=133651738 ",
			":leftswing!leftswing@leftswing.tmi.twitch.tv PRIVMSG #retoon :@Retoon yes"
		);
		let event = server_message_to_event(parse_raw(raw)).expect("Privmsg маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали ChatEvent::Message");
		};
		let reply = message.reply().expect("реплай распознан");
		assert_eq!(reply.author, "Retoon", "автор цитаты — display-name");
		assert_eq!(reply.text, "hello");
		assert!(!reply.deleted);
		assert_eq!(
			reply.parent_id.as_deref(),
			Some("6b13e51b-7ecb-43b5-ba5b-2bb5288df696"),
			"id родителя — клик скроллит к нему"
		);
	}

	#[test]
	fn privmsg_maps_author_badges_and_color() {
		let event =
			server_message_to_event(parse_raw(PRIVMSG_MODERATOR)).expect("Privmsg маппится");

		let ChatEvent::Message(message) = event else {
			panic!("ожидали ChatEvent::Message");
		};

		assert_eq!(message.platform(), Platform::Twitch);
		assert_eq!(message.channel(), "povly");
		assert_eq!(message.text(), "привет чат :)");
		assert_eq!(message.author().login, "povmod");
		assert_eq!(message.author().display, "PovMod");
		assert!(
			message.author().is_moderator(),
			"badge moderator/1 → Moderator"
		);
		// Task 18: версия тега сохраняется — ключ резолва картинки.
		let turbo = message
			.author()
			.badges
			.iter()
			.find(|b| b.kind == BadgeKind::Other("turbo".to_owned()))
			.expect("незнакомый бейдж → Other");
		assert_eq!(turbo.version.as_deref(), Some("1"));
		assert!(turbo.image.is_none(), "картинка разрешается в state");
		assert_eq!(message.author().color.as_deref(), Some("#1E90FF"));
	}

	#[test]
	fn privmsg_broadcaster_badge_and_utf8_text() {
		let event = server_message_to_event(parse_raw(PRIVMSG_BROADCASTER)).unwrap();
		let ChatEvent::Message(message) = event else {
			panic!("ожидали ChatEvent::Message");
		};

		assert!(
			message
				.author()
				.badges
				.iter()
				.any(|b| b.kind == BadgeKind::Broadcaster)
		);
		assert!(!message.author().is_moderator());
		assert_eq!(message.text(), "запуск стрима");
	}

	#[test]
	fn notice_maps_to_system_event() {
		let raw = ":tmi.twitch.tv NOTICE #povly :Login authentication failed";
		let event = server_message_to_event(parse_raw(raw)).expect("Notice маппится");

		match event {
			ChatEvent::System {
				platform,
				channel,
				text,
				..
			} => {
				assert_eq!(platform, Platform::Twitch);
				assert_eq!(channel, "povly");
				assert_eq!(text, "Login authentication failed");
			}
			_ => panic!("ожидали ChatEvent::System"),
		}
	}

	#[test]
	fn clearmsg_maps_to_message_deleted() {
		// Task 21 (фикстуры фазы 4): CLEARMSG — target-msg-id = id
		// исходного Privmsg; сообщение исчезает из истории (Task 17).
		let raw = concat!(
			"@login=povmod;room-id=111;target-msg-id=abc123;",
			"tmi-sent-ts=1700000005000 ",
			":tmi.twitch.tv CLEARMSG #povly :Сообщение удалено."
		);
		let event = server_message_to_event(parse_raw(raw)).expect("CLEARMSG маппится");

		let ChatEvent::MessageDeleted {
			platform,
			channel,
			message_id,
		} = event
		else {
			panic!("ожидали MessageDeleted");
		};
		assert_eq!(platform, Platform::Twitch);
		assert_eq!(channel, "povly");
		assert_eq!(message_id, "abc123", "target-msg-id = id удаляемого");
	}

	#[test]
	fn privmsg_subscriber_months_from_badge_info() {
		// Фикс 2026-12-22: месяцы подписки живут в badge-info, версия в
		// badges — версия КАРТИНКИ бейджа. У 2-месячного подписчика Twitch
		// шлёт `badges=subscriber/0` + `badge-info=subscriber/2` — раньше
		// тултип брал версию и показывал «0 мес.».
		let raw = concat!(
			"@badge-info=subscriber/2;badges=subscriber/0;color=;display-name=Sub2;",
			"emotes=;id=sub2-msg;mod=0;room-id=111;subscriber=1;tmi-sent-ts=1700000006000;",
			"user-id=200;user-type= ",
			":sub2!sub2@sub2.tmi.twitch.tv PRIVMSG #povly :привет"
		);
		let event = server_message_to_event(parse_raw(raw)).expect("Privmsg маппится");
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		let sub = message
			.author()
			.badges
			.iter()
			.find(|b| b.kind == BadgeKind::Subscriber)
			.expect("саб-бейдж");
		assert_eq!(sub.months, Some(2), "месяцы из badge-info");
		assert_eq!(
			sub.version.as_deref(),
			Some("0"),
			"версия картинки не подменяется месяцами"
		);
	}

	#[test]
	fn usernotice_maps_system_message_to_text() {
		let raw = concat!(
			"@badge-info=;badges=subscriber/3;color=;display-name=SubUser;emotes=;id=x1;",
			"login=subuser;mod=0;msg-id=sub;msg-param-cumulative-months=3;",
			"msg-param-should-share-streak=0;msg-param-sub-plan=1000;",
			"msg-param-sub-plan-name=Tier\\s1;room-id=111;",
			"subscriber=1;system-msg=SubUser\\ssubscribed;tmi-sent-ts=1700000003000;user-id=99;user-type= ",
			":jtv!jtv@jtv.tmi.twitch.tv USERNOTICE #povly"
		);

		let event = server_message_to_event(parse_raw(raw)).expect("UserNotice маппится");
		match event {
			ChatEvent::System { text, accent, .. } => {
				// Запрос 2026-12-21: структурированный текст по типу
				// события (msg-param-*) вместо сырой system-msg.
				assert!(text.contains("SubUser"), "автор в тексте: {text}");
				assert!(text.contains("3"), "месяцы в тексте: {text}");
				assert!(accent, "подписка — акцентная строка");
			}
			_ => panic!("ожидали ChatEvent::System"),
		}
	}

	#[test]
	fn usernotice_raid_uses_msg_params() {
		// Запрос 2026-12-21: рейд строится из msg-param-* (раньше текст
		// собирался только из system-msg — параметры терялись, у рейдов
		// system-msg часто пустой вовсе).
		let raw = concat!(
			"@badge-info=;badges=;color=;display-name=X;emotes=;id=x2;msg-id=x2-msg;",
			"login=x;mod=0;msg-id=raid;msg-param-displayName=RaidBoss;",
			"msg-param-viewerCount=42;msg-param-profileImageURL=https://cdn/x.png;",
			"room-id=111;subscriber=0;",
			"system-msg=X\\sis\\sraiding;tmi-sent-ts=1700000004000;",
			"turbo=0;user-id=100;user-type= ",
			":jtv!jtv@jtv.tmi.twitch.tv USERNOTICE #povly"
		);
		let event = server_message_to_event(parse_raw(raw)).expect("UserNotice маппится");
		match event {
			ChatEvent::System { text, accent, .. } => {
				assert!(text.contains("X"), "рейдящий в тексте: {text}");
				assert!(text.contains("42"), "зрители в тексте: {text}");
				assert!(accent, "рейд — акцентная строка");
			}
			_ => panic!("ожидали System"),
		}
	}

	#[test]
	fn service_messages_are_skipped() {
		// RoomState/Ping/Join — не содержательные для чата: None.
		// ROOMSTATE требует room-id, JOIN — полный префикс с ником
		// (как в реальных строках Twitch).
		let roomstate = concat!(
			"@room-id=111;emote-only=0;followers-only=-1;r9k=0;slow=0;subs-only=0 ",
			":tmi.twitch.tv ROOMSTATE #povly"
		);
		assert!(server_message_to_event(parse_raw(roomstate)).is_none());
		assert!(server_message_to_event(parse_raw("PING :tmi.twitch.tv")).is_none());
		assert!(
			server_message_to_event(parse_raw(":povly!povly@povly.tmi.twitch.tv JOIN #povly"))
				.is_none()
		);
	}

	#[test]
	fn long_privmsg_is_rejected_by_domain_model() {
		let long_text = "а".repeat(MAX_MESSAGE_LEN + 1);
		let raw = format!(
			concat!(
				"@badge-info=;badges=;color=;display-name=Povly;emotes=;id=long1;mod=0;",
				"room-id=111;subscriber=0;tmi-sent-ts=1700000002000;turbo=0;user-id=7;",
				"user-type= ",
				":povly!povly@povly.tmi.twitch.tv PRIVMSG #povly :{text}"
			),
			text = long_text
		);

		// Маппинг отдаёт None; модель при этом логирует причину отбраковки.
		assert!(server_message_to_event(parse_raw(&raw)).is_none());
	}

	#[test]
	fn normalize_channel_trims_hash_and_case() {
		assert_eq!(normalize_channel("Povly"), "povly");
		assert_eq!(normalize_channel("  #Povly "), "povly");
		assert_eq!(normalize_channel("povly"), "povly");
	}

	#[test]
	fn message_error_is_displayable() {
		let err = MessageError::TooLong(501);
		assert!(err.to_string().contains("501"));
	}
}
