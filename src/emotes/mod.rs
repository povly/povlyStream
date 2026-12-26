//! Модуль кастомных смайлов: доменные модели, порт провайдера,
//! двухуровневый кеш (память + диск) и токенизация сообщений.
//!
//! Провайдеры (BTTV/7TV/FFZ/GoodGame) реализуют трейт [`EmoteProvider`];
//! UI-рендер работает только с моделями, [`EmoteCache`] и словарём
//! [`EmoteDictionary`] — без HTTP-деталей конкретных API.

pub mod bttv;
pub mod cache;
pub mod ffz;
pub mod goodgame;
pub(crate) mod http_util;
pub mod images;
pub mod models;
pub mod provider;
pub mod seventv;
pub mod tokenize;

use std::sync::Arc;

use crate::emotes::cache::EmoteCache;
use crate::emotes::models::EmoteScope;
use crate::emotes::provider::EmoteProvider;
use crate::emotes::tokenize::EmoteDictionary;

/// Стартовая загрузка глобальных наборов всех провайдеров и сборка
/// словаря токенизатора. Сначала — кеш (диск/память), при промахе —
/// сеть; ошибки провайдера логируются ERROR и не роняют остальные.
/// Выполняется в фоновом tokio-потоке (см. `app::run` / `BaseRender`).
pub async fn bootstrap_dictionary(
	cache: Arc<EmoteCache>,
	providers: Vec<Arc<dyn EmoteProvider>>,
) -> EmoteDictionary {
	let mut sets = Vec::new();

	for provider in providers {
		let id = provider.provider();
		let scope = EmoteScope::Global;

		if let Some(cached) = cache.get(id, &scope) {
			sets.push(cached);
			continue;
		}

		match provider.global_set().await {
			Ok(set) => {
				cache.put(id, &set);
				sets.push(set);
			}
			Err(err) => {
				tracing::error!(
					provider = id.slug(),
					%err,
					"[emotes.bootstrap] ошибка провайдера — глобальный набор пропущен"
				);
			}
		}
	}

	EmoteDictionary::from_sets(&sets)
}

/// Загрузка канальных наборов всех провайдеров по Twitch user id
/// (Task 15.7): кеш → сеть. Возвращает словарь только из канальных
/// наборов — объединение с текущим словарём делает вызывающий код
/// (`extend_from_sets`: канальные коды перезаписывают глобальные).
pub async fn load_channel_sets(
	cache: Arc<EmoteCache>,
	providers: Vec<Arc<dyn EmoteProvider>>,
	twitch_user_id: &str,
) -> Vec<crate::emotes::models::EmoteSet> {
	let mut sets = Vec::new();
	let scope = EmoteScope::Channel(twitch_user_id.to_owned());

	for provider in providers {
		let id = provider.provider();
		if let Some(cached) = cache.get(id, &scope) {
			sets.push(cached);
			continue;
		}

		match provider.channel_set(twitch_user_id).await {
			Ok(set) => {
				cache.put(id, &set);
				sets.push(set);
			}
			Err(err) => {
				tracing::error!(
					provider = id.slug(),
					user_id = twitch_user_id,
					%err,
					"[emotes.bootstrap] ошибка канального набора — пропущен"
				);
			}
		}
	}

	sets
}
