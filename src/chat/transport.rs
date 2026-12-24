//! Порт `ChatTransport` — точка инверсии зависимостей (ARCHITECTURE.md).
//!
//! Порт объявляет домен: один транспорт = одно подключение к каналу
//! одной платформы. Адаптеры (`twitch/`, `youtube/`, `kick/`, `vk/`)
//! реализуют трейт; конкретный тип выбирается только в Composition Root.
//!
//! Контракт: `next_event` отдаёт только содержательные события
//! (`Message`/`System`/`PlatformStatus`); события жизненного цикла
//! (`Connected`/`Disconnected`) синтезирует хаб по результатам
//! `connect`/`disconnect` и завершению потока — так трейт остаётся
//! минимальным. Исключение — [`crate::chat::models::ChatEvent::Ended`]:
//! содержательное терминальное событие (стрим завершён самой платформой),
//! транспорт отдаёт его перед `None`; хаб завершает связь без
//! переподключения. `PlatformStatus` (Task 14) — статус стрима платформы,
//! не путать с состоянием подключения.
//!
//! MVP — только чтение: `send` возвращает [`TransportError::Unsupported`]
//! до будущей фазы авторизации платформ (см. Requirements Reconciliation).

use std::collections::VecDeque;

use async_trait::async_trait;

use crate::chat::models::ChatEvent;

/// Ошибки транспорта.
#[derive(Debug, thiserror::Error)]
pub enum TransportError {
	/// MVP — только чтение: отправка появится после фазы авторизации.
	#[error("sending is not supported until the platform authorization phase")]
	Unsupported,
	#[error("transport is not connected")]
	NotConnected,
	#[error("transport is already connected to channel {0}")]
	AlreadyConnected(String),
	#[error("connection error: {0}")]
	Connection(String),
}

/// Порт транспорта чата. Любая реализация взаимозаменяема (в т.ч.
/// [`MockTransport`] в тестах и UI без сети) — LSP по трейту.
#[async_trait]
pub trait ChatTransport: Send + Sync {
	/// Подключиться к каналу платформы (чтение чата).
	async fn connect(&mut self, channel: &str) -> Result<(), TransportError>;

	/// Отключиться от канала.
	async fn disconnect(&mut self) -> Result<(), TransportError>;

	/// Отправить сообщение в канал. До фазы авторизации —
	/// `Err(TransportError::Unsupported)` у всех адаптеров.
	async fn send(&mut self, text: &str) -> Result<(), TransportError>;

	/// Следующее событие потока; `None` — поток завершён (конец стрима,
	/// обрыв без восстановления). Реализации блокируются до появления
	/// события — вызывать из tokio-задачи, не из render().
	async fn next_event(&mut self) -> Option<ChatEvent>;
}

/// Мок-транспорт с загружаемым скриптом событий — для тестов и UI без
/// сети (в проде не конструируется — Composition Root ставит реальные
/// адаптеры; используется тестами модуля).
#[allow(dead_code)]
#[derive(Debug)]
pub struct MockTransport {
	connected: bool,
	channel: Option<String>,
	script: VecDeque<ChatEvent>,
}

#[allow(dead_code)]
impl MockTransport {
	/// Новый мок со скриптом событий (отдаются `next_event` по порядку).
	pub fn new(script: Vec<ChatEvent>) -> Self {
		tracing::debug!(count = script.len(), "[chat.transport.mock] мок создан");
		Self {
			connected: false,
			channel: None,
			script: VecDeque::from(script),
		}
	}

	pub fn is_connected(&self) -> bool {
		self.connected
	}

	pub fn channel(&self) -> Option<&str> {
		self.channel.as_deref()
	}
}

#[async_trait]
impl ChatTransport for MockTransport {
	async fn connect(&mut self, channel: &str) -> Result<(), TransportError> {
		tracing::debug!(channel, "[chat.transport.mock] connect");

		if self.connected {
			return Err(TransportError::AlreadyConnected(channel.to_owned()));
		}

		self.connected = true;
		self.channel = Some(channel.to_owned());
		Ok(())
	}

	async fn disconnect(&mut self) -> Result<(), TransportError> {
		tracing::debug!("[chat.transport.mock] disconnect");

		if !self.connected {
			return Err(TransportError::NotConnected);
		}

		self.connected = false;
		self.channel = None;
		Ok(())
	}

	async fn send(&mut self, text: &str) -> Result<(), TransportError> {
		tracing::debug!(len = text.len(), "[chat.transport.mock] send вызван");
		tracing::error!("[chat.transport.mock] отправка не поддерживается до фазы авторизации");
		Err(TransportError::Unsupported)
	}

	async fn next_event(&mut self) -> Option<ChatEvent> {
		match self.script.pop_front() {
			Some(event) => {
				tracing::debug!("[chat.transport.mock] событие из скрипта");
				Some(event)
			}
			None => {
				tracing::debug!("[chat.transport.mock] скрипт исчерпан — поток завершён");
				None
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::chat::models::{ChatMessage, Platform};

	fn system_event(text: &str) -> ChatEvent {
		ChatEvent::System {
			platform: Platform::Twitch,
			channel: "povly".to_owned(),
			text: text.to_owned(),
			accent: false,
		}
	}

	fn message_event(text: &str) -> ChatEvent {
		let author = crate::chat::models::Author {
			id: "1".to_owned(),
			login: "viewer".to_owned(),
			display: String::new(),
			badges: Vec::new(),
			color: None,
		};
		ChatEvent::Message(ChatMessage::new(Platform::Twitch, "povly", author, text).unwrap())
	}

	#[tokio::test]
	async fn script_events_are_yielded_in_order() {
		let mut transport = MockTransport::new(vec![
			message_event("первое"),
			system_event("второе"),
			message_event("третье"),
		]);

		assert!(!transport.is_connected());

		// Контракт мока: скрипт отдаётся по порядку, независимо от
		// подключения; исчерпание = None (поток завершён).
		assert!(matches!(
			transport.next_event().await,
			Some(ChatEvent::Message(_))
		));
		assert!(matches!(
			transport.next_event().await,
			Some(ChatEvent::System { .. })
		));
		assert!(matches!(
			transport.next_event().await,
			Some(ChatEvent::Message(_))
		));
		assert!(transport.next_event().await.is_none());
	}

	#[tokio::test]
	async fn connect_disconnect_lifecycle() {
		let mut transport = MockTransport::new(Vec::new());

		transport.connect("povly").await.unwrap();
		assert!(transport.is_connected());
		assert_eq!(transport.channel(), Some("povly"));

		// Повторное подключение к тому же транспорту — ошибка.
		let err = transport.connect("other").await.unwrap_err();
		assert!(matches!(err, TransportError::AlreadyConnected(channel) if channel == "other"));

		transport.disconnect().await.unwrap();
		assert!(!transport.is_connected());
		assert_eq!(transport.channel(), None);

		// Отключение неподключённого — ошибка.
		assert!(matches!(
			transport.disconnect().await.unwrap_err(),
			TransportError::NotConnected
		));
	}

	#[tokio::test]
	async fn send_is_unsupported_in_read_only_mvp() {
		let mut transport = MockTransport::new(Vec::new());
		transport.connect("povly").await.unwrap();

		let err = transport.send("привет").await.unwrap_err();
		assert!(matches!(err, TransportError::Unsupported));
	}
}
