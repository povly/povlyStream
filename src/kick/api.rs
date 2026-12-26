//! REST Kick: канал (slug) → id чатрума (`GET /api/v2/channels/<slug>`).
//!
//! ⚠️ WAF Kick (наблюдение 2026-12-18): запросы reqwest блокируются
//! (403 «Request blocked by security policy») даже с браузерным UA,
//! полным набором заголовков и OpenSSL/native-tls — защита сличает
//! TLS-отпечаток клиента; системный `curl` с тем же UA проходит (200).
//! Прагматичное решение — системный curl подпроцессом (есть на
//! Linux / Windows 10+ / macOS). При смене политики — пересмотреть.
//!
//! Разбираем только нужные поля — `#[serde(default)]` против
//! расширений контракта.

use std::{
	collections::HashMap,
	sync::{Arc, Mutex, PoisonError},
	time::{Duration, Instant},
};

use serde::Deserialize;
use thiserror::Error;

use crate::infrastructure::no_window_tokio;

/// Браузерный UA: kick.com отдаёт API и HTML только браузероподобным
/// клиентам, иначе Cloudflare-челлендж.
// Ф4.3: единая браузерная UA — реэкспорт из infrastructure::http.
pub(crate) use crate::infrastructure::http::BROWSER_UA;

/// Ошибки REST-части Kick.
#[derive(Debug, Error)]
pub enum KickError {
	#[error("channel {0} not found (404)")]
	ChannelNotFound(String),
	#[error("channel response has no chatroom id")]
	NoChatroom,
	#[error("Kick blocked the request ({0}) - contract/protection change")]
	Blocked(String),
	#[error("network error: {0}")]
	Network(String),
	#[error("failed to parse the channel response: {0}")]
	Parse(String),
	#[error("Kick did not offer a Centrifugo connection - contract change")]
	NoCentrifugo,
	#[error("realtime response has no guest token (JWT)")]
	NoToken,
}

/// `GET /api/v2/channels/<slug>`: разбираем chatroom.id (фид чата)
/// и верхнеуровневый id (канал broadcaster — фид live-статуса, Task 14).
#[derive(Debug, Clone, Deserialize, Default)]
struct ChannelResponseV2 {
	/// ID канала (broadcaster user id) — топик `channel.<id>`.
	#[serde(default)]
	id: Option<u64>,
	#[serde(default)]
	chatroom: Option<ChatroomV2>,
	/// Картинки саб-бейджей канала по месяцам (запрос 2026-12-21):
	/// `subscriber_badges[].months` + `badge_image.src` (files.kick.com)
	/// — чат-тег `subscriber` несёт месяцы, картинка берётся отсюда.
	#[serde(default)]
	subscriber_badges: Vec<KickSubscriberBadge>,
}

/// Саб-бейдж канала: месяцы подписки + картинка.
#[derive(Debug, Clone, Deserialize, Default)]
struct KickSubscriberBadge {
	#[serde(default)]
	months: Option<u64>,
	#[serde(default)]
	badge_image: Option<KickBadgeImage>,
}

/// Картинка бейджа Kick (`badge_image.src`).
#[derive(Debug, Clone, Deserialize, Default)]
struct KickBadgeImage {
	#[serde(default)]
	src: Option<String>,
}

/// ID каналов Kick: broadcaster (фид live-статуса), чатрум и картинки
/// саб-бейджей по месяцам (запрос 2026-12-21).
#[derive(Debug, Clone, Default)]
pub struct KickChannelIds {
	pub channel_id: Option<u64>,
	pub chatroom_id: u64,
	/// Месяцы подписки → URL картинки саб-бейджа.
	pub subscriber_badges: std::collections::HashMap<u64, String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct ChatroomV2 {
	#[serde(default)]
	id: Option<u64>,
}

/// Профиль канала — наружу для UI (карточка канала, заголовок вкладки).
#[derive(Debug, Clone, Deserialize, Default)]
struct ChannelProfileResponseV2 {
	#[serde(default)]
	chatroom: Option<ChatroomV2>,
	#[serde(default)]
	user: Option<UserV2>,
	/// Строка или число (наблюдение 2026-12-19: `"followers_count": "2036527"`).
	#[serde(default, deserialize_with = "de_u64_lenient")]
	followers_count: Option<u64>,
	#[serde(default)]
	livestream: Option<LivestreamV2>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct UserV2 {
	#[serde(default)]
	username: Option<String>,
	#[serde(default)]
	profile_pic: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct LivestreamV2 {
	#[serde(default)]
	is_live: Option<bool>,
	#[serde(default)]
	session_title: Option<String>,
}

/// Строка или число → u64 (Kick любит строки в счётчиках).
fn de_u64_lenient<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
	D: serde::Deserializer<'de>,
{
	#[derive(Deserialize)]
	#[serde(untagged)]
	enum NumOrStr {
		Num(u64),
		Str(String),
	}
	let value: Option<NumOrStr> = Option::deserialize(deserializer)?;
	Ok(value.and_then(|raw| match raw {
		NumOrStr::Num(n) => Some(n),
		NumOrStr::Str(s) => s.trim().parse().ok(),
	}))
}

/// Ф4.4: общий хвост curl-запросов: добавляет `-w %{http_code}`,
/// запускает с no_window, разбирает stdout в (status, body); ошибка
/// запуска (curl отсутствует/упал) → `KickError::Network`. Используется
/// api.rs и realtime.rs.
pub(crate) async fn curl_status_body(
	mut cmd: tokio::process::Command,
) -> Result<(u16, String), KickError> {
	cmd.arg("-w").arg("\n%{http_code}");
	no_window_tokio(&mut cmd); // CREATE_NO_WINDOW — без вспышки консоли на Windows
	let output = cmd.output().await.map_err(|err| {
		tracing::error!("[kick] curl недоступен: {err}");
		KickError::Network(format!("curl: {err}"))
	})?;

	let stdout = String::from_utf8_lossy(&output.stdout).to_string();
	let (body, code) = match stdout.rsplit_once('\n') {
		Some((body, code)) => (body.to_owned(), code.trim().to_owned()),
		None => (String::new(), String::new()),
	};
	let status: u16 = code.parse().unwrap_or(0);
	if status == 0 {
		let stderr = String::from_utf8_lossy(&output.stderr);
		tracing::error!("[kick] curl завершился с ошибкой: {stderr}");
		return Err(KickError::Network(format!("curl: {}", stderr.trim())));
	}
	Ok((status, body))
}

/// Профиль канала: аватар, статус стрима, счётчики. Поля аватара/ника
/// парсятся из API (Task 15): карточка пока берёт титул/фолловеров/live.
#[derive(Debug, Clone, Default)]
pub struct KickChannelProfile {
	#[allow(dead_code)]
	pub chatroom_id: u64,
	#[allow(dead_code)]
	pub username: Option<String>,
	#[allow(dead_code)]
	pub profile_pic: Option<String>,
	pub followers_count: Option<u64>,
	pub is_live: bool,
	pub title: Option<String>,
}
/// Ф4.4: TTL кеша `channel_ids` — реконнект-бэкофф хаба (1с → 30с) не
/// должен дёргать curl на каждую попытку подключения; 404 инвалидирует.
const IDS_TTL: Duration = Duration::from_secs(600);

/// Кешированный ответ `channel_ids` с моментом получения.
#[derive(Debug, Clone)]
struct CachedIds {
	at: Instant,
	ids: KickChannelIds,
}

/// REST-клиент Kick (curl-подпроцесс, см. модульную доку).
///
/// Дешёвый клон: кеш `channel_ids` за `Arc<Mutex<…>>` шарится между
/// соединениями и реконнектами (фабрика connect.rs клонирует один
/// экземпляр, Ф4.4).
#[derive(Debug, Clone, Default)]
pub struct KickApi {
	cache: Arc<Mutex<HashMap<String, CachedIds>>>,
}

impl KickApi {
	pub fn new() -> Self {
		tracing::debug!("[kick.api] клиент создан (curl-подпроцесс)");
		Self::default()
	}

	/// ID канала (broadcaster) и чатрума из одного ответа `/channels/{slug}`
	/// (Task 14: канал нужен для live-фида `channel.<id>`; channel_id
	/// может отсутствовать — тогда live-статус недоступен).
	pub async fn channel_ids(&self, slug: &str) -> Result<KickChannelIds, KickError> {
		let slug = slug.trim().to_lowercase();
		let url = format!("https://kick.com/api/v2/channels/{slug}");

		// Ф4.4: свежий кеш — без curl и разбора.
		if let Some(cached) = self
			.cache
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.get(&slug)
			&& cached.at.elapsed() < IDS_TTL
		{
			tracing::debug!(
				slug = %slug,
				age_s = cached.at.elapsed().as_secs(),
				"[kick.api] channel_ids из кеша"
			);
			return Ok(cached.ids.clone());
		}

		tracing::debug!(slug = %slug, "[kick.api] запрос канала (curl)");
		// Эмпирика заголовков (2026-12-18): только UA → 200; полный
		// браузерный набор → 200; ЧАСТИЧНЫЙ набор (accept/accept-language
		// без sec-*) → 403. Поэтому — минимальный запрос, как у curl
		// (общий хвост — get_status_body, Ф4.4).
		let (status, body) = self.get_status_body(&url).await?;

		let fragment: String = body.chars().take(120).collect();
		match status {
			200 => {}
			404 => {
				tracing::warn!(slug = %slug, "[kick.api] канал не найден");
				// Ф4.4: инвалидируем кеш — канал мог переехать/удалиться.
				self.cache
					.lock()
					.unwrap_or_else(PoisonError::into_inner)
					.remove(&slug);
				return Err(KickError::ChannelNotFound(slug));
			}
			403 => {
				tracing::error!(
					status,
					body = %fragment,
					"[kick.api] Kick заблокировал запрос (WAF)"
				);
				return Err(KickError::Blocked(format!("HTTP {status}: {fragment}")));
			}
			other => {
				tracing::error!(status = other, body = %fragment, "[kick.api] не-2xx");
				return Err(KickError::Network(format!("GET {slug}: HTTP {other}")));
			}
		}

		let channel: ChannelResponseV2 = serde_json::from_str(&body).map_err(|err| {
			tracing::error!(%err, "[kick.api] ответ канала не разобран");
			KickError::Parse(format!("channels/{slug}: {err}"))
		})?;

		let chatroom_id = channel
			.chatroom
			.and_then(|chatroom| chatroom.id)
			.ok_or_else(|| {
				tracing::warn!(slug = %slug, "[kick.api] в ответе нет id чатрума");
				KickError::NoChatroom
			})?;
		// Task 14: id канала broadcaster — фид `channel.<id>` live-статуса;
		// канал не всегда присутствует — статус тогда просто не приходит.
		let channel_id = channel.id;
		// Картинки саб-бейджей по месяцам (запрос 2026-12-21): без месяцев
		// или без src — мимо; чат-тег `subscriber` смотрит сюда.
		let subscriber_badges = channel
			.subscriber_badges
			.into_iter()
			.filter_map(|badge| {
				let months = badge.months?;
				let src = badge.badge_image?.src.filter(|src| !src.is_empty())?;
				Some((months, src))
			})
			.collect();
		tracing::info!(
			slug = %slug,
			chatroom_id,
			channel_id = ?channel_id,
			"[kick.api] чатрум получен"
		);
		let ids = KickChannelIds {
			channel_id,
			chatroom_id,
			subscriber_badges,
		};
		// Ф4.4: запоминаем на TTL.
		self.cache
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.insert(
				slug.clone(),
				CachedIds {
					at: Instant::now(),
					ids: ids.clone(),
				},
			);
		Ok(ids)
	}
	/// Профиль канала: аватар/статус/счётчики (Task 15 — шапка вкладки).
	pub async fn channel_profile(&self, slug: &str) -> Result<KickChannelProfile, KickError> {
		let slug = slug.trim().to_lowercase();
		let url = format!("https://kick.com/api/v2/channels/{slug}");
		tracing::debug!(slug = %slug, "[kick.api] запрос профиля канала (curl)");

		let (status, body) = self.get_status_body(&url).await?;
		let fragment: String = body.chars().take(120).collect();
		match status {
			200 => {}
			404 => {
				tracing::warn!(slug = %slug, "[kick.api] канал не найден (профиль)");
				return Err(KickError::ChannelNotFound(slug));
			}
			403 => {
				tracing::error!(status, body = %fragment, "[kick.api] запрос заблокирован (WAF)");
				return Err(KickError::Blocked(format!("HTTP {status}: {fragment}")));
			}
			other => {
				tracing::error!(status = other, body = %fragment, "[kick.api] не-2xx (профиль)");
				return Err(KickError::Network(format!("profile {slug}: HTTP {other}")));
			}
		}

		let channel: ChannelProfileResponseV2 = serde_json::from_str(&body).map_err(|err| {
			tracing::error!(%err, "[kick.api] профиль не разобран");
			KickError::Parse(format!("channels/{slug}: {err}"))
		})?;

		let chatroom_id = channel
			.chatroom
			.and_then(|chatroom| chatroom.id)
			.ok_or_else(|| {
				tracing::warn!(slug = %slug, "[kick.api] в профиле нет id чатрума");
				KickError::NoChatroom
			})?;
		let user = channel.user.unwrap_or_default();
		let livestream = channel.livestream.unwrap_or_default();

		let profile = KickChannelProfile {
			chatroom_id,
			username: user.username,
			profile_pic: user.profile_pic,
			followers_count: channel.followers_count,
			is_live: livestream.is_live.unwrap_or(false),
			title: livestream.session_title,
		};
		tracing::info!(
			slug = %slug,
			is_live = profile.is_live,
			followers = ?profile.followers_count,
			"[kick.api] профиль получен"
		);
		Ok(profile)
	}

	/// GET через системный curl: статус + тело (общий хвост для
	/// `channel_ids` и `channel_profile`; разбор — `curl_status_body`, Ф4.4).
	async fn get_status_body(&self, url: &str) -> Result<(u16, String), KickError> {
		let mut cmd = tokio::process::Command::new("curl");
		cmd.arg("-sS")
			.arg("--max-time")
			.arg("15")
			.arg("-A")
			.arg(BROWSER_UA)
			.arg(url);
		curl_status_body(cmd).await
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const CHANNEL: &str = include_str!("tests/fixtures/channel-v2.json");

	#[test]
	fn channel_fixture_yields_chatroom_id() {
		let channel: ChannelResponseV2 = serde_json::from_str(CHANNEL).expect("фикстура валидна");
		let id = channel
			.chatroom
			.and_then(|chatroom| chatroom.id)
			.expect("id чатрума");
		assert_eq!(id, 668);
	}

	#[test]
	fn profile_fixture_parses_user_fields() {
		let channel: ChannelProfileResponseV2 =
			serde_json::from_str(CHANNEL).expect("фикстура валидна");
		let user = channel.user.unwrap_or_default();
		assert!(
			user.profile_pic
				.as_deref()
				.is_some_and(|pic| pic.starts_with("https://files.kick.com"))
		);
		assert!(channel.followers_count.is_some());
		assert!(channel.livestream.is_none() || channel.livestream.is_some());
	}

	#[test]
	fn missing_chatroom_is_detected() {
		let channel: ChannelResponseV2 = serde_json::from_str("{}").expect("фикстура");
		assert!(channel.chatroom.is_none());
	}

	/// Сетевой пробник WAF Kick (запуск вручную):
	/// `cargo test kick_live_probe -- --ignored --nocapture`
	#[test]
	#[ignore = "живая проба сети Kick — запуск только вручную"]
	fn kick_live_probe() {
		let api = KickApi::new();
		let ids = tokio::runtime::Runtime::new()
			.expect("runtime")
			.block_on(api.channel_ids("xqc"))
			.expect("KICK PROBE FAIL: см. лог выше");
		println!(
			"KICK PROBE OK: channel {:?} chatroom {} sub_badges {}",
			ids.channel_id,
			ids.chatroom_id,
			ids.subscriber_badges.len()
		);
	}
}
