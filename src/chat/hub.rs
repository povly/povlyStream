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
//! подключение через фабрику, пока не придёт `Disconnect`. Исключение —
//! `Ended` (стрим завершён самой платформой): терминальное событие, связь
//! закрывается без переподключения.
//!
//! Хаб не знает конкретных адаптеров (DIP): наружу — фабрика
//! `TransportFactory`, которую даёт Composition Root.

use std::collections::HashMap;
use std::fmt;
use std::panic::AssertUnwindSafe;

use futures::FutureExt;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::chat::models::{ChatEvent, Platform};
use crate::chat::transport::ChatTransport;

/// Фабрика транспортов: каждый вызов даёт свежий транспорт для попытки
/// подключения (после обрыва старый клиент непригоден). Даётся извне —
/// хаб не знает twitch-irc и прочих SDK.
pub type TransportFactory = Box<dyn Fn() -> Box<dyn ChatTransport> + Send + Sync>;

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

	/// Тестовый: 10 мс — не тормозит юнит-тесты (инъекция в тестах).
	#[allow(dead_code)]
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
	#[error("connection {0} already exists")]
	AlreadyConnected(String),
	#[error("connection {0} not found")]
	NotConnected(String),
	#[error("connection task is not responding: {0}")]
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
}

/// C-CONV-METHODS: `label` был методом, собирающим строку вручную —
/// это форматирование, значит `Display`: логи и ошибки форматируют
/// `{key}` без лишней аллокации, ошибки хаба берут `key.to_string()`.
impl fmt::Display for ConnectionKey {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}#{}", self.platform, self.channel)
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
	/// Хендл супервизора (Task 1): он владеет хендлом задачи связи и
	/// репортит её панику. Завершённый супервизор — связь умерла.
	task: JoinHandle<()>,
}

impl Drop for ConnectionCtl {
	fn drop(&mut self) {
		// Дроп хаба: абортим супервизор, командный канал закрывается
		// полем следом — задача связи увидит None и завершится сама
		// (или её добьёт шатдаун рантайма).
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
		tracing::debug!(
			"[chat.hub] хаб создан (backoff {}..{} мс)",
			backoff.initial_ms,
			backoff.max_ms
		);
		Self {
			event_tx,
			backoff,
			connections: HashMap::new(),
		}
	}

	/// Подключиться к каналу платформы: спавн задачи связи + супервизора
	/// и запись в карту связей. Синхронный — сети нет, только spawn;
	/// требует контекст tokio-рантайма (`tokio::spawn` внутри), из UI
	/// вызывать через `handle.spawn` (Task 4).
	pub fn connect(
		&mut self,
		key: ConnectionKey,
		factory: TransportFactory,
	) -> Result<(), HubError> {
		if self.connections.contains_key(&key) {
			return Err(HubError::AlreadyConnected(key.to_string()));
		}

		tracing::info!("[chat.hub] запрос подключения: {key}");

		let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
		// Супервизор (Task 1): штатно задача связи не паникует (паники
		// фабрики и транспорта ловятся внутри run_connection), но если
		// задача всё же умерла — синтезируем Disconnected, чтобы UI не
		// показывал «зомби-онлайн».
		let task = tokio::spawn(supervise_connection(
			key.clone(),
			tokio::spawn(run_connection(
				key.clone(),
				factory,
				cmd_rx,
				self.event_tx.clone(),
				self.backoff,
			)),
			self.event_tx.clone(),
		));

		self.connections.insert(key, ConnectionCtl { cmd_tx, task });
		Ok(())
	}

	/// Отключить связь. Ждёт подтверждения задачи связи. UI идёт через
	/// `disconnect_request` (Task 4); полный await-disconnect — API
	/// фазы авторизации (бот-отправка), поэтому в проде пока не зовётся.
	#[allow(dead_code)]
	pub async fn disconnect(&mut self, key: &ConnectionKey) -> Result<(), HubError> {
		let reply = self.disconnect_request(key)?;
		match reply.await {
			Ok(res) => {
				if let Err(err) = res {
					tracing::warn!("[chat.hub] disconnect транспорта: {err}");
				}
				Ok(())
			}
			Err(_) => Err(HubError::Closed(key.to_string())),
		}
	}

	/// Синхронный запрос отключения (Task 4): удаляет связь из карты и
	/// отправляет командy Disconnect, возвращая канал подтверждения.
	/// Ожидание ответа — вне блокировки хаба: UI ждёт в gpui-задаче
	/// с таймаутом, не держа mutex.
	pub fn disconnect_request(
		&mut self,
		key: &ConnectionKey,
	) -> Result<oneshot::Receiver<Result<(), crate::chat::transport::TransportError>>, HubError>
	{
		let ctl = self
			.connections
			.remove(key)
			.ok_or_else(|| HubError::NotConnected(key.to_string()))?;

		tracing::info!("[chat.hub] запрос отключения: {key}");

		let (reply_tx, reply_rx) = oneshot::channel();
		ctl.cmd_tx
			.send(ConnectionCmd::Disconnect { reply: reply_tx })
			.map_err(|_| HubError::Closed(key.to_string()))?;
		Ok(reply_rx)
	}

	/// Отправить сообщение в канал (MVP: адаптеры вернут `Unsupported`,
	/// ошибка уйдёт в лог задачи связи). Синхронный push в командный
	/// канал (Task 4): сети нет — вызывающий поток не блокируется.
	pub fn send(&self, key: &ConnectionKey, text: impl Into<String>) -> Result<(), HubError> {
		let ctl = self
			.connections
			.get(key)
			.ok_or_else(|| HubError::NotConnected(key.to_string()))?;

		ctl.cmd_tx
			.send(ConnectionCmd::Send(text.into()))
			.map_err(|_| HubError::Closed(key.to_string()))
	}

	/// Есть ли живая связь (платформа, канал). Мёртвые задачи (крах
	/// мимо ловушек Task 1) считаются неподключёнными, записи чистятся
	/// лениво.
	#[allow(dead_code)]
	pub fn is_connected(&mut self, key: &ConnectionKey) -> bool {
		self.prune_dead(key);
		self.connections.contains_key(key)
	}

	/// Список активных связей (мёртвые записи подчищаются).
	pub fn connections(&mut self) -> Vec<ConnectionKey> {
		self.connections.retain(|_, ctl| !ctl.task.is_finished());
		self.connections.keys().cloned().collect()
	}

	/// Ленивая чистка мёртвой связи: супервизор завершился — задача
	/// связи тоже; запись из карты удаляем (Task 1). Вызывается из
	/// `is_connected` (не используется в проде до фазы авторизации).
	#[allow(dead_code)]
	fn prune_dead(&mut self, key: &ConnectionKey) {
		if self
			.connections
			.get(key)
			.is_some_and(|ctl| ctl.task.is_finished())
		{
			let ctl = self.connections.remove(key).expect("связь проверена выше");
			ctl.task.abort(); // супервизор уже завершается
		}
	}
}

/// Пейлоад паники (Task 1: паники адаптеров/фабрик не убивают задачу).
type PanicPayload = Box<dyn std::any::Any + Send>;

/// Jitter backoff (Task 10): ±20% случайного отклонения от номинала,
/// чтобы N связей не реконнектились синхронно (thundering herd).
/// Источник случайности — `RandomState` (сид из ОС, без внешних крейтов).
fn with_jitter(delay_ms: u64) -> u64 {
	use std::hash::{BuildHasher as _, Hasher as _};
	let percent = 80 + (std::hash::RandomState::new().build_hasher().finish() % 41);
	(delay_ms.saturating_mul(percent)) / 100
}

/// Await-вызов, устойчивый к панике: паника адаптера — это ошибка
/// соединения, а не смерть задачи связи (Task 1).
async fn caught<T>(fut: impl std::future::Future<Output = T>) -> Result<T, PanicPayload> {
	AssertUnwindSafe(fut).catch_unwind().await
}

/// Человекочитаемое сообщение из пейлоада паники (диагностика Task 1).
fn panic_message(payload: &PanicPayload) -> String {
	if let Some(s) = payload.downcast_ref::<&str>() {
		(*s).to_owned()
	} else if let Some(s) = payload.downcast_ref::<String>() {
		s.clone()
	} else {
		"неизвестный payload".to_owned()
	}
}

/// Супервизор задачи связи (Task 1): ждёт завершения; паника — ERROR
/// в лог и синтез Disconnected (задача умирает, не успев отправить
/// событие сама). Отмена (abort при дропе хаба) — тихо, событие не нужно.
async fn supervise_connection(
	key: ConnectionKey,
	task: JoinHandle<()>,
	event_tx: mpsc::Sender<ChatEvent>,
) {
	match task.await {
		Ok(()) => {}
		Err(join_err) => {
			if join_err.is_panic() {
				let payload = join_err.into_panic();
				tracing::error!(
					"[chat.hub] {key}: задача связи паниковала: {}",
					panic_message(&payload)
				);
				let _ = event_tx
					.send(ChatEvent::Disconnected {
						platform: key.platform,
						channel: key.channel.clone(),
					})
					.await;
			}
		}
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
	let mut delay_ms = backoff.initial_ms;
	let mut attempt: u32 = 0;

	tracing::debug!("[chat.hub] задача связи запущена: {key}");

	loop {
		// Фаза «транспорт» (Task 1): фабрика — внешний код, конструкторы
		// SDK могут паниковать. Паника — неудачная попытка: ERROR-лог и
		// общий backoff-цикл (свежий транспорт на следующем витке — по
		// контракту фабрика и должна давать транспорт на попытку).
		let mut transport =
			// &factory: вызов по ссылке — фабрика нужна на каждый виток цикла.
			match std::panic::catch_unwind(std::panic::AssertUnwindSafe(&factory)) {
				Ok(transport) => transport,
				Err(payload) => {
					tracing::error!(
						"[chat.hub] {key}: фабрика транспорта паниковала: {}",
						panic_message(&payload)
					);
					delay_ms = (delay_ms.saturating_mul(2)).min(backoff.max_ms);
					attempt += 1;
					continue;
				}
			};

		// Фаза «подключение»: первая попытка сразу, дальше — с задержкой.
		if attempt > 0 {
			// Task 10: jitter ±20% от номинала — связи не барабанят в
			// сервер синхронно после общего обрыва.
			let delay = with_jitter(delay_ms);
			tracing::warn!(
				"[chat.hub] {key}: переподключение через {delay} мс (попытка {})",
				attempt + 1
			);
			tokio::select! {
				cmd = cmd_rx.recv() => {
					if handle_cmd_while_offline(cmd, &key, &mut transport, &event_tx).await {
						return; // Disconnect получен
					}
					continue;
				}
				() = tokio::time::sleep(std::time::Duration::from_millis(delay)) => {}
			}
		}
		attempt += 1;

		// Подключение (Task 1): паника транспорта — неудача попытки.
		match caught(transport.connect(&key.channel)).await {
			Ok(Ok(())) => {
				tracing::info!("[chat.hub] {key}: подключено (попытка {attempt})");
				delay_ms = backoff.initial_ms;
				let _ = event_tx
					.send(ChatEvent::Connected {
						platform: key.platform,
						channel: key.channel.clone(),
					})
					.await;
			}
			Ok(Err(err)) => {
				tracing::error!(
					"[chat.hub] {key}: не удалось подключиться (попытка {attempt}): {err}"
				);
				delay_ms = (delay_ms.saturating_mul(2)).min(backoff.max_ms);
				continue;
			}
			Err(payload) => {
				tracing::error!(
					"[chat.hub] {key}: паника транспорта при подключении (попытка {attempt}): {}",
					panic_message(&payload)
				);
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
							// Task 1: паника транспорта при отправке — как ошибка.
							match caught(transport.send(&text)).await {
								Ok(Ok(())) => {}
								Ok(Err(err)) => {
									tracing::warn!("[chat.hub] {key}: send не удался: {err}");
								}
								Err(payload) => {
									tracing::warn!(
										"[chat.hub] {key}: паника транспорта при send: {}",
										panic_message(&payload)
									);
								}
							}
						}
						Some(ConnectionCmd::Disconnect { reply }) => {
							// Task 1: паника транспорта при disconnect — как ошибка.
							let res = match caught(transport.disconnect()).await {
								Ok(res) => res,
								Err(payload) => {
									tracing::error!(
										"[chat.hub] {key}: паника транспорта при disconnect: {}",
										panic_message(&payload)
									);
									Err(crate::chat::transport::TransportError::Connection(
										"транспорт паниковал при отключении".to_owned(),
									))
								}
							};
							// В online-фазе Connected уже был отправлен —
							// paired-событие обязательно.
							let _ = event_tx.send(ChatEvent::Disconnected {
								platform: key.platform,
								channel: key.channel.clone(),
							}).await;
							let _ = reply.send(res);
							tracing::info!("[chat.hub] {key}: связь закрыта");
							return;
						}
						None => {
							// Хаб дропнут — тихо завершаем связь.
							let _ = caught(transport.disconnect()).await;
							tracing::debug!("[chat.hub] {key}: хаб дропнут, связь закрыта");
							return;
						}
					}
				}
				event = caught(transport.next_event()) => {
					match event {
						// Task 1: паника транспорта = обрыв потока: Disconnected,
						// свежий транспорт, backoff-переподключение.
						Err(payload) => {
							tracing::error!(
								"[chat.hub] {key}: паника транспорта в next_event: {}",
								panic_message(&payload)
							);
							let _ = event_tx.send(ChatEvent::Disconnected {
								platform: key.platform,
								channel: key.channel.clone(),
							}).await;
							break; // к фазе «транспорт» — фабрика даст новый клиент
						}
						Ok(Some(event @ ChatEvent::Ended { .. })) => {
							// Конец стрима платформы: терминальное событие —
							// связь закрывается БЕЗ переподключения (фабрика
							// не вызывается; `return`, не `break`).
							// H6: полный канал (256) больше не вешает задачу
							// связи (Disconnect/shutdown доехали бы только по
							// таймауту) — дроп с WARN; закрытый приёмник —
							// жить незачем.
							match event_tx.try_send(event) {
								Ok(()) => {}
								Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
									tracing::warn!(
										"[chat.hub] {key}: канал событий переполнен — событие дропнуто"
									);
								}
								Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
									tracing::warn!("[chat.hub] {key}: приёмник событий закрыт");
									return;
								}
							}
							tracing::info!(
								"[chat.hub] {key}: стрим завершён — связь закрыта (без переподключения)"
							);
							// paired-событие: Connected уже был отправлен.
							let _ = event_tx.send(ChatEvent::Disconnected {
								platform: key.platform,
								channel: key.channel.clone(),
							}).await;
							return;
						}
						Ok(Some(event)) => {
							// H6: полный канал (256) больше не вешает задачу
							// связи (Disconnect/shutdown доехали бы только по
							// таймауту) — дроп с WARN; закрытый приёмник —
							// жить незачем.
							match event_tx.try_send(event) {
								Ok(()) => {}
								Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
									tracing::warn!(
										"[chat.hub] {key}: канал событий переполнен — событие дропнуто"
									);
								}
								Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
									tracing::warn!("[chat.hub] {key}: приёмник событий закрыт");
									return;
								}
							}
						}
						Ok(None) => {
							tracing::warn!("[chat.hub] {key}: поток транспорта закрыт — переподключение");
							let _ = event_tx.send(ChatEvent::Disconnected {
								platform: key.platform,
								channel: key.channel.clone(),
							}).await;
							break; // к фазе «транспорт» — фабрика даст новый клиент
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
			tracing::info!(
				"[chat.hub] {}#{}: связь закрыта (offline-фаза)",
				key.platform.label(),
				key.channel
			);
			true
		}
		Some(ConnectionCmd::Send(text)) => {
			tracing::debug!(len = text.len(), "[chat.hub] send в offline-фазе отклонён");
			false
		}
		None => {
			let _ = caught(transport.disconnect()).await;
			tracing::debug!("[chat.hub] хаб дропнут (offline-фаза), связь закрыта");
			true
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::chat::models::{Author, ChatMessage};
	use crate::chat::transport::{MockTransport, TransportError};
	use std::sync::Arc;
	use std::sync::atomic::{AtomicUsize, Ordering};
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
		ChatEvent::Message(ChatMessage::new(platform, channel, author(), text).unwrap())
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
		let no_reconnect = Backoff {
			initial_ms: 60_000,
			max_ms: 60_000,
		};
		let mut hub = ChatHub::new(event_tx, no_reconnect);

		let key1 = ConnectionKey::new(Platform::Twitch, "povly");
		let key2 = ConnectionKey::new(Platform::YouTube, "abc123");
		hub.connect(
			key1.clone(),
			mock_factory(vec![message_event(Platform::Twitch, "povly", "твич")]),
		)
		.unwrap();
		hub.connect(
			key2.clone(),
			mock_factory(vec![message_event(Platform::YouTube, "abc123", "ютуб")]),
		)
		.unwrap();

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
		hub.connect(key.clone(), factory).unwrap();

		// 1) Connected + "раз" из первой попытки.
		assert!(matches!(
			next_event(&mut event_rx).await,
			ChatEvent::Connected { .. }
		));
		let ChatEvent::Message(m) = next_event(&mut event_rx).await else {
			panic!("ожидали Message");
		};
		assert_eq!(m.text(), "раз");

		// 2) Поток исчерпан → хаб шлёт Disconnected и переподключается.
		assert!(matches!(
			next_event(&mut event_rx).await,
			ChatEvent::Disconnected { .. }
		));

		// 3) После backoff — новый Connected и "два" из свежего мока.
		assert!(matches!(
			next_event(&mut event_rx).await,
			ChatEvent::Connected { .. }
		));
		let ChatEvent::Message(m) = next_event(&mut event_rx).await else {
			panic!("ожидали Message после переподключения");
		};
		assert_eq!(m.text(), "два");
		assert!(
			attempts.load(Ordering::SeqCst) >= 2,
			"фабрика должна была вызываться повторно"
		);

		hub.disconnect(&key).await.unwrap();
	}

	#[tokio::test]
	async fn stream_ended_event_closes_link_without_reconnect() {
		// Терминальное событие `Ended` (стрим завершён платформой):
		// Connected → Ended → Disconnected; фабрика НЕ вызывается
		// повторно — переподключения нет (регресс-пара к
		// stream_end_triggers_reconnect_with_backoff, где поток просто
		// закрылся `None`).
		let attempts = Arc::new(AtomicUsize::new(0));
		let attempts_for_factory = attempts.clone();
		let factory: TransportFactory = Box::new(move || {
			attempts_for_factory.fetch_add(1, Ordering::SeqCst);
			Box::new(MockTransport::new(vec![ChatEvent::Ended {
				platform: Platform::YouTube,
				channel: "ytchan".to_owned(),
			}]))
		});

		let (event_tx, mut event_rx) = mpsc::channel(256);
		let mut hub = ChatHub::new(event_tx, Backoff::test());
		let key = ConnectionKey::new(Platform::YouTube, "ytchan");
		hub.connect(key.clone(), factory).unwrap();

		assert!(matches!(
			next_event(&mut event_rx).await,
			ChatEvent::Connected { .. }
		));
		assert!(matches!(
			next_event(&mut event_rx).await,
			ChatEvent::Ended { .. }
		));
		assert!(matches!(
			next_event(&mut event_rx).await,
			ChatEvent::Disconnected { .. }
		));

		// Пауза больше тестового backoff (10–50 мс): задача связи уже
		// завершена `return`-ом, переподключений нет.
		tokio::time::sleep(Duration::from_millis(200)).await;
		assert_eq!(
			attempts.load(Ordering::SeqCst),
			1,
			"фабрика не вызывалась повторно"
		);
		assert!(
			event_rx.try_recv().is_err(),
			"канал событий пуст — ничего лишнего не отправлено"
		);
		assert!(
			!hub.is_connected(&key),
			"связь закрыта (запись подчищается лениво)"
		);
	}

	#[tokio::test]
	async fn duplicate_connect_is_rejected() {
		let (event_tx, _event_rx) = mpsc::channel(256);
		let mut hub = ChatHub::new(event_tx, Backoff::test());
		let key = ConnectionKey::new(Platform::Twitch, "povly");

		hub.connect(key.clone(), mock_factory(vec![])).unwrap();
		let err = hub.connect(key.clone(), mock_factory(vec![])).unwrap_err();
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

	/// Транспорт, паникующий в next_event (Task 1: смерть задачи связи
	/// из-за бага адаптера не должна оставлять связь «зомби-онлайн»).
	struct PanickyTransport;

	#[async_trait::async_trait]
	impl ChatTransport for PanickyTransport {
		async fn connect(&mut self, _channel: &str) -> Result<(), TransportError> {
			Ok(())
		}

		async fn disconnect(&mut self) -> Result<(), TransportError> {
			Ok(())
		}

		async fn send(&mut self, _text: &str) -> Result<(), TransportError> {
			Err(TransportError::Unsupported)
		}

		async fn next_event(&mut self) -> Option<ChatEvent> {
			panic!("[тест] адаптер паникует в next_event");
		}
	}

	#[tokio::test]
	async fn transport_panic_triggers_disconnected_and_reconnect() {
		// Первая фабрика — паникующий транспорт, дальше — живой мок.
		let attempts = Arc::new(AtomicUsize::new(0));
		let attempts_for_factory = attempts.clone();
		let factory: TransportFactory = Box::new(move || {
			let n = attempts_for_factory.fetch_add(1, Ordering::SeqCst);
			if n == 0 {
				Box::new(PanickyTransport)
			} else {
				Box::new(MockTransport::new(vec![message_event(
					Platform::Twitch,
					"povly",
					"выжила",
				)]))
			}
		});

		let (event_tx, mut event_rx) = mpsc::channel(256);
		let mut hub = ChatHub::new(event_tx, Backoff::test());
		let key = ConnectionKey::new(Platform::Twitch, "povly");
		hub.connect(key.clone(), factory).unwrap();

		// 1) Успешный connect → Connected; 2) паника next_event →
		// Disconnected и переподключение; 3) свежий транспорт →
		// Connected + сообщение.
		assert!(matches!(
			next_event(&mut event_rx).await,
			ChatEvent::Connected { .. }
		));
		assert!(matches!(
			next_event(&mut event_rx).await,
			ChatEvent::Disconnected { .. }
		));
		assert!(matches!(
			next_event(&mut event_rx).await,
			ChatEvent::Connected { .. }
		));
		let ChatEvent::Message(m) = next_event(&mut event_rx).await else {
			panic!("ожидали Message после восстановления");
		};
		assert_eq!(m.text(), "выжила");
		assert!(
			attempts.load(Ordering::SeqCst) >= 2,
			"фабрика дала свежий транспорт"
		);

		hub.disconnect(&key).await.unwrap();
	}

	#[tokio::test]
	async fn factory_panic_is_contained_with_backoff() {
		// Первая фабрика паникует (конструктор SDK), вторая — рабочая:
		// задача связи не умирает, связь появляется после backoff.
		let attempts = Arc::new(AtomicUsize::new(0));
		let attempts_for_factory = attempts.clone();
		let factory: TransportFactory = Box::new(move || {
			let n = attempts_for_factory.fetch_add(1, Ordering::SeqCst);
			assert!(n != 0, "[тест] фабрика паникует при создании транспорта");
			Box::new(MockTransport::new(vec![message_event(
				Platform::Kick,
				"kickchan",
				"после падения фабрики",
			)]))
		});

		let (event_tx, mut event_rx) = mpsc::channel(256);
		let mut hub = ChatHub::new(event_tx, Backoff::test());
		let key = ConnectionKey::new(Platform::Kick, "kickchan");
		hub.connect(key.clone(), factory).unwrap();

		assert!(matches!(
			next_event(&mut event_rx).await,
			ChatEvent::Connected { .. }
		));
		let ChatEvent::Message(m) = next_event(&mut event_rx).await else {
			panic!("ожидали Message");
		};
		assert_eq!(m.text(), "после падения фабрики");
		assert!(attempts.load(Ordering::SeqCst) >= 2);
		assert!(hub.is_connected(&key), "связь жива после паники фабрики");

		hub.disconnect(&key).await.unwrap();
	}

	#[tokio::test]
	async fn disconnect_request_times_out_instead_of_blocking() {
		// Task 4: disconnect_request синхронен и не ждёт сеть; если задача
		// связи не может отправить Disconnected (канал событий забит),
		// вызывающий поток не блокируется — ожидание завершается таймаутом.
		let (event_tx, _event_rx) = mpsc::channel::<ChatEvent>(1);
		let mut hub = ChatHub::new(event_tx, Backoff::test());
		let key = ConnectionKey::new(Platform::Twitch, "povly");
		hub.connect(
			key.clone(),
			mock_factory(vec![message_event(Platform::Twitch, "povly", "текст")]),
		)
		.unwrap();

		// Задача связи застрянет на отправке Message (канал 1 забит
		// Connected) — ответ на Disconnect не придёт никогда.
		let reply = hub.disconnect_request(&key).expect("команда отправлена");
		let result = tokio::time::timeout(Duration::from_millis(100), reply).await;
		assert!(
			result.is_err(),
			"ожидали таймаут, а не ответ: канал забит — UI не должен блокироваться"
		);
	}

	#[tokio::test]
	async fn supervisor_reports_task_panic_as_disconnected() {
		// Прямой контракт супервизора: паника задачи связи (мимо ловушек
		// run_connection) → ERROR-лог + синтез Disconnected.
		let (event_tx, mut event_rx) = mpsc::channel(16);
		let inner = tokio::spawn(async {
			panic!("[тест] задача связи паникует мимо ловушек");
		});
		let key = ConnectionKey::new(Platform::Twitch, "povly");
		tokio::spawn(supervise_connection(key.clone(), inner, event_tx));

		assert!(matches!(
			next_event(&mut event_rx).await,
			ChatEvent::Disconnected { .. }
		));
	}

	#[test]
	fn jitter_stays_within_twenty_percent_and_varies() {
		// Task 10: отклонение в границах ±20% от номинала; на серии
		// вызовов значения варьируются (не вырождается в константу).
		for nominal in [1_000u64, 5_000, 30_000] {
			let mut samples: Vec<u64> = (0..50).map(|_| with_jitter(nominal)).collect();
			for actual in &samples {
				assert!(
					*actual >= nominal * 80 / 100 && *actual <= nominal * 120 / 100,
					"jitter {actual} вне границ [{}, {}] для номинала {nominal}",
					nominal * 80 / 100,
					nominal * 120 / 100
				);
			}
			samples.sort_unstable();
			samples.dedup();
			assert!(
				samples.len() > 1,
				"jitter вырожден в константу для {nominal}"
			);
		}
	}
}
