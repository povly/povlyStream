//! Вью-модели UI: вкладки-фильтры и утилиты отображения.

use crate::state::ChatMessageView;
use crate::ui::platforms::{LinkState, Platform};
use rust_i18n::t;

/// Активная вкладка-фильтр списка сообщений. Enum, а не `Option<Platform>`:
/// «Все» — отдельное осмысленное состояние, матч исчерпывающий.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
	All,
	Channel(Platform),
}

impl Tab {
	/// Показывать ли сообщение платформы `platform` на этой вкладке.
	pub fn matches(self, platform: Platform) -> bool {
		match self {
			Tab::All => true,
			Tab::Channel(active) => active == platform,
		}
	}

	/// Текст вкладки.
	pub fn label(self) -> String {
		match self {
			// Локализация (запрос 2026-12-22): хардкод «Все» не переводился.
			Tab::All => t!("tabs.all").to_string(),
			Tab::Channel(platform) => platform.label().to_owned(),
		}
	}
}

/// Упоминание ли это зрителя (запрос 2026-12-22): токен `@nick`,
/// возможно с висячей пунктуацией (`,.` и т.п.), сравнение без
/// регистра. Пустой ник — никогда не упоминание (чтобы пустая
/// настройка не подсвечивала весь чат). Чистая функция — тесты ниже.
pub fn is_mention_token(token: &str, nick: &str) -> bool {
	let nick = nick.trim();
	if nick.is_empty() {
		return false;
	}
	let mut word = token.trim_matches(|c: char| c.is_whitespace() || c.is_ascii_punctuation());
	if let Some(stripped) = word.strip_prefix('@') {
		word = stripped;
	}
	// После среза пунктуации токен может опустеть («@», «!») —
	// пустое слово ником быть не может.
	!word.is_empty() && word.eq_ignore_ascii_case(nick)
}

/// Принадлежит ли сообщение этому зрителю (карточка, Task 19): по user id
/// (точно), до узнавания id — по логину без регистра. Системные строки
/// вызывающий отсекает до вызова. Чистая функция — покрывается тестами.
pub fn message_belongs_to_viewer(
	message: &crate::state::ChatMessageView,
	viewer_id: Option<&str>,
	viewer_login: &str,
) -> bool {
	if let (Some(viewer_id), Some(author_id)) = (viewer_id, message.author_id.as_deref()) {
		return viewer_id == author_id;
	}
	!viewer_login.is_empty() && message.author_login.eq_ignore_ascii_case(viewer_login)
}

/// Тон точки статуса на канальной вкладке. Чистое перечисление: маппинг
/// в цвета активной темы — в рендере (`ui/main.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DotTone {
	/// Связь установлена — зелёная точка.
	Online,
	/// Устанавливается — жёлтая точка.
	Progress,
	/// Завершается — красная точка.
	Ending,
}

/// Точка статуса канальной вкладки (запрос 2026-12-23): жёлтая =
/// connecting, зелёная = online, красная = disconnecting. Offline —
/// вкладка скрыта целиком (`channel_tabs`), точка не нужна → `None`.
/// Чистая функция — покрывается тестами (Task 7).
pub fn status_dot(link: LinkState) -> Option<DotTone> {
	match link {
		LinkState::Online => Some(DotTone::Online),
		LinkState::Connecting => Some(DotTone::Progress),
		LinkState::Disconnecting => Some(DotTone::Ending),
		LinkState::Offline => None,
	}
}

/// Видимые вкладки-фильтры: «Все» (мультичат) — всегда; канальная
/// платформа — только пока её связь не Offline. Так при запуске виден
/// только мультичат, а бейджи зрителей не теряются (план
/// platform-connect-modal, Requirements Reconciliation).
pub fn channel_tabs(links: &[LinkState]) -> Vec<Tab> {
	let mut tabs = vec![Tab::All];
	tabs.extend(
		Platform::ALL
			.iter()
			.filter(|p| links[p.index()] != LinkState::Offline)
			.map(|p| Tab::Channel(*p)),
	);
	tabs
}

/// Запись истории карточки зрителя после схлопывания дубликатов.
#[derive(Debug, Clone)]
pub struct HistoryEntry {
	/// Свежий экземпляр из группы одинаковых сообщений.
	pub message: std::sync::Arc<crate::state::ChatMessageView>,
	/// Сколько одинаковых сообщений схлопнуто (≥ 1).
	pub count: usize,
}

/// Схлопывание дубликатов в истории карточки зрителя (запрос
/// 2026-12-23: боты постят одну строку десятки раз). Одинаковый текст
/// одного автора (после trim) — одна запись со счётчиком; показывается
/// свежий экземпляр (вход отсортирован «свежие сверху»). Чистая
/// функция — тесты ниже.
pub fn dedupe_history(
	history: &[std::sync::Arc<crate::state::ChatMessageView>],
) -> Vec<HistoryEntry> {
	let mut entries: Vec<HistoryEntry> = Vec::new();
	for message in history {
		let text = message.text.trim();
		let seen = entries.iter_mut().find(|e| {
			e.message.author_login == message.author_login && e.message.text.trim() == text
		});
		match seen {
			Some(entry) => entry.count += 1,
			None => entries.push(HistoryEntry {
				message: message.clone(),
				count: 1,
			}),
		}
	}
	entries
}

/// Похоже ли имя на бота (запрос 2026-12-23: «по нику bot... бывает
/// bot или Bot большой»): регистронезависимый поиск «bot» в логине
/// или отображаемом имени. Эвристика только для метки 🤖, не для
/// логики. Чистая функция — тесты ниже.
pub fn is_bot_author(login: &str, display: &str) -> bool {
	login.to_lowercase().contains("bot") || display.to_lowercase().contains("bot")
}

/// Видима ли строка в чате (запрос 2026-12-24 «не показывать бота»):
/// при включённой настройке строки ботов (nightbot, streamelements и
/// т.п. — «bot» в логине/имени) прячутся целиком. Системные строки и
/// эхо (автор пуст) остаются. Чистая функция — тесты ниже.
pub fn chat_row_visible(message: &ChatMessageView, hide_bots: bool) -> bool {
	!(hide_bots && is_bot_author(&message.author_login, &message.author))
}

/// Индексы видимых строк (вкладка + скрытие ботов) — **единственный**
/// источник фильтрации: и синхронизация счётчика скроллера (ui/main),
/// и построение строк (chat_panel) обязаны считать по одной функции —
/// рассинхрон = паника индексов в row-билдере (репорт 2026-12-24:
/// клик по вкладке с включённым «скрывать ботов» ронял приложение).
pub fn visible_indices(
	snapshot: &[std::sync::Arc<ChatMessageView>],
	tab: Tab,
	hide_bots: bool,
) -> Vec<usize> {
	snapshot
		.iter()
		.enumerate()
		.filter(|(_, m)| tab.matches(m.platform) && chat_row_visible(m, hide_bots))
		.map(|(ix, _)| ix)
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::state::ChatMessageView;

	fn row(login: &str, id: Option<&str>) -> ChatMessageView {
		ChatMessageView {
			id: 1,
			platform: Platform::Twitch,
			channel: String::new(),
			author: "Viewer".to_owned(),
			author_login: login.to_owned(),
			author_id: id.map(|s| s.to_owned()),
			color: None,
			text: "текст".to_owned(),
			native_emotes: Vec::new(),
			segments: Vec::new(),
			time: "10:00".to_owned(),
			system: false,
			accent: false,
			message_id: None,
			badges: Vec::new(),
			superchat: None,
			highlights: Vec::new(),
			reply: None,
		}
	}

	#[test]
	fn chat_row_visible_hides_only_bots() {
		// Запрос 2026-12-24 «не показывать бота»: строки с «bot» в
		// логине/имени прячутся; люди и системные (пустой автор) — нет.
		let bot = row("nightbot", Some("1"));
		let human = row("viewer", Some("2"));
		let mut system = row("", None);
		system.system = true;
		assert!(!chat_row_visible(&bot, true), "бот скрыт");
		assert!(chat_row_visible(&human, true), "человек виден");
		assert!(chat_row_visible(&system, true), "система видна");
		assert!(chat_row_visible(&bot, false), "выключено — боты видны");
	}

	#[test]
	fn visible_indices_matches_row_filter() {
		// Репорт 2026-12-24 (паника «index out of bounds» при клике по
		// вкладке с включённым «скрывать ботов»): счётчик скроллера и
		// строки чата обязаны считать по одной функции — рассинхрон
		// фильтров недопустим.
		let human_twitch = row("viewer", Some("1"));
		let bot_twitch = row("nightbot", Some("2"));
		let human_youtube = {
			let mut m = row("yt_viewer", Some("3"));
			m.platform = Platform::YouTube;
			m
		};
		let snapshot = [
			std::sync::Arc::new(human_twitch),
			std::sync::Arc::new(bot_twitch),
			std::sync::Arc::new(human_youtube),
		];
		let with_bots = visible_indices(&snapshot, Tab::All, false);
		assert_eq!(with_bots, vec![0, 1, 2], "выключено — все строки");
		let without_bots = visible_indices(&snapshot, Tab::All, true);
		assert_eq!(without_bots, vec![0, 2], "бот скрыт, индексы — позиции снапшота");
		let youtube = visible_indices(&snapshot, Tab::Channel(Platform::YouTube), true);
		assert_eq!(youtube, vec![2], "вкладка + боты вместе");
	}

	#[test]
	fn channel_tabs_initially_only_multichat() {
		// План platform-connect-modal: при запуске (все Offline) видна
		// только вкладка «Все» — «изначально оставить только мультичат».
		let links = [LinkState::Offline; Platform::ALL.len()];
		assert_eq!(channel_tabs(&links), vec![Tab::All]);
	}

	#[test]
	fn channel_tabs_visible_while_link_active() {
		// Канальная вкладка видна в Connecting/Online/Disconnecting.
		let mut links = [LinkState::Offline; Platform::ALL.len()];
		links[Platform::Twitch.index()] = LinkState::Online;
		links[Platform::Kick.index()] = LinkState::Connecting;
		assert_eq!(
			channel_tabs(&links),
			vec![
				Tab::All,
				Tab::Channel(Platform::Twitch),
				Tab::Channel(Platform::Kick)
			]
		);
	}

	#[test]
	fn channel_tabs_hides_after_disconnect() {
		// Disconnecting вкладка ещё видна (красная точка), после
		// перехода в Offline — скрыта, остаётся только «Все».
		let mut links = [LinkState::Offline; Platform::ALL.len()];
		links[Platform::YouTube.index()] = LinkState::Disconnecting;
		assert!(channel_tabs(&links).contains(&Tab::Channel(Platform::YouTube)));
		links[Platform::YouTube.index()] = LinkState::Offline;
		assert_eq!(channel_tabs(&links), vec![Tab::All]);
	}

	#[test]
	fn status_dot_tones_match_link_state() {
		// Запрос 2026-12-23: yellow = connecting, green = online,
		// red = disconnecting; offline-вкладки скрыты — точки нет.
		assert_eq!(status_dot(LinkState::Online), Some(DotTone::Online));
		assert_eq!(status_dot(LinkState::Connecting), Some(DotTone::Progress));
		assert_eq!(status_dot(LinkState::Disconnecting), Some(DotTone::Ending));
		assert_eq!(status_dot(LinkState::Offline), None);
	}

	/// Сообщение с заданным текстом (для тестов дедупликации).
	fn row_with_text(login: &str, id: u64, text: &str) -> ChatMessageView {
		let mut m = row(login, Some(&id.to_string()));
		m.text = text.to_owned();
		m
	}

	#[test]
	fn dedupe_history_merges_duplicates_with_count() {
		// Task 13: 2 одинаковых строки бота → одна запись ×2;
		// показывается свежий экземпляр (вход «свежие сверху»).
		let fresh = std::sync::Arc::new(row_with_text("nightbot", 1, "!title"));
		let older = std::sync::Arc::new(row_with_text("nightbot", 2, "!title"));
		let other = std::sync::Arc::new(row_with_text("nightbot", 3, "привет"));
		let grouped = dedupe_history(&[fresh, older, other]);
		assert_eq!(grouped.len(), 2, "дубликат схлопнут");
		assert_eq!(grouped[0].count, 2);
		assert_eq!(grouped[0].message.id, 1, "свежий экземпляр первым");
		assert_eq!(grouped[1].count, 1);
	}

	#[test]
	fn dedupe_history_respects_trim_and_author() {
		// Trim по краям схлопывает; другой автор — не схлопывается;
		// регистр текста важен (дубликаты ботов байт-в-байт).
		let a = std::sync::Arc::new(row_with_text("bot", 1, "  !title  "));
		let b = std::sync::Arc::new(row_with_text("bot", 2, "!title"));
		let human = std::sync::Arc::new(row_with_text("povly", 3, "!title"));
		let caps = std::sync::Arc::new(row_with_text("bot", 4, "!TITLE"));
		let grouped = dedupe_history(&[a, b, human, caps]);
		assert_eq!(grouped.len(), 3, "trim схлопнул, автор/регистр разделили");
		assert_eq!(grouped[0].count, 2);
		assert_eq!(grouped[1].message.author_login, "povly");
		assert_eq!(grouped[2].count, 1);
	}

	#[test]
	fn is_bot_author_is_case_insensitive() {
		// Запрос 2026-12-23: «бывает bot или Bot большой».
		assert!(is_bot_author("nightbot", "Nightbot"));
		assert!(is_bot_author("bot", "Bot"));
		assert!(is_bot_author("someone", "BOT переводы"));
		assert!(!is_bot_author("povly", "Povly"));
	}

	#[test]
	fn viewer_matched_by_user_id_first() {
		// id точнее логина: совпал id — сообщение принадлежит зрителю,
		// даже если логин в карточке другой.
		assert!(message_belongs_to_viewer(
			&row("viewer", Some("42")),
			Some("42"),
			"другой"
		));
		assert!(!message_belongs_to_viewer(
			&row("viewer", Some("42")),
			Some("99"),
			"viewer"
		));
	}

	#[test]
	fn viewer_matched_by_login_when_id_missing() {
		assert!(message_belongs_to_viewer(
			&row("Viewer42", None),
			None,
			"viewer42"
		));
		// У зрителя id есть, у раннего сообщения ещё нет — fallback по логину.
		assert!(message_belongs_to_viewer(
			&row("Viewer42", None),
			Some("42"),
			"viewer42"
		));
		assert!(!message_belongs_to_viewer(
			&row("другой", None),
			None,
			"viewer42"
		));
		assert!(!message_belongs_to_viewer(&row("", None), None, ""));
	}

	#[test]
	fn mention_token_matches_nick_case_insensitive() {
		// Запрос 2026-12-22: @упоминания зрителя — без регистра, с @ или без.
		use super::is_mention_token;

		assert!(is_mention_token("@povly", "povly"));
		assert!(is_mention_token("@PovLy", "povly"), "регистр не важен");
		assert!(is_mention_token("povly", "povly"), "токен без @ — тоже ник");
	}

	#[test]
	fn mention_token_trims_trailing_punctuation() {
		// Запрос 2026-12-22: висячая пунктуация не ломает совпадение.
		use super::is_mention_token;

		assert!(is_mention_token("@povly,", "povly"), "запятая после ника");
		assert!(is_mention_token("@povly!", "povly"), "восклицательный знак");
		assert!(is_mention_token("@povly.", "povly"), "точка после ника");
	}

	#[test]
	fn mention_token_rejects_partial_and_empty_nick() {
		// Запрос 2026-12-22: частичное совпадение — не упоминание;
		// пустой/пробельный ник выключает подсветку полностью.
		use super::is_mention_token;

		assert!(!is_mention_token("@povlyfan", "povly"), "подстрока ника");
		assert!(!is_mention_token("@", "povly"), "голый @");
		assert!(!is_mention_token("@povly", ""), "пустой ник");
		assert!(!is_mention_token("@povly", "   "), "пробельный ник");
		assert!(!is_mention_token("не_ник", "povly"), "обычное слово");
	}

	#[test]
	fn mention_token_inside_word_is_not_a_mention() {
		// Запрос 2026-12-22: @в середине слова (email-подобное) — не упоминание:
		// слово-токен «mail@povly» не равно нику после среза пунктуации.
		use super::is_mention_token;

		assert!(!is_mention_token("mail@povly", "povly"));
	}

	#[test]
	fn tab_all_label_is_localized_not_raw_key() {
		// Запрос 2026-12-22: «Все» локализовано (tabs.all); сырой ключ
		// в метке — признак отсутствующей записи в локалях.
		let label = Tab::All.label();
		assert!(!label.is_empty(), "метка вкладки пуста");
		assert_ne!(label, "tabs.all", "ключ локализации не подставился");
		assert!(!Tab::Channel(Platform::Twitch).label().is_empty());
	}
}
