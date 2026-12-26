//! Общие WS-хелперы транспортов: конфиг tungstenite со сниженными
//! буферами/капами (Task 2 «снижение памяти») + watchdog неактивности
//! для vk и goodgame (Ф4.8). EventSub держит свой вариант watchdog —
//! у него другой тип ошибок сессии.

use std::sync::Once;
use std::time::Duration;

use futures::StreamExt;

// ─── Конфиг WS-соединений (Task 2 «снижение памяти») ───
//
// Источник значений — план memory-optimization (ресёрч docs.rs
// tungstenite): дефолты tungstenite 0.30 избыточны для чат-ворклоада —
// 128 КиБ читающий буфер на каждое соединение (eager-аллокация),
// сообщения до 64 МиБ, кадры до 16 МиБ, write-буфер без капа.

/// Читающий буфер: 8 КиБ вместо 128 КиБ (дефолт). Аллоцируется eagerly
/// на каждое соединение; чат-кадры Centrifugo/GoodGame — единицы КиБ,
/// соединений у приложения 5-10, экономия ~120 КиБ × N.
pub const WS_READ_BUFFER_SIZE: usize = 8 * 1024;

/// Максимум входящего сообщения: 2 МиБ вместо 64 МиБ (дефолт). Крупнейший
/// легитимный кадр — подписка Centrifugo с метаданными смайлов, по
/// ресёрчу плана укладывается в 2 МиБ; остальное — защита от мусора.
pub const WS_MAX_MESSAGE_SIZE: usize = 2 * 1024 * 1024;

/// Максимум входящего кадра: 1 МиБ (сообщения платформ идут одним кадром).
pub const WS_MAX_FRAME_SIZE: usize = 1024 * 1024;

/// Кап write-буфера: 1 МиБ (дефолт — безлимит). Исходящие у клиентов —
/// только пинги и подписки (<1 КиБ); кап даёт backpressure при заторе
/// записи. Держим >= write_buffer_size + 1 сообщение (требование
/// документации tungstenite).
pub const WS_MAX_WRITE_BUFFER_SIZE: usize = 1024 * 1024;

/// Целевой размер write-буфера — дефолтные 128 КиБ (явно, для читаемости).
pub const WS_WRITE_BUFFER_SIZE: usize = 128 * 1024;

/// Единый конфиг tungstenite для всех WS-соединений приложения
/// (vk, goodgame, kick, twitch-eventsub; оверлей капируется билдером
/// axum — write-буфер там не настраивается). INFO — один раз на процесс
/// (первое применение), DEBUG — на каждое новое соединение.
pub fn ws_config() -> tokio_tungstenite::tungstenite::protocol::WebSocketConfig {
	static LOGGED: Once = Once::new();
	LOGGED.call_once(|| {
		tracing::info!(
			read_buffer_kb = WS_READ_BUFFER_SIZE / 1024,
			max_message_mib = WS_MAX_MESSAGE_SIZE / (1024 * 1024),
			max_frame_mib = WS_MAX_FRAME_SIZE / (1024 * 1024),
			max_write_buffer_mib = WS_MAX_WRITE_BUFFER_SIZE / (1024 * 1024),
			write_buffer_kb = WS_WRITE_BUFFER_SIZE / 1024,
			"[infrastructure.ws] конфиг tungstenite применён ко всем WS-соединениям"
		);
	});
	tracing::debug!(
		read = WS_READ_BUFFER_SIZE,
		max_message = WS_MAX_MESSAGE_SIZE,
		max_frame = WS_MAX_FRAME_SIZE,
		max_write_buffer = WS_MAX_WRITE_BUFFER_SIZE,
		write_buffer = WS_WRITE_BUFFER_SIZE,
		"[infrastructure.ws] конфиг на новое WS-соединение"
	);
	// Структ non_exhaustive — литералом снаружи крейта нельзя (E0639),
	// собираем от дефолта и переопределяем поля.
	let mut cfg = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default();
	cfg.read_buffer_size = WS_READ_BUFFER_SIZE;
	cfg.write_buffer_size = WS_WRITE_BUFFER_SIZE;
	cfg.max_write_buffer_size = WS_MAX_WRITE_BUFFER_SIZE;
	cfg.max_message_size = Some(WS_MAX_MESSAGE_SIZE);
	cfg.max_frame_size = Some(WS_MAX_FRAME_SIZE);
	cfg
}

/// Исход чтения кадра с watchdog неактивности (Ф4.8).
pub(crate) enum FrameOrTimeout {
	Frame(Result<tokio_tungstenite::tungstenite::Message, tokio_tungstenite::tungstenite::Error>),
	/// Поток закрыт сервером.
	Closed,
	/// Тишина дольше порога — соединение мёртвое.
	Timeout,
}

/// Чтение следующего кадра WS с watchdog неактивности (Ф4.8):
/// тишина дольше timeout — не блокируемся навсегда; истёкший порог —
/// `Timeout` с WARN (тег лога передаёт вызывающий модуль). Превышение
/// капов конфига (`Error::Capacity`) логируется WARN с тегом вызывающего.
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
		Ok(Some(frame)) => {
			// Капы [`ws_config`] дают `Error::Capacity` — WARN вместо
			// тихого прохода в транспорт (LOGGING Task 2).
			if let Err(err) = &frame {
				if matches!(err, tokio_tungstenite::tungstenite::Error::Capacity(_)) {
					tracing::warn!("[{tag}] кадр отклонён капом WS-конфига: {err}");
				}
			}
			FrameOrTimeout::Frame(frame)
		}
		Ok(None) => FrameOrTimeout::Closed,
		Err(_elapsed) => {
			tracing::warn!(
				"[{tag}] нет кадров {timeout:?} — watchdog неактивности, обрываем связь"
			);
			FrameOrTimeout::Timeout
		}
	}
}

#[cfg(test)]
mod config_tests {
	use super::*;

	/// Капы из плана memory-optimization (Task 2): 8 КиБ / 2 МиБ / 1 МиБ
	/// / 1 МиБ / 128 КиБ. Смена значений в [`ws_config`] ломает тест
	/// намеренно — план и код не должны расходиться.
	#[test]
	fn ws_config_caps_match_plan() {
		let cfg = ws_config();
		assert_eq!(cfg.read_buffer_size, WS_READ_BUFFER_SIZE);
		assert_eq!(cfg.read_buffer_size, 8 * 1024);
		assert_eq!(cfg.max_message_size, Some(2 * 1024 * 1024));
		assert_eq!(cfg.max_frame_size, Some(1024 * 1024));
		assert_eq!(cfg.max_write_buffer_size, 1024 * 1024);
		assert_eq!(cfg.write_buffer_size, 128 * 1024);
	}
}
