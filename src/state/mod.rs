//! Состояние приложения: сообщения чата и статусы подключений.
//!
//! Живёт как GPUI-Entity (обновление только через `entity.update`,
//! что назначает перерисовку). Сетевой поток (хаб) пишет сюда через
//! UI-pump задачу — [`AppState::apply`] нормализует `ChatEvent`.

use gpui_kit::{Entity, Global};

use crate::chat::models::{ChatEvent, NativeEmote};
use crate::emotes::tokenize::{EmoteDictionary, MessageSegment, segment_with_native};
use crate::twitch::eventsub::SuspiciousStatus;
use crate::ui::platforms::{LinkState, Platform};
use std::collections::HashMap;
use std::rc::Rc;

/// Лимит истории сообщений: старше — батчево удаляются с головы
/// (Task 15.6). Память ограничена, длинные стримы не раздувают UI.
const MAX_HISTORY: usize = 3000;

/// GPUI-глобал с entity состояния — доступ из любой точки приложения
/// (`cx.global::<StateGlobal>()`), регистрируется в Composition Root.
pub struct StateGlobal {
	pub state: Entity<AppState>,
}

impl Global for StateGlobal {}

/// Строка чата для отображения (DTO вьюх; домен — `chat::models`).
#[derive(Debug, Clone)]
pub struct ChatMessageView {
	/// Стабильный уникальный id в окне: element-id смайлов строятся от
	/// него — дубликаты ломают состояние ховера/тултипов gpui (Task 15.4).
	pub id: usize,
	pub platform: Platform,
	pub author: String,
	/// Логин автора (Twitch) — поиск профиля и истории в карточке (Task 19).
	pub author_login: String,
	/// user id автора — ключ статуса suspicious и точной истории карточки.
	pub author_id: Option<String>,
	/// Цвет автора от платформы (hex-строка "#RRGGBB"), если есть.
	pub color: Option<String>,
	pub text: String,
	/// Позиционные аннотации родных смайлов — хранятся, чтобы пересобрать
	/// сегменты после обновления словаря (Task 15.1).
	pub native_emotes: Vec<NativeEmote>,
	/// Готовые сегменты `Text`/`Emote`: токенизация выполняется один раз
	/// при поступлении сообщения; render только отрисовывает (тяжёлый
	/// парсинг в render запрещён ARCHITECTURE.md).
	pub segments: Vec<MessageSegment>,
	/// «19:41» — отформатировано заранее, чтобы render не форматировал.
	pub time: String,
	/// Системное сообщение (подписка, суперчат, notice) — серым.
	pub system: bool,
	/// Платформенный id сообщения (Task 17) — ключ MessageDeleted.
	pub message_id: Option<String>,
}

impl ChatMessageView {
	/// Текущее время UTC «ЧЧ:ММ» — без chrono: арифметика по `SystemTime`.
	pub fn now_hhmm() -> String {
		let secs = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.map(|d| d.as_secs())
			.unwrap_or(0);
		let minutes_total = secs / 60;
		let hh = (minutes_total / 60) % 24;
		let mm = minutes_total % 60;
		format!("{hh:02}:{mm:02}")
	}
}

/// Статус стрима платформы (Task 14) — отдельно от состояния
/// подключения: чат онлайн, а стрим может быть офлайн.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamStatus {
	pub live: bool,
	pub viewers: Option<u64>,
}

/// Общее состояние приложения.
#[derive(Debug)]
pub struct AppState {
	pub messages: Vec<ChatMessageView>,
	/// Статусы подключений по `Platform::ALL`.
	pub links: [LinkState; Platform::ALL.len()],
	/// Статусы стримов по `Platform::ALL` (Task 14); `None` — платформа
	/// не сообщала (например, YouTube иннертубом live-статус не отдаёт).
	pub live: [Option<StreamStatus>; Platform::ALL.len()],
	/// Словарь смайлов для токенизации при рендере. Пустой до завершения
	/// фоновой загрузки глобальных наборов (`emotes::bootstrap_dictionary`).
	pub emote_dictionary: EmoteDictionary,
	/// Rc-снапшот истории для рендера: пересобирается при добавлении
	/// сообщения / обновлении словаря, render клонирует только указатель
	/// (без него — клон всех сообщений на каждый кадр, Task 15.4).
	pub snapshot: Rc<Vec<ChatMessageView>>,
	/// Счётчик id сообщений (Task 15.6): после prune длина вектора
	/// перестаёт быть уникальной — id живёт отдельно.
	next_message_id: usize,
	/// Сколько сообщений удалено с головы с момента старта; скроллер
	/// синхронизируется по дельте (Task 15.6).
	pruned_total: usize,
	/// Twitch user id по логину канала — ключ канальных наборов смайлов
	/// (Task 15.7).
	twitch_channel_ids: HashMap<String, String>,
	/// Каналы, чей user id узнан впервые и ещё не загружен (drain-очередь
	/// для pump'а, Task 15.7).
	pending_channel_ids: Vec<String>,
	/// Статусы «подозрительных» зрителей Twitch из EventSub (Task 18):
	/// флаги Twitch (low-trust, ban evasion, bans в связанных каналах).
	/// Ключ — Twitch user id; заполняется pump'ом EventSub-задачи.
	suspicious: HashMap<String, SuspiciousStatus>,
}

impl AppState {
	pub fn new() -> Self {
		tracing::info!("[app.state] состояние приложения создано");
		Self {
			messages: Vec::new(),
			links: [LinkState::Offline; Platform::ALL.len()],
			live: [None; Platform::ALL.len()],
			emote_dictionary: EmoteDictionary::empty(),
			snapshot: Rc::new(Vec::new()),
			next_message_id: 0,
			pruned_total: 0,
			twitch_channel_ids: HashMap::new(),
			pending_channel_ids: Vec::new(),
			suspicious: HashMap::new(),
		}
	}

	/// Пересобрать Rc-снапшот истории (после мутаций `messages`).
	fn rebuild_snapshot(&mut self) {
		self.snapshot = Rc::new(self.messages.clone());
	}

	/// Заменить словарь смайлов (после фоновой загрузки наборов) и
	/// пересобрать сегменты истории — смайлы появляются и в старых
	/// сообщениях.
	pub fn set_emote_dictionary(&mut self, dictionary: EmoteDictionary) {
		tracing::info!(
			codes = dictionary.len(),
			"[app.state] словарь смайлов обновлён"
		);
		self.emote_dictionary = dictionary;

		for message in &mut self.messages {
			message.segments = segment_with_native(
				&self.emote_dictionary,
				&message.text,
				&message.native_emotes,
			);
		}
		tracing::debug!(
			count = self.messages.len(),
			"[app.state] сегменты истории пересобраны"
		);
		self.rebuild_snapshot();
	}

	/// Добавить сообщение: токенизация здесь — один раз на сообщение
	/// (render отрисовывает готовые сегменты).
	pub fn push_view(
		&mut self,
		platform: Platform,
		author: String,
		author_login: String,
		author_id: Option<String>,
		color: Option<String>,
		text: String,
		system: bool,
		native_emotes: Vec<NativeEmote>,
	) {
		let segments = segment_with_native(&self.emote_dictionary, &text, &native_emotes);
		// id из отдельного счётчика: после prune длина вектора уникальности
		// не гарантирует (Task 15.6).
		let id = self.next_message_id;
		self.next_message_id += 1;
		self.messages.push(ChatMessageView {
			id,
			platform,
			author,
			author_login,
			author_id,
			color,
			text,
			native_emotes,
			segments,
			time: ChatMessageView::now_hhmm(),
			system,
			message_id: None,
		});

		// Батчевый prune с головы при превышении лимита (Task 15.6).
		if self.messages.len() > MAX_HISTORY {
			let excess = self.messages.len() - MAX_HISTORY;
			self.messages.drain(0..excess);
			self.pruned_total += excess;
			tracing::debug!(
				dropped = excess,
				total_dropped = self.pruned_total,
				"[app.state] история подрезана до {MAX_HISTORY}"
			);
		}
		self.rebuild_snapshot();
	}

	/// Сколько сообщений удалено с головы за всё время — дельта нужна
	/// скроллеру для splice-синхронизации (Task 15.6).
	pub fn pruned_total(&self) -> usize {
		self.pruned_total
	}

	/// Забрать каналы, чей Twitch user id узнан впервые (Task 15.7):
	/// pump по ним фоново грузит канальные наборы смайлов.
	pub fn take_pending_channel_ids(&mut self) -> Vec<String> {
		std::mem::take(&mut self.pending_channel_ids)
	}

	/// Обновить статус suspicious зрителя (событие EventSub, Task 18).
	/// Вызывается из pump-задачи; notify делает вызывающий.
	pub fn set_suspicious(&mut self, status: SuspiciousStatus) {
		tracing::debug!(
			user = %status.user_login,
			shared_bans = status.shared_ban_channels,
			"[app.state] статус suspicious обновлён"
		);
		self.suspicious.insert(status.user_id.clone(), status);
	}

	/// Статус suspicious по Twitch user id — карточка зрителя (Task 19).
	pub fn suspicious_for(&self, user_id: &str) -> Option<&SuspiciousStatus> {
		self.suspicious.get(user_id)
	}

	/// Известные Twitch user id каналов (значения карты Task 15.7) —
	/// контроллер досье подписывает EventSub по ним (Task 18/19).
	pub fn twitch_channel_ids(&self) -> Vec<String> {
		let mut ids: Vec<String> = self.twitch_channel_ids.values().cloned().collect();
		ids.sort();
		ids
	}

	/// Применить событие хаба к состоянию. Логи отбраковки — WARN.
	pub fn apply(&mut self, event: &ChatEvent) {
		match event {
			ChatEvent::Message(m) => {
				tracing::debug!(
					platform = m.platform().label(),
					len = m.text().len(),
					"[app.state] сообщение в состояние"
				);

				// Twitch user id канала — впервые? Ставим канал в очередь
				// канальных наборов смайлов (Task 15.7).
				if m.platform() == Platform::Twitch
					&& let Some(channel_id) = m.channel_id()
				{
					let login = m.channel();
					if let std::collections::hash_map::Entry::Vacant(entry) =
						self.twitch_channel_ids.entry(login.to_owned())
					{
						entry.insert(channel_id.to_owned());
						self.pending_channel_ids.push(channel_id.to_owned());
						tracing::debug!(
							channel = login,
							user_id = channel_id,
							"[app.state] канал в очереди канальных наборов"
						);
					}
				}

				self.push_view(
					m.platform(),
					m.author().display_name().to_owned(),
					m.author().login.clone(),
					Some(m.author().id.clone()),
					m.author().color.clone(),
					m.text().to_owned(),
					false,
					m.emotes().to_vec(),
				);
				// Task 17: платформенный id — ключ реального удаления
				// (Twitch CLEARMSG, Kick MessageDeleted).
				if let Some(id) = m.id()
					&& let Some(last) = self.messages.last_mut()
				{
					last.message_id = Some(id.to_owned());
				}
			}
			ChatEvent::System { platform, text, .. } => {
				self.push_view(
					*platform,
					String::new(),
					String::new(),
					None,
					None,
					text.clone(),
					true,
					Vec::new(),
				);
			}
			ChatEvent::Connected { platform, channel } => {
				tracing::info!("[app.state] связь онлайн: {}#{}", platform.label(), channel);
				self.links[platform.index()] = LinkState::Online;
			}
			ChatEvent::Disconnected { platform, channel } => {
				tracing::info!("[app.state] связь офлайн: {}#{}", platform.label(), channel);
				self.links[platform.index()] = LinkState::Offline;
			}
			ChatEvent::MessageDeleted {
				platform,
				message_id,
				..
			} => {
				// Task 17: реальное удаление — сообщение исчезает из истории
				// по (платформа, платформенный id).
				tracing::info!(
					platform = platform.label(),
					message_id = %message_id,
					"[app.state] удаление сообщения"
				);
				let before = self.messages.len();
				self.messages.retain(|m| {
					!(m.platform == *platform && m.message_id.as_deref() == Some(message_id))
				});
				if self.messages.len() != before {
					self.rebuild_snapshot();
					tracing::debug!(
						removed = before - self.messages.len(),
						"[app.state] удалено: {message_id}"
					);
				}
			}
			ChatEvent::PlatformStatus {
				platform,
				live,
				viewers,
				..
			} => {
				// Task 14: live-статус стрима — в отдельное измерение
				// состояния (не путать с LinkState подключения).
				tracing::info!(
					platform = platform.label(),
					live,
					viewers = ?viewers,
					"[app.state] статус стрима"
				);
				self.live[platform.index()] = Some(StreamStatus {
					live: *live,
					viewers: *viewers,
				});
			}
		}
	}

	/// Демо-сообщения: чтобы UI был живым до первого реального подключения
	/// (сценарий из docs/ui.md; заменяется событиями хаба).
	pub fn with_demo(mut self) -> Self {
		for (platform, author, color, text) in [
			(
				Platform::Twitch,
				"povly",
				Some("#0000FF"),
				"запускаем стрим, всем привет",
			),
			(Platform::YouTube, "Иван", None, "первый!"),
			(
				Platform::Kick,
				"streamfan",
				Some("#53FC18"),
				"привет из кика",
			),
			(
				Platform::Twitch,
				"МодераторНика",
				Some("#1E90FF"),
				"напоминаю про правила чата",
			),
		] {
			self.push_view(
				platform,
				author.to_owned(),
				author.to_owned(),
				None,
				color.map(|c| c.to_owned()),
				text.to_owned(),
				false,
				Vec::new(),
			);
		}
		self
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::chat::models::{Author, ChatMessage};

	#[test]
	fn message_deleted_removes_from_history() {
		// Task 17: MessageDeleted убирает сообщение по платформенному id,
		// не трогая чужие платформы и сообщения без id.
		let mut app_state = AppState::new();
		let author = Author {
			id: "1".to_owned(),
			login: "viewer".to_owned(),
			display: String::new(),
			badges: Vec::new(),
			color: None,
		};
		app_state.apply(&ChatEvent::Message(
			ChatMessage::new(Platform::Kick, "xqc", author.clone(), "удаляй меня")
				.unwrap()
				.with_id("uuid-1"),
		));
		app_state.apply(&ChatEvent::Message(
			ChatMessage::new(Platform::Twitch, "povly", author, "не трогай меня").unwrap(),
		));
		assert_eq!(
			app_state
				.messages
				.last()
				.and_then(|m| m.message_id.as_deref()),
			None,
			"Twitch без id — message_id пуст"
		);
		let before = app_state.snapshot.len();

		app_state.apply(&ChatEvent::MessageDeleted {
			platform: Platform::Kick,
			channel: "xqc".to_owned(),
			message_id: "uuid-1".to_owned(),
		});

		assert!(app_state.snapshot.len() < before, "сообщение исчезло");
		assert!(
			app_state
				.messages
				.iter()
				.all(|m| m.message_id.as_deref() != Some("uuid-1")),
			"удалённое не остаётся в истории"
		);
	}

	#[test]
	fn platform_status_updates_live_and_keeps_links() {
		// Task 14/16: PlatformStatus пишет live-измерение, не трогая
		// состояние подключения (чат онлайн — стрим офлайн).
		let mut app_state = AppState::new();
		app_state.apply(&ChatEvent::Connected {
			platform: Platform::Kick,
			channel: "xqc".to_owned(),
		});
		app_state.apply(&ChatEvent::PlatformStatus {
			platform: Platform::Kick,
			channel: "xqc".to_owned(),
			live: true,
			viewers: Some(1234),
		});

		let status = app_state.live[Platform::Kick.index()].expect("статус записан");
		assert!(status.live);
		assert_eq!(status.viewers, Some(1234));
		assert_eq!(
			app_state.links[Platform::Kick.index()],
			LinkState::Online,
			"подключение не затронуто"
		);

		app_state.apply(&ChatEvent::PlatformStatus {
			platform: Platform::Kick,
			channel: "xqc".to_owned(),
			live: false,
			viewers: None,
		});
		let status = app_state.live[Platform::Kick.index()].expect("статус записан");
		assert!(!status.live);
		assert_eq!(status.viewers, None);
		assert_eq!(
			app_state.links[Platform::Kick.index()],
			LinkState::Online,
			"офлайн-стрим не рвёт подключение"
		);
	}
}
