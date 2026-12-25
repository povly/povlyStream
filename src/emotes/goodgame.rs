//! GoodGame-провайдер смайлов: `https://goodgame.ru/js/minified/global.json`.
//!
//! Один файл — два вида наборов: `Smiles` (общие, 313) и
//! `Channel_Smiles` (ключ — числовой channel_id, 569 наборов; проба
//! 2026-12-25). Файл качается лениво один раз на жизнь провайдера
//! (`tokio::sync::OnceCell`) и переиспользуется и глобальным, и
//! канальными наборами — вызовы `channel_set` с чужими (Twitch) id
//! дёшевы: разбор уже скачанного JSON, пустой набор кешируется как
//! обычно (паттерн BTTV против 404-спама).
//!
//! Масштабы URL: 1x → `img` (png), 2x → `img_big` (png), 3x → `img_gif`
//! (только анимированные; gif-рендер поддержан вендор-патчем gpui и
//! `<img>` оверлея). Битые записи (пустой код/URL) — WARN и пропуск.
//!
//! Логи: `[emotes.goodgame]` DEBUG запросы/наборы, WARN пропуски.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;

use crate::emotes::models::{Emote, EmoteError, EmoteScope, EmoteSet, Provider};
use crate::emotes::provider::EmoteProvider;

/// URL общего файла смайлов GoodGame.
const API_URL: &str = "https://goodgame.ru/js/minified/global.json";

/// Смайл в `global.json` (проба 2026-12-25: поля id/bind/name/internal_id/
/// img/img_big/img_gif/animated/... — разбираем только нужное).
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ApiEmote {
	/// Код в тексте сообщения (`sing`).
	#[serde(default)]
	pub name: String,
	#[serde(default)]
	pub img: String,
	#[serde(default)]
	pub img_big: String,
	/// Есть только у анимированных (`animated: true`).
	#[serde(default)]
	pub img_gif: Option<String>,
	/// Внутренний id (число или строка в JSON — толерантно, см. `ApiGlobal::emote_id`).
	#[serde(default)]
	pub internal_id: serde_json::Value,
}

/// Ответ `global.json`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ApiGlobal {
	/// Общедоступные смайлы.
	#[serde(rename = "Smiles", default)]
	pub smiles: Vec<ApiEmote>,
	/// Канальные наборы: ключ — числовой channel_id строкой.
	#[serde(rename = "Channel_Smiles", default)]
	pub channel_smiles: HashMap<String, Vec<ApiEmote>>,
}

impl ApiGlobal {
	/// Толерантный id смайла: число или строка; пусто — фолбэк на имя.
	fn emote_id(emote: &ApiEmote) -> String {
		match &emote.internal_id {
			serde_json::Value::String(s) => s.clone(),
			serde_json::Value::Number(n) => n.to_string(),
			_ => emote.name.clone(),
		}
	}

	/// Маппинг записи API в доменный `Emote` (масштабы 1x/2x/3x-gif);
	/// битая запись — `None` с WARN.
	pub(crate) fn map_emote(emote: &ApiEmote) -> Option<Emote> {
		let mut urls = Vec::new();
		if !emote.img.is_empty() {
			urls.push((1u8, emote.img.clone()));
		}
		if !emote.img_big.is_empty() {
			urls.push((2u8, emote.img_big.clone()));
		}
		if let Some(gif) = emote.img_gif.as_deref()
			&& !gif.is_empty()
		{
			urls.push((3u8, gif.to_owned()));
		}
		// Код в сообщениях GG обёрнут двоеточиями (`:имя:` — живая проба
		// 2026-12-25: 11/11 смайлов в историях топ-каналов). Код словаря
		// хранит двоеточия — токенизация съедает их с картинкой, хвостов
		// не остаётся; обычные слова без двоеточий не матчятся.
		let code = format!(":{}:", emote.name);
		match Emote::new(Provider::GoodGame, Self::emote_id(emote), code, urls) {
			Ok(emote) => Some(emote),
			Err(err) => {
				tracing::warn!(code = %emote.name, %err, "[emotes.goodgame] смайл пропущен");
				None
			}
		}
	}

	/// Маппинг списка (отбраковка битых записей).
	pub(crate) fn map_emotes(list: &[ApiEmote]) -> Vec<Emote> {
		list.iter().filter_map(Self::map_emote).collect()
	}
}

/// Клиент GoodGame: один `reqwest::Client` + ленивый кеш `global.json`.
pub struct GoodGameProvider {
	http: reqwest::Client,
	/// `global.json`, скачанный один раз (глобальный + канальные наборы).
	global: tokio::sync::OnceCell<Arc<ApiGlobal>>,
}

impl GoodGameProvider {
	/// Клиент с UA приложения и таймаутом (паттерн BTTV).
	#[allow(dead_code)]
	pub fn new() -> Result<Self, EmoteError> {
		let http = reqwest::Client::builder()
			.user_agent(concat!("povly-stream/", env!("CARGO_PKG_VERSION")))
			.timeout(Duration::from_secs(15))
			.build()
			.map_err(|err| {
				tracing::error!(%err, "[emotes.goodgame] не удалось собрать reqwest::Client");
				EmoteError::Provider(format!("GoodGame client: {err}"))
			})?;
		Ok(Self {
			http,
			global: tokio::sync::OnceCell::new(),
		})
	}

	/// Подменить HTTP-клиент (переиспользование, прод).
	pub fn with_client(http: reqwest::Client) -> Self {
		Self {
			http,
			global: tokio::sync::OnceCell::new(),
		}
	}

	/// `global.json` — лениво, один раз на жизнь провайдера.
	async fn fetch_global(&self) -> Result<Arc<ApiGlobal>, EmoteError> {
		self.global
			.get_or_try_init(|| async {
				tracing::debug!("[emotes.goodgame] запрос global.json");
				let response = self.http.get(API_URL).send().await?;
				response.error_for_status_ref()?;
				let parsed: ApiGlobal = response.json().await?;
				tracing::debug!(
					smiles = parsed.smiles.len(),
					channel_sets = parsed.channel_smiles.len(),
					"[emotes.goodgame] global.json разобран"
				);
				Ok(Arc::new(parsed))
			})
			.await
			.map(Arc::clone)
	}
}

#[async_trait]
impl EmoteProvider for GoodGameProvider {
	fn provider(&self) -> Provider {
		Provider::GoodGame
	}

	async fn global_set(&self) -> Result<EmoteSet, EmoteError> {
		let global = self.fetch_global().await?;
		let mapped = ApiGlobal::map_emotes(&global.smiles);
		if mapped.is_empty() {
			tracing::warn!("[emotes.goodgame] глобальный набор пуст");
		}
		tracing::debug!(
			count = mapped.len(),
			"[emotes.goodgame] глобальный набор собран"
		);
		Ok(EmoteSet::new(EmoteScope::Global, mapped))
	}

	/// Канальный набор по числовому channel_id GG. Ключ чужой платформы
	/// (Twitch id из общего цикла загрузки) — честный пустой набор из
	/// уже скачанного JSON, без повторной сети.
	async fn channel_set(&self, channel_id: &str) -> Result<EmoteSet, EmoteError> {
		let global = self.fetch_global().await?;
		let scope = EmoteScope::Channel(channel_id.to_owned());
		match global.channel_smiles.get(channel_id) {
			Some(list) => {
				let mapped = ApiGlobal::map_emotes(list);
				tracing::debug!(
					channel_id,
					count = mapped.len(),
					"[emotes.goodgame] канальный набор собран"
				);
				Ok(EmoteSet::new(scope, mapped))
			}
			None => {
				tracing::debug!(
					channel_id,
					"[emotes.goodgame] канальных смайлов нет — пустой набор"
				);
				Ok(EmoteSet::new(scope, Vec::new()))
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::{ApiEmote, ApiGlobal};
	use crate::emotes::models::{EmoteScope, Provider};
	use crate::emotes::tokenize::EmoteDictionary;

	/// Урезанный живой ответ (проба 2026-12-25; внутренний id — число).
	const SAMPLE: &str = r#"{
		"Smiles": [
			{"id":"874","bind":"26","name":"sing","donat":0,"premium":0,"internal_id":104,
			 "img":"https://goodgame.ru/images/smiles/sing.png?0",
			 "img_big":"https://goodgame.ru/images/smiles/sing-big.png?0",
			 "img_gif":"https://goodgame.ru/images/anismiles/sing-gif.gif?0",
			 "animated":"1","tag":"","channel":"","channel_id":0}
		],
		"Channel_Smiles": {
			"1577": [{"id":"95","name":"shimoro2","internal_id":"2",
				"img":"https://goodgame.ru/images/smiles/shimoro2.png",
				"img_big":"https://goodgame.ru/images/smiles/shimoro2-big.png"}]
		}
	}"#;

	#[test]
	fn parses_sample_and_maps_scales() {
		let global: ApiGlobal = serde_json::from_str(SAMPLE).expect("global.json разобран");
		assert_eq!(global.smiles.len(), 1);
		assert_eq!(global.channel_smiles.len(), 1);

		let mapped = ApiGlobal::map_emote(&global.smiles[0]).expect("смайл собран");
		assert_eq!(mapped.provider(), Provider::GoodGame);
		assert_eq!(mapped.code(), ":sing:", "код GG — с двоеточиями");
		assert_eq!(mapped.id(), "104", "числовой internal_id → строка");
		assert!(mapped.url(1).is_some(), "1x img");
		assert!(mapped.url(2).is_some(), "2x img_big");
		assert!(mapped.url(3).is_some(), "3x img_gif");
	}

	#[test]
	fn broken_entries_are_skipped() {
		let broken = ApiEmote {
			name: String::new(),
			img: String::new(),
			img_big: String::new(),
			img_gif: None,
			internal_id: serde_json::Value::Null,
		};
		assert!(
			ApiGlobal::map_emote(&broken).is_none(),
			"пустой код отбракован"
		);
	}

	#[test]
	fn gg_codes_segment_messages_and_keep_provider_priority() {
		let global: ApiGlobal = serde_json::from_str(SAMPLE).expect("global.json разобран");
		let gg_set = crate::emotes::models::EmoteSet::new(
			EmoteScope::Global,
			ApiGlobal::map_emotes(&global.smiles),
		);
		// Словарь только из GG: код с двоеточиями сегментируется целиком
		// (двоеточия уходят в Emote, хвостов не остаётся).
		let dict = EmoteDictionary::from_sets(&[gg_set.clone()]);
		let segments = dict.segment("ну по факту :sing: работает");
		assert!(
			segments.iter().any(
				|s| matches!(s, crate::emotes::tokenize::MessageSegment::Emote(e) if e.code() == ":sing:")
			),
			"GG-код с двоеточиями должен стать Emote-сегментом"
		);
		// Голое имя без двоеточий — обычное слово, не смайл GG.
		let plain = dict.segment("ну по факту sing работает");
		assert!(
			plain
				.iter()
				.all(|s| matches!(s, crate::emotes::tokenize::MessageSegment::Text(_))),
			"sing без двоеточий не смайл GG"
		);
		// Двоеточия исключают коллизии с BTTV/7TV/FFZ: их коды без
		// двоеточий, формы независимы.
		let bttv = crate::emotes::models::Emote::new(
			Provider::Bttv,
			"b1",
			"sing",
			[(1u8, "https://cdn.betterttv.net/emote/b1/1x".to_owned())],
		)
		.expect("bttv смайл собран");
		let dict2 = EmoteDictionary::from_sets(&[
			crate::emotes::models::EmoteSet::new(EmoteScope::Global, vec![bttv]),
			gg_set,
		]);
		let segments2 = dict2.segment(":sing: sing");
		let got_gg = segments2.iter().any(|s| {
			matches!(s, crate::emotes::tokenize::MessageSegment::Emote(e) if e.provider() == Provider::GoodGame)
		});
		let got_bttv = segments2.iter().any(|s| {
			matches!(s, crate::emotes::tokenize::MessageSegment::Emote(e) if e.provider() == Provider::Bttv)
		});
		assert!(
			got_gg && got_bttv,
			":sing: → GG, sing → BTTV — обе формы живут"
		);
	}
}
