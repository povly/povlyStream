//! Общие WS-хелперы транспортов (Ф4.8): watchdog неактивности для
//! vk и goodgame. EventSub держит свой вариант — у него другой тип
//! ошибок сессии.

use std::time::Duration;

use futures::StreamExt;

/// Исход чтения кадра с watchdog неактивности (Task 3).
pub(crate) enum FrameOrTimeout {
	Frame(Result<tokio_tungstenite::tungstenite::Message, tokio_tungstenite::tungstenite::Error>),
	/// Поток закрыт сервером.
	Closed,
	/// Тишина дольше порога — соединение мёртвое.
	Timeout,
}

/// Чтение следующего кадра WS с watchdog неактивности (Task 3):
/// тишина дольше timeout — не блокируемся навсегда; истёкший порог —
/// `Timeout` с WARN (тег лога передаёт вызывающий модуль).
pub(crate) async fn next_frame_with_watchdog<S>(
	stream: &mut S,
	timeout: Duration,
	tag: &str,
) -> FrameOrTimeout
where
	S: futures::Stream<
			Item = Result<
				tokio_tungstenite::tungstenite::Message,
				tokio_tungstenite::tungstenite::Error,
			>,
		> + Unpin,
{
	match tokio::time::timeout(timeout, stream.next()).await {
		Ok(Some(frame)) => FrameOrTimeout::Frame(frame),
		Ok(None) => FrameOrTimeout::Closed,
		Err(_elapsed) => {
			tracing::warn!(
				"[{tag}] нет кадров {timeout:?} — watchdog неактивности, обрываем связь"
			);
			FrameOrTimeout::Timeout
		}
	}
}
