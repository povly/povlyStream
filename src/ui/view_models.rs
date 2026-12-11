//! Вью-модели UI: вкладки-фильтры и утилиты отображения.

use crate::ui::platforms::Platform;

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
			Tab::All => "Все".to_owned(),
			Tab::Channel(platform) => platform.label().to_owned(),
		}
	}
}
