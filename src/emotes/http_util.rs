//! Общие HTTP-хелперы провайдеров смайлов (централизация Ф4.1):
//! GET → JSON и GET → `Option<JSON>` (404 — штатное отсутствие канала).
//! Логи тегом провайдера, ошибки — `EmoteError::Provider` с меткой.

use serde::de::DeserializeOwned;

use crate::emotes::models::EmoteError;

/// GET → проверка статуса → JSON. HTTP и десериализация логируются
/// ERROR и возвращаются как `EmoteError::Provider`.
pub(crate) async fn get_json<T: DeserializeOwned>(
	http: &reqwest::Client,
	tag: &str,
	label: &str,
	url: &str,
) -> Result<T, EmoteError> {
	let response = http
		.get(url)
		.send()
		.await
		.map_err(|err| {
			tracing::error!(url, %err, "[{tag}] HTTP-ошибка запроса");
			EmoteError::Provider(format!("{label} {url}: {err}"))
		})?
		.error_for_status()
		.map_err(|err| {
			tracing::error!(url, %err, "[{tag}] HTTP-статус не 2xx");
			EmoteError::Provider(format!("{label} {url}: {err}"))
		})?;

	response.json::<T>().await.map_err(|err| {
		tracing::error!(url, %err, "[{tag}] не удалось разобрать JSON");
		EmoteError::Provider(format!("{label} {url}: {err}"))
	})
}

/// GET → JSON; HTTP 404 — «канала нет у провайдера»: `Ok(None)` без
/// ERROR. Пустой набор кешируется как любой другой — иначе 404 спамил
/// ERROR и дёргал сеть на каждое сообщение канала (репорт 2026-12-24).
pub(crate) async fn get_json_optional<T: DeserializeOwned>(
	http: &reqwest::Client,
	tag: &str,
	label: &str,
	url: &str,
) -> Result<Option<T>, EmoteError> {
	let response = http.get(url).send().await.map_err(|err| {
		tracing::error!(url, %err, "[{tag}] HTTP-ошибка запроса");
		EmoteError::Provider(format!("{label} {url}: {err}"))
	})?;
	if response.status() == reqwest::StatusCode::NOT_FOUND {
		tracing::info!(url, "[{tag}] 404 — канала нет, пустой набор");
		return Ok(None);
	}
	let response = response.error_for_status().map_err(|err| {
		tracing::error!(url, %err, "[{tag}] HTTP-статус не 2xx");
		EmoteError::Provider(format!("{label} {url}: {err}"))
	})?;

	let json = response.json::<T>().await.map_err(|err| {
		tracing::error!(url, %err, "[{tag}] не удалось разобрать JSON");
		EmoteError::Provider(format!("{label} {url}: {err}"))
	})?;
	Ok(Some(json))
}
