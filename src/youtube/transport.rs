//! `YouTubeChatTransport` — адаптер порта `ChatTransport` на innertube
//! (Task 22; протокол — `docs/integrations.md` §3.1).
//!
//! Один транспорт = одно подключение к одному стриму (контракт порта).
//! MVP — чтение без токена: bootstrap по нормализованному вводу →
//! polling `POST youtubei/v1/live_chat/get_live_chat` с паузой
//! **ровно `timeoutMs`** из ответа — темпом управляет сервер YouTube;
//! быстрее опускаться нельзя (блокировки/капчи).
//!
//! Жизненный цикл (требования Task 22 + фикс переподключения):
//! - пустой `continuations` → `Ended` (терминальное событие) затем `None`
//!   — хаб завершает связь **без** переподключения;
//! - невалидный continuation (API-ошибка, нет `continuationContents`) →
//!   повторный bootstrap внутри транспорта; повторная неудача → `None`;
//! - временная ошибка poll (сеть/разбор) → in-place retry с паузой
//!   1с → 2с → 4с (бюджет 3 попытки); исчерпание → `None` (дальше хаб
//!   со своим backoff);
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

/// Лимит подряд невалидных continuation: после стольких re-bootstrap
/// без успешного poll связь закрывается (блокировка/капча — не сеть,
/// повторный вход бесполезен). Инъецируется в тесты параметром.
const MAX_REBOOTSTRAP_STREAK: u32 = 3;

/// Политика in-place retry временных ошибок poll (сеть/разбор): пауза
/// удваивается от `initial_ms` с потолком `max_ms`, бюджет — `max_attempts`
/// попыток подряд. Успешный poll сбрасывает счётчик; исчерпание бюджета
/// закрывает связь (дальше хаб со своим backoff). Инъецируется транспортом
/// для тестов (сокращённый бюджет/паузы).
#[derive(Debug, Clone, Copy)]
struct RetryPolicy {
	initial_ms: u64,
	max_ms: u64,
	max_attempts: u32,
}

impl Default for RetryPolicy {
	fn default() -> Self {
		Self {
			initial_ms: 1000,
			max_ms: 4000,
			max_attempts: 3,
		}
	}
}

impl RetryPolicy {
	/// Пауза перед попыткой `attempt` (нумерация с 1): при дефолте
	/// 1с → 2с → 4с; `None` — бюджет исчерпан, связь не восстанавливать.
	fn next_delay(&self, attempt: u32) -> Option<Duration> {
		if attempt == 0 || attempt > self.max_attempts {
			return None;
		}
		let mut delay = self.initial_ms;
		for _ in 1..attempt {
			delay = delay.saturating_mul(2).min(self.max_ms);
		}
		Some(Duration::from_millis(delay.min(self.max_ms)))
	}
}

/// Лимит памяти дедупликации: последних N id сообщений (B7) — как у VK.
const SEEN_IDS_CAP: usize = 512;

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
	/// B7: недавно виденные id сообщений — дедуп пересекающейся истории
	/// после re-bootstrap. Переживает re-bootstrap намеренно.
	seen_ids: VecDeque<String>,
	/// Подряд неудачных poll (временные ошибки): сброс при успехе,
	/// teardown по бюджету `RetryPolicy`.
	consecutive_poll_errors: u32,
	/// Подряд невалидных continuation (без успешного poll): сброс при
	/// успехе, teardown по лимиту `MAX_REBOOTSTRAP_STREAK` — иначе
	/// горячая петля при блокировке/капче (re-bootstrap + мгновенный
	/// poll без паузы).
	rebootstrap_streak: u32,
	/// Последний `timeoutMs` сервера — пауза перед poll после
	/// re-bootstrap (дефолт 5000 мс).
	last_timeout_ms: u64,
}

impl Connected {
	/// Успешный poll: счётчики ошибок сброшены — связь считается здоровой
	/// (бюджеты retry и re-bootstrap начинаются заново).
	fn note_poll_success(&mut self) {
		self.consecutive_poll_errors = 0;
		self.rebootstrap_streak = 0;
	}

	/// Невалидный continuation: инкремент стрика. `true` — re-bootstrap
	/// в пределах лимита; `false` — лимит достигнут, связь пора закрыть.
	fn note_invalid_continuation(&mut self, max_streak: u32) -> bool {
		self.rebootstrap_streak += 1;
		self.rebootstrap_streak < max_streak
	}

	/// Re-bootstrap удался: пауза перед следующим poll — последний
	/// `timeoutMs` сервера (не 0), иначе мгновенный poll при блокировке
	/// даёт горячую петлю.
	fn note_rebootstrapped(&mut self) {
		self.next_poll_at = Some(Instant::now() + Duration::from_millis(self.last_timeout_ms));
	}
}

/// Адаптер чата YouTube на innertube.
pub struct YouTubeChatTransport {
	http: Option<reqwest::Client>,
	/// Ошибка сборки клиента (Task 12): транспорт в состоянии ошибки —
	/// connect() сразу даёт Err вместо паники в tokio-задаче связи.
	init_error: Option<String>,
	connected: Option<Connected>,
	/// Политика retry временных ошибок poll (инъекция для тестов).
	poll_policy: RetryPolicy,
}

impl YouTubeChatTransport {
	/// Сборка HTTP-клиента YouTube: UA приложения + таймаут 15 с.
	/// Инфаллибельная: вызывающий решает, что делать при ошибке TLS.
	/// Ф4.7: прод-фабрика берёт общий клиент из HttpGlobal.app; функция
	/// остаётся для `new()` (паттерн порта) и тестов.
	pub fn build_http_client() -> Result<reqwest::Client, reqwest::Error> {
		crate::infrastructure::http::client_builder().build()
	}

	/// Своя сборка клиента с UA приложения (паттерн порта; прод —
	/// with_client, Ф4.7). Инфаллибельный (Task 12): при неудаче
	/// сборки TLS-клиента транспорт уходит в состояние ошибки, а не
	/// паникует внутри задачи связи.
	#[allow(dead_code)]
	pub fn new() -> Self {
		match Self::build_http_client() {
			Ok(http) => {
				tracing::debug!("[youtube.transport] транспорт создан");
				Self {
					http: Some(http),
					init_error: None,
					connected: None,
					poll_policy: RetryPolicy::default(),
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
					poll_policy: RetryPolicy::default(),
				}
			}
		}
	}

	/// Подменить HTTP-клиент (переиспользование общего из Composition Root).
	pub fn with_client(http: reqwest::Client) -> Self {
		tracing::debug!("[youtube.transport] транспорт создан (общий HTTP-клиент)");
		Self {
			http: Some(http),
			init_error: None,
			connected: None,
			poll_policy: RetryPolicy::default(),
		}
	}

	/// Инъекция политики retry (тесты: сокращённый бюджет/паузы) —
	/// вызывается из тестов модуля; вне тестов не используется.
	#[allow(dead_code)]
	fn with_poll_policy(http: reqwest::Client, poll_policy: RetryPolicy) -> Self {
		Self {
			http: Some(http),
			init_error: None,
			connected: None,
			poll_policy,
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

		let events = page_events(&chat.actions, &state.video_id, &mut state.seen_ids);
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
				// Запоминаем для паузы после re-bootstrap (не 0).
				state.last_timeout_ms = timeout_ms;
				tracing::debug!(
					timeout_ms,
					"[youtube.transport] следующий poll не раньше дедлайна"
				);
				Ok(PollOutcome::Events)
			}
			None => Ok(PollOutcome::Ended),
		}
	}

	/// Ветвление после временной ошибки poll (сеть/разбор): инкремент
	/// счётчика и решение по `RetryPolicy`. `Some(delay)` — пауза и
	/// продолжить (связь жива); `None` — бюджет исчерпан: связь закрыта
	/// (`connected = None`), дальше хаб со своим backoff.
	fn handle_poll_error(&mut self, err: &YoutubeError) -> Option<Duration> {
		let state = self.connected.as_mut()?;
		state.consecutive_poll_errors += 1;
		let decision = self.poll_policy.next_delay(state.consecutive_poll_errors);
		match decision {
			Some(delay) => {
				tracing::warn!(
					attempt = state.consecutive_poll_errors,
					delay_ms = delay.as_millis() as u64,
					%err,
					"[youtube.transport] временная ошибка poll — повторная попытка"
				);
			}
			None => {
				tracing::error!(
					attempts = state.consecutive_poll_errors,
					"[youtube.transport] бюджет retry исчерпан — связь закрыта: {err}"
				);
				self.connected = None;
			}
		}
		decision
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
			// B1: маркер отката — truncate принимает БАЙТЫ, а не символы;
			// обратный отсчёт по символам ранил кириллицу (паника на границе).
			let mark = content.len();
			content.push_str(&placeholder);
			let end = content.chars().count();
			match NativeEmote::new(emoji.emoji_id.clone(), start, end) {
				Ok(annotation) => native.push(annotation.with_url(url)),
				Err(err) => {
					tracing::warn!("[youtube.transport] аннотация эмодзи отбракована: {err}");
					// Аннотации нет — заместителя откатываем целиком: битый
					// смайл не оставляем текстом (поведение исходного кода;
					// комментарий ранее врал, описывая соседнюю ветку).
					content.truncate(mark);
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

/// Разобрать действия страницы в события с дедупликацией id (B7):
/// начальный continuation после re-bootstrap отдаёт историю,
/// пересекающуюся с уже выданной — повтор id отбрасывается. Вынесено
/// из poll для юнит-тестов без сети.
fn page_events(
	actions: &[LiveChatAction],
	video_id: &str,
	seen: &mut VecDeque<String>,
) -> VecDeque<ChatEvent> {
	let mut events = VecDeque::new();
	for action in actions {
		if let Some(event) = map_action(action, video_id) {
			if let ChatEvent::Message(message) = &event {
				if let Some(id) = message.id() {
					if !seen_new(seen, id) {
						tracing::debug!(id = %id, "[youtube.transport] дубликат id — пропущен");
						continue;
					}
				}
			}
			events.push_back(event);
		}
	}
	events
}

/// B7: первый раз виден id — запомнить и вернуть true. Кольцевой
/// буфер: переполнение выталкивает старейший (лимит памяти дедупа).
fn seen_new(seen: &mut VecDeque<String>, id: &str) -> bool {
	if seen.iter().any(|seen_id| seen_id == id) {
		return false;
	}
	if seen.len() >= SEEN_IDS_CAP {
		seen.pop_front();
	}
	seen.push_back(id.to_owned());
	true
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
			seen_ids: VecDeque::new(),
			consecutive_poll_errors: 0,
			rebootstrap_streak: 0,
			last_timeout_ms: 5000,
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
				// Временная ошибка: in-place retry — связь жива; бюджет
				// исчерпан → teardown внутри handle_poll_error (дальше хаб
				// со своим backoff).
				Err(err) => match self.handle_poll_error(&err) {
					Some(delay) => {
						tokio::time::sleep(delay).await;
						continue;
					}
					None => return None,
				},
			};

			match outcome {
				PollOutcome::Events => {
					state.note_poll_success();
					continue;
				}
				PollOutcome::Ended => {
					// Конец стрима: терминальное событие, затем закрытие
					// потока (`None` на следующем вызове). Хаб завершает
					// связь без переподключения — фабрика не вызывается.
					tracing::info!("[youtube.transport] стрим завершён (пустой continuations)");
					let video_id = state.video_id.clone();
					self.connected = None;
					return Some(ChatEvent::Ended {
						platform: Platform::YouTube,
						channel: video_id,
					});
				}
				PollOutcome::InvalidContinuation => {
					// Стрик невалидных continuation: лимит — teardown
					// (иначе горячая петля при блокировке/капче).
					if !state.note_invalid_continuation(MAX_REBOOTSTRAP_STREAK) {
						tracing::warn!(
							"[youtube.transport] continuation невалиден {} раз подряд — поток завершён",
							state.rebootstrap_streak
						);
						self.connected = None;
						return None;
					}
					tracing::warn!("[youtube.transport] повторный bootstrap");
					let target = state.target.clone();
					match bootstrap(&target, http).await {
						Ok(fresh) => {
							state.target = target;
							state.video_id = fresh.video_id;
							state.ytcfg = fresh.ytcfg;
							state.continuation = fresh.continuation;
							// Пауза перед следующим poll = последний
							// timeoutMs сервера, не 0.
							state.note_rebootstrapped();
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
	const CHAT_EMOJI_BAD: &str = include_str!("tests/fixtures/chat-emoji-bad-annotation.json");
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

	/// Connected-стейт без сети: общий вход для state-тестов.
	fn test_connected() -> Connected {
		Connected {
			target: YoutubeTarget::VideoId("dQw4w9WgXcQ".to_owned()),
			video_id: "dQw4w9WgXcQ".to_owned(),
			ytcfg: Ytcfg::default(),
			continuation: "x".to_owned(),
			next_poll_at: None,
			queue: VecDeque::new(),
			seen_ids: VecDeque::new(),
			consecutive_poll_errors: 0,
			rebootstrap_streak: 0,
			last_timeout_ms: 5000,
		}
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
			native[0].url_at(1),
			Some("https://yt3.ggpht.com/big.png"),
			"последний thumbnail — самый крупный"
		);
	}

	#[test]
	fn cyrillic_with_invalid_annotation_does_not_panic() {
		// B1: кириллица + невалидная аннотация (пустой emojiId при живой
		// картинке) — раньше паника «byte index is not a char boundary»,
		// обрывавшая tokio-задачу связи.
		let event = map_action(&parse_action(CHAT_EMOJI_BAD), "vid").expect("событие");
		let ChatEvent::Message(message) = &event else {
			panic!("ожидали Message");
		};

		assert_eq!(
			message.text(),
			"привет, чайник! конец",
			"битая аннотация откатывается целиком (truncate по байтовому маркеру)"
		);
		assert!(message.emotes().is_empty(), "аннотация отбракована");
	}

	#[test]
	fn repeated_id_after_rebootstrap_is_deduplicated() {
		// B7: история после re-bootstrap пересекается с уже выданной —
		// повтор строки с тем же id отбрасывается.
		let action = parse_action(CHAT_EMOJI);
		let mut seen = VecDeque::new();
		let first = page_events(std::slice::from_ref(&action), "vid", &mut seen);
		assert_eq!(first.len(), 1, "первый раз — событие выдаётся");
		let second = page_events(std::slice::from_ref(&action), "vid", &mut seen);
		assert!(second.is_empty(), "повтор id — дубликат отброшен");
		assert_eq!(seen.len(), 1, "seen-set хранит один id");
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
			poll_policy: RetryPolicy::default(),
		};
		let err = futures::executor::block_on(transport.connect("dQw4w9WgXcQ")).unwrap_err();
		assert!(matches!(err, TransportError::Connection(_)));
	}

	#[tokio::test]
	#[ignore = "живая сеть: инспекция формата бейджей/эмодзи YouTube (запуск вручную с --nocapture)"]
	async fn inspect_live_badge_shape() {
		let http = YouTubeChatTransport::build_http_client().unwrap();
		// Живой стрим с активными модераторами в чате.
		let boot = match bootstrap(&YoutubeTarget::VideoId("DkTy823qUas".to_owned()), &http).await {
			Ok(boot) => boot,
			Err(_) => bootstrap(&YoutubeTarget::VideoId("jfKfPfyJRdk".to_owned()), &http)
				.await
				.expect("второй живой стрим"),
		};
		println!("VIDEO_ID={}", boot.video_id);

		let body = serde_json::json!({
			"context": boot.ytcfg.context,
			"continuation": boot.continuation,
		});
		let response = http
			.post(LIVE_CHAT_URL)
			.header("User-Agent", BROWSER_UA)
			.header("Content-Type", "application/json")
			.json(&body)
			.send()
			.await
			.unwrap();
		let text = response.text().await.unwrap();
		println!("PAGE_LEN={}", text.len());

		for marker in ["liveChatAuthorBadgeRenderer", "\"emoji\"", "authorBadges"] {
			match text.find(marker) {
				Some(index) => {
					let start = index.saturating_sub(220);
					let end = (index + 780).min(text.len());
					println!("--- {marker} @{index}\n{}", &text[start..end]);
				}
				None => println!("--- {marker}: НЕ НАЙДЕНО"),
			}
		}
	}

	#[tokio::test]
	async fn send_is_unsupported_in_read_only_mvp() {
		let mut transport = YouTubeChatTransport::with_client(
			crate::infrastructure::http::client_builder()
				.build()
				.unwrap(),
		);
		let err = transport.send("привет").await.unwrap_err();
		assert!(matches!(err, TransportError::Unsupported));
	}

	#[tokio::test]
	async fn connect_rejects_double_connection_state() {
		// Без сети: connected-состояние ставится вручную — проверяем
		// контракт «уже подключён», как у остальных адаптеров.
		let mut transport = YouTubeChatTransport::with_client(
			crate::infrastructure::http::client_builder()
				.build()
				.unwrap(),
		);
		transport.connected = Some(test_connected());

		let err = transport.connect("dQw4w9WgXcQ").await.unwrap_err();
		assert!(matches!(err, TransportError::AlreadyConnected(_)));
	}

	#[test]
	fn retry_policy_doubles_delay_then_exhausts() {
		let policy = RetryPolicy::default();
		assert_eq!(policy.next_delay(1), Some(Duration::from_secs(1)));
		assert_eq!(policy.next_delay(2), Some(Duration::from_secs(2)));
		assert_eq!(policy.next_delay(3), Some(Duration::from_secs(4)));
		assert_eq!(policy.next_delay(4), None, "бюджет 3 попытки");
		assert_eq!(policy.next_delay(0), None, "нумерация с 1");
	}

	#[test]
	fn poll_success_resets_error_counter() {
		let mut state = test_connected();
		state.consecutive_poll_errors = 2;
		state.rebootstrap_streak = 1;
		state.note_poll_success();
		assert_eq!(state.consecutive_poll_errors, 0, "успех сбрасывает счётчик");
		assert_eq!(state.rebootstrap_streak, 0, "успех сбрасывает стрик");
	}

	#[test]
	fn rebootstrap_streak_increments_then_closes_at_limit() {
		let mut state = test_connected();
		assert!(
			state.note_invalid_continuation(MAX_REBOOTSTRAP_STREAK),
			"1-й невалидный — re-bootstrap разрешён"
		);
		assert_eq!(state.rebootstrap_streak, 1);
		assert!(
			state.note_invalid_continuation(MAX_REBOOTSTRAP_STREAK),
			"2-й невалидный — re-bootstrap разрешён"
		);
		assert_eq!(state.rebootstrap_streak, 2);
		assert!(
			!state.note_invalid_continuation(MAX_REBOOTSTRAP_STREAK),
			"3-й подряд — лимит, поток завершён"
		);
		assert_eq!(state.rebootstrap_streak, 3);
	}

	#[test]
	fn rebootstrap_pause_uses_last_server_timeout() {
		let mut state = test_connected();
		state.last_timeout_ms = 7000;

		let before = Instant::now();
		state.note_rebootstrapped();
		let after = Instant::now();

		let next = state.next_poll_at.expect("пауза выставлена");
		assert!(
			next - before >= Duration::from_millis(7000),
			"пауза не короче timeoutMs сервера"
		);
		assert!(
			next - after <= Duration::from_millis(7000),
			"пауза ровно timeoutMs (без лишнего)"
		);
	}

	#[tokio::test]
	async fn retry_budget_exhaustion_closes_link() {
		// Без сети: ошибки poll подсунуты напрямую — бюджет max_attempts=0
		// означает teardown на первой же ошибке (дальше хаб со своим
		// backoff), а не мгновенную горячую петлю.
		let mut transport = YouTubeChatTransport::with_poll_policy(
			crate::infrastructure::http::client_builder()
				.build()
				.unwrap(),
			RetryPolicy {
				max_attempts: 0,
				..RetryPolicy::default()
			},
		);
		transport.connected = Some(test_connected());

		let decision = transport.handle_poll_error(&YoutubeError::Network("тест".to_owned()));
		assert_eq!(decision, None, "бюджет 0 — попыток нет");
		assert!(transport.connected.is_none(), "связь закрыта");
	}

	#[tokio::test]
	async fn retry_policy_pauses_within_budget_then_closes() {
		// Дефолтный бюджет 3: три ошибки дают паузы (связь жива, connected
		// на месте), четвёртая — teardown. Паузы возвращает политика;
		// sleep делает только next_event, тест сеть не трогает.
		let mut transport = YouTubeChatTransport::with_client(
			crate::infrastructure::http::client_builder()
				.build()
				.unwrap(),
		);
		transport.connected = Some(test_connected());
		let err = YoutubeError::Network("тест".to_owned());

		assert_eq!(
			transport.handle_poll_error(&err),
			Some(Duration::from_secs(1))
		);
		assert_eq!(
			transport.handle_poll_error(&err),
			Some(Duration::from_secs(2))
		);
		assert_eq!(
			transport.handle_poll_error(&err),
			Some(Duration::from_secs(4))
		);
		assert!(
			transport.connected.is_some(),
			"бюджет не исчерпан — связь жива"
		);

		assert_eq!(transport.handle_poll_error(&err), None, "бюджет исчерпан");
		assert!(transport.connected.is_none(), "связь закрыта после бюджета");
	}
}
