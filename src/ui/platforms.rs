//! UI-слой платформ: единый доменный `Platform` + методы отображения.
//!
//! Источник истины — `chat::models::Platform` (ARCHITECTURE.md: один
//! тип, никаких двойных enum'ов). Модуль реэкспортит его и добавляет
//! UI-методы (цвет, подсказки) через `impl`-блок в своём слое.

pub use crate::chat::models::Platform;

impl Platform {
	/// Все платформы мультичата (порядок = порядок сайдбара/вкладок).
	pub const ALL: [Platform; 4] = [
		Platform::Twitch,
		Platform::YouTube,
		Platform::Kick,
		Platform::VkLive,
	];

	/// Индекс платформы в `ALL` (для массивов состояния).
	pub fn index(self) -> usize {
		Self::ALL.iter().position(|p| *p == self).expect("платформа из ALL всегда находится")
	}

	/// Фирменный цвет платформы (точки, вкладки) — hex, модуль не знает gpui.
	pub fn color(self) -> u32 {
		match self {
			Platform::Twitch => 0x9146FF,
			Platform::YouTube => 0xFF0033,
			Platform::Kick => 0x53FC18,
			Platform::VkLive => 0x0077FF,
		}
	}

	/// Подсказка поля канала: у каждой платформы свой формат идентификатора.
	pub fn placeholder(self) -> &'static str {
		match self {
			Platform::Twitch => "ник канала",
			Platform::YouTube => "ID видео или @хэндл",
			Platform::Kick => "slug канала",
			Platform::VkLive => "имя канала",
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
	pub fn label(&self) -> &'static str {
		match self {
			LinkState::Offline => "офлайн",
			LinkState::Connecting => "подключение…",
			LinkState::Disconnecting => "отключение…",
			LinkState::Online => "онлайн",
		}
	}

	/// Цвет индикатора: серый/жёлтый/оранжевый/зелёный.
	pub fn color(&self) -> u32 {
		match self {
			LinkState::Offline => 0x808080,
			LinkState::Connecting => 0xE6B800,
			LinkState::Disconnecting => 0xE08A00,
			LinkState::Online => 0x2DBE4F,
		}
	}
}
