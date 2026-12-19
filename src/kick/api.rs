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

use serde::Deserialize;
use thiserror::Error;

/// Браузерный UA: kick.com отдаёт API и HTML только браузероподобным
/// клиентам, иначе Cloudflare-челлендж.
pub(crate) const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Ошибки REST-части Kick.
#[derive(Debug, Error)]
pub enum KickError {
	#[error("канал {0} не найден (404)")]
	ChannelNotFound(String),
	#[error("в ответе канала нет id чатрума")]
	NoChatroom,
	#[error("Kick заблокировал запрос ({0}) — смена контракта/защиты")]
	Blocked(String),
	#[error("ошибка сети: {0}")]
	Network(String),
	#[error("не удалось разобрать ответ канала: {0}")]
	Parse(String),
	#[error("Kick не предложил Centrifugo-соединение — смена контракта")]
	NoCentrifugo,
	#[error("в ответе realtime нет гостевого токена")]
	NoToken,
}

/// `GET /api/v2/channels/<slug>`: разбираем только chatroom.id.
#[derive(Debug, Clone, Deserialize, Default)]
struct ChannelResponseV2 {
	#[serde(default)]
	chatroom: Option<ChatroomV2>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct ChatroomV2 {
	#[serde(default)]
	id: Option<u64>,
}

/// REST-клиент Kick (curl-подпроцесс, см. модульную доку).
#[derive(Debug, Clone, Default)]
pub struct KickApi;

impl KickApi {
	pub fn new() -> Self {
		tracing::debug!("[kick.api] клиент создан (curl-подпроцесс)");
		Self
	}

	/// ID чатрума канала по slug (нижний регистр).
	pub async fn chatroom_id(&self, slug: &str) -> Result<u64, KickError> {
		let slug = slug.trim().to_lowercase();
		let url = format!("https://kick.com/api/v2/channels/{slug}");
		tracing::debug!(slug = %slug, "[kick.api] запрос канала (curl)");

		// Эмпирика заголовков (2026-12-18): только UA → 200; полный
		// браузерный набор → 200; ЧАСТИЧНЫЙ набор (accept/accept-language
		// без sec-*) → 403. Поэтому — минимальный запрос, как у curl.
		let output = tokio::process::Command::new("curl")
			.arg("-sS")
			.arg("--max-time")
			.arg("15")
			.arg("-A")
			.arg(BROWSER_UA)
			.arg("-w")
			.arg("\n%{http_code}")
			.arg(&url)
			.output()
			.await
			.map_err(|err| {
				tracing::error!("[kick.api] curl недоступен: {err}");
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
			tracing::error!("[kick.api] curl завершился с ошибкой: {stderr}");
			return Err(KickError::Network(format!("curl: {}", stderr.trim())));
		}

		let fragment: String = body.chars().take(120).collect();
		match status {
			200 => {}
			404 => {
				tracing::warn!(slug = %slug, "[kick.api] канал не найден");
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

		let id = channel
			.chatroom
			.and_then(|chatroom| chatroom.id)
			.ok_or_else(|| {
				tracing::warn!(slug = %slug, "[kick.api] в ответе нет id чатрума");
				KickError::NoChatroom
			})?;

		tracing::info!(slug = %slug, chatroom_id = id, "[kick.api] чатрум получен");
		Ok(id)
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
		assert_eq!(id, 410_517);
	}

	#[test]
	fn missing_chatroom_is_detected() {
		let channel: ChannelResponseV2 = serde_json::from_str("{}").expect("фикстура");
		assert!(channel.chatroom.is_none());
	}

	/// Сетевой пробник WAF Kick (запуск вручную):
	/// `cargo test kick_live_probe -- --ignored --nocapture`
	#[test]
	#[ignore]
	fn kick_live_probe() {
		let api = KickApi::new();
		let id = tokio::runtime::Runtime::new()
			.expect("runtime")
			.block_on(api.chatroom_id("xqc"))
			.expect("KICK PROBE FAIL: см. лог выше");
		println!("KICK PROBE OK: chatroom {id}");
	}
}
