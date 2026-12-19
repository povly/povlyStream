//! Мост HTTP gpui → reqwest: gpui-fast требует зарегистрированный
//! `HttpClient` для загрузки удалённых ассетов (`img(url)`); без него
//! картинка падает с «No HttpClient available» (наблюдение 2026-12-12).
//!
//! Реализация исполняет запросы в tokio-рантайме приложения (gpui-шный
//! исполнитель — не tokio: JoinHandle можно ожидать и вне его контекста)
//! и буферизует тела (картинки смайлов — маленькие; стриминг не нужен).

use std::sync::Arc;

use anyhow::Context as _;
use bytes::Bytes;
use futures::future::BoxFuture;
use http_client::{AsyncBody, HttpClient, Inner};

/// Адаптер `HttpClient` поверх `reqwest::Client`.
pub struct ReqwestHttpClient {
	http: reqwest::Client,
	tokio: tokio::runtime::Handle,
}

impl ReqwestHttpClient {
	/// Клиент + рантайм, в котором будут выполняться запросы.
	pub fn new(http: reqwest::Client, tokio: tokio::runtime::Handle) -> Arc<Self> {
		Arc::new(Self { http, tokio })
	}

	/// Полное чтение тела запроса (запросы gpui — маленькие).
	async fn request_body(body: AsyncBody) -> anyhow::Result<Bytes> {
		match body.0 {
			Inner::Empty => Ok(Bytes::new()),
			Inner::Bytes(cursor) => Ok(cursor.into_inner()),
			Inner::AsyncReader(mut reader) => {
				let mut buffer = Vec::new();
				futures::AsyncReadExt::read_to_end(&mut reader, &mut buffer)
					.await
					.context("чтение тела запроса")?;
				Ok(buffer.into())
			}
		}
	}
}

impl HttpClient for ReqwestHttpClient {
	fn user_agent(&self) -> Option<&http::header::HeaderValue> {
		None
	}

	fn proxy(&self) -> Option<&http_client::Url> {
		None
	}

	fn send(
		&self,
		request: http::Request<AsyncBody>,
	) -> BoxFuture<'static, anyhow::Result<http::Response<AsyncBody>>> {
		let http = self.http.clone();
		let tokio = self.tokio.clone();
		Box::pin(async move {
			let (parts, body) = request.into_parts();
			let body_bytes = Self::request_body(body).await?;
			let url = parts.uri.to_string();

			let mut outgoing = http.request(parts.method, &url).headers(parts.headers);
			if !body_bytes.is_empty() {
				outgoing = outgoing.body(body_bytes);
			}

			// Сеть — в tokio-рантайме: ожидание JoinHandle вне tokio
			// безопасно (это обычный future над состоянием задачи).
			let response = tokio
				.spawn(async move { outgoing.send().await })
				.await
				.context("задача HTTP прервана")?
				.context("ошибка HTTP-запроса")?;

			let status = response.status();
			// Предохранитель памяти (Task 15.6): не тянуть гигантские тела.
			const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
			if let Some(len) = response
				.content_length()
				.filter(|&len| len as usize > MAX_RESPONSE_BYTES)
			{
				return Err(anyhow::anyhow!(
					"тело ответа {len} байт превышает лимит {MAX_RESPONSE_BYTES}"
				));
			}
			let headers = response.headers().clone();
			// Task 7: chunked-ответы без Content-Length не буферизуем
			// целиком — читаем чанками и обрываем при превышении лимита.
			let bytes = tokio
				.spawn(async move {
					let mut buffer = Vec::with_capacity(64 * 1024);
					let mut response = response;
					while let Some(chunk) = response.chunk().await.context("чтение чанка")?
					{
						if buffer.len() + chunk.len() > MAX_RESPONSE_BYTES {
							anyhow::bail!(
								"тело ответа превысило лимит {MAX_RESPONSE_BYTES} (обрыв по ходу загрузки)"
							);
						}
						buffer.extend_from_slice(&chunk);
					}
					Ok::<Bytes, anyhow::Error>(buffer.into())
				})
				.await
				.context("задача чтения тела прервана")?
				.context("чтение тела ответа")?;

			let mut builder = http::Response::builder().status(status);
			for (name, value) in &headers {
				builder = builder.header(name, value);
			}
			builder
				.body(AsyncBody::from(bytes))
				.context("сборка HTTP-ответа")
		})
	}
}
