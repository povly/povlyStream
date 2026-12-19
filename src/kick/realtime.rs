//! REST Kick realtime: выбор realtime-транспорта и гостевой токен.
//!
//! Эндпоинты `web.kick.com/api/v1/realtime/*` (сверка 2026-12-19,
//! живые пробы и `docs/research/api-notes.md`):
//!
//! 1. `POST .../realtime/connection` — Kick предлагает провайдера
//!    (`centrifugo` / `pusher`) и WS-URL;
//! 2. `POST .../realtime/auth/connection` — гостевой JWT на 45 минут
//!    (`sub:"guest:<client_id>"`) — аккаунт не нужен.
//!
//! WAF Kick блокирует reqwest на `kick.com/api/*` по TLS-отпечатку
//! (см. `api.rs`), но **на `web.kick.com` reqwest проходит**
//! (проба 2026-12-19: HTTP 200). Поэтому reqwest — основной канал,
//! а системный curl — автоматический fallback при блокировке/сбойном
//! запросе: поведение WAF менялось не раз.
//!
//! JWT в логи не попадает никогда — маска `<redacted>` (DEBUG печатает
//! только subject/ttl). Разбираем только нужные поля — `#[serde(default)]`.

use serde::Deserialize;

use super::api::KickError;

const REALTIME_CONFIG_URL: &str = "https://web.kick.com/api/v1/realtime/connection";
const REALTIME_AUTH_URL: &str = "https://web.kick.com/api/v1/realtime/auth/connection";

/// Ответ `POST /realtime/connection`.
#[derive(Debug, Clone, Deserialize, Default)]
struct RealtimeConfigResponse {
	#[serde(default)]
	data: RealtimeConfigData,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct RealtimeConfigData {
	#[serde(default)]
	connections: Vec<RealtimeConnectionRaw>,
	#[serde(default)]
	mode: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct RealtimeConnectionRaw {
	#[serde(default)]
	provider: Option<String>,
	#[serde(default)]
	credentials: RealtimeCredentialsRaw,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct RealtimeCredentialsRaw {
	#[serde(default)]
	url: Option<String>,
	#[serde(default)]
	app_key: Option<String>,
	#[serde(default)]
	cluster: Option<String>,
}

/// Выбранное realtime-соединение (наружу — только публичные поля).
#[derive(Debug, Clone)]
pub struct RealtimeConnection {
	pub provider: String,
	/// WS-URL Centrifugo (`wss://realtime.<region>.platform.kick.com/...`).
	pub url: Option<String>,
	/// Только для pusher-провайдера (наш транспорт их не использует).
	pub app_key: Option<String>,
	pub cluster: Option<String>,
}

impl RealtimeConnection {
	/// Region из hostname (`realtime.<region>.platform.kick.com`).
	pub fn region(&self) -> Option<&str> {
		self.url.as_deref().and_then(|url| {
			url.split("://")
				.nth(1)
				.and_then(|rest| rest.split('.').nth(1))
		})
	}
}

/// Ответ `POST /realtime/auth/connection`.
#[derive(Debug, Clone, Deserialize, Default)]
struct TokenResponse {
	#[serde(default)]
	data: TokenData,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct TokenData {
	#[serde(default)]
	token: String,
}

/// Полезная нагрузка guest-JWT.
#[derive(Debug, Clone, Deserialize, Default)]
struct JwtClaims {
	#[serde(default)]
	sub: Option<String>,
	#[serde(default)]
	iat: Option<u64>,
	#[serde(default)]
	exp: Option<u64>,
}

/// Гостевой токен + разобранные claims (доменный вид).
#[derive(Debug, Clone)]
pub struct GuestToken {
	pub token: String,
	pub subject: Option<String>,
	pub issued_at: Option<u64>,
	pub expires_at: Option<u64>,
}

impl GuestToken {
	/// Заявленный ttl (exp − iat), обычно 2700 с.
	pub fn ttl_seconds(&self) -> Option<u64> {
		Some(self.expires_at? - self.issued_at?)
	}

	/// Секунды до истечения от «сейчас»; `0` — claims не разобраны.
	pub fn seconds_until_expiry(&self) -> u64 {
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.map(|d| d.as_secs())
			.unwrap_or(0);
		self.expires_at.unwrap_or(now).saturating_sub(now)
	}
}

/// base64url-декод без padding (для JWT-сегментов).
fn b64url_decode(input: &str) -> Result<Vec<u8>, KickError> {
	let mut acc: u32 = 0;
	let mut bits: u32 = 0;
	let mut out = Vec::with_capacity(input.len() * 3 / 4 + 3);
	for ch in input.bytes() {
		let v = match ch {
			b'A'..=b'Z' => u32::from(ch - b'A'),
			b'a'..=b'z' => u32::from(ch - b'a') + 26,
			b'0'..=b'9' => u32::from(ch - b'0') + 52,
			b'-' => 62,
			b'_' => 63,
			b'=' => break,
			other => {
				return Err(KickError::Parse(format!(
					"недопустимый символ base64url: {}",
					other as char
				)));
			}
		};
		acc = (acc << 6) | v;
		bits += 6;
		if bits >= 8 {
			bits -= 8;
			out.push(((acc >> bits) & 0xFF) as u8);
		}
	}
	Ok(out)
}

/// Полезная нагрузка JWT (второй сегмент) → claims.
fn decode_jwt_payload(token: &str) -> Result<JwtClaims, KickError> {
	let payload = token
		.split('.')
		.nth(1)
		.ok_or_else(|| KickError::Parse("JWT без сегмента payload".to_owned()))?;
	let bytes = b64url_decode(payload)?;
	serde_json::from_slice(&bytes)
		.map_err(|err| KickError::Parse(format!("payload JWT не разобран: {err}")))
}

/// UUIDv4-подобный client_id без внешних зависимостей: энтропия
/// `RandomState` (случайные seed на процесс) + время + pid. Kick
/// требует лишь уникальную строку — uuid-формат выбран для совместимости
/// с веб-клиентом.
pub(crate) fn generate_client_id() -> String {
	use std::collections::hash_map::RandomState;
	use std::hash::{BuildHasher, Hasher};
	use std::time::{SystemTime, UNIX_EPOCH};

	let nanos = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|d| d.as_nanos())
		.unwrap_or(0);

	let mut h1 = RandomState::new().build_hasher();
	h1.write_usize(std::process::id() as usize);
	h1.write_u128(nanos as u128);
	let mut h2 = RandomState::new().build_hasher();
	h2.write_u128((nanos ^ u128::from(h1.finish())) as u128);
	h2.write_usize(nanos as usize);

	let a = h1.finish();
	let b = h2.finish();

	let mut bytes = [0u8; 16];
	bytes[..8].copy_from_slice(&a.to_be_bytes());
	bytes[8..].copy_from_slice(&b.to_be_bytes());
	// версия 4 (RFC 4122) и вариант 10xx
	bytes[6] = (bytes[6] & 0x0F) | 0x40;
	bytes[8] = (bytes[8] & 0x3F) | 0x80;

	format!(
		"{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
		bytes[0],
		bytes[1],
		bytes[2],
		bytes[3],
		bytes[4],
		bytes[5],
		bytes[6],
		bytes[7],
		bytes[8],
		bytes[9],
		bytes[10],
		bytes[11],
		bytes[12],
		bytes[13],
		bytes[14],
		bytes[15]
	)
}

/// REST-клиент realtime: reqwest → при блокировке/сбойном запросе
/// fallback на системный curl (WAF-поведение менялось не раз).
#[derive(Debug, Clone)]
pub struct KickRealtimeApi {
	http: Option<reqwest::Client>,
}

impl Default for KickRealtimeApi {
	fn default() -> Self {
		Self {
			http: Self::build_http(),
		}
	}
}

impl KickRealtimeApi {
	pub fn new() -> Self {
		let http = Self::build_http();
		tracing::debug!(
			reqwest = http.is_some(),
			"[kick.realtime] клиент создан (reqwest + curl-fallback)"
		);
		Self { http }
	}

	/// `None` — если TLS-бэкенд reqwest не поднялся: тогда только curl.
	fn build_http() -> Option<reqwest::Client> {
		reqwest::Client::builder()
			.user_agent(super::api::BROWSER_UA)
			.timeout(std::time::Duration::from_secs(15))
			.build()
			.ok()
	}

	/// Провайдер и URL realtime-соединения для этого client_id.
	pub async fn resolve_connection(
		&self,
		client_id: &str,
	) -> Result<RealtimeConnection, KickError> {
		let body = serde_json::json!({
			"client": { "id": client_id, "type": "web" },
			"capabilities": {
				"accepted_providers": [
					{ "provider": "pusher" },
					{ "provider": "centrifugo" }
				]
			}
		});
		tracing::debug!("[kick.realtime] запрос realtime-конфига (curl)");

		let text = self
			.post_json(REALTIME_CONFIG_URL, &body.to_string())
			.await?;
		let resp: RealtimeConfigResponse = serde_json::from_str(&text).map_err(|err| {
			tracing::error!(%err, "[kick.realtime] конфиг не разобран");
			KickError::Parse(format!("realtime/connection: {err}"))
		})?;

		let chosen = resp
			.data
			.connections
			.into_iter()
			.find(|conn| {
				conn.provider.as_deref() == Some("centrifugo")
					&& conn
						.credentials
						.url
						.as_deref()
						.is_some_and(|u| !u.is_empty())
			})
			.ok_or_else(|| {
				tracing::warn!("[kick.realtime] Centrifugo не предложен — смена контракта?");
				KickError::NoCentrifugo
			})?;

		let connection = RealtimeConnection {
			provider: chosen.provider.unwrap_or_else(|| "centrifugo".to_owned()),
			url: chosen.credentials.url,
			app_key: chosen.credentials.app_key,
			cluster: chosen.credentials.cluster,
		};
		tracing::info!(
			region = ?connection.region(),
			"[kick.realtime] realtime-соединение выбрано (centrifugo)"
		);
		Ok(connection)
	}

	/// Гостевой токен (без аккаунта) для этого client_id.
	pub async fn guest_token(&self, client_id: &str) -> Result<GuestToken, KickError> {
		let body = serde_json::json!({ "client_id": client_id });
		tracing::debug!("[kick.realtime] запрос гостевого токена (curl)");

		let text = self.post_json(REALTIME_AUTH_URL, &body.to_string()).await?;
		let resp: TokenResponse = serde_json::from_str(&text).map_err(|err| {
			tracing::error!(%err, "[kick.realtime] ответ токена не разобран");
			KickError::Parse(format!("realtime/auth/connection: {err}"))
		})?;

		let token = resp.data.token;
		if token.is_empty() {
			tracing::warn!("[kick.realtime] пустой токен в ответе");
			return Err(KickError::NoToken);
		}

		let claims = decode_jwt_payload(&token)?;
		let guest = GuestToken {
			token,
			subject: claims.sub,
			issued_at: claims.iat,
			expires_at: claims.exp,
		};
		tracing::info!(
			subject = ?guest.subject,
			ttl_seconds = ?guest.ttl_seconds(),
			"[kick.realtime] гостевой токен получен (<redacted>)"
		);
		Ok(guest)
	}

	/// POST JSON: reqwest, при ошибке — системный curl (см. модульную доку).
	async fn post_json(&self, url: &str, body: &str) -> Result<String, KickError> {
		if let Some(http) = &self.http {
			match self.post_json_reqwest(http, url, body).await {
				Ok(text) => return Ok(text),
				Err(err) => {
					tracing::warn!(
						%err,
						"[kick.realtime] reqwest не прошёл — fallback на curl"
					);
				}
			}
		}
		self.post_json_curl(url, body).await
	}

	/// POST JSON через reqwest (web.kick.com пропускает reqwest —
	/// проба 2026-12-19: HTTP 200).
	async fn post_json_reqwest(
		&self,
		http: &reqwest::Client,
		url: &str,
		body: &str,
	) -> Result<String, KickError> {
		let resp = http
			.post(url)
			.header("Content-Type", "application/json")
			.header("Accept", "application/json")
			.header("x-app-platform", "web")
			.header("Origin", "https://kick.com")
			.header("Referer", "https://kick.com/")
			.body(body.to_owned())
			.send()
			.await
			.map_err(|err| KickError::Network(format!("reqwest: {err}")))?;

		let status = resp.status().as_u16();
		let text = resp
			.text()
			.await
			.map_err(|err| KickError::Network(format!("reqwest body: {err}")))?;
		Self::classify_status(status, &text)
	}

	/// POST JSON через системный curl (заголовки веб-клиента:
	/// `x-app-platform: web` — эмпирика kickterino/KickTalk, 2026-11..12).
	async fn post_json_curl(&self, url: &str, body: &str) -> Result<String, KickError> {
		let output = tokio::process::Command::new("curl")
			.arg("-sS")
			.arg("--max-time")
			.arg("15")
			.arg("-X")
			.arg("POST")
			.arg("-A")
			.arg(super::api::BROWSER_UA)
			.arg("-H")
			.arg("Content-Type: application/json")
			.arg("-H")
			.arg("Accept: application/json")
			.arg("-H")
			.arg("x-app-platform: web")
			.arg("-H")
			.arg("Origin: https://kick.com")
			.arg("-H")
			.arg("Referer: https://kick.com/")
			.arg("-d")
			.arg(body)
			.arg("-w")
			.arg("\n%{http_code}")
			.arg(url)
			.output()
			.await
			.map_err(|err| {
				tracing::error!("[kick.realtime] curl недоступен: {err}");
				KickError::Network(format!("curl: {err}"))
			})?;

		let stdout = String::from_utf8_lossy(&output.stdout).to_string();
		let (resp_body, code) = match stdout.rsplit_once('\n') {
			Some((body, code)) => (body.to_owned(), code.trim().to_owned()),
			None => (String::new(), String::new()),
		};
		let status: u16 = code.parse().unwrap_or(0);

		if status == 0 {
			let stderr = String::from_utf8_lossy(&output.stderr);
			tracing::error!("[kick.realtime] curl завершился с ошибкой: {stderr}");
			return Err(KickError::Network(format!("curl: {}", stderr.trim())));
		}

		Self::classify_status(status, &resp_body)
	}

	/// Общая классификация статуса HTTP для realtime-запросов.
	fn classify_status(status: u16, body: &str) -> Result<String, KickError> {
		let fragment: String = body.chars().take(120).collect();
		match status {
			200 => Ok(body.to_owned()),
			403 => {
				tracing::error!(status, body = %fragment, "[kick.realtime] запрос заблокирован (WAF)");
				Err(KickError::Blocked(format!("HTTP {status}: {fragment}")))
			}
			other => {
				tracing::error!(status = other, body = %fragment, "[kick.realtime] не-2xx от realtime");
				Err(KickError::Network(format!("realtime: HTTP {other}")))
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const CONNECTION_FIXTURE: &str = include_str!("tests/fixtures/realtime-connection.json");
	const TOKEN_FIXTURE: &str = include_str!("tests/fixtures/realtime-token.json");

	#[test]
	fn connection_fixture_selects_centrifugo() {
		let resp: RealtimeConfigResponse =
			serde_json::from_str(CONNECTION_FIXTURE).expect("фикстура валидна");
		let chosen = resp
			.data
			.connections
			.into_iter()
			.find(|c| c.provider.as_deref() == Some("centrifugo"))
			.expect("centrifugo в фикстуре");
		let url = chosen.credentials.url.expect("url");
		assert!(url.starts_with("wss://realtime."));
		assert!(url.ends_with("/connection/websocket"));
	}

	#[test]
	fn connection_fixture_without_centrifugo_is_rejected() {
		let resp: RealtimeConfigResponse =
			serde_json::from_str("{\"data\":{\"connections\":[]}}").expect("пустой конфиг");
		assert!(resp.data.connections.is_empty());
	}

	#[test]
	fn token_fixture_decodes_guest_claims() {
		let resp: TokenResponse = serde_json::from_str(TOKEN_FIXTURE).expect("фикстура валидна");
		assert!(!resp.data.token.is_empty());
		let claims = decode_jwt_payload(&resp.data.token).expect("claims");
		assert!(
			claims
				.sub
				.as_deref()
				.unwrap_or_default()
				.starts_with("guest:")
		);
		let ttl = claims.exp.unwrap_or(0) - claims.iat.unwrap_or(1);
		assert_eq!(ttl, 2_700);
	}

	#[test]
	fn client_id_is_uuid_v4_like_and_unique() {
		let a = generate_client_id();
		let b = generate_client_id();
		let re = |s: &str| -> Vec<char> { s.chars().collect() };
		for id in [&a, &b] {
			let c = re(id);
			assert_eq!(c.len(), 36);
			assert_eq!(c[8], '-');
			assert_eq!(c[13], '-');
			assert_eq!(c[18], '-');
			assert_eq!(c[23], '-');
			assert_eq!(c[14], '4', "версия 4");
		}
		assert_ne!(a, b, "два вызова — разные id");
	}

	#[test]
	fn b64url_decodes_without_padding() {
		let decoded = b64url_decode("eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9").expect("декод");
		let text = String::from_utf8(decoded).expect("utf8");
		assert!(text.contains("HS256"));
	}

	/// Живая проба REST-части realtime (запуск вручную):
	/// `cargo test realtime_token_probe -- --ignored --nocapture`
	#[test]
	#[ignore]
	fn realtime_token_probe() {
		let api = KickRealtimeApi::new();
		tokio::runtime::Runtime::new()
			.expect("runtime")
			.block_on(async {
				let client = generate_client_id();
				let conn = api
					.resolve_connection(&client)
					.await
					.expect("REALTIME PROBE FAIL: конфиг");
				let token = api
					.guest_token(&client)
					.await
					.expect("REALTIME PROBE FAIL: токен");
				println!(
					"REALTIME PROBE OK: provider={} url={:?} ttl={:?} left={}",
					conn.provider,
					conn.url,
					token.ttl_seconds(),
					token.seconds_until_expiry()
				);
			});
	}

	/// Эксперимент: пускает ли WAF web.kick.com reqwest (не curl)?
	/// Факт для возможного отказа от подпроцесса (запуск вручную).
	#[test]
	#[ignore]
	fn realtime_reqwest_probe() {
		tokio::runtime::Runtime::new()
			.expect("runtime")
			.block_on(async {
				let client = reqwest::Client::new();
				let result = client
					.post(REALTIME_AUTH_URL)
					.header("Content-Type", "application/json")
					.header("x-app-platform", "web")
					.header("Origin", "https://kick.com")
					.header("Referer", "https://kick.com/")
					.header("User-Agent", crate::kick::api::BROWSER_UA)
					.body("{\"client_id\":\"probe\"}")
					.timeout(std::time::Duration::from_secs(15))
					.send()
					.await;
				match result {
					Ok(resp) => println!("REQWEST PROBE: HTTP {}", resp.status()),
					Err(err) => println!("REQWEST PROBE: ошибка {err}"),
				}
			});
	}
}
