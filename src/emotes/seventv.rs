//! 7TV-провайдер смайлов: REST v3 `7tv.io/v3` + CDN `cdn.7tv.app`
//! (контракты — `docs/integrations.md` §6).
//!
//! Канал (по Twitch user id): `GET /v3/users/twitch/<userId>` →
//! `emote_set.emotes[]` (код смайла в поле `name`). Глобальный набор:
//! `GET /v3/emote-sets/global` → тот же объект набора. Картинки —
//! масштабы 1x..4x, всегда `.webp`.
//!
//! Битые записи (пустой код/id) пропускаются с WARN.

use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;

use crate::emotes::models::{Emote, EmoteError, EmoteScope, EmoteSet, Provider};
use crate::emotes::provider::EmoteProvider;

/// Базовый URL REST API 7TV.
const API_BASE: &str = "https://7tv.io/v3";
/// Шаблон CDN картинок 7TV (масштаб подставляется в `{scale}x`).
const CDN_TEMPLATE: &str = "https://cdn.7tv.app/emote";
/// Масштабы, отдаваемые CDN 7TV (1x..4x).
const SCALES: [u8; 4] = [1, 2, 3, 4];

/// Смайл в наборе 7TV (код — поле `name`).
#[derive(Debug, Deserialize)]
pub(crate) struct ApiEmote {
	pub id: String,
	#[serde(default)]
	pub name: String,
}

/// Набор смайлов 7TV (`emote_set` у пользователя, тело ответа global).
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ApiEmoteSet {
	#[serde(default)]
	pub emotes: Vec<ApiEmote>,
}

/// Ответ `GET /v3/users/twitch/<userId>`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ApiUser {
	#[serde(default)]
	pub emote_set: ApiEmoteSet,
}

/// Клиент 7TV: один `reqwest::Client` на провайдера.
pub struct SevenTvProvider {
	http: reqwest::Client,
}

impl SevenTvProvider {
	/// Клиент с UA приложения и таймаутом на запрос (прод использует
	/// `with_client` из Composition Root; конструктор — паттерн порта).
	#[allow(dead_code)]
	pub fn new() -> Result<Self, EmoteError> {
		let http = reqwest::Client::builder()
			.user_agent(concat!("povly-stream/", env!("CARGO_PKG_VERSION")))
			.timeout(Duration::from_secs(15))
			.build()
			.map_err(|err| {
				tracing::error!(%err, "[emotes.7tv] не удалось собрать reqwest::Client");
				EmoteError::Provider(format!("7TV client: {err}"))
			})?;
		Ok(Self { http })
	}

	/// Подменить HTTP-клиент (переиспользование, тесты).
	pub fn with_client(http: reqwest::Client) -> Self {
		Self { http }
	}

	/// GET → JSON; HTTP 404 — «канала нет у провайдера»: `Ok(None)` без
	/// ERROR (пустой набор кешируется — сеть не дёргается на каждое
	/// сообщение канала, репорт 2026-12-24).
	async fn fetch_json_optional<T: serde::de::DeserializeOwned>(
		&self,
		url: &str,
	) -> Result<Option<T>, EmoteError> {
		let response = self.http.get(url).send().await.map_err(|err| {
			tracing::error!(url, %err, "[emotes.7tv] HTTP-ошибка запроса");
			EmoteError::Provider(format!("7TV {url}: {err}"))
		})?;
		if response.status() == reqwest::StatusCode::NOT_FOUND {
			tracing::info!(url, "[emotes.7tv] 404 — канала нет, пустой набор");
			return Ok(None);
		}
		let response = response.error_for_status().map_err(|err| {
			tracing::error!(url, %err, "[emotes.7tv] HTTP-статус не 2xx");
			EmoteError::Provider(format!("7TV {url}: {err}"))
		})?;

		let json = response.json::<T>().await.map_err(|err| {
			tracing::error!(url, %err, "[emotes.7tv] не удалось разобрать JSON");
			EmoteError::Provider(format!("7TV {url}: {err}"))
		})?;
		Ok(Some(json))
	}

	/// GET → проверка статуса → JSON (ERROR + `EmoteError::Provider`).
	async fn fetch_json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T, EmoteError> {
		let response = self
			.http
			.get(url)
			.send()
			.await
			.map_err(|err| {
				tracing::error!(url, %err, "[emotes.7tv] HTTP-ошибка запроса");
				EmoteError::Provider(format!("7TV {url}: {err}"))
			})?
			.error_for_status()
			.map_err(|err| {
				tracing::error!(url, %err, "[emotes.7tv] HTTP-статус не 2xx");
				EmoteError::Provider(format!("7TV {url}: {err}"))
			})?;

		response.json::<T>().await.map_err(|err| {
			tracing::error!(url, %err, "[emotes.7tv] не удалось разобрать JSON");
			EmoteError::Provider(format!("7TV {url}: {err}"))
		})
	}
}

/// CDN-URL картинок смайла по всем поддерживаемым масштабам (`.webp`).
fn cdn_urls(emote: &ApiEmote) -> impl Iterator<Item = (u8, String)> + '_ {
	SCALES
		.iter()
		.copied()
		.map(move |scale| (scale, format!("{CDN_TEMPLATE}/{}/{scale}x.webp", emote.id)))
}

/// Маппинг одного смайла API → домен. Битые записи — WARN и `None`.
pub(crate) fn map_emote(api: &ApiEmote) -> Option<Emote> {
	match Emote::new(
		Provider::SevenTv,
		api.id.clone(),
		api.name.clone(),
		cdn_urls(api),
	) {
		Ok(emote) => Some(emote),
		Err(err) => {
			tracing::warn!(code = %api.name, %err, "[emotes.7tv] смайл пропущен");
			None
		}
	}
}

/// Маппинг набора API-смайлов (с отбраковкой битых записей).
pub(crate) fn map_emotes(list: &[ApiEmote]) -> Vec<Emote> {
	list.iter().filter_map(map_emote).collect()
}

#[async_trait]
impl EmoteProvider for SevenTvProvider {
	fn provider(&self) -> Provider {
		Provider::SevenTv
	}

	async fn global_set(&self) -> Result<EmoteSet, EmoteError> {
		let url = format!("{API_BASE}/emote-sets/global");
		tracing::debug!("[emotes.7tv] запрос глобального набора");

		let set: ApiEmoteSet = self.fetch_json(&url).await?;
		let mapped = map_emotes(&set.emotes);

		if mapped.is_empty() {
			tracing::warn!("[emotes.7tv] глобальный набор пуст");
		}
		tracing::debug!(
			total = set.emotes.len(),
			mapped = mapped.len(),
			"[emotes.7tv] глобальный набор получен"
		);

		Ok(EmoteSet::new(EmoteScope::Global, mapped))
	}

	async fn channel_set(&self, twitch_user_id: &str) -> Result<EmoteSet, EmoteError> {
		let url = format!("{API_BASE}/users/twitch/{twitch_user_id}");
		tracing::debug!(
			user_id = twitch_user_id,
			"[emotes.7tv] запрос набора канала"
		);

		let user: ApiUser = self
			.fetch_json_optional(&url)
			.await?
			.unwrap_or_default();
		let mapped = map_emotes(&user.emote_set.emotes);

		if mapped.is_empty() {
			tracing::warn!(user_id = twitch_user_id, "[emotes.7tv] набор канала пуст");
		}
		tracing::info!(
			user_id = twitch_user_id,
			count = mapped.len(),
			"[emotes.7tv] набор канала загружен"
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

	const GLOBAL: &str = include_str!("tests/fixtures/seventv-global.json");
	const USER: &str = include_str!("tests/fixtures/seventv-user.json");

	#[test]
	fn global_fixture_maps_emotes_with_webp_urls() {
		let set: ApiEmoteSet = serde_json::from_str(GLOBAL).expect("фикстура валидна");
		let mapped = map_emotes(&set.emotes);

		assert_eq!(mapped.len(), 2);
		assert_eq!(mapped[0].code(), "SKERRIED");
		assert_eq!(mapped[0].provider(), Provider::SevenTv);
		assert!(mapped[0].best_url().unwrap().ends_with("/4x.webp"));
	}

	#[test]
	fn user_fixture_reads_emote_set() {
		let user: ApiUser = serde_json::from_str(USER).expect("фикстура валидна");
		let mapped = map_emotes(&user.emote_set.emotes);

		assert_eq!(mapped.len(), 1);
		assert_eq!(mapped[0].code(), "povlyCry");
	}

	#[test]
	fn emote_without_name_is_skipped() {
		let list: Vec<ApiEmote> =
			serde_json::from_str(r#"[{ "id": "abc" }, { "id": "def", "name": "ok" }]"#).unwrap();
		let mapped = map_emotes(&list);
		assert_eq!(mapped.len(), 1);
		assert_eq!(mapped[0].code(), "ok");
	}
}
