//! Состояние приложения: сообщения чата и статусы подключений.
//!
//! Живёт как GPUI-Entity (обновление только через `entity.update`,
//! что назначает перерисовку). Сетевой поток (хаб) пишет сюда через
//! UI-pump задачу — [`AppState::apply`] нормализует `ChatEvent`.

use gpui_kit::{Entity, Global};

use crate::chat::models::ChatEvent;
use crate::ui::platforms::{LinkState, Platform};

/// GPUI-глобал с entity состояния — доступ из любой точки приложения
/// (`cx.global::<StateGlobal>()`), регистрируется в Composition Root.
pub struct StateGlobal {
	pub state: Entity<AppState>,
}

impl Global for StateGlobal {}

/// Строка чата для отображения (DTO вьюх; домен — `chat::models`).
#[derive(Debug, Clone)]
pub struct ChatMessageView {
	pub platform: Platform,
	pub author: String,
	/// Цвет автора от платформы (hex-строка "#RRGGBB"), если есть.
	pub color: Option<String>,
	pub text: String,
	/// «19:41» — отформатировано заранее, чтобы render не форматировал.
	pub time: String,
	/// Системное сообщение (подписка, суперчат, notice) — серым.
	pub system: bool,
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

/// Общее состояние приложения.
#[derive(Debug)]
pub struct AppState {
	pub messages: Vec<ChatMessageView>,
	/// Статусы подключений по `Platform::ALL`.
	pub links: [LinkState; Platform::ALL.len()],
}

impl AppState {
	pub fn new() -> Self {
		tracing::info!("[app.state] состояние приложения создано");
		Self {
			messages: Vec::new(),
			links: [LinkState::Offline; Platform::ALL.len()],
		}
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
				self.messages.push(ChatMessageView {
					platform: m.platform(),
					author: m.author().display_name().to_owned(),
					color: m.author().color.clone(),
					text: m.text().to_owned(),
					time: ChatMessageView::now_hhmm(),
					system: false,
				});
			}
			ChatEvent::System { platform, text, .. } => {
				self.messages.push(ChatMessageView {
					platform: *platform,
					author: String::new(),
					color: None,
					text: text.clone(),
					time: ChatMessageView::now_hhmm(),
					system: true,
				});
			}
			ChatEvent::Connected { platform, channel } => {
				tracing::info!("[app.state] связь онлайн: {}#{}", platform.label(), channel);
				self.links[platform.index()] = LinkState::Online;
			}
			ChatEvent::Disconnected { platform, channel } => {
				tracing::info!("[app.state] связь офлайн: {}#{}", platform.label(), channel);
				self.links[platform.index()] = LinkState::Offline;
			}
		}
	}

	/// Демо-сообщения: чтобы UI был живым до первого реального подключения
	/// (сценарий из docs/ui.md; заменяется событиями хаба).
	pub fn with_demo(mut self) -> Self {
		for (platform, author, color, text) in [
			(Platform::Twitch, "povly", Some("#0000FF"), "запускаем стрим, всем привет"),
			(Platform::YouTube, "Иван", None, "первый!"),
			(Platform::Kick, "streamfan", Some("#53FC18"), "привет из кика"),
			(Platform::Twitch, "МодераторНика", Some("#1E90FF"), "напоминаю про правила чата"),
		] {
			self.messages.push(ChatMessageView {
				platform,
				author: author.to_owned(),
				color: color.map(|c| c.to_owned()),
				text: text.to_owned(),
				time: ChatMessageView::now_hhmm(),
				system: false,
			});
		}
		self
	}
}
