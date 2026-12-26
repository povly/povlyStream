//! Общие HTTP-хелперы провайдеров смайлов (централизация Ф4.1):
//! GET → JSON и GET → `Option<JSON>` (404 — штатное отсутствие канала).
//! Логи тегом провайдера, ошибки — `EmoteError::Provider` с меткой.
//! Ф3.9: транзиентные сбои (обрывы, декод, 5xx) ретраятся — образец
//! `ImageCache::download` (репорт 2026-12-24: VK CDN рвёт keep-alive).

use std::time::Duration;

use serde::de::DeserializeOwned;

use crate::emotes::models::EmoteError;

/// Число попыток загрузки набора (образец `ImageCache::download`).
const ATTEMPTS: u32 = 3;
/// Стартовая задержка ретрая (растёт с номером попытки).
const RETRY_DELAY: Duration = Duration::from_millis(400);

/// Транзиентный ли сбой: обрыв соединения/тела, декод, 5xx — ретраятся;
/// 4xx и прочее — нет.
fn is_transient(err: &reqwest::Error) -> bool {
	err.is_body()
		|| err.is_decode()
		|| err.is_request()
		|| err.status().is_some_and(|status| status.is_server_error())
}

/// GET с ретраями транзиентных сбоев → Response (без 404-логики).
async fn fetch_response(
	http: &reqwest::Client,
	tag: &str,
	label: &str,
	url: &str,
) -> Result<reqwest::Response, EmoteError> {
	let mut attempt = 0;
	loop {
		attempt += 1;
		match http.get(url).send().await {
			Ok(response) => match response.error_for_status() {
				Ok(response) => return Ok(response),
				Err(err) => {
					if is_transient(&err) && attempt < ATTEMPTS {
						tracing::debug!(url, attempt, %err, "[{tag}] сбой загрузки — ретрай");
						tokio::time::sleep(RETRY_DELAY * attempt).await;
						continue;
					}
					return Err(EmoteError::Provider(format!("{label} {url}: {err}")));
				}
			},
			Err(err) => {
				if is_transient(&err) && attempt < ATTEMPTS {
					tracing::debug!(url, attempt, %err, "[{tag}] сетевой сбой — ретрай");
					tokio::time::sleep(RETRY_DELAY * attempt).await;
					continue;
				}
				return Err(EmoteError::Provider(format!("{label} {url}: {err}")));
			}
		}
	}
}

/// GET → проверка статуса → JSON. HTTP и десериализация логируются
/// ERROR и возвращаются как `EmoteError::Provider`.
pub(crate) async fn get_json<T: DeserializeOwned>(
	http: &reqwest::Client,
	tag: &str,
	label: &str,
	url: &str,
) -> Result<T, EmoteError> {
	let response = fetch_response(http, tag, label, url).await?;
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
	let response = fetch_response(http, tag, label, url).await?;
	if response.status() == reqwest::StatusCode::NOT_FOUND {
		tracing::info!(url, "[{tag}] 404 — канала нет, пустой набор");
		return Ok(None);
	}
	let json = response.json::<T>().await.map_err(|err| {
		tracing::error!(url, %err, "[{tag}] не удалось разобрать JSON");
		EmoteError::Provider(format!("{label} {url}: {err}"))
	})?;
	Ok(Some(json))
}
