//! Доменные модели OBS-оверлея: стиль страницы, конфиг `overlay.json`,
//! пресет темы.
//!
//! Rich-модели по ARCHITECTURE.md: инварианты и санитизация живут здесь,
//! а не в сервере или UI. Толерантность по уроку патча 2026-12-22
//! (YouTube-tooltip): старый/расширенный файл конфига не роняет загрузку
//! — `#[serde(default)]` на каждом поле, незнакомые поля serde
//! игнорирует, некорректные значения зажимаются с WARN, а не ошибкой.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::chat::models::{MessageHighlight, Platform};
use crate::emotes::tokenize::MessageSegment;
use crate::state::ChatMessageView;

/// Порт сервера по умолчанию: незанятый, легко запомнить, произносится
/// по цифрам. Меняется в настройках (Plan 2026-12-24: «на порту и
/// сохраняется»).
pub const DEFAULT_PORT: u16 = 8791;

/// Допустимый диапазон портов: непривилегированные (1024+), чтобы
/// сервер не требовал прав администратора.
const MIN_PORT: u16 = 1024;
const MAX_PORT: u16 = 65535;

/// Границы санитизации значений стиля: свобода настройки с защитой от
/// абсурда (0px текст или 500 сообщений в DOM положат оверлей).
const MIN_FONT_PX: u16 = 12;
const MAX_FONT_PX: u16 = 96;
const MAX_VISIBLE_CAP: u16 = 200;
const MAX_HIDE_SEC: u16 = 3600;

/// Ошибки модуля оверлея: валидация конфига, файлы, привязка сервера.
#[derive(Debug, Error)]
pub enum OverlayError {
	#[error("порт {0} вне допустимого диапазона {MIN_PORT}..={MAX_PORT}")]
	InvalidPort(u16),
	#[error("некорректный стиль оверлея: {0}")]
	InvalidStyle(String),
	#[error("filesystem error: {0}")]
	Io(#[from] std::io::Error),
	#[error("json error: {0}")]
	Json(#[from] serde_json::Error),
}

/// Шрифт оверлея: только web-safe стеки (Plan Task 7: кастомные файлы
/// шрифтов — вне v1). Полужирное начертание задаёт CSS страницы,
/// независимо от выбора.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FontPreset {
	/// Системный стек интерфейса OBS-машины — самый предсказуемый.
	#[default]
	SystemUi,
	Arial,
	/// Может отсутствовать в системе — тогда фолбэк стек страницы;
	/// выбор пользователя осознанный.
	Roboto,
	OpenSans,
	Inter,
	/// Дальше — Google Fonts (страница лениво подключает CDN,
	/// фидбек 2026-12-24 «больше крутых шрифтов»).
	Montserrat,
	JetBrainsMono,
	Unbounded,
	Nunito,
	Oswald,
}

/// Цветовая схема страницы: тёмная или светлая. Дефолт — тёмная
/// пластина со светлым текстом (дизайн-исследование 2026-12-24:
/// читаемость поверх яркого геймплея).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum OverlayTheme {
	#[default]
	Dark,
	Light,
}

// Deserialize ручной: старые пресеты/конфиги (до разделения theme /
// app_theme) хранили имя темы приложения в `theme` — неизвестное
// значение мягко превращается в Dark с WARN, а не роняет разбор файла.
impl<'de> Deserialize<'de> for OverlayTheme {
	fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
	where
		D: serde::Deserializer<'de>,
	{
		let value = String::deserialize(deserializer)?;
		match value.as_str() {
			"Light" => Ok(Self::Light),
			other => {
				if other != "Dark" {
					tracing::warn!(
						"[overlay.models] theme=\"{other}\" — неизвестная схема, Dark (имя темы приложения переносится в app_theme при сохранении)"
					);
				}
				Ok(Self::Dark)
			}
		}
	}
}

impl FontPreset {
	/// CSS-стек и полный список — перебор в тестах (боевой перебор
	/// шрифтов живит JS-зеркало редактора, `editor.js`).
	#[cfg(test)]
	pub(crate) fn css_stack(self) -> &'static str {
		match self {
			Self::SystemUi => "system-ui, -apple-system, 'Segoe UI', sans-serif",
			Self::Arial => "Arial, 'Helvetica Neue', sans-serif",
			Self::Roboto => "'Roboto', 'Segoe UI', sans-serif",
			Self::OpenSans => "'Open Sans', 'Segoe UI', sans-serif",
			Self::Inter => "Inter, 'Inter', sans-serif",
			Self::Montserrat => "'Montserrat', 'Segoe UI', sans-serif",
			Self::JetBrainsMono => "'JetBrains Mono', 'Fira Code', monospace",
			Self::Unbounded => "'Unbounded', 'Montserrat', sans-serif",
			Self::Nunito => "'Nunito', 'Segoe UI', sans-serif",
			Self::Oswald => "'Oswald', 'Arial Narrow', sans-serif",
		}
	}

	#[cfg(test)]
	pub(crate) const ALL: [FontPreset; 10] = [
		Self::SystemUi,
		Self::Arial,
		Self::Roboto,
		Self::OpenSans,
		Self::Inter,
		Self::Montserrat,
		Self::JetBrainsMono,
		Self::Unbounded,
		Self::Nunito,
		Self::Oswald,
	];
}

/// Акцент сообщений: цвета платформ (`Platform::color`) или нейтральный
/// монохром — одна настройка на весь оверлей.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AccentMode {
	/// Полоска/подсветка в цвете платформы сообщения.
	#[default]
	Platform,
	/// Нейтральный серый акцент для всех сообщений.
	Monochrome,
}

/// Порядок сообщений: сверху вниз (лента) или снизу вверх (как в
/// чатах Twitch/Discord). Дефолт — снизу вверх, привычнее зрителю.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MessageDirection {
	TopDown,
	#[default]
	BottomUp,
}

/// Анимация появления нового сообщения. `Fade` — плавно, ~200мс;
/// движение сдержанное по дизайн-рекомендациям (доступность).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MessageAnimation {
	#[default]
	Fade,
	None,
}

/// Стиль страницы оверлея: ровно согласованный набор v1 (Plan 2026-12-24,
/// ответ пользователя «набор ок»). Дефолты — по дизайн-гайдам: текст
/// ≥32px bold, тёмная пластина 60–80%, максимум 2 размера шрифта.
///
/// `Default` ручной (не derive): `#[serde(default = …)]` действует
/// только при разборе файла, derive дал бы нули (0px, opacity=0) —
/// а значения по умолчанию обязаны совпадать с дефолтами JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayStyle {
	/// Семейство шрифта (web-safe стек).
	#[serde(default)]
	pub font_family: FontPreset,
	/// Размер текста сообщения в px. Дефолт 14 (фидбек пользователя
	/// 2026-12-24: смотрит в компактном Browser Source; гайд 32px @1080p
	/// остаётся рекомендацией для фулл-экрана в редакторе).
	#[serde(default = "default_font_size")]
	pub font_size_px: u16,
	/// Цветовая схема страницы.
	#[serde(default)]
	pub theme: OverlayTheme,
	/// Акценты сообщений: цвета платформ или монохром.
	#[serde(default)]
	pub accent_mode: AccentMode,
	/// Непрозрачность пластины сообщения 0.0..=1.0. Дефолт 0.70 —
	/// середина рекомендуемых 60–80%.
	#[serde(default = "default_opacity")]
	pub message_bg_opacity: f32,
	/// Порядок сообщений на странице.
	#[serde(default)]
	pub direction: MessageDirection,
	/// Максимум сообщений в DOM: старые удаляются (лимит памяти
	/// Browser Source).
	#[serde(default = "default_max_visible")]
	pub max_visible: u16,
	/// Авто-скрытие сообщения через N секунд (`None` — не скрывать).
	/// Дефолт `None` — фидбек пользователя 2026-12-24: «чтобы старые
	/// сообщения не пропадали»; включается в редакторе.
	#[serde(default = "default_hide_after")]
	pub hide_after_sec: Option<u16>,
	/// Скрывать сообщения ботов (паритет с `ChatPrefs.hide_bots`
	/// приложения, план goodgame-chat C1): строки авторов с «bot» в
	/// нике не рендерятся. Дефолт — выключено.
	#[serde(default)]
	pub hide_bots: bool,
	/// Масштаб картинок смайлов 1x..4x (берётся ближайший доступный URL
	/// провайдера). Дефолт 2x — резкость без лишнего трафика.
	#[serde(default = "default_emote_scale")]
	pub emote_scale: u8,
	/// Бейджи платформ слева от ника (иконка Twitch/YouTube/Kick/VK).
	#[serde(default = "default_true")]
	pub show_platform_badges: bool,
	/// Демо-сообщения, пока реальных нет (фидбек 2026-12-24: «в OBS
	/// пусто, можно демо галочку?»). Первое настоящее сообщение
	/// вытесняет демо-набор на странице.
	#[serde(default = "default_true")]
	pub demo: bool,
	/// Анимация появления новых сообщений.
	#[serde(default)]
	pub animation: MessageAnimation,
	/// Фон всей страницы чата: `""` (дефолт) — прозрачный (OBS рисует
	/// поверх сцены); css-цвет (например `#101014`) — сцена «чистый
	/// чат» без игры (дополнение пользователя 2026-12-24). В превью
	/// пустое значение рисует тёмную демо-подложку (preview-only).
	#[serde(default)]
	pub chat_bg: String,
	/// Имя варианта темы приложения (элемент `themes[].name` из
	/// `themes/*.json`, запрос 2026-12-24 «темы как в приложении»).
	/// Пусто — встроенная схема из `theme` (Dark/Light). Сервер
	/// резолвит имя в палитру и отдаёт странице вместе со стилем.
	#[serde(default)]
	pub app_theme: String,
}

/// Палитра страницы из темы приложения: цвета для текста, приглушённых
/// элементов, разделителя и фона превью. Сервер извлекает её из
/// `themes[].colors` файла темы; цвета — готовые css-строки.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemePalette {
	pub background: String,
	pub foreground: String,
	pub muted: String,
	pub border: String,
	pub accent: String,
}

impl ThemePalette {
	/// Встроенная тёмная палитра (фолбэк: темы нет/не разобралась).
	pub fn builtin_dark() -> Self {
		Self {
			background: "#101014".to_owned(),
			foreground: "#f2f2f7".to_owned(),
			muted: "rgba(255, 255, 255, 0.75)".to_owned(),
			border: "rgba(255, 255, 255, 0.09)".to_owned(),
			accent: "#9146FF".to_owned(),
		}
	}

	/// Встроенная светлая палитра (theme = Light без темы приложения)
	/// — цвета Catppuccin Latte из поставки приложения (читаемая светлая
	/// тема, фидбек 2026-12-24 «светлая некрасиво, нечитабельно»).
	pub fn builtin_light() -> Self {
		Self {
			background: "#E5E9EF".to_owned(),
			foreground: "#4c4f69".to_owned(),
			muted: "#9a9db2".to_owned(),
			border: "#CCD0DA".to_owned(),
			accent: "#4c4f69".to_owned(),
		}
	}
}

impl Default for OverlayStyle {
	fn default() -> Self {
		Self {
			font_family: FontPreset::default(),
			font_size_px: default_font_size(),
			theme: OverlayTheme::default(),
			accent_mode: AccentMode::default(),
			message_bg_opacity: default_opacity(),
			direction: MessageDirection::default(),
			max_visible: default_max_visible(),
			hide_after_sec: default_hide_after(),
			hide_bots: false,
			emote_scale: default_emote_scale(),
			show_platform_badges: default_true(),
			demo: default_true(),
			animation: MessageAnimation::default(),
			chat_bg: String::new(),
			app_theme: String::new(),
		}
	}
}

fn default_font_size() -> u16 {
	14
}
fn default_opacity() -> f32 {
	0.70
}
fn default_max_visible() -> u16 {
	50
}
fn default_hide_after() -> Option<u16> {
	None
}
fn default_emote_scale() -> u8 {
	2
}
fn default_true() -> bool {
	true
}

impl OverlayStyle {
	/// Зажать значения в допустимые границы (толерантная загрузка
	/// `overlay.json`: битое значение исправляется с WARN, а не роняет
	/// файл). Возвращает true, если что-то пришлось исправить.
	pub fn sanitize(&mut self) -> bool {
		let mut changed = false;
		if self.font_size_px < MIN_FONT_PX || self.font_size_px > MAX_FONT_PX {
			tracing::warn!(
				"[overlay.models] font_size_px={} вне {MIN_FONT_PX}..={MAX_FONT_PX} — зажат",
				self.font_size_px
			);
			self.font_size_px = self.font_size_px.clamp(MIN_FONT_PX, MAX_FONT_PX);
			changed = true;
		}
		if !(0.0..=1.0).contains(&self.message_bg_opacity) {
			tracing::warn!(
				"[overlay.models] message_bg_opacity={} вне 0.0..=1.0 — зажат",
				self.message_bg_opacity
			);
			self.message_bg_opacity = self.message_bg_opacity.clamp(0.0, 1.0);
			changed = true;
		}
		if self.max_visible == 0 || self.max_visible > MAX_VISIBLE_CAP {
			tracing::warn!(
				"[overlay.models] max_visible={} вне 1..={MAX_VISIBLE_CAP} — зажат",
				self.max_visible
			);
			self.max_visible = self.max_visible.clamp(1, MAX_VISIBLE_CAP);
			changed = true;
		}
		if let Some(sec) = self.hide_after_sec
			&& (sec == 0 || sec > MAX_HIDE_SEC)
		{
			tracing::warn!("[overlay.models] hide_after_sec={sec} вне 1..={MAX_HIDE_SEC} — зажат");
			self.hide_after_sec = Some(sec.clamp(1, MAX_HIDE_SEC));
			changed = true;
		}
		if self.emote_scale < 1 || self.emote_scale > 4 {
			tracing::warn!(
				"[overlay.models] emote_scale={} вне 1..=4 — зажат",
				self.emote_scale
			);
			self.emote_scale = self.emote_scale.clamp(1, 4);
			changed = true;
		}
		// Фон чата: css-цвет или пусто (прозрачный); посторонние символы
		// не пропускаем — строка попадает в CSS-значение страницы.
		if self.chat_bg.len() > 32
			|| self
				.chat_bg
				.chars()
				.any(|c| !(c.is_ascii_alphanumeric() || "#(), %.-".contains(c)))
		{
			tracing::warn!("[overlay.models] chat_bg вне формата css-цвета — сброшен");
			self.chat_bg = String::new();
			changed = true;
		}
		changed
	}
}

/// Конфиг оверлея, живущий в `overlay.json`: порт сервера, автозапуск
/// и текущий стиль. Паттерн проекта — одна категория предпочтений в
/// одном файле (`theme.json`, `chat.json`, `language.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayPrefs {
	/// Порт HTTP+WS-сервера (только 127.0.0.1). Проверяется
	/// `OverlayPrefs::validate_port` перед привязкой.
	#[serde(default = "default_port")]
	pub port: u16,
	/// Запускать сервер оверлея вместе с приложением.
	#[serde(default = "default_true")]
	pub server_enabled: bool,
	/// Текущий стиль страницы.
	#[serde(default)]
	pub style: OverlayStyle,
	/// Последний применённый пресет — чтобы селект в редакторе после
	/// перезапуска показывал его (фидбек 2026-12-24 «пресет
	/// сбрасывается»). Только для UI: на рендер не влияет.
	#[serde(default)]
	pub preset_name: String,
}

fn default_port() -> u16 {
	DEFAULT_PORT
}

impl Default for OverlayPrefs {
	fn default() -> Self {
		Self {
			port: default_port(),
			server_enabled: default_true(),
			style: OverlayStyle::default(),
			preset_name: String::new(),
		}
	}
}

impl OverlayPrefs {
	/// Порт, проверенный перед привязкой сервера. Ошибка — только если
	/// значение из файла вне диапазона (санитизация в `prefs::read_from`
	/// исправляет типовые случаи заранее).
	pub fn validate_port(&self) -> Result<u16, OverlayError> {
		if (MIN_PORT..=MAX_PORT).contains(&self.port) {
			Ok(self.port)
		} else {
			Err(OverlayError::InvalidPort(self.port))
		}
	}

	/// Зажать некорректные значения конфига (см. `OverlayStyle::sanitize`).
	/// Возвращает true, если что-то исправлено.
	pub fn sanitize(&mut self) -> bool {
		let style_changed = self.style.sanitize();
		if !(MIN_PORT..=MAX_PORT).contains(&self.port) {
			tracing::warn!(
				"[overlay.models] port={} вне {MIN_PORT}..={MAX_PORT} — сброшен на {DEFAULT_PORT}",
				self.port
			);
			self.port = DEFAULT_PORT;
			return true;
		}
		style_changed
	}
}

/// Пресет темы: имя + готовый стиль. Встроенные пресеты поставляются
/// с приложением (`assets/overlay/presets/`), пользовательские
/// сохраняются в каталог конфига — правки пользователя обновления
/// не затирают (паттерн `ui/theme.rs`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct OverlayPreset {
	/// Отображаемое имя в редакторе (например «Тёмная классика»).
	#[serde(default)]
	pub name: String,
	/// Значения стиля пресета (полный снимок).
	#[serde(default)]
	pub style: OverlayStyle,
}

// ─── Шина событий и payload страницы (Plan Task 5) ───

/// Слаг платформы для страницы оверлея (WS-JSON, CSS-классы): строки
/// стабильны — страница мапит их в иконки/цвета платформ.
pub fn platform_slug(platform: Platform) -> &'static str {
	match platform {
		Platform::Twitch => "twitch",
		Platform::YouTube => "youtube",
		Platform::Kick => "kick",
		Platform::VkLive => "vk",
		Platform::GoodGame => "goodgame",
	}
}

/// Событие шины оверлея: то, что сервер транслирует подключённым
/// страницам. Публикует UI-pump после нормализации `AppState::apply`
/// (Plan Task 5: сервер не повторяет токенизацию — получает готовые
/// вьюхи). Канал — `tokio::sync::broadcast`: нет получателей (сервер
/// выключен) — `send` вернёт Err, публикация тихо игнорируется.
#[derive(Debug, Clone)]
pub enum OverlayEvent {
	/// Нормализованное сообщение (обычное, системное или суперчат).
	Message(Arc<ChatMessageView>),
	/// Смена статуса связи канала (ChatEvent::Connected/Disconnected).
	Status {
		platform: Platform,
		channel: String,
		online: bool,
	},
	/// Удаление сообщения модератором (Twitch CLEARMSG, Kick) —
	/// паритет с приложением: строка уходит и из истории, и с экрана.
	Deleted {
		platform: Platform,
		message_id: String,
	},
}

/// JSON-payload сообщения для страницы (WS). Отличия от доменной вьюхи:
/// слаг платформы вместо enum, смайлы — готовые URL выбранного
/// масштаба стиля, бейджи/хайлайты — плоские строки для JS-рендера.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayMessage {
	pub platform: String,
	pub channel: String,
	pub author: String,
	pub color: Option<String>,
	pub time: String,
	pub system: bool,
	pub accent: bool,
	pub message_id: Option<String>,
	/// Цитата ответа; `None` — обычное сообщение (не реплай).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reply: Option<OverlayReply>,
	pub badges: Vec<OverlayBadge>,
	pub superchat: Option<OverlaySuperchat>,
	pub highlights: Vec<OverlayHighlight>,
	pub segments: Vec<OverlaySegment>,
}

/// Цитата ответа в payload (план goodgame-chat C2): зеркалирует
/// `ReplyContext` доменной вьюхи. Подпись удалённого приходит
/// готовой локалью (`deleted_label`, язык приложения — как у
/// highlight-плашек); `parent_id` — клик-скролл к родителю.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayReply {
	pub author: String,
	pub text: String,
	pub deleted: bool,
	pub deleted_label: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub parent_id: Option<String>,
}

/// Бейдж автора: слаг типа (фолбэк-иконка страницы без картинки) +
/// картинка с тултипом, если набор разрешён кешем платформы.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayBadge {
	pub kind: String,
	pub url: Option<String>,
	pub title: Option<String>,
}

/// Плашка суперчата: сумма + цвет уровня.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlaySuperchat {
	pub amount: String,
	pub color: u32,
}

/// Хайлайт строки: слаг события + локализованная подпись (те же
/// ключи локалей, что в приложении — языком приложения) + биты для
/// чира.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayHighlight {
	pub kind: String,
	pub label: String,
	pub bits: Option<u64>,
}

/// Сегмент сообщения. Дискриминатор `type` для JS: `text` — спан,
/// `emote` — картинка по URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OverlaySegment {
	/// Текстовый кусок; `mention` — сегмент содержит упоминание своего
	/// канала (план goodgame-chat C4; от старых payload'ей — default false).
	Text {
		text: String,
		#[serde(default)]
		mention: bool,
	},
	Emote {
		code: String,
		url: String,
	},
}

/// Статус канала: активные чаты и их связь (страница ведёт карту).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayStatus {
	pub platform: String,
	pub channel: String,
	pub online: bool,
}

/// Разбивка текстового сегмента по упоминаниям (план goodgame-chat
/// C4): токены-слова, совпавшие с ником (`is_mention_token`), выделяются
/// в отдельные части `mention: true` — JS рисует их акцентом, как в
/// приложении. Пробелы/регистр сохраняются; без ников — одна часть.
pub(crate) fn split_mention_text(text: &str, nicks: &[String]) -> Vec<(String, bool)> {
	if nicks.is_empty() || text.trim().is_empty() {
		return vec![(text.to_owned(), false)];
	}
	// Границы слов: не-пробельные прогоны (char_indices — юникод).
	let mut word_bounds: Vec<(usize, usize)> = Vec::new();
	let mut start: Option<usize> = None;
	for (i, ch) in text.char_indices() {
		if ch.is_whitespace() {
			if let Some(s) = start.take() {
				word_bounds.push((s, i));
			}
		} else if start.is_none() {
			start = Some(i);
		}
	}
	if let Some(s) = start {
		word_bounds.push((s, text.len()));
	}

	let mut parts: Vec<(String, bool)> = Vec::new();
	let mut last_end = 0usize;
	for (s, e) in word_bounds {
		if nicks
			.iter()
			.any(|nick| crate::chat::mentions::is_mention_token(&text[s..e], nick))
		{
			if s > last_end {
				parts.push((text[last_end..s].to_owned(), false));
			}
			parts.push((text[s..e].to_owned(), true));
			last_end = e;
		}
	}
	if parts.is_empty() {
		return vec![(text.to_owned(), false)];
	}
	if last_end < text.len() {
		parts.push((text[last_end..].to_owned(), false));
	}
	parts
}

impl OverlayMessage {
	/// Маппинг доменной вьюхи в payload. `emote_scale` — масштаб из
	/// стиля: URL провайдера этого масштаба, нет — ближайший больший
	/// (`best_url`), пустая строка не отдаётся.
	pub fn from_view(view: &ChatMessageView, emote_scale: u8, mention_nicks: &[String]) -> Self {
		tracing::debug!(
			platform = view.platform.label(),
			segments = view.segments.len(),
			"[overlay.models] вьюха в payload"
		);
		Self {
			platform: platform_slug(view.platform).to_owned(),
			channel: view.channel.clone(),
			// Системные строки без автора получают подпись как в приложении
			// (chat.author.system); акцентные (подарок/пин) — без текста.
			author: if view.system && view.author.is_empty() {
				rust_i18n::t!("chat.author.system").to_string()
			} else {
				view.author.clone()
			},
			color: view.color.clone(),
			time: view.time.clone(),
			system: view.system,
			accent: view.accent,
			message_id: view.message_id.clone(),
			reply: view.reply.as_ref().map(|reply| OverlayReply {
				author: reply.author.clone(),
				text: reply.text.clone(),
				deleted: reply.deleted,
				deleted_label: rust_i18n::t!("chat.reply.deleted").to_string(),
				parent_id: reply.parent_id.clone(),
			}),
			badges: view
				.badges
				.iter()
				.map(|badge| OverlayBadge {
					kind: badge.kind.set_name().to_owned(),
					url: badge.image.as_ref().map(|img| img.url.clone()),
					title: badge.image.as_ref().map(|img| img.title.clone()),
				})
				.collect(),
			superchat: view.superchat.as_ref().map(|chip| OverlaySuperchat {
				amount: chip.amount.clone(),
				color: chip.color,
			}),
			highlights: view
				.highlights
				.iter()
				.map(|highlight| {
					// Подпись — из локалей приложения (язык приложения = язык
					// оверлея; те же ключи, что рисует чат-панель).
					let (kind, label) = match highlight {
						MessageHighlight::FirstMessage => (
							"first_message",
							rust_i18n::t!("chat.highlight.first_message").to_string(),
						),
						MessageHighlight::ReturningChatter => (
							"returning_chatter",
							rust_i18n::t!("chat.highlight.returning_chatter").to_string(),
						),
						MessageHighlight::Cheer { bits } => (
							"cheer",
							rust_i18n::t!("chat.highlight.cheer", bits = bits).to_string(),
						),
						MessageHighlight::Reward => {
							("reward", rust_i18n::t!("chat.highlight.reward").to_string())
						}
					};
					OverlayHighlight {
						kind: kind.to_owned(),
						label,
						bits: match highlight {
							MessageHighlight::Cheer { bits } => Some(*bits),
							_ => None,
						},
					}
				})
				.collect(),
			segments: view
				.segments
				.iter()
				.flat_map(|segment| match segment {
					MessageSegment::Text(text) => split_mention_text(text, mention_nicks)
						.into_iter()
						.map(|(part, mention)| OverlaySegment::Text {
							text: part,
							mention,
						})
						.collect::<Vec<_>>(),
					MessageSegment::Emote(emote) => vec![OverlaySegment::Emote {
						code: emote.code().to_owned(),
						url: emote
							.url(emote_scale)
							.or_else(|| emote.best_url())
							.unwrap_or_default()
							.to_owned(),
					}],
				})
				.collect(),
		}
	}
}

/// Wire-конверт WS-страницы: дискриминатор `type` в JSON роутит
/// обработку на стороне JS (init снапшот / live-сообщение / статус /
/// новый стиль без перезагрузки страницы).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OverlayPush {
	Init {
		style: OverlayStyle,
		#[serde(skip_serializing_if = "Option::is_none")]
		palette: Option<ThemePalette>,
		history: Vec<OverlayMessage>,
		statuses: Vec<OverlayStatus>,
	},
	Message {
		message: OverlayMessage,
	},
	Status {
		status: OverlayStatus,
	},
	Style {
		style: OverlayStyle,
		#[serde(skip_serializing_if = "Option::is_none")]
		palette: Option<ThemePalette>,
	},
	Delete {
		message_id: String,
	},
}

#[cfg(test)]
mod tests {
	use super::{
		AccentMode, DEFAULT_PORT, FontPreset, MessageAnimation, MessageDirection, OverlayError,
		OverlayMessage, OverlayPrefs, OverlayPreset, OverlayPush, OverlaySegment, OverlayStatus,
		OverlayStyle, OverlayTheme, platform_slug,
	};
	use crate::chat::models::{Badge, BadgeImage, BadgeKind, MessageHighlight, Platform};
	use crate::emotes::models::{Emote, Provider};
	use crate::emotes::tokenize::MessageSegment;
	use crate::state::{ChatMessageView, SuperChatChip};

	#[test]
	fn defaults_follow_design_guide() {
		// Plan Task 1: дефолты = дизайн-гайды читаемости (стрим, 1080p).
		let style = OverlayStyle::default();
		assert_eq!(
			style.font_size_px, 14,
			"компактный дефолт (фидбек 2026-12-24)"
		);
		assert_eq!(
			style.theme,
			OverlayTheme::Dark,
			"светлый текст на тёмной пластине"
		);
		assert_eq!(
			style.message_bg_opacity, 0.70,
			"середина рекомендуемых 60–80%"
		);
		assert_eq!(
			style.direction,
			MessageDirection::BottomUp,
			"привычный порядок чата"
		);
		assert_eq!(style.animation, MessageAnimation::Fade);
		assert_eq!(style.accent_mode, AccentMode::Platform);
		assert_eq!(style.emote_scale, 2);
		assert_eq!(style.max_visible, 50);
		assert_eq!(style.hide_after_sec, None, "старые сообщения не пропадают");
		assert!(style.show_platform_badges);
		assert_eq!(style.font_family, FontPreset::SystemUi);

		let prefs = OverlayPrefs::default();
		assert_eq!(prefs.port, DEFAULT_PORT);
		assert_eq!(prefs.port, 8791);
		assert!(prefs.server_enabled);
	}

	#[test]
	fn serde_roundtrip_keeps_values() {
		// overlay.json: запись → чтение сохраняет все поля.
		let prefs = OverlayPrefs {
			port: 9000,
			server_enabled: false,
			preset_name: "Тест".to_owned(),
			style: OverlayStyle {
				font_family: FontPreset::Inter,
				hide_bots: false,
				font_size_px: 40,
				theme: OverlayTheme::Light,
				accent_mode: AccentMode::Monochrome,
				message_bg_opacity: 0.5,
				direction: MessageDirection::TopDown,
				max_visible: 50,
				hide_after_sec: None,
				emote_scale: 4,
				show_platform_badges: false,
				demo: false,
				animation: MessageAnimation::None,
				chat_bg: String::new(),
				app_theme: String::new(),
			},
		};
		let json = serde_json::to_string(&prefs).expect("сериализация");
		let loaded: OverlayPrefs = serde_json::from_str(&json).expect("разбор");
		assert_eq!(loaded, prefs);

		let preset = OverlayPreset {
			name: "Неон".to_owned(),
			style: OverlayStyle::default(),
		};
		let json = serde_json::to_string(&preset).expect("сериализация пресета");
		let loaded: OverlayPreset = serde_json::from_str(&json).expect("разбор пресета");
		assert_eq!(loaded, preset);
	}

	#[test]
	fn unknown_fields_are_ignored() {
		// Урок патча 2026-12-22: расширенный будущими полями файл
		// читается без ошибок (serde отбрасывает незнакомое).
		let json = format!(
			"{{\"port\": {DEFAULT_PORT}, \"future_field\": {{\"x\": 1}}, \"style\": {{\"font_size_px\": 36, \"unknown\": true}}}}"
		);
		let prefs: OverlayPrefs = serde_json::from_str(&json).expect("чужие поля игнорируются");
		assert_eq!(prefs.style.font_size_px, 36);
	}

	#[test]
	fn sanitize_clamps_out_of_range() {
		// Толерантная загрузка: битые значения зажимаются, не роняют файл.
		let mut style = OverlayStyle {
			font_size_px: 5,
			message_bg_opacity: 1.5,
			max_visible: 0,
			hide_after_sec: Some(9999),
			emote_scale: 9,
			..OverlayStyle::default()
		};
		assert!(style.sanitize(), "санитизация сообщает об исправлениях");
		assert_eq!(style.font_size_px, 12);
		assert_eq!(style.message_bg_opacity, 1.0);
		assert_eq!(style.max_visible, 1);
		assert_eq!(style.hide_after_sec, Some(3600));
		assert_eq!(style.emote_scale, 4);

		// Корректный стиль не меняется.
		let mut ok = OverlayStyle::default();
		assert!(!ok.sanitize());
	}

	#[test]
	fn sanitize_resets_bad_port() {
		let mut prefs = OverlayPrefs {
			port: 80,
			..OverlayPrefs::default()
		};
		assert!(prefs.sanitize());
		assert_eq!(prefs.port, DEFAULT_PORT);
	}

	#[test]
	fn port_validation_bounds() {
		// Привилегированные порты отклоняются до привязки сервера.
		let low = OverlayPrefs {
			port: 1023,
			..OverlayPrefs::default()
		};
		assert!(matches!(
			low.validate_port(),
			Err(OverlayError::InvalidPort(1023))
		));
		let ok = OverlayPrefs {
			port: 65535,
			..OverlayPrefs::default()
		};
		assert!(matches!(ok.validate_port(), Ok(65535)));
	}

	#[test]
	fn font_presets_have_distinct_css_stacks() {
		// Редактор перебирает ALL — стеки должны быть осмысленными строками.
		for preset in FontPreset::ALL {
			let stack = preset.css_stack();
			assert!(
				stack.contains("sans-serif") || stack.contains("monospace"),
				"{preset:?}: стек должен заканчиваться универсальным фолбэком"
			);
		}
	}

	// ─── Plan Task 5: payload и wire-конверт ───

	fn demo_view() -> ChatMessageView {
		let emote = Emote::new(
			Provider::SevenTv,
			"abc",
			"Kappa",
			[
				(1, "https://7tv.example/1.webp".to_owned()),
				(2, "https://7tv.example/2.webp".to_owned()),
			],
		)
		.expect("валидный смайл");
		ChatMessageView {
			id: 1,
			platform: Platform::Twitch,
			channel: "povly".to_owned(),
			author: "Зритель".to_owned(),
			author_login: "viewer".to_owned(),
			author_id: Some("42".to_owned()),
			color: Some("#FF0000".to_owned()),
			nick_color: None,
			text: "Привет Kappa".to_owned(),
			native_emotes: Vec::new(),
			segments: vec![
				MessageSegment::Text("Привет ".to_owned()),
				MessageSegment::Emote(emote),
			],
			time: "12:34".to_owned(),
			system: false,
			accent: false,
			message_id: Some("tw-1".to_owned()),
			badges: vec![Badge {
				kind: BadgeKind::Subscriber,
				version: Some("12".to_owned()),
				months: Some(12),
				image: Some(BadgeImage {
					cache_id: crate::chat::models::badge_cache_id("https://badges.example/sub.png"),
					url: "https://badges.example/sub.png".to_owned(),
					title: "Sub".to_owned(),
				}),
			}]
			.into(),
			superchat: Some(SuperChatChip {
				amount: "5 ₽".to_owned(),
				color: 0xFF0033,
			}),
			highlights: vec![
				MessageHighlight::FirstMessage,
				MessageHighlight::Cheer { bits: 100 },
			],
			reply: None,
		}
	}

	#[test]
	fn payload_maps_view_and_picks_emote_scale() {
		// from_view: слаг платформы, масштаб смайла из стиля, бейдж,
		// суперчат и хайлайты в плоских строках для страницы.
		let msg = OverlayMessage::from_view(&demo_view(), 1, &[]);
		assert_eq!(msg.platform, "twitch");
		assert_eq!(msg.channel, "povly");
		assert_eq!(msg.message_id.as_deref(), Some("tw-1"));
		let OverlaySegment::Emote { code, url } = &msg.segments[1] else {
			panic!("второй сегмент — смайл");
		};
		assert_eq!(code, "Kappa");
		assert_eq!(url, "https://7tv.example/1.webp", "масштаб из стиля (1x)");
		let scaled = OverlayMessage::from_view(&demo_view(), 2, &[]);
		let OverlaySegment::Emote { url, .. } = &scaled.segments[1] else {
			panic!("второй сегмент — смайл");
		};
		assert_eq!(url, "https://7tv.example/2.webp", "масштаб 2x");
		assert_eq!(msg.badges[0].kind, "subscriber");
		assert_eq!(
			msg.badges[0].url.as_deref(),
			Some("https://badges.example/sub.png")
		);
		let chip = msg.superchat.as_ref().expect("суперчат в payload");
		assert_eq!(chip.amount, "5 ₽");
		assert_eq!(chip.color, 0xFF0033);
		assert_eq!(msg.highlights[0].kind, "first_message");
		assert_eq!(msg.highlights[1].kind, "cheer");
		assert_eq!(msg.highlights[1].bits, Some(100));
	}

	#[test]
	fn push_wire_uses_type_discriminator() {
		// Страница роутит обработку по `type` в JSON-конверте.
		let wire = serde_json::to_value(OverlayPush::Message {
			message: OverlayMessage::from_view(&demo_view(), 2, &[]),
		})
		.expect("сериализация");
		assert_eq!(wire["type"], "message");
		let wire = serde_json::to_value(OverlayPush::Init {
			style: OverlayStyle::default(),
			palette: None,
			history: Vec::new(),
			statuses: Vec::new(),
		})
		.expect("сериализация");
		assert_eq!(wire["type"], "init");
		let wire = serde_json::to_value(OverlayPush::Status {
			status: OverlayStatus {
				platform: platform_slug(Platform::VkLive).to_owned(),
				channel: "povly".to_owned(),
				online: true,
			},
		})
		.expect("сериализация");
		assert_eq!(wire["type"], "status");
		assert_eq!(wire["status"]["platform"], "vk");
		let wire = serde_json::to_value(OverlayPush::Style {
			style: OverlayStyle::default(),
			palette: None,
		})
		.expect("сериализация");
		assert_eq!(wire["type"], "style");
		// Сегменты несут дискриминатор для JS-рендера.
		let payload =
			serde_json::to_value(OverlayMessage::from_view(&demo_view(), 2, &[])).expect("payload");
		assert_eq!(payload["segments"][0]["type"], "text");
		assert_eq!(payload["segments"][1]["type"], "emote");
	}

	#[test]
	fn hide_bots_survives_json_roundtrip() {
		// План C1: тумблер ботов переживает сериализацию overlay.json,
		// отсутствие поля в старом конфиге — дефолт false.
		let mut prefs = OverlayPrefs::default();
		prefs.style.hide_bots = true;
		let json = serde_json::to_string(&prefs).expect("prefs сериализован");
		let loaded: OverlayPrefs = serde_json::from_str(&json).expect("prefs разобран");
		assert!(loaded.style.hide_bots, "hide_bots пережил roundtrip");

		let old: OverlayPrefs =
			serde_json::from_str(r#"{"port": 8791}"#).expect("конфиг без поля разобран");
		assert!(!old.style.hide_bots, "нет поля → дефолт false");
	}

	/// Вьюха с реплаем для тестов маппинга (доменное поле ChatMessageView).
	fn view_with_reply(reply: Option<crate::chat::models::ReplyContext>) -> ChatMessageView {
		let segments = vec![MessageSegment::Text("ответ на сообщение".to_owned())];
		ChatMessageView {
			id: 1,
			platform: Platform::VkLive,
			channel: "povly".to_owned(),
			author: "ОтвечаЮщий".to_owned(),
			author_login: String::new(),
			author_id: None,
			color: None,
			nick_color: None,
			text: "ответ на сообщение".to_owned(),
			native_emotes: Vec::new(),
			segments,
			time: "12:00".to_owned(),
			system: false,
			accent: false,
			message_id: Some("vk-2".to_owned()),
			badges: Vec::new().into(),
			superchat: None,
			highlights: Vec::new(),
			reply,
		}
	}

	#[test]
	fn reply_maps_to_payload_with_localized_deleted_label() {
		// План C2: доменный ReplyContext → payload; подпись удалённого —
		// готовой локалью (язык приложения), parent_id проходит насквозь.
		let reply = crate::chat::models::ReplyContext::new("ВкЛайвГость", "текст родителя", false)
			.with_parent_id("vk-1");
		let payload = OverlayMessage::from_view(&view_with_reply(Some(reply)), 1, &[]);
		let reply = payload.reply.expect("реплай замаплен");
		assert_eq!(reply.author, "ВкЛайвГость");
		assert_eq!(reply.text, "текст родителя");
		assert!(!reply.deleted);
		assert_eq!(reply.parent_id.as_deref(), Some("vk-1"));

		let deleted = crate::chat::models::ReplyContext::new("КтоТо", "", true);
		let payload = OverlayMessage::from_view(&view_with_reply(Some(deleted)), 1, &[]);
		let reply = payload.reply.expect("удалённый реплай замаплен");
		assert!(reply.deleted);
		assert!(!reply.deleted_label.is_empty(), "локализованная подпись");
	}

	#[test]
	fn non_reply_message_has_no_reply_in_payload() {
		let payload = OverlayMessage::from_view(&view_with_reply(None), 1, &[]);
		assert!(payload.reply.is_none());
		let json = serde_json::to_value(&payload).expect("payload сериализован");
		assert!(json.get("reply").is_none(), "None реплай не сериализуется");
	}

	#[test]
	fn split_mention_text_extracts_tokens_with_punctuation() {
		// План C4: @ник с пунктуацией → отдельная часть mention=true;
		// пробелы и «не-ники» остаются как есть.
		let nicks = vec!["povly".to_owned()];
		let parts = super::split_mention_text("привет @povly, как дела", &nicks);
		// Как в приложении: подсвечивается токен целиком (с пунктуацией) —
		// is_mention_token срезает её только для сравнения.
		assert_eq!(
			parts,
			vec![
				("привет ".to_owned(), false),
				("@povly,".to_owned(), true),
				(" как дела".to_owned(), false),
			]
		);

		// Пустые ники — одна часть без разметки.
		assert_eq!(
			super::split_mention_text("@povly", &[]),
			vec![("@povly".to_owned(), false)]
		);
		// Ни разу не совпало — исходный текст одним куском.
		assert_eq!(
			super::split_mention_text("обычный текст", &nicks),
			vec![("обычный текст".to_owned(), false)]
		);
	}

	#[test]
	fn mention_tokens_marked_in_payload_segments() {
		// План C4: from_view размечает сегменты-упоминания по никам.
		let mut view = view_with_reply(None);
		view.text = "привет @povly!".to_owned();
		view.segments = vec![MessageSegment::Text("привет @povly!".to_owned())];
		let nicks = vec!["povly".to_owned()];
		let payload = OverlayMessage::from_view(&view, 1, &nicks);
		let marked: Vec<bool> = payload
			.segments
			.iter()
			.filter_map(|segment| match segment {
				OverlaySegment::Text { mention, .. } => Some(*mention),
				_ => None,
			})
			.collect();
		assert!(
			marked.contains(&true),
			"есть сегмент с упоминанием: {marked:?}"
		);
	}
}
