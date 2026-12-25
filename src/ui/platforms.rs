//! UI-слой платформ: единый доменный `Platform` + методы отображения.
//!
//! Источник истины — `chat::models::Platform` (ARCHITECTURE.md: один
//! тип, никаких двойных enum'ов). Модуль реэкспортит его и добавляет
//! UI-методы (цвет, подсказки) через `impl`-блок в своём слое.

pub use crate::chat::models::Platform;

use rust_i18n::t;

impl Platform {
	/// Все платформы мультичата (порядок = порядок вкладок).
	pub const ALL: [Platform; 5] = [
		Platform::Twitch,
		Platform::YouTube,
		Platform::Kick,
		Platform::VkLive,
		Platform::GoodGame,
	];

	/// Индекс платформы в `ALL` (для массивов состояния).
	pub fn index(self) -> usize {
		Self::ALL
			.iter()
			.position(|p| *p == self)
			.expect("платформа из ALL всегда находится")
	}

	/// Фирменный цвет платформы (точки, вкладки) — hex, модуль не знает gpui.
	pub fn color(self) -> u32 {
		match self {
			Platform::Twitch => 0x9146FF,
			Platform::YouTube => 0xFF0033,
			Platform::Kick => 0x53FC18,
			Platform::VkLive => 0x0077FF,
			// Фирменный стальной синий GG (favicon/тема сайта; ресёрч §4):
			// отличим от VK 0x0077FF и Twitch 0x9146FF.
			Platform::GoodGame => 0x3F5F8F,
		}
	}

	/// Путь к SVG-иконке платформы в ассетах приложения
	/// (`assets/icons/platform/…`, Task 15.9). Файл — монотонный глиф:
	/// цвет задаётся в месте отрисовки фирменным цветом платформы.
	pub fn icon_path(self) -> &'static str {
		match self {
			Platform::Twitch => "icons/platform/twitch.svg",
			Platform::YouTube => "icons/platform/youtube.svg",
			Platform::Kick => "icons/platform/kick.svg",
			Platform::VkLive => "icons/platform/vk.svg",
			Platform::GoodGame => "icons/platform/goodgame.svg",
		}
	}

	/// Подсказка поля канала: у каждой платформы свой формат идентификатора.
	pub fn placeholder(self) -> String {
		match self {
			Platform::Twitch => t!("platform.placeholder.twitch").to_string(),
			Platform::YouTube => t!("platform.placeholder.youtube").to_string(),
			Platform::Kick => t!("platform.placeholder.kick").to_string(),
			Platform::VkLive => t!("platform.placeholder.vk").to_string(),
			Platform::GoodGame => t!("platform.placeholder.goodgame").to_string(),
		}
	}
}

/// Состояние одного подключения (маленький автомат, а не bool).
/// Промежуточные состояния показывают, ЧТО именно происходит —
/// «подключение…» и «отключение…» не путаются (фидбек пользователя).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkState {
	Offline,
	Connecting,
	Disconnecting,
	Online,
}

impl LinkState {
	pub fn label(&self) -> String {
		match self {
			LinkState::Offline => t!("platform.state.offline").to_string(),
			LinkState::Connecting => t!("platform.state.connecting").to_string(),
			LinkState::Disconnecting => t!("platform.state.disconnecting").to_string(),
			LinkState::Online => t!("platform.state.online").to_string(),
		}
	}

	// Цвет статуса берётся из активной темы (main.rs: muted / base.yellow /
	// base.green) — хардкод hex не различает светлую и тёмную темы.
}
