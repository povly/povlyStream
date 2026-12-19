//! `YouTubeChatTransport` — адаптер порта `ChatTransport` на innertube
//! (Task 22; протокол — `docs/integrations.md` §3.1).
//!
//! Один транспорт = одно подключение к одному стриму (контракт порта).
//! MVP — чтение без токена: bootstrap по нормализованному вводу →
//! polling `POST youtubei/v1/live_chat/get_live_chat` с паузой
//! **ровно `timeoutMs`** из ответа — темпом управляет сервер YouTube;
//! быстрее опускаться нельзя (блокировки/капчи).
//!
//! Жизненный цикл (требования Task 22):
//! - пустой `continuations` → INFO «стрим завершён» + `None`
//!   (хаб перезапустит транспорт с backoff);
//! - невалидный continuation (API-ошибка, нет `continuationContents`) →
//!   повторный bootstrap внутри транспорта; повторная неудача → `None`;
//! - `send` → `TransportError::Unsupported` до фазы авторизации.
//!
//! Логирование (требования Task 22): `[youtube.transport]` INFO
//! подключение (videoId); DEBUG размер страницы и паузу; WARN
//! неизвестные renderer'ы; ERROR API-ошибки. `[youtube.connect]` INFO
//! запрос подключения.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use async_trait::async_trait;

use crate::chat::models::{Author, ChatEvent, ChatMessage, NativeEmote, Platform, superchat_color};
use crate::chat::transport::{ChatTransport, TransportError};
use crate::youtube::bootstrap::{BROWSER_UA, Bootstrap, bootstrap};
use crate::youtube::models::{
	LiveChatAction, LiveChatResponse, YoutubeError, YoutubeTarget, Ytcfg, normalize_input,
};

/// Адрес polling-запроса innertube.
const LIVE_CHAT_URL: &str =
	"https://www.youtube.com/youtubei/v1/live_chat/get_live_chat?prettyPrint=false";

/// Подключённое состояние: всё, что нужно poll-циклу.
struct Connected {
	/// Исходная цель — для повторного bootstrap при невалидном continuation.
	target: YoutubeTarget,
	/// ID видео активного стрима (= channel_id сообщений).
	video_id: String,
	ytcfg: Ytcfg,
	/// Токен текущей страницы (обновляется каждым ответом).
	continuation: String,
	/// Дедлайн следующего poll: `момент ответа + timeoutMs`.
	next_poll_at: Option<Instant>,
	/// События разобранной страницы, ожидающие выдачи через `next_event`.
	queue: VecDeque<ChatEvent>,
}

/// Адаптер чата YouTube на innertube.
pub struct YouTubeChatTransport {
	http: Option<reqwest::Client>,
	/// Ошибка сборки клиента (Task 12): транспорт в состоянии ошибки —
	/// connect() сразу даёт Err вместо паники в tokio-задаче связи.
	init_error: Option<String>,
	connected: Option<Connected>,
}

impl YouTubeChatTransport {
	/// Клиент с UA приложения. Инфаллибельный (Task 12): при неудаче
	/// сборки TLS-клиента транспорт уходит в состояние ошибки, а не
	/// паникует внутри задачи связи.
	pub fn new() -> Self {
		let http = reqwest::Client::builder()
			.user_agent(concat!("povly-stream/", env!("CARGO_PKG_VERSION")))
			.timeout(Duration::from_secs(15))
			.build();
		match http {
			Ok(http) => {
				tracing::debug!("[youtube.transport] транспорт создан");
				Self {
					http: Some(http),
					init_error: None,
					connected: None,
				}
			}
			Err(err) => {
				tracing::error!(
					"[youtube.transport] клиент не собран — транспорт в состоянии ошибки: {err}"
				);
				Self {
					http: None,
					init_error: Some(err.to_string()),
					connected: None,
				}
			}
		}
	}

	/// Подменить HTTP-клиент (переиспользование общего из Composition Root).
	#[allow(dead_code)]
	pub fn with_client(http: reqwest::Client) -> Self {
		tracing::debug!("[youtube.transport] транспорт создан (общий HTTP-клиент)");
		Self {
			http: Some(http),
			init_error: None,
			connected: None,
		}
	}

	/// Один poll: POST get_live_chat → разбор → события в очередь →
	/// обновить continuation и дедлайн паузы. Свободная ассоциированная
	/// функция: http и connected — разные поля `self`, раздельные borrow'и
	/// допустимы только через явные аргументы.
	async fn poll(
		http: &reqwest::Client,
		state: &mut Connected,
	) -> Result<PollOutcome, YoutubeError> {
		let body = serde_json::json!({
			"context": state.ytcfg.context,
			"continuation": state.continuation,
		});

		let response = http
			.post(LIVE_CHAT_URL)
			.header("User-Agent", BROWSER_UA)
			.header("Content-Type", "application/json")
			.json(&body)
			.send()
			.await
			.map_err(|err| {
				tracing::error!(%err, "[youtube.transport] ошибка сети при poll");
				YoutubeError::Network(format!("poll: {err}"))
			})?;

		let status = response.status();
		let text = response.text().await.map_err(|err| {
			tracing::error!(%err, "[youtube.transport] чтение ответа не удалось");
			YoutubeError::Network(format!("poll body: {err}"))
		})?;

		if !status.is_success() {
			// API-ошибка: чаще всего continuation протух — сигнал re-bootstrap.
			tracing::error!(
				status = status.as_u16(),
				body = %text.chars().take(200).collect::<String>(),
				"[youtube.transport] API-ошибка"
			);
			return Ok(PollOutcome::InvalidContinuation);
		}

		let parsed: LiveChatResponse = serde_json::from_str(&text).map_err(|err| {
			tracing::error!(%err, "[youtube.transport] ответ не разобран");
			YoutubeError::Parse(format!("get_live_chat: {err}"))
		})?;

		let Some(chat) = parsed.chat() else {
			// Ответ без continuationContents — невалидный continuation.
			tracing::warn!("[youtube.transport] continuation невалиден (нет continuationContents)");
			return Ok(PollOutcome::InvalidContinuation);
		};

		let mut events = VecDeque::new();
		for action in &chat.actions {
			if let Some(event) = map_action(action, &state.video_id) {
				events.push_back(event);
			}
		}
		tracing::debug!(
			events = events.len(),
			"[youtube.transport] страница разобрана"
		);
		state.queue.extend(events);

		match chat.next() {
			Some((token, timeout_ms)) => {
				state.continuation = token.to_owned();
				// РОВНО timeoutMs из ответа: темпом управляет сервер.
				state.next_poll_at = Some(Instant::now() + Duration::from_millis(timeout_ms));
				tracing::debug!(
					timeout_ms,
					"[youtube.transport] следующий poll не раньше дедлайна"
				);
				Ok(PollOutcome::Events)
			}
			None => Ok(PollOutcome::Ended),
		}
	}
}

/// Результат одного poll (без сетевых ошибок — они наверх с `Err`).
enum PollOutcome {
	/// Страница разобрана, события в очереди / дедлайн обновлён.
	Events,
	/// Пустой `continuations` — конец стрима.
	Ended,
	/// Невалидный continuation — нужен повторный bootstrap.
	InvalidContinuation,
}

/// Маппинг действия чата → доменное событие. Неизвестные формы — WARN и
/// `None`; отбраковка моделью (`ChatMessage::new`) — WARN и `None`.
fn map_action(action: &LiveChatAction, video_id: &str) -> Option<ChatEvent> {
	let item = action.add_chat_item.as_ref()?.item.as_ref()?;

	// Task 20: header-форма (liveChatTextMessageRenderer /
	// headerLiveChatTextMessageRenderer) — одинаковое содержимое.
	let header_form = item.text_message.is_none() && item.header_text_message.is_some();
	if header_form {
		tracing::debug!("[youtube.transport] header-форма текстового сообщения");
	}
	if let Some(text) = item
		.text_message
		.as_ref()
		.or(item.header_text_message.as_ref())
	{
		// Прохождение по runs: текст — как есть; эмодзи-раны — позиционные
		// аннотации с прямым URL картинки (рендер как у Twitch-нативов,
		// решение пользователя 2026-12-18 «смайлики именно в сообщениях»).
		let mut content = String::new();
		let mut native = Vec::new();
		for run in &text.message.runs {
			let Some(emoji) = &run.emoji else {
				content.push_str(&run.text);
				continue;
			};
			let placeholder = if run.text.is_empty() {
				emoji.placeholder()
			} else {
				run.text.clone()
			};
			if placeholder.is_empty() {
				continue;
			}
			let Some(url) = emoji.thumbnail_url() else {
				// Картинки нет — заместителя оставляем текстом.
				content.push_str(&placeholder);
				continue;
			};
			let start = content.chars().count();
			content.push_str(&placeholder);
			let end = content.chars().count();
			match NativeEmote::new(emoji.emoji_id.clone(), start, end) {
				Ok(annotation) => native.push(annotation.with_url(url)),
				Err(err) => {
					tracing::warn!("[youtube.transport] аннотация эмодзи отбракована: {err}");
					// Аннотации нет — заместителя оставляем текстом.
					content.truncate(content.chars().count() - placeholder.chars().count());
				}
			}
		}

		// Task 20: headerBadges (модератор/спонсор) → бейджи автора.
		let badges = text.all_badges();
		if !badges.is_empty() {
			tracing::debug!(
				count = badges.len(),
				"[youtube.transport] бейджи автора разобраны"
			);
		}
		let author = Author {
			id: text.author_external_channel_id.clone(),
			login: String::new(),
			display: text.author_display(),
			badges,
			color: None,
		};
		return match ChatMessage::new(Platform::YouTube, video_id, author, content) {
			Ok(message) => {
				// Task 20: renderer id — ключ будущих удалений (как msg-id
				// у Twitch); YouTube удалений пока не шлёт, arм готов.
				let mut message = message.with_channel_id(video_id).with_native_emotes(native);
				if !text.id.is_empty() {
					message = message.with_id(text.id.clone());
				}
				Some(ChatEvent::Message(message))
			}
			Err(err) => {
				tracing::warn!("[youtube.transport] сообщение отбраковано моделью: {err}");
				None
			}
		};
	}

	// Task 20: суперчат — структурированная сумма с цветом уровня
	// вместо плоской системной строки.
	if let Some(paid) = &item.paid_message {
		let amount = paid
			.purchase_amount
			.as_ref()
			.map(|a| a.simple_text.clone())
			.unwrap_or_default();
		let body = paid
			.message
			.as_ref()
			.map(|message| message.plain_text())
			.unwrap_or_default();
		let color = superchat_color(&amount);
		tracing::debug!(amount = %amount, "[youtube.transport] суперчат разобран");
		return Some(ChatEvent::SuperChat {
			platform: Platform::YouTube,
			channel: video_id.to_owned(),
			author: Author {
				id: paid.author_external_channel_id.clone(),
				login: String::new(),
				display: paid.author_display(),
				badges: paid.all_badges(),
				color: None,
			},
			amount,
			text: body,
			color,
		});
	}

	// Суперстикер: тот же контрак суммы, текста нет.
	if let Some(sticker) = &item.paid_sticker {
		let amount = sticker
			.purchase_amount
			.as_ref()
			.map(|a| a.simple_text.clone())
			.unwrap_or_default();
		let color = superchat_color(&amount);
		tracing::debug!(amount = %amount, "[youtube.transport] суперстикер разобран");
		return Some(ChatEvent::SuperChat {
			platform: Platform::YouTube,
			channel: video_id.to_owned(),
			author: Author {
				id: sticker.author_external_channel_id.clone(),
				login: String::new(),
				display: sticker.author_display(),
				badges: sticker.all_badges(),
				color: None,
			},
			amount,
			text: String::new(),
			color,
		});
	}

	if let Some(membership) = &item.membership {
		let author = membership
			.author_name
			.as_ref()
			.map(|name| name.simple_text.clone())
			.unwrap_or_default();
		let header = membership
			.header_subtext
			.as_ref()
			.map(value_text)
			.unwrap_or_default();
		return Some(system(video_id, format!("{author}: {header}")));
	}

	tracing::warn!("[youtube.transport] неизвестная форма действия — пропущена");
	None
}

fn system(video_id: &str, text: String) -> ChatEvent {
	ChatEvent::System {
		platform: Platform::YouTube,
		channel: video_id.to_owned(),
		text,
		// Мембершип остаётся плоской строкой (Task 20 коснулся только
		// суперчата/стикера — они ушли в ChatEvent::SuperChat).
		accent: false,
	}
}

/// Текст из произвольной формы simpleText | runs (для headerSubtext).
fn value_text(value: &serde_json::Value) -> String {
	if let Some(text) = value.get("simpleText").and_then(|v| v.as_str()) {
		return text.to_owned();
	}
	value
		.get("runs")
		.and_then(|runs| runs.as_array())
		.map(|runs| {
			runs.iter()
				.filter_map(|run| run.get("text").and_then(|text| text.as_str()))
				.collect::<Vec<&str>>()
				.concat()
		})
		.unwrap_or_default()
}

#[async_trait]
impl ChatTransport for YouTubeChatTransport {
	async fn connect(&mut self, channel: &str) -> Result<(), TransportError> {
		// Task 12: ошибка сборки клиента — Err, не паника.
		if let Some(err) = &self.init_error {
			return Err(TransportError::Connection(format!(
				"клиент не собран: {err}"
			)));
		}
		if self.connected.is_some() {
			return Err(TransportError::AlreadyConnected(channel.to_owned()));
		}
		tracing::info!(channel = %channel, "[youtube.connect] запрос подключения");

		let target = normalize_input(channel);
		let http = self
			.http
			.as_ref()
			.expect("http-клиент есть при отсутствии init_error");
		let boot: Bootstrap = bootstrap(&target, http).await.map_err(|err| {
			tracing::error!("[youtube.connect] bootstrap не удался: {err}");
			TransportError::Connection(err.to_string())
		})?;

		tracing::info!(
			video_id = %boot.video_id,
			"[youtube.connect] подключено к live_chat стрима"
		);
		self.connected = Some(Connected {
			target,
			video_id: boot.video_id,
			ytcfg: boot.ytcfg,
			continuation: boot.continuation,
			next_poll_at: None,
			queue: VecDeque::new(),
		});
		Ok(())
	}

	async fn disconnect(&mut self) -> Result<(), TransportError> {
		if self.connected.is_some() {
			tracing::info!("[youtube.transport] отключение от стрима");
			self.connected = None;
		}
		Ok(())
	}

	async fn send(&mut self, text: &str) -> Result<(), TransportError> {
		tracing::debug!(len = text.len(), "[youtube.transport] send вызван");
		// Future (авторизация): innertube-отправка требует OAuth-куки.
		tracing::error!("[youtube.transport] отправка не поддерживается до фазы авторизации");
		Err(TransportError::Unsupported)
	}

	async fn next_event(&mut self) -> Option<ChatEvent> {
		loop {
			// Нет состояния — поток завершён: хаб перезапустит транспорт.
			let state = self.connected.as_mut()?;

			// Пейсинг: пауза до дедлайна — РОВНО timeoutMs из ответа.
			// Disconnect из хаба при этом задержится не более чем на
			// timeoutMs (≈5–10 c) — приемлемо (план Task 22).
			if let Some(deadline) = state.next_poll_at {
				let now = Instant::now();
				if deadline > now {
					let delay = deadline - now;
					tracing::debug!(
						delay_ms = delay.as_millis() as u64,
						"[youtube.transport] пауза до следующего poll"
					);
					tokio::time::sleep(delay).await;
				}
			}

			// Выдаём накопленную страницу перед следующим poll.
			if let Some(event) = state.queue.pop_front() {
				return Some(event);
			}

			// Клиент есть всегда в connected-фазе (connect гарантирует);
			// borrow полей раздельный — http и connected независимы.
			let http = self.http.as_ref().expect("клиент собран в connected-фазе");
			let outcome = match Self::poll(http, state).await {
				Ok(outcome) => outcome,
				Err(err) => {
					tracing::error!("[youtube.transport] ошибка polling: {err}");
					self.connected = None;
					return None;
				}
			};

			match outcome {
				PollOutcome::Events => continue,
				PollOutcome::Ended => {
					tracing::info!("[youtube.transport] стрим завершён (пустой continuations)");
					self.connected = None;
					return None;
				}
				PollOutcome::InvalidContinuation => {
					tracing::warn!("[youtube.transport] повторный bootstrap");
					let target = state.target.clone();
					match bootstrap(&target, http).await {
						Ok(fresh) => {
							state.target = target;
							state.video_id = fresh.video_id;
							state.ytcfg = fresh.ytcfg;
							state.continuation = fresh.continuation;
							state.next_poll_at = None;
						}
						Err(err) => {
							tracing::warn!(
								"[youtube.transport] повторный bootstrap не удался: {err} — поток завершён"
							);
							self.connected = None;
							return None;
						}
					}
				}
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const CHAT_TEXT: &str = include_str!("tests/fixtures/chat-text.json");
	const CHAT_EMOJI: &str = include_str!("tests/fixtures/chat-emoji.json");
	const CHAT_SUPERCHAT: &str = include_str!("tests/fixtures/chat-superchat.json");
	const CHAT_STICKER: &str = include_str!("tests/fixtures/chat-sticker.json");
	const CHAT_MEMBERSHIP: &str = include_str!("tests/fixtures/chat-membership.json");
	const CHAT_END: &str = include_str!("tests/fixtures/chat-end.json");

	fn parse_action(raw: &str) -> LiveChatAction {
		serde_json::from_str(raw).expect("фикстура валидна")
	}

	fn message_of(event: &ChatEvent) -> (&str, &str) {
		let ChatEvent::Message(message) = event else {
			panic!("ожидали Message");
		};
		(message.channel(), message.text())
	}

	fn system_of(event: &ChatEvent) -> String {
		let ChatEvent::System { text, .. } = event else {
			panic!("ожидали System");
		};
		text.clone()
	}

	#[test]
	fn text_action_maps_to_message_with_channel_id() {
		let event = map_action(&parse_action(CHAT_TEXT), "dQw4w9WgXcQ").expect("событие");

		let (channel, text) = message_of(&event);
		assert_eq!(channel, "dQw4w9WgXcQ", "channel_id = videoId");
		assert_eq!(text, "привет чат :)");

		let ChatEvent::Message(message) = &event else {
			unreachable!()
		};
		assert_eq!(message.platform(), Platform::YouTube);
		assert_eq!(message.author().display, "Иван");
		assert_eq!(message.channel_id(), Some("dQw4w9WgXcQ"));
	}

	#[test]
	fn emoji_runs_become_native_annotations_with_urls() {
		let event = map_action(&parse_action(CHAT_EMOJI), "vid").expect("событие");
		let ChatEvent::Message(message) = &event else {
			panic!("ожидали Message");
		};

		assert_eq!(
			message.text(),
			"смайл :party: конец",
			"заместитель в тексте"
		);
		let native = message.emotes();
		assert_eq!(native.len(), 1, "одна аннотация");
		assert_eq!((native[0].start, native[0].end), (6, 13));
		assert_eq!(
			native[0].url.as_deref(),
			Some("https://yt3.ggpht.com/big.png"),
			"последний thumbnail — самый крупный"
		);
	}

	#[test]
	fn superchat_maps_to_structured_event() {
		// Task 20: суперчат — структурированная сумма с цветом уровня.
		let event = map_action(&parse_action(CHAT_SUPERCHAT), "vid").expect("событие");
		let ChatEvent::SuperChat {
			author,
			amount,
			text,
			color,
			..
		} = &event
		else {
			panic!("ожидали SuperChat: {event:?}");
		};
		assert_eq!(author.display, "Щедрый");
		assert_eq!(amount, "500,00 ₽");
		assert_eq!(text, "за отличный стрим!");
		// 500 ₽ ≈ 5.6 USD → зелёный уровень.
		assert_eq!(*color, 0x43A047);
	}

	#[test]
	fn sticker_maps_to_structured_event_without_text() {
		let event = map_action(&parse_action(CHAT_STICKER), "vid").expect("событие");
		let ChatEvent::SuperChat {
			amount,
			text,
			color,
			..
		} = &event
		else {
			panic!("ожидали SuperChat: {event:?}");
		};
		assert_eq!(amount, "20,00 ₽");
		assert_eq!(text, "", "стикер без сообщения");
		// 20 ₽ ≈ 0.2 USD → синий уровень.
		assert_eq!(*color, 0x1E88E5);
	}

	#[test]
	fn text_message_carries_renderer_id_and_badges() {
		// Task 20: renderer id и headerBadges попадают в доменную модель.
		let event = map_action(&parse_action(CHAT_TEXT), "vid").expect("событие");
		let ChatEvent::Message(message) = &event else {
			panic!("ожидали Message");
		};
		assert_eq!(message.id(), Some("msg-1"));
		assert_eq!(
			message.author().badges,
			vec![crate::chat::models::Badge::of_kind(
				crate::chat::models::BadgeKind::Moderator
			)],
			"фикстура: бейдж модератора"
		);
	}

	#[test]
	fn membership_maps_to_system() {
		let event = map_action(&parse_action(CHAT_MEMBERSHIP), "vid").expect("событие");
		let text = system_of(&event);
		assert!(text.contains("присоединился к спонсорам"), "{text}");
	}

	#[test]
	fn empty_action_is_skipped_with_warn() {
		let action: LiveChatAction = serde_json::from_str("{}").expect("фикстура");
		assert!(
			map_action(&action, "vid").is_none(),
			"пустое действие → None"
		);
	}

	#[test]
	fn end_page_has_no_next_token() {
		let response: LiveChatResponse = serde_json::from_str(CHAT_END).expect("фикстура");
		let chat = response.chat().expect("секция чата есть");
		assert!(chat.next().is_none(), "пустой continuations → Ended");
	}

	#[test]
	fn init_error_is_reported_without_panic() {
		// Task 12: неудачная сборка клиента — состояние ошибки, не паника:
		// connect даёт Err вместо expect в tokio-задаче связи.
		let mut transport = YouTubeChatTransport {
			http: None,
			init_error: Some("тест-сборки".to_owned()),
			connected: None,
		};
		let err = futures::executor::block_on(transport.connect("dQw4w9WgXcQ")).unwrap_err();
		assert!(matches!(err, TransportError::Connection(_)));
	}

	#[tokio::test]
	async fn send_is_unsupported_in_read_only_mvp() {
		let mut transport = YouTubeChatTransport::with_client(reqwest::Client::new());
		let err = transport.send("привет").await.unwrap_err();
		assert!(matches!(err, TransportError::Unsupported));
	}

	#[tokio::test]
	async fn connect_rejects_double_connection_state() {
		// Без сети: connected-состояние ставится вручную — проверяем
		// контракт «уже подключён», как у остальных адаптеров.
		let mut transport = YouTubeChatTransport::with_client(reqwest::Client::new());
		transport.connected = Some(Connected {
			target: YoutubeTarget::VideoId("dQw4w9WgXcQ".to_owned()),
			video_id: "dQw4w9WgXcQ".to_owned(),
			ytcfg: Ytcfg::default(),
			continuation: "x".to_owned(),
			next_poll_at: None,
			queue: VecDeque::new(),
		});

		let err = transport.connect("dQw4w9WgXcQ").await.unwrap_err();
		assert!(matches!(err, TransportError::AlreadyConnected(_)));
	}
}
