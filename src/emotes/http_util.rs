//! Общие HTTP-хелперы провайдеров смайлов (централизация Ф4.1):
//! GET → JSON и GET → `Option<JSON>` (404 — штатное отсутствие канала).
//! Логи тегом провайдера, ошибки — `EmoteError::Provider` с меткой.
//! Ф3.9: транзиентные сбои (обрывы, декод, 5xx) ретраются — образец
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

/// GET → JSON с ретраями транзиентных сбоев. `not_found_is_ok`:
/// HTTP 404 → `Ok(None)` без ERROR (штатное «у канала нет смайлов»,
/// репорт 2026-12-24); иначе 404 — обычная клиентская ошибка.
async fn fetch_and_parse<T: DeserializeOwned>(
	http: &reqwest::Client,
	tag: &str,
	label: &str,
	url: &str,
	not_found_is_ok: bool,
) -> Result<Option<T>, EmoteError> {
	let mut attempt = 0;
	loop {
		attempt += 1;
		let response = match http.get(url).send().await {
			Ok(response) => response,
			Err(err) => {
				if is_transient(&err) && attempt < ATTEMPTS {
					tracing::debug!(url, attempt, %err, "[{tag}] сетевой сбой — ретрай");
					tokio::time::sleep(RETRY_DELAY * attempt).await;
					continue;
				}
				return Err(EmoteError::Provider(format!("{label} {url}: {err}")));
			}
		};
		if not_found_is_ok && response.status() == reqwest::StatusCode::NOT_FOUND {
			tracing::info!(url, "[{tag}] 404 — канала нет, пустой набор");
			return Ok(None);
		}
		let response = match response.error_for_status() {
			Ok(response) => response,
			Err(err) => {
				if is_transient(&err) && attempt < ATTEMPTS {
					tracing::debug!(url, attempt, %err, "[{tag}] сбой загрузки — ретрай");
					tokio::time::sleep(RETRY_DELAY * attempt).await;
					continue;
				}
				return Err(EmoteError::Provider(format!("{label} {url}: {err}")));
			}
		};
		return match response.json::<T>().await {
			Ok(json) => Ok(Some(json)),
			// Декод тела — транзиентный сбой (CDN отдал мусор): ретрай.
			Err(err) if is_transient(&err) && attempt < ATTEMPTS => {
				tracing::debug!(url, attempt, %err, "[{tag}] сбой декода — ретрай");
				tokio::time::sleep(RETRY_DELAY * attempt).await;
				continue;
			}
			Err(err) => {
				tracing::error!(url, %err, "[{tag}] не удалось разобрать JSON");
				Err(EmoteError::Provider(format!("{label} {url}: {err}")))
			}
		};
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
	match fetch_and_parse::<T>(http, tag, label, url, false).await? {
		Some(json) => Ok(json),
		// 404 при not_found_is_ok=false недостижим — ветка для полноты.
		None => Err(EmoteError::Provider(format!("{label} {url}: пустой ответ"))),
	}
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
	fetch_and_parse::<T>(http, tag, label, url, true).await
}
