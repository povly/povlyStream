//! FFZ-провайдер смайлов: REST `api.frankerfacez.com/v1` + CDN
//! `cdn.frankerfacez.com` (контракты — `docs/integrations.md` §6).
//!
//! Глобальные: `GET /v1/set/global`; канал (по Twitch user id):
//! `GET /v1/room/id/<userId>`. В обоих ответах смайлы лежат в объекте
//! `sets` (наборы, ключ — id набора): берём все наборы и мержим их
//! `emoticons[]` — устойчиво к расхождению `default_sets`/`room.set`.
//! Картинки — масштабы 1x/2x/4x (по шаблону CDN из плана; поля `urls`
//! в ответах не используем).
//!
//! Битые записи (пустой код/id) пропускаются с WARN.

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;

use crate::emotes::models::{Emote, EmoteError, EmoteScope, EmoteSet, Provider};
use crate::emotes::provider::EmoteProvider;

/// Базовый URL REST API FFZ.
const API_BASE: &str = "https://api.frankerfacez.com/v1";
/// Базовый URL CDN картинок FFZ.
const CDN_BASE: &str = "https://cdn.frankerfacez.com/emote";
/// Хост CDN FFZ (пути из поля `urls` ответа — относительные).
const CDN_HOST: &str = "https://cdn.frankerfacez.com";
/// Масштабы, отдаваемые CDN FFZ (1x/2x/4x).
const SCALES: [u8; 3] = [1, 2, 4];

/// Смайл в наборе FFZ (`emoticons[]`); id — числовой. Поле `urls`
/// содержит **реальные** существующие файлы (ключи «1»/«2»/«4»,
/// значения — относительные пути) — приоритетнее шаблона.
#[derive(Debug, Deserialize)]
pub(crate) struct ApiEmote {
	pub id: u64,
	#[serde(default)]
	pub name: String,
	#[serde(default)]
	pub urls: BTreeMap<String, String>,
}

/// Набор смайлов FFZ (значение в объекте `sets`).
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ApiSet {
	#[serde(default)]
	pub emoticons: Vec<ApiEmote>,
}

/// Верхнеуровневый ответ FFZ (и `/set/global`, и `/room/id/<id>`):
/// смайлы во всех наборах объекта `sets`. Поля `default_sets`/`room`
/// игнорируем — мержим все наборы.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ApiSets {
	#[serde(default)]
	pub sets: BTreeMap<String, ApiSet>,
}

/// Клиент FFZ: один `reqwest::Client` на провайдера.
pub struct FfzProvider {
	http: reqwest::Client,
}

impl FfzProvider {
	/// Клиент с UA приложения и таймаутом на запрос (прод использует
	/// `with_client` из Composition Root; конструктор — паттерн порта).
	#[allow(dead_code)]
	pub fn new() -> Result<Self, EmoteError> {
		let http = reqwest::Client::builder()
			.user_agent(concat!("povly-stream/", env!("CARGO_PKG_VERSION")))
			.timeout(Duration::from_secs(15))
			.build()
			.map_err(|err| {
				tracing::error!(%err, "[emotes.ffz] не удалось собрать reqwest::Client");
				EmoteError::Provider(format!("FFZ client: {err}"))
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
			tracing::error!(url, %err, "[emotes.ffz] HTTP-ошибка запроса");
			EmoteError::Provider(format!("FFZ {url}: {err}"))
		})?;
		if response.status() == reqwest::StatusCode::NOT_FOUND {
			tracing::info!(url, "[emotes.ffz] 404 — канала нет, пустой набор");
			return Ok(None);
		}
		let response = response.error_for_status().map_err(|err| {
			tracing::error!(url, %err, "[emotes.ffz] HTTP-статус не 2xx");
			EmoteError::Provider(format!("FFZ {url}: {err}"))
		})?;

		let json = response.json::<T>().await.map_err(|err| {
			tracing::error!(url, %err, "[emotes.ffz] не удалось разобрать JSON");
			EmoteError::Provider(format!("FFZ {url}: {err}"))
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
				tracing::error!(url, %err, "[emotes.ffz] HTTP-ошибка запроса");
				EmoteError::Provider(format!("FFZ {url}: {err}"))
			})?
			.error_for_status()
			.map_err(|err| {
				tracing::error!(url, %err, "[emotes.ffz] HTTP-статус не 2xx");
				EmoteError::Provider(format!("FFZ {url}: {err}"))
			})?;

		response.json::<T>().await.map_err(|err| {
			tracing::error!(url, %err, "[emotes.ffz] не удалось разобрать JSON");
			EmoteError::Provider(format!("FFZ {url}: {err}"))
		})
	}
}

/// URL картинок смайла: реальные пути из `urls` ответа (относительные —
/// приписываем хост CDN; абсолютные — как есть); пусто — шаблон из плана
/// `<CDN>/<id>/<1|2|4>`.
fn cdn_urls(emote: &ApiEmote) -> Box<dyn Iterator<Item = (u8, String)> + '_> {
	let real: Vec<(u8, String)> = emote
		.urls
		.iter()
		.filter_map(|(scale, path)| {
			let scale = scale.parse::<u8>().ok()?;
			if !(1..=4).contains(&scale) || path.trim().is_empty() {
				return None;
			}
			let url = if path.starts_with("http://") || path.starts_with("https://") {
				path.clone()
			} else {
				format!("{CDN_HOST}{path}")
			};
			Some((scale, url))
		})
		.collect();

	if real.is_empty() {
		Box::new(
			SCALES
				.iter()
				.copied()
				.map(move |scale| (scale, format!("{CDN_BASE}/{}/{scale}", emote.id))),
		)
	} else {
		Box::new(real.into_iter())
	}
}

/// Маппинг одного смайла API → домен. Битые записи — WARN и `None`.
pub(crate) fn map_emote(api: &ApiEmote) -> Option<Emote> {
	match Emote::new(
		Provider::Ffz,
		emote_id(api.id),
		api.name.clone(),
		cdn_urls(api),
	) {
		Ok(emote) => Some(emote),
		Err(err) => {
			tracing::warn!(code = %api.name, %err, "[emotes.ffz] смайл пропущен");
			None
		}
	}
}

/// Строковый id смайла для доменной модели и CDN-URL.
fn emote_id(id: u64) -> String {
	id.to_string()
}

/// Маппинг всех наборов ответа в один список смайлов (с отбраковкой).
pub(crate) fn map_sets(sets: &ApiSets) -> Vec<Emote> {
	let mut emotes = Vec::new();
	for set in sets.sets.values() {
		emotes.extend(set.emoticons.iter().filter_map(map_emote));
	}
	emotes
}

#[async_trait]
impl EmoteProvider for FfzProvider {
	fn provider(&self) -> Provider {
		Provider::Ffz
	}

	async fn global_set(&self) -> Result<EmoteSet, EmoteError> {
		let url = format!("{API_BASE}/set/global");
		tracing::debug!("[emotes.ffz] запрос глобального набора");

		let sets: ApiSets = self.fetch_json(&url).await?;
		let mapped = map_sets(&sets);

		if mapped.is_empty() {
			tracing::warn!("[emotes.ffz] глобальный набор пуст");
		}
		tracing::debug!(
			sets = sets.sets.len(),
			mapped = mapped.len(),
			"[emotes.ffz] глобальный набор получен"
		);

		Ok(EmoteSet::new(EmoteScope::Global, mapped))
	}

	async fn channel_set(&self, twitch_user_id: &str) -> Result<EmoteSet, EmoteError> {
		let url = format!("{API_BASE}/room/id/{twitch_user_id}");
		tracing::debug!(
			user_id = twitch_user_id,
			"[emotes.ffz] запрос набора канала"
		);

		let sets: ApiSets = self
			.fetch_json_optional(&url)
			.await?
			.unwrap_or_default();
		let mapped = map_sets(&sets);

		if mapped.is_empty() {
			tracing::warn!(user_id = twitch_user_id, "[emotes.ffz] набор канала пуст");
		}
		tracing::info!(
			user_id = twitch_user_id,
			count = mapped.len(),
			"[emotes.ffz] набор канала загружен"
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

	const GLOBAL: &str = include_str!("tests/fixtures/ffz-global.json");
	const ROOM: &str = include_str!("tests/fixtures/ffz-room.json");

	#[test]
	fn global_fixture_uses_real_urls_from_response() {
		let sets: ApiSets = serde_json::from_str(GLOBAL).expect("фикстура валидна");
		let mapped = map_sets(&sets);

		assert_eq!(mapped.len(), 1);
		let emote = &mapped[0];
		assert_eq!(emote.code(), "KCArgH");
		assert_eq!(emote.provider(), Provider::Ffz);
		// Реальные пути из `urls` с приписанным хостом CDN.
		assert_eq!(emote.url(1), Some("https://cdn.frankerfacez.com/emote/1/1"));
		assert_eq!(
			emote.best_url(),
			Some("https://cdn.frankerfacez.com/emote/1/4")
		);
	}

	#[test]
	fn room_fixture_merges_sets_and_keeps_available_scales_only() {
		let sets: ApiSets = serde_json::from_str(ROOM).expect("фикстура валидна");
		let mapped = map_sets(&sets);

		assert_eq!(mapped.len(), 1);
		let emote = &mapped[0];
		assert_eq!(emote.code(), "povlyFFZ");
		// У смайла в фикстуре только 1x/2x — лучший доступный 2x, 4x нет.
		assert_eq!(
			emote.best_url(),
			Some("https://cdn.frankerfacez.com/emote/42/2")
		);
		assert_eq!(emote.url(4), None);
	}

	#[test]
	fn emote_without_urls_falls_back_to_cdn_template() {
		let api = ApiEmote {
			id: 7,
			name: "templEmote".to_owned(),
			urls: BTreeMap::new(),
		};
		let emote = map_emote(&api).expect("шаблонный смайл валиден");
		assert_eq!(emote.url(1), Some("https://cdn.frankerfacez.com/emote/7/1"));
		assert_eq!(
			emote.best_url(),
			Some("https://cdn.frankerfacez.com/emote/7/4")
		);
	}
}
