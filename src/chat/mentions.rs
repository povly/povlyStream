//! Предикат упоминания ника — общий для UI (подсветка в чате) и оверлея
//! (разметка сегментов payload, план goodgame-chat C4). Раньше жил в
//! `ui/view_models.rs` — перенесён в ядро `chat`: `overlay` не может
//! зависеть от `ui` (ARCHITECTURE.md), а «токен — это ник?» — доменная
//! логика, не рендерная.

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

#[cfg(test)]
mod tests {
	use super::is_mention_token;

	#[test]
	fn mention_token_matches_nick_case_insensitive() {
		// Запрос 2026-12-22: @упоминания зрителя — без регистра, с @ или без.
		assert!(is_mention_token("@povly", "povly"));
		assert!(is_mention_token("@PovLy", "povly"), "регистр не важен");
		assert!(is_mention_token("povly", "povly"), "токен без @ — тоже ник");
	}

	#[test]
	fn mention_token_trims_trailing_punctuation() {
		// Запрос 2026-12-22: висячая пунктуация не ломает совпадение.
		assert!(is_mention_token("@povly,", "povly"), "запятая после ника");
		assert!(is_mention_token("@povly!", "povly"), "восклицательный знак");
		assert!(is_mention_token("@povly.", "povly"), "точка после ника");
	}

	#[test]
	fn mention_token_rejects_partial_and_empty_nick() {
		// Запрос 2026-12-22: частичное совпадение — не упоминание;
		// пустой/пробельный ник выключает подсветку полностью.
		assert!(!is_mention_token("@povlyfan", "povly"), "подстрока ника");
		assert!(!is_mention_token("@", "povly"), "голый @");
		assert!(!is_mention_token("@povly", ""), "пустой ник");
		assert!(!is_mention_token("@povly", "   "), "пробельный ник");
		assert!(!is_mention_token("не_ник", "povly"), "обычное слово");
	}
}
