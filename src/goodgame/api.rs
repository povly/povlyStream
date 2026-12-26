//! REST GoodGame: канал (имя) → числовой `channel_id` для `join`.
//!
//! Эндпоинт `GET /api/getchannelstatus?id={key}` отвечает XML; канал не
//! найден — **пустой `<root/>` с HTTP 200** (не ошибка транспорта —
//! решение по пустому корню, проба 2026-12-25). `/api/4/channel/{key}`
//! → 404, не используется. WAF как у Kick отсутствует — обычный reqwest
//! (проба 2026-12-25 прошла без блокировок). Разбор — извлечение тега
//! `<stream_id>` без новых зависимостей (XML фиксированной формы).
//!
//! Логи: `[gg.api]` INFO резолв, WARN не найден/ошибки с контекстом.

use std::fmt::Write as _;
use std::time::Duration;

use thiserror::Error;

/// Браузерный UA (эмпирика kick/vk: часть хостов режет не-браузерных клиентов).
// Ф4.3: единая браузерная UA — реэкспорт из infrastructure::http.
use crate::infrastructure::http::BROWSER_UA;

/// Таймаут REST-запроса резолва (на запросе: общий браузерный клиент —
/// Ф4.7 — имеет дефолт 15 c).
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(10);

/// REST-база GoodGame.
const API_BASE: &str = "https://goodgame.ru/api/getchannelstatus";

/// Ошибки REST-части GoodGame.
#[derive(Debug, Error)]
pub enum GoodGameError {
	#[error("channel {0} not found (empty <root/> response)")]
	ChannelNotFound(String),
	#[error("channel response has no <stream_id>")]
	NoChannelId,
	#[error("network error: {0}")]
	Network(String),
}

/// REST-клиент GoodGame (резолв канала). Клон — общий клиент (Ф4.7).
#[derive(Clone)]
pub struct GoodGameApi {
	http: reqwest::Client,
}

impl GoodGameApi {
	/// Своя сборка клиента (паттерн порта; прод — with_client, Ф4.7);
	/// ошибка — наружу (Task 12: не паника).
	#[allow(dead_code)]
	pub fn new() -> Result<Self, GoodGameError> {
		let http = crate::infrastructure::http::client_builder()
			.user_agent(BROWSER_UA)
			.timeout(RESOLVE_TIMEOUT)
			.build()
			.map_err(|err| GoodGameError::Network(format!("client: {err}")))?;
		Ok(Self { http })
	}

	/// Ф4.7: клиент снаружи — общий браузерный клиент из HttpGlobal
	/// (Composition Root). Таймаут резолва выставляется на запросе.
	pub fn with_client(http: reqwest::Client) -> Self {
		Self { http }
	}

	/// Имя канала (`Miker`, допустимы URL `https://goodgame.ru/Miker`) →
	/// числовой `channel_id` для `join`.
	pub async fn resolve_channel(&self, key: &str) -> Result<u64, GoodGameError> {
		tracing::info!(key = %key, "[gg.api] резолв channel_id");
		// Ф4.7: таймаут резолва — на запросе (общий браузерный клиент
		// имеет дефолт 15 c; контракт резолва — 10 c, как раньше).
		let body = self
			.http
			.get(format!("{API_BASE}?id={}", percent_encode(key)))
			.timeout(RESOLVE_TIMEOUT)
			.send()
			.await
			.map_err(|err| {
				tracing::warn!("[gg.api] запрос не прошёл: {err}");
				GoodGameError::Network(err.to_string())
			})?
			.text()
			.await
			.map_err(|err| GoodGameError::Network(err.to_string()))?;

		match extract_stream_id(&body) {
			Some(id) => {
				tracing::info!(key = %key, channel_id = id, "[gg.api] channel_id получен");
				Ok(id)
			}
			None if body.contains("<root/>") || body.contains("<root />") => {
				tracing::warn!("[gg.api] канал не найден (пустой <root/>): {key}");
				Err(GoodGameError::ChannelNotFound(key.to_owned()))
			}
			None => {
				tracing::warn!(
					"[gg.api] в ответе нет stream_id (смена контракта?): {} байт",
					body.len()
				);
				Err(GoodGameError::NoChannelId)
			}
		}
	}
}

/// Минимальный percent-encoding параметра запроса (алфанумерика и
/// `-._~` — как есть, остальное — %XX; имена каналов GG — слаги, но
/// пользователь может вставить URL с хвостом).
fn percent_encode(value: &str) -> String {
	let mut out = String::with_capacity(value.len());
	for byte in value.bytes() {
		match byte {
			b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
				out.push(byte as char);
			}
			_ => {
				let _ = write!(out, "%{byte:02X}");
			}
		}
	}
	out
}

/// Извлечение `<stream_id>N</stream_id>` из XML-ответа (форма фиксированная).
pub(crate) fn extract_stream_id(body: &str) -> Option<u64> {
	let start = body.find("<stream_id>")? + "<stream_id>".len();
	let rest = &body[start..];
	let end = rest.find('<')?;
	let raw = rest[..end].trim();
	raw.parse::<u64>().ok()
}

#[cfg(test)]
mod tests {
	use super::extract_stream_id;

	/// Живой ответ (проба 2026-12-25, урезанный).
	const SAMPLE: &str = r#"<?xml version="1.0"?><root><stream id="5"><stream_id>5</stream_id><key>Miker</key><status>Dead</status></stream></root>"#;

	#[test]
	fn extracts_stream_id_from_sample() {
		assert_eq!(extract_stream_id(SAMPLE), Some(5));
	}

	#[test]
	fn empty_root_is_none() {
		assert_eq!(extract_stream_id("<?xml version=\"1.0\"?><root/>"), None);
	}

	#[test]
	fn garbage_is_none() {
		assert_eq!(extract_stream_id("not xml at all"), None);
		assert_eq!(extract_stream_id("<stream_id>abc</stream_id>"), None);
	}
}
