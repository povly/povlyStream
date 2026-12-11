//! Хаб чата: агрегатор N транспортов в единый поток `ChatEvent`.
//!
//! Архитектура — актор на транспорт: каждая связь «(платформа, канал)»
//! живёт в отдельной tokio-задаче, которая единолично владеет своим
//! `Box<dyn ChatTransport>` (методы порта требуют `&mut self`) и слушает
//! командный канал (`Send`/`Disconnect`). События транспорта и события
//! жизненного цикла (`Connected`/`Disconnected` — по контракту порта их
//! синтезирует именно хаб) идут в общий `mpsc::Sender<ChatEvent>` для UI.
//!
//! Переподключение — экспоненциальный backoff внутри задачи связи:
//! обрыв потока (`next_event → None`) или неудача `connect` перезапускают
//! подключение через фабрику, пока не придёт `Disconnect`.
//!
//! Хаб не знает конкретных адаптеров (DIP): наружу — фабрика
//! `TransportFactory`, которую даёт Composition Root.

use std::collections::HashMap;

use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::chat::models::{ChatEvent, Platform};
use crate::chat::transport::ChatTransport;

/// Фабрика транспортов: каждый вызов даёт свежий транспорт для попытки
/// подключения (после обрыва старый клиент непригоден). Даётся извне —
/// хаб не знает twitch-irc и прочих SDK.
pub type TransportFactory =
	Box<dyn Fn() -> Box<dyn ChatTransport> + Send + Sync>;

/// Параметры переподключения (инъецируются для тестов: маленькие задержки).
#[derive(Debug, Clone, Copy)]
pub struct Backoff {
	pub initial_ms: u64,
	pub max_ms: u64,
}

impl Backoff {
	/// Продакшн-дефолт: 1 c, удвоение до 30 c.
	pub const fn production() -> Self {
		Self {
			initial_ms: 1_000,
			max_ms: 30_000,
		}
	}

	/// Тестовый: 10 мс — не тормозит юнит-тесты.
	pub const fn test() -> Self {
		Self {
			initial_ms: 10,
			max_ms: 50,
		}
	}
}

/// Ошибки хаба (не путать с `TransportError` транспорта).
#[derive(Debug, thiserror::Error)]
pub enum HubError {
	#[error("связь {0} уже существует")]
	AlreadyConnected(String),
	#[error("связь {0} не найдена")]
	NotConnected(String),
	#[error("задача связи не отвечает: {0}")]
	Closed(String),
}

/// Ключ связи: одна платформа + один канал = один транспорт.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConnectionKey {
	pub platform: Platform,
	pub channel: String,
}

impl ConnectionKey {
	pub fn new(platform: Platform, channel: impl Into<String>) -> Self {
		Self {
			platform,
			channel: channel.into(),
		}
	}

	pub fn label(&self) -> String {
		format!("{}#{}", self.platform.label(), self.channel)
	}
}

/// Команды задаче связи (единственный способ дотянуться до транспорта,
/// который владеет задачей).
enum ConnectionCmd {
	Send(String),
	Disconnect {
		reply: oneshot::Sender<Result<(), crate::chat::transport::TransportError>>,
	},
}

/// Контроль связи со стороны хаба.
struct ConnectionCtl {
	cmd_tx: mpsc::UnboundedSender<ConnectionCmd>,
	task: JoinHandle<()>,
}

impl Drop for ConnectionCtl {
	fn drop(&mut self) {
		// Дроп хаба: закрываем командный канал — задача завершится сама.
		self.task.abort();
	}
}

/// Хаб мультичата.
pub struct ChatHub {
	event_tx: mpsc::Sender<ChatEvent>,
	backoff: Backoff,
	connections: HashMap<ConnectionKey, ConnectionCtl>,
}

impl ChatHub {
	/// Новый хаб. `event_tx` — общий поток событий для UI (буферизация 256).
	pub fn new(event_tx: mpsc::Sender<ChatEvent>, backoff: Backoff) -> Self {
		tracing::debug!("[chat.hub] хаб создан (backoff {}..{} мс)", backoff.initial_ms, backoff.max_ms);
		Self {
			event_tx,
			backoff,
			connections: HashMap::new(),
		}
	}

	/// Подключиться к каналу платформы. Задача связи спавнится через
	/// `tokio::spawn` — вызывать в контексте tokio-рантайма.
	pub async fn connect(
		&mut self,
		key: ConnectionKey,
		factory: TransportFactory,
	) -> Result<(), HubError> {
		if self.connections.contains_key(&key) {
			return Err(HubError::AlreadyConnected(key.label()));
		}

		tracing::info!("[chat.hub] запрос подключения: {}", key.label());

		let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
		let task = tokio::spawn(run_connection(
			key.clone(),
			factory,
			cmd_rx,
			self.event_tx.clone(),
			self.backoff,
		));

		self.connections.insert(key, ConnectionCtl { cmd_tx, task });
		Ok(())
	}

	/// Отключить связь. Ждёт подтверждения задачи связи.
	pub async fn disconnect(&mut self, key: &ConnectionKey) -> Result<(), HubError> {
		let ctl = self
			.connections
			.remove(key)
			.ok_or_else(|| HubError::NotConnected(key.label()))?;

		tracing::info!("[chat.hub] запрос отключения: {}", key.label());

		let (reply_tx, reply_rx) = oneshot::channel();
		ctl.cmd_tx
			.send(ConnectionCmd::Disconnect { reply: reply_tx })
			.map_err(|_| HubError::Closed(key.label()))?;

		match reply_rx.await {
			Ok(res) => {
				if let Err(err) = res {
					tracing::warn!("[chat.hub] disconnect транспорта: {err}");
				}
				Ok(())
			}
			Err(_) => Err(HubError::Closed(key.label())),
		}
	}

	/// Отправить сообщение в канал (MVP: адаптеры вернут `Unsupported`,
	/// ошибка уйдёт в лог задачи связи).
	pub async fn send(
		&self,
		key: &ConnectionKey,
		text: impl Into<String>,
	) -> Result<(), HubError> {
		let ctl = self
			.connections
			.get(key)
			.ok_or_else(|| HubError::NotConnected(key.label()))?;

		ctl.cmd_tx
			.send(ConnectionCmd::Send(text.into()))
			.map_err(|_| HubError::Closed(key.label()))
	}

	/// Есть ли живая связь (платформа, канал).
	pub fn is_connected(&self, key: &ConnectionKey) -> bool {
		self.connections.contains_key(key)
	}

	/// Список активных связей.
	pub fn connections(&self) -> Vec<ConnectionKey> {
		self.connections.keys().cloned().collect()
	}
}

/// Цикл задачи связи: подключение → чтение потока → команды;
/// обрыв/неудача → backoff → повторное подключение через фабрику.
async fn run_connection(
	key: ConnectionKey,
	factory: TransportFactory,
	mut cmd_rx: mpsc::UnboundedReceiver<ConnectionCmd>,
	event_tx: mpsc::Sender<ChatEvent>,
	backoff: Backoff,
) {
	let label = key.label();
	let mut delay_ms = backoff.initial_ms;
	let mut attempt: u32 = 0;
	let mut transport = factory();

	tracing::debug!("[chat.hub] задача связи запущена: {label}");

	loop {
		// Фаза «подключение»: первая попытка сразу, дальше — с задержкой.
		if attempt > 0 {
			tracing::warn!(
				"[chat.hub] {label}: переподключение через {delay_ms} мс (попытка {})",
				attempt + 1
			);
			tokio::select! {
				cmd = cmd_rx.recv() => {
					if handle_cmd_while_offline(cmd, &key, &mut transport, &event_tx).await {
						return; // Disconnect получен
					}
					continue;
				}
				_ = tokio::time::sleep(std::time::Duration::from_millis(delay_ms)) => {}
			}
		}
		attempt += 1;

		match transport.connect(&key.channel).await {
			Ok(()) => {
				tracing::info!("[chat.hub] {label}: подключено (попытка {attempt})");
				delay_ms = backoff.initial_ms;
				let _ = event_tx
					.send(ChatEvent::Connected {
						platform: key.platform,
						channel: key.channel.clone(),
					})
					.await;
			}
			Err(err) => {
				tracing::error!("[chat.hub] {label}: не удалось подключиться (попытка {attempt}): {err}");
				delay_ms = (delay_ms.saturating_mul(2)).min(backoff.max_ms);
				continue;
			}
		}

		// Фаза «онлайн»: события транспорта + команды.
		loop {
			tokio::select! {
				cmd = cmd_rx.recv() => {
					match cmd {
						Some(ConnectionCmd::Send(text)) => {
							if let Err(err) = transport.send(&text).await {
								tracing::warn!("[chat.hub] {label}: send не удался: {err}");
							}
						}
						Some(ConnectionCmd::Disconnect { reply }) => {
							let res = transport.disconnect().await;
							// В online-фазе Connected уже был отправлен —
							// paired-событие обязательно.
							let _ = event_tx.send(ChatEvent::Disconnected {
								platform: key.platform,
								channel: key.channel.clone(),
							}).await;
							let _ = reply.send(res);
							tracing::info!("[chat.hub] {label}: связь закрыта");
							return;
						}
						None => {
							// Хаб дропнут — тихо завершаем связь.
							let _ = transport.disconnect().await;
							tracing::debug!("[chat.hub] {label}: хаб дропнут, связь закрыта");
							return;
						}
					}
				}
				event = transport.next_event() => {
					match event {
						Some(event) => {
							if event_tx.send(event).await.is_err() {
								// Приёмник событий дропнут (UI закрылся) — жить незачем.
								tracing::warn!("[chat.hub] {label}: приёмник событий закрыт");
								return;
							}
						}
						None => {
							tracing::warn!("[chat.hub] {label}: поток транспорта закрыт — переподключение");
							let _ = event_tx.send(ChatEvent::Disconnected {
								platform: key.platform,
								channel: key.channel.clone(),
							}).await;
							transport = factory(); // старый клиент непригоден
							break; // к фазе «подключение» с backoff
						}
					}
				}
			}
		}
	}
}

/// Команды, допустимые в offline-фазе: Disconnect — завершить;
/// Send — ошибка «не подключено» (в лог); `None` — хаб дропнут.
async fn handle_cmd_while_offline(
	cmd: Option<ConnectionCmd>,
	key: &ConnectionKey,
	transport: &mut Box<dyn ChatTransport>,
	event_tx: &mpsc::Sender<ChatEvent>,
) -> bool {
	use crate::chat::transport::TransportError;

	match cmd {
		Some(ConnectionCmd::Disconnect { reply }) => {
			let _ = reply.send(Err(TransportError::NotConnected));
			let _ = event_tx
				.send(ChatEvent::Disconnected {
					platform: key.platform,
					channel: key.channel.clone(),
				})
				.await;
			tracing::info!("[chat.hub] {}#{}: связь закрыта (offline-фаза)", key.platform.label(), key.channel);
			true
		}
		Some(ConnectionCmd::Send(text)) => {
			tracing::debug!(len = text.len(), "[chat.hub] send в offline-фазе отклонён");
			false
		}
		None => {
			let _ = transport.disconnect().await;
			tracing::debug!("[chat.hub] хаб дропнут (offline-фаза), связь закрыта");
			true
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::chat::models::{Author, ChatMessage};
	use crate::chat::transport::MockTransport;
	use std::sync::atomic::{AtomicUsize, Ordering};
	use std::sync::Arc;
	use std::time::Duration;

	fn author() -> Author {
		Author {
			id: "1".to_owned(),
			login: "viewer".to_owned(),
			display: String::new(),
			badges: Vec::new(),
			color: None,
		}
	}

	fn message_event(platform: Platform, channel: &str, text: &str) -> ChatEvent {
		ChatEvent::Message(
			ChatMessage::new(platform, channel, author(), text).unwrap(),
		)
	}

	fn mock_factory(script: Vec<ChatEvent>) -> TransportFactory {
		Box::new(move || Box::new(MockTransport::new(script.clone())))
	}

	/// Ждать событие с таймаутом — тест не должен висеть при поломке хаба.
	async fn next_event(rx: &mut mpsc::Receiver<ChatEvent>) -> ChatEvent {
		tokio::time::timeout(Duration::from_secs(2), rx.recv())
			.await
			.expect("событие не пришло за 2 с")
			.expect("канал событий закрыт")
	}

	#[tokio::test]
	async fn two_channels_merge_into_one_stream() {
		let (event_tx, mut event_rx) = mpsc::channel(256);
		// Гигантский backoff: переподключение не должно вспыхнуть во время
		// чтения — тест проверяет ровно первую попытку каждой связи.
		let no_reconnect = Backoff { initial_ms: 60_000, max_ms: 60_000 };
		let mut hub = ChatHub::new(event_tx, no_reconnect);

		let key1 = ConnectionKey::new(Platform::Twitch, "povly");
		let key2 = ConnectionKey::new(Platform::YouTube, "abc123");
		hub.connect(key1.clone(), mock_factory(vec![message_event(Platform::Twitch, "povly", "твич")])).await.unwrap();
		hub.connect(key2.clone(), mock_factory(vec![message_event(Platform::YouTube, "abc123", "ютуб")])).await.unwrap();

		// Собираем все события первой жизни обеих связей: для каждой
		// Connected → Message → Disconnected (скрипт мока исчерпается
		// сразу; переподключение отключено гигантским backoff).
		// Межплатформенный порядок произвольный, внутри связи — строго.
		let mut connected = Vec::new();
		let mut messages = Vec::new();
		let mut per_key: HashMap<(Platform, String), Vec<u8>> = HashMap::new();
		for _ in 0..6 {
			match next_event(&mut event_rx).await {
				ChatEvent::Connected { platform, channel } => {
					connected.push((platform, channel.clone()));
					per_key.entry((platform, channel)).or_default().push(0);
				}
				ChatEvent::Message(m) => {
					messages.push((m.platform(), m.text().to_owned()));
					per_key
						.entry((m.platform(), m.channel().to_owned()))
						.or_default()
						.push(1);
				}
				ChatEvent::Disconnected { platform, channel } => {
					per_key.entry((platform, channel)).or_default().push(2);
				}
				other => panic!("неожиданное событие: {other:?}"),
			}
		}

		// Жизненный цикл каждой связи: Connected → Message → Disconnected.
		let expected = vec![0u8, 1, 2];
		for (key, sequence) in &per_key {
			assert_eq!(sequence, &expected, "порядок событий {key:?}");
		}

		assert_eq!(connected.len(), 2, "Connected на каждую связь");
		assert!(connected.contains(&(Platform::Twitch, "povly".to_owned())));
		assert!(connected.contains(&(Platform::YouTube, "abc123".to_owned())));

		assert_eq!(messages.len(), 2);
		assert!(messages.contains(&(Platform::Twitch, "твич".to_owned())));
		assert!(messages.contains(&(Platform::YouTube, "ютуб".to_owned())));

		assert!(hub.is_connected(&key1));
		assert!(hub.is_connected(&key2));
		assert_eq!(hub.connections().len(), 2);

		// Убираем связи — задачи завершаются, дроп не вешает тест.
		hub.disconnect(&key1).await.unwrap();
		hub.disconnect(&key2).await.unwrap();
		assert!(!hub.is_connected(&key1));
	}

	#[tokio::test]
	async fn stream_end_triggers_reconnect_with_backoff() {
		// Первая попытка: один мок с событием; далее — моки с другим событием.
		let attempts = Arc::new(AtomicUsize::new(0));
		let attempts_for_factory = attempts.clone();
		let factory: TransportFactory = Box::new(move || {
			let n = attempts_for_factory.fetch_add(1, Ordering::SeqCst);
			let script = if n == 0 {
				vec![message_event(Platform::Kick, "kickchan", "раз")]
			} else {
				vec![message_event(Platform::Kick, "kickchan", "два")]
			};
			Box::new(MockTransport::new(script))
		});

		let (event_tx, mut event_rx) = mpsc::channel(256);
		let mut hub = ChatHub::new(event_tx, Backoff::test());
		let key = ConnectionKey::new(Platform::Kick, "kickchan");
		hub.connect(key.clone(), factory).await.unwrap();

		// 1) Connected + "раз" из первой попытки.
		assert!(matches!(next_event(&mut event_rx).await, ChatEvent::Connected { .. }));
		let ChatEvent::Message(m) = next_event(&mut event_rx).await else {
			panic!("ожидали Message");
		};
		assert_eq!(m.text(), "раз");

		// 2) Поток исчерпан → хаб шлёт Disconnected и переподключается.
		assert!(matches!(next_event(&mut event_rx).await, ChatEvent::Disconnected { .. }));

		// 3) После backoff — новый Connected и "два" из свежего мока.
		assert!(matches!(next_event(&mut event_rx).await, ChatEvent::Connected { .. }));
		let ChatEvent::Message(m) = next_event(&mut event_rx).await else {
			panic!("ожидали Message после переподключения");
		};
		assert_eq!(m.text(), "два");
		assert!(attempts.load(Ordering::SeqCst) >= 2, "фабрика должна была вызываться повторно");

		hub.disconnect(&key).await.unwrap();
	}

	#[tokio::test]
	async fn duplicate_connect_is_rejected() {
		let (event_tx, _event_rx) = mpsc::channel(256);
		let mut hub = ChatHub::new(event_tx, Backoff::test());
		let key = ConnectionKey::new(Platform::Twitch, "povly");

		hub.connect(key.clone(), mock_factory(vec![])).await.unwrap();
		let err = hub.connect(key.clone(), mock_factory(vec![])).await.unwrap_err();
		assert!(matches!(err, HubError::AlreadyConnected(_)));
		assert!(matches!(hub.disconnect(&key).await, Ok(())));
	}

	#[tokio::test]
	async fn disconnect_unknown_key_is_not_connected() {
		let (event_tx, _event_rx) = mpsc::channel(256);
		let mut hub = ChatHub::new(event_tx, Backoff::test());
		let key = ConnectionKey::new(Platform::VkLive, "vkchan");

		let err = hub.disconnect(&key).await.unwrap_err();
		assert!(matches!(err, HubError::NotConnected(_)));
	}
}
