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

/// Строка истории сообщений зрителя в карточке (Task 19): снимок данных
/// состояния — render только отрисовывает.
#[derive(Debug, Clone)]
pub struct CardHistoryEntry {
	/// «ЧЧ:ММ» — отформатировано заранее.
	pub time: String,
	pub text: String,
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
		}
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
}
