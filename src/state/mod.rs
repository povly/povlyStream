//! Состояние приложения: сообщения чата и статусы подключений.
//!
//! Живёт как GPUI-Entity (обновление только через `entity.update`,
//! что назначает перерисовку). Сетевой поток (хаб) пишет сюда через
//! UI-pump задачу — [`AppState::apply`] нормализует `ChatEvent`.

use gpui_kit::{Entity, Global};
use rust_i18n::t;

use crate::chat::models::{
	Badge, BadgeSet, ChatEvent, MessageHighlight, MessageParts, NativeEmote, ReplyContext,
	resolve_badge_image,
};
use crate::emotes::tokenize::{EmoteDictionary, MessageSegment, segment_with_native};
use crate::twitch::eventsub::SuspiciousStatus;
use crate::ui::platforms::{LinkState, Platform};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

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
	/// Логин канала (Task 18: маппинг логин→id при резолве бейджей
	/// истории; у эхо/демо строк пустой).
	pub channel: String,
	pub author: String,
	/// Логин автора (Twitch) — поиск профиля и истории в карточке (Task 19).
	pub author_login: String,
	/// user id автора — ключ статуса suspicious и точной истории карточки.
	pub author_id: Option<String>,
	/// Цвет автора от платформы (hex-строка "#RRGGBB"), если есть.
	pub color: Option<String>,
	/// Цвет ника автора, разобранный из hex при apply (H7): render не
	/// парсит строку и не гонит конверсию на каждый кадр. `None` —
	/// платформа цвет не отдала.
	pub nick_color: Option<gpui_kit::Hsla>,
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
	/// Акцент системной строки (Task 19): подарки/награды/пины Kick —
	/// цветом платформы вместо серого.
	pub accent: bool,
	/// Платформенный id сообщения (Task 17) — ключ MessageDeleted.
	pub message_id: Option<String>,
	/// Бейджи автора с картинками/тултипами, разрешёнными по кешу
	/// наборов платформы (Task 18); пусто у системных сообщений.
	/// Arc<Vec> — карточка зрителя берёт их без клона Vec на кадр
	/// (Ф3.10), а ленивый резолв картинок истории пишет через
	/// Arc::make_mut (внутренняя мутация при шаринге — клон).
	pub badges: std::sync::Arc<Vec<Badge>>,
	/// Плашка суперчата (Task 20): сумма + цвет уровня; `None` — обычная
	/// или системная строка.
	pub superchat: Option<SuperChatChip>,
	/// Заметные события строки (запрос 2026-12-21): подсветка + плашки
	/// справа наверху («Первое сообщение», «Возвращается», чир).
	pub highlights: Vec<MessageHighlight>,
	/// Цитата ответа (запрос 2026-12-24: реплай VK — строка над текстом,
	/// как в веб-чате VK); `None` — обычное сообщение.
	pub reply: Option<ReplyContext>,
}

impl ChatMessageView {
	/// Текущее время UTC «ЧЧ:ММ» — без chrono: арифметика по `SystemTime`.
	pub fn now_hhmm() -> String {
		let secs = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.map_or(0, |d| d.as_secs());
		let minutes_total = secs / 60;
		let hh = (minutes_total / 60) % 24;
		let mm = minutes_total % 60;
		format!("{hh:02}:{mm:02}")
	}
}

/// Плашка суперчата (Task 20): сумма + цвет уровня YouTube.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuperChatChip {
	pub amount: String,
	pub color: u32,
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
	/// Статусы подключений по `Platform::ALL`.
	pub links: [LinkState; Platform::ALL.len()],
	/// Статусы стримов по `Platform::ALL` (Task 14); `None` — платформа
	/// не сообщала (например, YouTube иннертубом live-статус не отдаёт).
	pub live: [Option<StreamStatus>; Platform::ALL.len()],
	/// Словарь смайлов для токенизации при рендере. Пустой до завершения
	/// фоновой загрузки глобальных наборов (`emotes::bootstrap_dictionary`).
	pub emote_dictionary: EmoteDictionary,
	/// Журнал сообщений — единственное хранилище истории, read-only
	/// для рендера: тот берёт `Rc`-клон указателя (без клона сообщений,
	/// Task 15.4). Мутации — через `Rc::make_mut` (copy-on-write): пока
	/// прошлый кадр держит старый снапшот, копируется вектор указателей
	/// (~24 КБ на 3000 строк), а не сами сообщения; после отпускания —
	/// работа in-place, ноль копий. Раньше журнал и снапшот жили
	/// раздельно, и каждый push делал глубокий клон всей истории
	/// (строки/сегменты/бейджи × 3000) — аллокационный шум на живом
	/// канале. Элементы `Arc`: история карточки зрителя и редкие правки
	/// (словарь, бейджи) клонируют указатель, полная строка — только при
	/// мутации (`Arc::make_mut`).
	pub snapshot: Rc<Vec<Arc<ChatMessageView>>>,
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
	/// Каналы GoodGame, чей числовой channel_id уже в очереди канальных
	/// наборов (план goodgame-chat, Task B1; дедуп, чтобы не спамить
	/// очередь на каждом сообщении).
	gg_channel_ids: HashSet<String>,
	/// Статусы «подозрительных» зрителей Twitch из EventSub (Task 18):
	/// флаги Twitch (low-trust, ban evasion, bans в связанных каналах).
	/// Ключ — Twitch user id; заполняется pump'ом EventSub-задачи.
	suspicious: HashMap<String, SuspiciousStatus>,
	/// Глобальные наборы бейджей Twitch (Task 18, `chat/badges/global`).
	badge_sets_global: Vec<BadgeSet>,
	/// Канальные наборы бейджей Twitch (Task 18,
	/// `chat/badges/broadcaster`); перекрывают глобальные. Ключ —
	/// Twitch user id канала.
	badge_sets_channel: HashMap<String, Vec<BadgeSet>>,
	/// Живой каталог сезонных бейджей (запрос 2026-12-21): скачан с
	/// трекера при старте сессии; пусто — офлайн, работает встроенный
	/// срез (`badges_catalog::resolve`).
	runtime_badges: crate::twitch::badges_catalog::Catalog,
}

impl AppState {
	pub fn new() -> Self {
		tracing::info!("[app.state] состояние приложения создано");
		Self {
			links: [LinkState::Offline; Platform::ALL.len()],
			live: [None; Platform::ALL.len()],
			emote_dictionary: EmoteDictionary::empty(),
			snapshot: Rc::new(Vec::new()),
			next_message_id: 0,
			pruned_total: 0,
			twitch_channel_ids: HashMap::new(),
			pending_channel_ids: Vec::new(),
			gg_channel_ids: HashSet::new(),
			suspicious: HashMap::new(),
			badge_sets_global: Vec::new(),
			badge_sets_channel: HashMap::new(),
			runtime_badges: HashMap::new(),
		}
	}

	/// Мутируемый доступ к журналу (copy-on-write): пока прошлый кадр
	/// держит старый снапшот, `Rc::make_mut` клонирует вектор указателей
	/// (не сами сообщения); журнал никем больше не занят — работа
	/// in-place. Единственный способ получить `&mut` на журнал.
	fn journal_mut(&mut self) -> &mut Vec<Arc<ChatMessageView>> {
		Rc::make_mut(&mut self.snapshot)
	}

	/// Добавить строку в журнал и подрезать историю: батчевый prune с
	/// головы при превышении лимита (Task 15.6). Единственная точка
	/// вставки — инвариант «журнал не длиннее MAX_HISTORY» живёт здесь.
	fn push_message(&mut self, view: ChatMessageView) -> Arc<ChatMessageView> {
		let journal = self.journal_mut();
		// Plan Task 5: дуга наружу — созданная вьюха уходит в шину
		// оверлея (apply возвращает её pump'у) одновременно с журналом.
		let arc = Arc::new(view);
		journal.push(Arc::clone(&arc));
		if journal.len() > MAX_HISTORY {
			let excess = journal.len() - MAX_HISTORY;
			journal.drain(0..excess);
			self.pruned_total += excess;
			tracing::debug!(
				dropped = excess,
				total_dropped = self.pruned_total,
				"[app.state] история подрезана до {MAX_HISTORY}"
			);
		}
		arc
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

		for message in Rc::make_mut(&mut self.snapshot) {
			// Редкая операция (словарь меняется один-два раза за сессию):
			// строка клонируется, только если её держит прошлый кадр.
			let message = Arc::make_mut(message);
			message.segments = segment_with_native(
				&self.emote_dictionary,
				&message.text,
				&message.native_emotes,
			);
		}
		tracing::debug!(
			count = self.snapshot.len(),
			"[app.state] сегменты истории пересобраны"
		);
	}

	/// Добавить сообщение: токенизация здесь — один раз на сообщение
	/// (render отрисовывает готовые сегменты). Параметры — плоский DTO
	/// истории; рос сверх порога clippy на бейджах (Task 18) — гасим
	/// точечно до потенциального рефакторинга параметров (Task 22).
	#[allow(clippy::too_many_arguments)]
	pub fn push_view(
		&mut self,
		platform: Platform,
		channel: String,
		author: String,
		author_login: String,
		author_id: Option<String>,
		color: Option<String>,
		text: String,
		system: bool,
		accent: bool,
		native_emotes: Vec<NativeEmote>,
		badges: Vec<Badge>,
		highlights: Vec<MessageHighlight>,
		message_id: Option<String>,
		reply: Option<ReplyContext>,
	) -> Arc<ChatMessageView> {
		let segments = segment_with_native(&self.emote_dictionary, &text, &native_emotes);
		// id из отдельного счётчика: после prune длина вектора уникальности
		// не гарантирует (Task 15.6).
		let id = self.next_message_id;
		self.next_message_id += 1;
		self.push_message(ChatMessageView {
			id,
			platform,
			channel,
			author,
			author_login,
			author_id,
			nick_color: color
				.as_deref()
				.and_then(crate::chat::models::parse_hex_color)
				.map(|hex| gpui_kit::Hsla::from(gpui_kit::rgb(hex))),
			color,
			text,
			native_emotes,
			segments,
			time: ChatMessageView::now_hhmm(),
			system,
			accent,
			badges: badges.into(),
			superchat: None,
			highlights,
			message_id,
			reply,
		})
	}

	/// Сколько сообщений удалено с головы за всё время — дельта нужна
	/// скроллеру для splice-синхронизации (Task 15.6).
	pub fn pruned_total(&self) -> usize {
		self.pruned_total
	}

	/// JSON-снимок состояния для отладки (Ф9.1): журнал сообщений и
	/// метаданные — пользователь присылает файл из «Настроек →
	/// Диагностика», когда «не те данные». Сборка через `json!` БЕЗ
	/// derive Serialize: дамп — одноразовый путь, ripple derive по
	/// моделям чата не нужен. Секретов в state нет (токены живут в
	/// конфигах, не здесь) — файл безопасно отправлять для разбора.
	pub fn debug_dump(&self) -> serde_json::Value {
		let journal: Vec<serde_json::Value> = self
			.snapshot
			.iter()
			.map(|message| {
				serde_json::json!({
					"id": message.id,
					"platform": message.platform.label(),
					"channel": message.channel,
					"author_login": message.author_login,
					"author_display": message.author,
					"author_id": message.author_id.as_deref(),
					"color": message.color.as_deref(),
					"text": message.text,
					"message_id": message.message_id.as_deref(),
					"badges": message
						.badges
						.iter()
						.map(|badge| {
							serde_json::json!({
								"kind": badge.kind.to_string(),
								"image_url":
									badge.image.as_ref().map(|image| image.url.as_str()),
								"image_title":
									badge.image.as_ref().map(|image| image.title.as_str()),
								"version": badge.version,
								"months": badge.months,
							})
						})
						.collect::<Vec<_>>(),
					"highlights": message
						.highlights
						.iter()
						.map(Self::highlight_tag)
						.collect::<Vec<_>>(),
					"has_reply": message.reply.is_some(),
					"reply_nick": message
						.reply
						.as_ref()
						.map(|reply| reply.author.as_str()),
					"native_emotes_count": message.native_emotes.len(),
				})
			})
			.collect();

		// Статусы связей по всем платформам (метки — как в UI) и счётчики
		// метаданных: урезанная история и карта suspicious важны для
		// разборов «почему строка пропала».
		let links: serde_json::Map<String, serde_json::Value> = Platform::ALL
			.iter()
			.copied()
			.map(|platform| {
				(
					platform.label().to_owned(),
					serde_json::Value::String(self.links[platform.index()].label()),
				)
			})
			.collect();

		serde_json::json!({
			"journal": journal,
			"total": self.snapshot.len(),
			"pruned_total": self.pruned_total,
			"links": links,
			"suspicious_count": self.suspicious.len(),
			"generated_at": std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.map_or(0, |d| d.as_secs()),
		})
	}

	/// Стабильные теги highlight'ов для дампа (Ф9.1): машинные строки,
	/// не локализованные плашки чата — дамп grep'ает разработчик.
	fn highlight_tag(highlight: &MessageHighlight) -> String {
		match highlight {
			MessageHighlight::FirstMessage => "first_message".to_owned(),
			MessageHighlight::ReturningChatter => "returning_chatter".to_owned(),
			MessageHighlight::Cheer { bits } => format!("cheer:{bits}"),
			MessageHighlight::Reward => "reward".to_owned(),
		}
	}

	/// Строка суперчата (Task 20): автор, плашка суммы с цветом уровня
	/// и текст сообщения. Структура идёт отдельным полем вью `superchat`:
	/// рендер строит плашку вместо серой системной строки.
	#[allow(clippy::too_many_arguments)]
	pub fn push_superchat(
		&mut self,
		platform: Platform,
		channel: String,
		author: String,
		author_login: String,
		author_id: Option<String>,
		text: String,
		amount: String,
		color: u32,
	) -> Arc<ChatMessageView> {
		let segments = segment_with_native(&self.emote_dictionary, &text, &[]);
		let id = self.next_message_id;
		self.next_message_id += 1;
		tracing::debug!(
			platform = platform.label(),
			amount = %amount,
			"[app.state] суперчат в состояние"
		);
		let view = ChatMessageView {
			id,
			platform,
			channel,
			author,
			author_login,
			author_id,
			color: None,
			nick_color: None,
			text,
			native_emotes: Vec::new(),
			segments,
			time: ChatMessageView::now_hhmm(),
			system: false,
			accent: true,
			message_id: None,
			badges: Vec::new().into(),
			superchat: Some(SuperChatChip { amount, color }),
			highlights: Vec::new(),
			reply: None,
		};
		self.push_message(view)
	}

	/// Забрать каналы, чей Twitch user id узнан впервые (Task 15.7):
	/// pump по ним фоново грузит канальные наборы смайлов.
	pub fn take_pending_channel_ids(&mut self) -> Vec<String> {
		std::mem::take(&mut self.pending_channel_ids)
	}

	/// Глобальные наборы бейджей Twitch (Task 18): приходят из pump'а
	/// после загрузки Helix; история перевычисляет картинки бейджей.
	pub fn set_global_badges(&mut self, sets: Vec<BadgeSet>) {
		tracing::debug!(
			count = sets.len(),
			"[app.state] глобальные наборы бейджей загружены"
		);
		self.badge_sets_global = sets;
		self.resolve_history_badges();
	}

	/// Канальный набор бейджей Twitch (Task 18); перекрывает глобальный.
	pub fn set_channel_badges(&mut self, channel_id: &str, sets: Vec<BadgeSet>) {
		tracing::debug!(
			channel_id,
			count = sets.len(),
			"[app.state] канальный набор бейджей загружен"
		);
		self.badge_sets_channel.insert(channel_id.to_owned(), sets);
		self.resolve_history_badges();
	}

	/// Живой каталог сезонных бейджей (для pump-гварда «уже скачан?»).
	pub fn runtime_badges(&self) -> &crate::twitch::badges_catalog::Catalog {
		&self.runtime_badges
	}

	/// Положить свежий скачанный каталог сезонных бейджей и «излечить»
	/// историю — картинки появляются и в старых строках (паттерн
	/// `set_emote_dictionary`, запрос 2026-12-21).
	pub fn set_runtime_badges(&mut self, catalog: crate::twitch::badges_catalog::Catalog) {
		self.runtime_badges = catalog;
		self.resolve_history_badges();
	}

	/// Разрешить картинки бейджей автора против кеша наборов (Task 18):
	/// канал — по channel_id (fallback — карта логин→id), затем
	/// глобальные. Возвращает число разрешённых картинок.
	fn resolve_author_badges(
		&self,
		badges: &mut [Badge],
		channel_id: Option<&str>,
		channel_login: &str,
	) -> usize {
		let channel_sets = channel_id
			.and_then(|id| self.badge_sets_channel.get(id))
			.or_else(|| {
				self.twitch_channel_ids
					.get(channel_login)
					.and_then(|id| self.badge_sets_channel.get(id))
			});
		let channel_sets: &[BadgeSet] = channel_sets.map_or(&[], Vec::as_slice);
		let mut resolved = 0usize;
		for badge in badges.iter_mut() {
			if badge.image.is_some() {
				continue;
			}
			let Some(version) = badge.version.as_deref() else {
				continue;
			};
			if let Some(image) = resolve_badge_image(
				channel_sets,
				&self.badge_sets_global,
				badge.kind.set_name(),
				version,
			)
			.or_else(|| {
				// Живой каталог трекера (запрос 2026-12-21): свежее
				// встроенного срезa.
				crate::twitch::badges_catalog::runtime_lookup(
					&self.runtime_badges,
					badge.kind.set_name(),
					version,
				)
			})
			.or_else(|| {
				// Сезонные/ивентовые бейджи без Helix: официальный CDN
				// URL из встроенного срезa (офлайн-фолбэк).
				crate::twitch::badges_catalog::resolve(badge.kind.set_name(), version)
			}) {
				badge.image = Some(image);
				resolved += 1;
			}
		}
		resolved
	}

	/// Пересобрать картинки бейджей истории (Task 18) — паттерн
	/// `set_emote_dictionary`: наборы пришли позже сообщений, старые
	/// строки тоже получают картинки. Резолвы считаются до записи,
	/// чтобы не пересекаться borrow'ами журнала.
	fn resolve_history_badges(&mut self) {
		struct BadgeFix {
			message_ix: usize,
			badge_ix: usize,
			image: crate::chat::models::BadgeImage,
		}
		if self.badge_sets_global.is_empty()
			&& self.badge_sets_channel.is_empty()
			&& self.runtime_badges.is_empty()
		{
			return;
		}
		let mut fixes = Vec::new();
		for (message_ix, message) in self.snapshot.iter().enumerate() {
			if message.platform != Platform::Twitch {
				continue;
			}
			let channel_sets = self
				.twitch_channel_ids
				.get(&message.channel)
				.and_then(|id| self.badge_sets_channel.get(id));
			let channel_sets: &[BadgeSet] = channel_sets.map_or(&[], Vec::as_slice);
			for (badge_ix, badge) in message.badges.iter().enumerate() {
				let Some(version) = badge.version.as_deref() else {
					continue;
				};
				if let Some(image) = resolve_badge_image(
					channel_sets,
					&self.badge_sets_global,
					badge.kind.set_name(),
					version,
				)
				.or_else(|| {
					crate::twitch::badges_catalog::runtime_lookup(
						&self.runtime_badges,
						badge.kind.set_name(),
						version,
					)
				})
				.or_else(|| crate::twitch::badges_catalog::resolve(badge.kind.set_name(), version))
				{
					fixes.push(BadgeFix {
						message_ix,
						badge_ix,
						image,
					});
				}
			}
		}
		if fixes.is_empty() {
			return;
		}
		let resolved = fixes.len();
		let journal = Rc::make_mut(&mut self.snapshot);
		for fix in fixes {
			// Ф3.10: бейджи во вьюхе за Arc<Vec> — внутренняя мутация
			// через make_mut (шаринг клонируется только при конфликте).
			let view = Arc::make_mut(&mut journal[fix.message_ix]);
			let badges = Arc::make_mut(&mut view.badges);
			badges[fix.badge_ix].image = Some(fix.image);
		}
		tracing::debug!(resolved, "[app.state] бейджи истории разрешены");
	}

	/// Лимит памяти статусов suspicious (Ф3.4): переполнение означает
	/// шторм/дрейф — вытесняем произвольную запись (HashMap без
	/// порядка; деградация безопасная).
	const SUSPICIOUS_CAP: usize = 1000;

	/// Обновить статус suspicious зрителя (событие EventSub, Task 18).
	/// Вызывается из pump-задачи; notify делает вызывающий.
	pub fn set_suspicious(&mut self, status: SuspiciousStatus) {
		tracing::debug!(
			user = %status.user_login,
			shared_bans = status.shared_ban_channels,
			"[app.state] статус suspicious обновлён"
		);
		// Ф3.4: cap — вытеснение произвольной записи при переполнении.
		if self.suspicious.len() >= Self::SUSPICIOUS_CAP
			&& !self.suspicious.contains_key(&status.user_id)
			&& let Some(oldest) = self.suspicious.keys().next().cloned()
		{
			self.suspicious.remove(&oldest);
		}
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

	/// Логины подключённых Twitch-каналов (ключи карты login → user id;
	/// канал попадает сюда, когда от него пришло первое сообщение).
	/// Фидбек 2026-12-22: упоминания @логин подсвечиваются автоматически —
	/// «свой ник» это логин канала, настраивать вручную не нужно.
	pub fn twitch_channel_logins(&self) -> Vec<String> {
		let mut logins: Vec<String> = self.twitch_channel_ids.keys().cloned().collect();
		logins.sort();
		logins
	}

	/// Применить событие хаба к состоянию. Логи отбраковки — WARN.
	pub fn apply(&mut self, event: ChatEvent) -> Vec<Arc<ChatMessageView>> {
		// Plan Task 5: созданные вьюхи — в шину оверлея (публикует pump;
		// статусные ветки вьюх не создают, но перечень единый на выходе).
		let mut created: Vec<Arc<ChatMessageView>> = Vec::new();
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

				// GoodGame: числовой channel_id из кадра — в очередь канальных
				// наборов (GG-смайлы, план goodgame-chat B1). BTTV/7TV/FFZ по
				// этому ключу получат 404 → пустой набор (штатный путь).
				if m.platform() == Platform::GoodGame
					&& let Some(channel_id) = m.channel_id()
					&& self.gg_channel_ids.insert(channel_id.to_owned())
				{
					self.pending_channel_ids.push(channel_id.to_owned());
					tracing::debug!(
						channel_id,
						"[app.state] GG-канал в очереди канальных наборов"
					);
				}

				// H7: разборка owned-сообщения move'ом (после очередей
				// каналов) — клоны badges/to_vec в apply больше не нужны.
				let parts = MessageParts::from(m);
				let mut author_badges = parts.badges;
				if parts.platform == Platform::Twitch && !author_badges.is_empty() {
					let resolved = self.resolve_author_badges(
						&mut author_badges,
						parts.channel_id.as_deref(),
						&parts.channel,
					);
					if resolved > 0 {
						tracing::debug!(resolved, "[app.state] картинки бейджей разрешены");
					}
				}

				// Хайлайты сообщения (запрос 2026-12-21, уточнение): только
				// платформенный сигнал — Twitch-теги first-msg («за всё время
				// ни разу не писал в канал»), returning-chatter, bits.
				// Локальная детекция по сессии убрана: постоянные зрители
				// помечались «первым сообщением» после каждого перезапуска.
				let highlights = parts.highlights;
				if !highlights.is_empty() {
					tracing::debug!(
						platform = parts.platform.label(),
						count = highlights.len(),
						"[app.state] хайлайты сообщения"
					);
				}

				created.push(self.push_view(
					parts.platform,
					parts.channel,
					parts.author_display,
					parts.author_login,
					Some(parts.author_id),
					parts.color,
					parts.text,
					false,
					false,
					parts.emotes,
					author_badges,
					highlights,
					// Task 17: платформенный id — ключ реального удаления
					// (Twitch CLEARMSG, Kick MessageDeleted) — сразу в вьюху.
					parts.id,
					parts.reply,
				));
			}
			ChatEvent::System {
				platform,
				channel,
				text,
				accent,
			} => {
				tracing::debug!(
					platform = platform.label(),
					accent,
					"[app.state] системное сообщение"
				);
				created.push(self.push_view(
					platform,
					channel.clone(),
					String::new(),
					String::new(),
					None,
					None,
					text.clone(),
					true,
					accent,
					Vec::new(),
					Vec::new(),
					Vec::new(),
					None,
					None,
				));
			}
			ChatEvent::SuperChat {
				platform,
				channel,
				author,
				amount,
				text,
				color,
			} => {
				// Task 20: структурированный суперчат — автор + плашка
				// суммы с цветом уровня YouTube.
				created.push(self.push_superchat(
					platform,
					channel.clone(),
					author.display_name().to_owned(),
					author.login.clone(),
					Some(author.id.clone()),
					text.clone(),
					amount.clone(),
					color,
				));
			}
			ChatEvent::Connected { platform, channel } => {
				tracing::info!("[app.state] связь онлайн: {}#{}", platform.label(), channel);
				self.links[platform.index()] = LinkState::Online;
			}
			ChatEvent::Ended { platform, channel } => {
				// Конец стрима платформы: причина отключения видна в чате.
				// Статусы связи не трогаем — `Disconnected` придёт от хаба.
				tracing::debug!(
					platform = platform.label(),
					channel = %channel,
					"[app.state] стрим завершён"
				);
				created.push(self.push_view(
					platform,
					channel.clone(),
					String::new(),
					String::new(),
					None,
					None,
					t!("state.stream_ended").to_string(),
					true,
					false,
					Vec::new(),
					Vec::new(),
					Vec::new(),
					None,
					None,
				));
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
				let before = self.snapshot.len();
				Rc::make_mut(&mut self.snapshot).retain(|m| {
					!(m.platform == platform
						&& m.message_id.as_deref() == Some(message_id.as_str()))
				});
				if self.snapshot.len() != before {
					tracing::debug!(
						removed = before - self.snapshot.len(),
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
				self.live[platform.index()] = Some(StreamStatus { live, viewers });
			}
		}
		created
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::chat::models::{Author, ChatMessage, MessageHighlight};
	use crate::twitch::eventsub::SuspiciousStatus;

	#[test]
	fn suspicious_map_is_capped() {
		// Ф3.4: переполнение карты вытесняет записи — память ограничена
		// даже при шторме EventSub-статусов.
		let mut app_state = AppState::new();
		for i in 0..1001 {
			app_state.set_suspicious(SuspiciousStatus {
				user_id: format!("user-{i}"),
				user_login: format!("user{i}"),
				user_name: format!("User{i}"),
				broadcaster_login: "povly".to_owned(),
				low_trust_status: "active_monitoring".to_owned(),
				types: Vec::new(),
				shared_ban_channels: 0,
				ban_evasion_evaluation: String::new(),
				message_text: None,
			});
		}
		assert!(
			app_state.suspicious.len() <= AppState::SUSPICIOUS_CAP,
			"размер ≤ cap: {}",
			app_state.suspicious.len()
		);
		assert!(
			app_state.suspicious.contains_key("user-1000"),
			"последняя запись жива"
		);
	}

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
		app_state.apply(ChatEvent::Message(
			ChatMessage::new(Platform::Kick, "xqc", author.clone(), "удаляй меня")
				.unwrap()
				.with_id("uuid-1"),
		));
		app_state.apply(ChatEvent::Message(
			ChatMessage::new(Platform::Twitch, "povly", author, "не трогай меня").unwrap(),
		));
		assert_eq!(
			app_state
				.snapshot
				.last()
				.and_then(|m| m.message_id.as_deref()),
			None,
			"Twitch без id — message_id пуст"
		);
		let before = app_state.snapshot.len();

		app_state.apply(ChatEvent::MessageDeleted {
			platform: Platform::Kick,
			channel: "xqc".to_owned(),
			message_id: "uuid-1".to_owned(),
		});

		assert!(app_state.snapshot.len() < before, "сообщение исчезло");
		assert!(
			app_state
				.snapshot
				.iter()
				.all(|m| m.message_id.as_deref() != Some("uuid-1")),
			"удалённое не остаётся в истории"
		);
	}

	#[test]
	fn runtime_catalog_heals_history_without_helix() {
		// Запрос 2026-12-21 (автоматизация): живой каталог приходит
		// позже сообщений и без Helix-токена — сезонный бейдж получает
		// картинку и в истории, и в новых сообщениях. Набор НЕ из
		// встроенного срезa: иначе резолвился бы сразу, до фетча.
		let mut app_state = AppState::new();
		let author = Author {
			id: "42".to_owned(),
			login: "viewer".to_owned(),
			display: "Viewer".to_owned(),
			badges: vec![crate::chat::models::Badge {
				kind: crate::chat::models::BadgeKind::Other("test-seasonal-badge".to_owned()),
				version: Some("1".to_owned()),
				months: None,
				image: None,
			}],
			color: None,
		};
		app_state.apply(ChatEvent::Message(
			ChatMessage::new(Platform::Twitch, "povly", author, "с сезонным бейджем").unwrap(),
		));
		assert!(
			app_state.snapshot.last().unwrap().badges[0].image.is_none(),
			"до скачивания живого каталога картинки нет"
		);

		let mut catalog = crate::twitch::badges_catalog::Catalog::new();
		catalog.insert(
			"test-seasonal-badge".to_owned(),
			[(
				"1".to_owned(),
				"https://static-cdn.jtvnw.net/badges/v1/3ff668be-59a3-4e3e-96af-e6b2908b3171/3"
					.to_owned(),
			)]
			.into_iter()
			.collect(),
		);
		app_state.set_runtime_badges(catalog);

		let image = app_state.snapshot.last().unwrap().badges[0]
			.image
			.as_ref()
			.expect("история излечена живым каталогом");
		assert!(image.url.contains("3ff668be"));
		assert_eq!(image.title, "Test Seasonal Badge");
	}

	#[test]
	fn first_message_highlight_comes_only_from_platform() {
		// Запрос 2026-12-21 (уточнение): «первое сообщение» — только
		// платформенный сигнал Twitch (тег first-msg=1: зритель за всё
		// время ни разу не писал в канал). Локальная детекция по сессии
		// убрана — постоянные зрители помечались после каждого
		// перезапуска приложения.
		let mut app_state = AppState::new();
		let author = crate::chat::models::Author {
			id: "42".to_owned(),
			login: "viewer".to_owned(),
			display: "Viewer".to_owned(),
			badges: Vec::new(),
			color: None,
		};

		app_state.apply(ChatEvent::Message(
			ChatMessage::new(
				Platform::Twitch,
				"povly",
				author.clone(),
				"просто сообщение",
			)
			.unwrap(),
		));
		assert!(
			app_state.snapshot[0].highlights.is_empty(),
			"без платформенного тега плашки нет — сессия не помечает"
		);

		// Платформенный хайлайт проходит во вью без изменений.
		app_state.apply(ChatEvent::Message(
			ChatMessage::new(Platform::Twitch, "povly", author, "первый раз за всё время")
				.unwrap()
				.with_highlights(vec![MessageHighlight::FirstMessage]),
		));
		assert_eq!(
			app_state.snapshot[1].highlights,
			vec![MessageHighlight::FirstMessage],
			"тег платформы доходит до рендера"
		);
	}

	#[test]
	fn platform_status_updates_live_and_keeps_links() {
		// Task 14/16: PlatformStatus пишет live-измерение, не трогая
		// состояние подключения (чат онлайн — стрим офлайн).
		let mut app_state = AppState::new();
		app_state.apply(ChatEvent::Connected {
			platform: Platform::Kick,
			channel: "xqc".to_owned(),
		});
		app_state.apply(ChatEvent::PlatformStatus {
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

		app_state.apply(ChatEvent::PlatformStatus {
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

	#[test]
	fn stream_ended_adds_system_message_and_keeps_links() {
		// Конец стрима: пользователь видит причину отключения системной
		// строкой; статусы связи не меняются — `Disconnected` придёт от хаба.
		let mut app_state = AppState::new();
		app_state.apply(ChatEvent::Connected {
			platform: Platform::YouTube,
			channel: "dQw4w9WgXcQ".to_owned(),
		});
		app_state.apply(ChatEvent::Ended {
			platform: Platform::YouTube,
			channel: "dQw4w9WgXcQ".to_owned(),
		});

		let last = app_state.snapshot.last().expect("сообщение добавлено");
		assert!(last.system, "терминальное — системное сообщение");
		assert!(!last.accent, "без акцента — как обычная системная строка");
		assert_eq!(
			last.text,
			t!("state.stream_ended"),
			"текст причины отключения"
		);
		assert_eq!(
			app_state.links[Platform::YouTube.index()],
			LinkState::Online,
			"статусы связи не меняются"
		);
	}

	#[test]
	fn snapshot_is_stable_while_journal_grows() {
		// COW-журнал: Rc-снапшот, взятый прошлым «кадром», мёртв для
		// последующих мутаций — рендер всегда видит целостную историю,
		// новые строки появляются только в свежем снапшоте.
		let mut app_state = AppState::new();
		let author = Author {
			id: "1".to_owned(),
			login: "viewer".to_owned(),
			display: String::new(),
			badges: Vec::new(),
			color: None,
		};
		app_state.apply(ChatEvent::Message(
			ChatMessage::new(Platform::Twitch, "povly", author.clone(), "первое").unwrap(),
		));
		let old = Rc::clone(&app_state.snapshot);
		app_state.apply(ChatEvent::Message(
			ChatMessage::new(Platform::Twitch, "povly", author, "второе").unwrap(),
		));

		assert_eq!(old.len(), 1, "прошлый кадр не видит новых строк");
		assert_eq!(old[0].text, "первое", "старый снапшот не мутируется");
		assert_eq!(app_state.snapshot.len(), 2, "свежий снапшот растёт");
		assert_eq!(app_state.snapshot[1].text, "второе");
	}

	#[test]
	fn debug_dump_contains_journal_and_meta() {
		// Ф9.3: дамп собирается из фактической структуры ChatMessageView —
		// у Kick-строки с бейджами все поля на месте, метаданные согласованы
		// с журналом (total, pruned_total, статусы связей).
		let mut app_state = AppState::new();
		let author = Author {
			id: "42".to_owned(),
			login: "subuser".to_owned(),
			display: "SubUser".to_owned(),
			badges: vec![sub_badge("12")],
			color: None,
		};
		app_state.apply(ChatEvent::Message(
			ChatMessage::new(Platform::Kick, "xqc", author, "привет")
				.unwrap()
				.with_highlights(vec![MessageHighlight::FirstMessage]),
		));
		app_state.apply(ChatEvent::Message(
			ChatMessage::new(
				Platform::Twitch,
				"povly",
				Author {
					id: "7".to_owned(),
					login: "viewer".to_owned(),
					display: String::new(),
					badges: Vec::new(),
					color: None,
				},
				"и тебе",
			)
			.unwrap(),
		));

		let dump = app_state.debug_dump();
		let journal = dump["journal"].as_array().expect("журнал в дампе");
		assert_eq!(journal.len(), 2, "оба сообщения в дампе");
		let first = &journal[0];
		assert_eq!(first["platform"], "Kick", "платформа — метка");
		assert_eq!(first["text"], "привет", "текст целиком");
		let badges = first["badges"].as_array().expect("бейджи в дампе");
		assert!(!badges.is_empty(), "бейджи автора не пусты");
		assert_eq!(badges[0]["kind"], "subscriber", "тип бейджа — Display");
		assert_eq!(first["highlights"][0], "first_message", "тег highlight'а");
		assert_eq!(dump["total"], 2, "метаданные: всего строк");
		assert_eq!(dump["pruned_total"], 0, "метаданные: урезано с головы");
		assert!(
			dump["links"]
				.as_object()
				.is_some_and(|links| links.values().all(|state| state.is_string())),
			"статусы всех платформ — строки"
		);
	}

	fn sub_badge(version: &str) -> crate::chat::models::Badge {
		crate::chat::models::Badge {
			kind: crate::chat::models::BadgeKind::Subscriber,
			version: Some(version.to_owned()),
			months: None,
			image: None,
		}
	}

	#[test]
	fn badges_resolve_on_arrival_and_history_heals() {
		// Task 18: наборы пришли позже сообщений — картинки появляются
		// и в истории (паттерн set_emote_dictionary).
		use crate::chat::models::{BadgeSet, BadgeVersion};

		let mut app_state = AppState::new();
		let author = Author {
			id: "42".to_owned(),
			login: "subuser".to_owned(),
			display: "SubUser".to_owned(),
			badges: vec![sub_badge("12")],
			color: None,
		};
		app_state.apply(ChatEvent::Message(
			ChatMessage::new(Platform::Twitch, "povly", author, "привет")
				.unwrap()
				.with_channel_id("111"),
		));
		assert!(
			app_state
				.snapshot
				.last()
				.and_then(|m| m.badges.first())
				.and_then(|b| b.image.as_ref())
				.is_none(),
			"до загрузки наборов картинки нет"
		);

		let sets = vec![BadgeSet {
			set_id: "subscriber".to_owned(),
			versions: vec![BadgeVersion {
				id: "12".to_owned(),
				url: "https://cdn/sub/12/2".to_owned(),
				title: "Subscriber (Tier 2)".to_owned(),
			}],
		}];
		app_state.set_channel_badges("111", sets);

		let badge = &app_state.snapshot.last().expect("сообщение есть").badges[0];
		let image = badge.image.as_ref().expect("история излечена");
		assert_eq!(image.url, "https://cdn/sub/12/2");
		assert_eq!(image.title, "Subscriber (Tier 2)");
	}
}
