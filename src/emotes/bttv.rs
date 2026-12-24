//! BTTV-провайдер смайлов: REST `api.betterttv.net/3` + CDN
//! `cdn.betterttv.net` (контракты — `docs/integrations.md` §6).
//!
//! Глобальный набор: `GET /3/cached/emotes/global` → массив смайлов.
//! Канал (по Twitch user id): `GET /3/cached/users/twitch/<userId>` →
//! `channelEmotes[]` + `sharedEmotes[]`. Картинки — масштабы 1x..3x,
//! расширение `gif` у анимированных, иначе `png`.
//!
//! Битые записи (пустой код/id) пропускаются с WARN: один кривой
//! смайл не должен ронять весь набор.

use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;

use crate::emotes::models::{Emote, EmoteError, EmoteScope, EmoteSet, Provider};
use crate::emotes::provider::EmoteProvider;

/// Базовый URL REST API BTTV.
const API_BASE: &str = "https://api.betterttv.net/3";
/// Базовый URL CDN картинок BTTV.
const CDN_BASE: &str = "https://cdn.betterttv.net/emote";
/// Масштабы, отдаваемые CDN BTTV (1x..3x).
const SCALES: [u8; 3] = [1, 2, 3];

/// Смайл в ответе BTTV (десериализуем только нужные поля).
#[derive(Debug, Deserialize)]
pub(crate) struct ApiEmote {
	pub id: String,
	pub code: String,
	/// Признак анимации: у анимированных CDN-файлы `.gif`.
	#[serde(default)]
	pub animated: bool,
}

/// Ответ `GET /3/cached/users/twitch/<userId>`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ApiUser {
	#[serde(rename = "channelEmotes", default)]
	pub channel_emotes: Vec<ApiEmote>,
	#[serde(rename = "sharedEmotes", default)]
	pub shared_emotes: Vec<ApiEmote>,
}

/// Клиент BTTV: один `reqwest::Client` на провайдера.
pub struct BttvProvider {
	http: reqwest::Client,
}

impl BttvProvider {
	/// Клиент с UA приложения и таймаутом на запрос (прод использует
	/// `with_client` из Composition Root; конструктор — паттерн порта).
	#[allow(dead_code)]
	pub fn new() -> Result<Self, EmoteError> {
		let http = reqwest::Client::builder()
			.user_agent(concat!("povly-stream/", env!("CARGO_PKG_VERSION")))
			.timeout(Duration::from_secs(15))
			.build()
			.map_err(|err| {
				tracing::error!(%err, "[emotes.bttv] не удалось собрать reqwest::Client");
				EmoteError::Provider(format!("BTTV client: {err}"))
			})?;
		Ok(Self { http })
	}

	/// Подменить HTTP-клиент (переиспользование, тесты).
	pub fn with_client(http: reqwest::Client) -> Self {
		Self { http }
	}

	/// GET → JSON; HTTP 404 — «канала нет у провайдера»: `Ok(None)` без
	/// ERROR. Пустой набор кешируется как любой другой — иначе 404
	/// спамил ERROR и дёргал сеть на каждое сообщение канала
	/// (репорт 2026-12-24: канал без BTTV/FFZ смайлов).
	async fn fetch_json_optional<T: serde::de::DeserializeOwned>(
		&self,
		url: &str,
	) -> Result<Option<T>, EmoteError> {
		let response = self.http.get(url).send().await.map_err(|err| {
			tracing::error!(url, %err, "[emotes.bttv] HTTP-ошибка запроса");
			EmoteError::Provider(format!("BTTV {url}: {err}"))
		})?;
		if response.status() == reqwest::StatusCode::NOT_FOUND {
			tracing::info!(url, "[emotes.bttv] 404 — канала нет, пустой набор");
			return Ok(None);
		}
		let response = response.error_for_status().map_err(|err| {
			tracing::error!(url, %err, "[emotes.bttv] HTTP-статус не 2xx");
			EmoteError::Provider(format!("BTTV {url}: {err}"))
		})?;

		let json = response.json::<T>().await.map_err(|err| {
			tracing::error!(url, %err, "[emotes.bttv] не удалось разобрать JSON");
			EmoteError::Provider(format!("BTTV {url}: {err}"))
		})?;
		Ok(Some(json))
	}

	/// GET → проверка статуса → JSON. HTTP и десериализация
	/// логируются ERROR (требования задачи) и возвращаются как
	/// `EmoteError::Provider`.
	async fn fetch_json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T, EmoteError> {
		let response = self
			.http
			.get(url)
			.send()
			.await
			.map_err(|err| {
				tracing::error!(url, %err, "[emotes.bttv] HTTP-ошибка запроса");
				EmoteError::Provider(format!("BTTV {url}: {err}"))
			})?
			.error_for_status()
			.map_err(|err| {
				tracing::error!(url, %err, "[emotes.bttv] HTTP-статус не 2xx");
				EmoteError::Provider(format!("BTTV {url}: {err}"))
			})?;

		response.json::<T>().await.map_err(|err| {
			tracing::error!(url, %err, "[emotes.bttv] не удалось разобрать JSON");
			EmoteError::Provider(format!("BTTV {url}: {err}"))
		})
	}
}

/// CDN-URL картинок смайла по всем поддерживаемым масштабам.
fn cdn_urls(emote: &ApiEmote) -> impl Iterator<Item = (u8, String)> + '_ {
	let ext = if emote.animated { "gif" } else { "png" };
	SCALES
		.iter()
		.copied()
		.map(move |scale| (scale, format!("{CDN_BASE}/{}/{scale}x.{ext}", emote.id)))
}

/// Маппинг одного смайла API → домен. Битые записи — WARN и `None`.
pub(crate) fn map_emote(api: &ApiEmote) -> Option<Emote> {
	match Emote::new(
		Provider::Bttv,
		api.id.clone(),
		api.code.clone(),
		cdn_urls(api),
	) {
		Ok(emote) => Some(emote),
		Err(err) => {
			tracing::warn!(code = %api.code, %err, "[emotes.bttv] смайл пропущен");
			None
		}
	}
}

/// Маппинг списка API-смайлов (с отбраковкой битых записей).
pub(crate) fn map_emotes(list: &[ApiEmote]) -> Vec<Emote> {
	list.iter().filter_map(map_emote).collect()
}

/// Маппинг ответа users/<userId>: канальные + общие (shared) смайлы.
pub(crate) fn map_user_response(user: &ApiUser) -> Vec<Emote> {
	let mut emotes = map_emotes(&user.channel_emotes);
	emotes.extend(map_emotes(&user.shared_emotes));
	emotes
}

#[async_trait]
impl EmoteProvider for BttvProvider {
	fn provider(&self) -> Provider {
		Provider::Bttv
	}

	async fn global_set(&self) -> Result<EmoteSet, EmoteError> {
		let url = format!("{API_BASE}/cached/emotes/global");
		tracing::debug!("[emotes.bttv] запрос глобального набора");

		let emotes: Vec<ApiEmote> = self.fetch_json(&url).await?;
		let mapped = map_emotes(&emotes);

		if mapped.is_empty() {
			tracing::warn!("[emotes.bttv] глобальный набор пуст");
		}
		tracing::debug!(
			total = emotes.len(),
			mapped = mapped.len(),
			"[emotes.bttv] глобальный набор получен"
		);

		Ok(EmoteSet::new(EmoteScope::Global, mapped))
	}

	async fn channel_set(&self, twitch_user_id: &str) -> Result<EmoteSet, EmoteError> {
		let url = format!("{API_BASE}/cached/users/twitch/{twitch_user_id}");
		tracing::debug!(
			user_id = twitch_user_id,
			"[emotes.bttv] запрос набора канала"
		);

		let user: ApiUser = self
			.fetch_json_optional(&url)
			.await?
			.unwrap_or_default();
		let mapped = map_user_response(&user);

		if mapped.is_empty() {
			tracing::warn!(user_id = twitch_user_id, "[emotes.bttv] набор канала пуст");
		}
		tracing::info!(
			user_id = twitch_user_id,
			count = mapped.len(),
			"[emotes.bttv] набор канала загружен"
		);

		Ok(EmoteSet::new(
			EmoteScope::Channel(twitch_user_id.to_owned()),
			mapped,
		))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const GLOBAL: &str = include_str!("tests/fixtures/bttv-global.json");
	const USER: &str = include_str!("tests/fixtures/bttv-user.json");

	#[test]
	fn global_fixture_maps_all_emotes_with_cdn_urls() {
		let list: Vec<ApiEmote> = serde_json::from_str(GLOBAL).expect("фикстура валидна");
		let mapped = map_emotes(&list);

		assert_eq!(mapped.len(), 2);
		assert_eq!(mapped[0].code(), "miniK");
		assert_eq!(mapped[0].provider(), Provider::Bttv);

		// Статичный смайл — png; лучший масштаб 3x.
		assert!(mapped[0].best_url().unwrap().ends_with("/3x.png"));
		// Анимированный — gif.
		assert!(mapped[1].url(1).unwrap().ends_with("/1x.gif"));
		assert!(mapped[1].best_url().unwrap().ends_with("/3x.gif"));
	}

	#[test]
	fn user_fixture_merges_channel_and_shared_emotes() {
		let user: ApiUser = serde_json::from_str(USER).expect("фикстура валидна");
		let emotes = map_user_response(&user);

		assert_eq!(emotes.len(), 2);
		assert!(emotes.iter().any(|e| e.code() == "povlyHop"));
		assert!(emotes.iter().any(|e| e.code() == "kkonaWide"));
	}

	#[test]
	fn broken_record_is_skipped_not_fatal() {
		// Пустой id: запись разваливается в доменной модели — пропускается.
		let list: Vec<ApiEmote> = serde_json::from_str(r#"[{ "id": "", "code": "x" }]"#).unwrap();
		assert!(map_emotes(&list).is_empty());
	}
}
