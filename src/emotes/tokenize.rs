//! Токенизация текста сообщения: разбор на сегменты `Text`/`Emote`
//! по словарю кодов наборов смайлов.
//!
//! Алгоритм — «длиннейший код»: в каждой позиции сначала пробуем самые
//! длинные кандидаты; совпадение принимается только на границах слов
//! (соседний символ не буквенно-цифровой), поэтому `pajaDank` внутри
//! `pajaDanker` не сработает, а рядом с кириллицей и эмодзи — сработает
//! (эмодзи не `is_alphanumeric`).
//!
//! Чистая логика без HTTP и рендера — тесты (Task 16) гоняют её на
//! фикстурах провайдеров.

use std::collections::HashMap;

use crate::chat::models::NativeEmote;
use crate::emotes::models::{Emote, EmoteSet, Provider};

/// CDN родных смайлов Twitch (анонимный доступ; масштабы 1.0–3.0).
const TWITCH_CDN_TEMPLATE: &str = "https://static-cdn.jtvnw.net/emoticons/v2";

/// Сегмент сообщения: кусок текста или найденный смайл.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageSegment {
	Text(String),
	Emote(Emote),
}

/// Словарь кодов смайлов для токенизации. Строится из наборов
/// провайдеров (глобальные + канальные); код уникален, при коллизии
/// между провайдерами остаётся первый (порядок наборов = приоритет).
#[derive(Debug, Clone, Default)]
pub struct EmoteDictionary {
	codes: HashMap<String, Emote>,
	/// Длина самого длинного кода в символах — верхняя граница окна.
	max_code_len: usize,
}

impl EmoteDictionary {
	/// Пустой словарь (сообщения идут сплошным текстом).
	pub fn empty() -> Self {
		Self::default()
	}

	/// Словарь из наборов провайдеров. Порядок наборов = приоритет при
	/// одинаковых кодах.
	pub fn from_sets(sets: &[EmoteSet]) -> Self {
		Self::from_emotes(sets.iter().flat_map(|set| set.emotes().iter().cloned()))
	}

	/// Словарь из списка смайлов.
	pub fn from_emotes(emotes: impl IntoIterator<Item = Emote>) -> Self {
		let mut dict = Self::empty();
		for emote in emotes {
			if emote.code().is_empty() {
				continue;
			}
			if dict.codes.contains_key(emote.code()) {
				tracing::debug!(
					code = emote.code(),
					"[emotes.tokenize] дубликат кода — оставлен первый"
				);
				continue;
			}
			dict.max_code_len = dict.max_code_len.max(emote.code().chars().count());
			dict.codes.insert(emote.code().to_owned(), emote);
		}
		if dict.codes.is_empty() {
			tracing::warn!("[emotes.tokenize] словарь смайлов пуст — сообщения без смайлов");
		} else {
			tracing::debug!(
				codes = dict.codes.len(),
				"[emotes.tokenize] словарь смайлов построен"
			);
		}
		dict
	}

	pub fn len(&self) -> usize {
		self.codes.len()
	}

	pub fn is_empty(&self) -> bool {
		self.codes.is_empty()
	}

	/// Разбор текста на сегменты `Text`/`Emote` (DEBUG: число сегментов
	/// и найденные коды — требования логирования задачи).
	pub fn segment(&self, text: &str) -> Vec<MessageSegment> {
		if self.codes.is_empty() {
			return vec![MessageSegment::Text(text.to_owned())];
		}

		let chars: Vec<char> = text.chars().collect();
		let mut segments: Vec<MessageSegment> = Vec::new();
		let mut found: Vec<String> = Vec::new();
		let mut text_start = 0usize;
		let mut i = 0usize;

		while i < chars.len() {
			let mut matched: Option<(usize, Emote)> = None;

			// Длиннейший код: перебор длин от максимума к единице.
			let max_len = self.max_code_len.min(chars.len() - i);
			for len in (1..=max_len).rev() {
				let candidate: String = chars[i..i + len].iter().collect();
				let Some(emote) = self.codes.get(&candidate) else {
					continue;
				};
				// Границы слова: соседние буквенно-цифровые символы
				// запрещают совпадение (кириллица и латиница учитываются
				// единообразно; эмодзи/пунктуация — нет).
				let before_ok = i == 0 || !chars[i - 1].is_alphanumeric();
				let after_ok = i + len == chars.len() || !chars[i + len].is_alphanumeric();
				if before_ok && after_ok {
					matched = Some((len, emote.clone()));
					break;
				}
			}

			if let Some((len, emote)) = matched {
				if text_start < i {
					segments.push(MessageSegment::Text(chars[text_start..i].iter().collect()));
				}
				found.push(emote.code().to_owned());
				segments.push(MessageSegment::Emote(emote));
				i += len;
				text_start = i;
			} else {
				i += 1;
			}
		}

		if text_start < chars.len() {
			segments.push(MessageSegment::Text(chars[text_start..].iter().collect()));
		}

		tracing::debug!(
			segments = segments.len(),
			emotes = found.len(),
			codes = %found.join(","),
			"[emotes.tokenize] сегментация выполнена"
		);

		segments
	}

	/// Дополнить словарь канальными наборами (Task 15.7): коды канала
	/// **перезаписывают** глобальные — специфичное для канала важнее.
	pub fn extend_from_sets(&mut self, sets: &[EmoteSet]) {
		let mut replaced = 0usize;
		for emote in sets.iter().flat_map(|set| set.emotes().iter()) {
			if emote.code().is_empty() {
				continue;
			}
			self.max_code_len = self.max_code_len.max(emote.code().chars().count());
			if self
				.codes
				.insert(emote.code().to_owned(), emote.clone())
				.is_some()
			{
				replaced += 1;
			}
		}
		tracing::debug!(
			replaced,
			total = self.codes.len(),
			"[emotes.tokenize] словарь дополнен канальными наборами"
		);
	}
}

/// Сегментация с позиционными аннотациями родных смайлов платформы:
/// диапазоны аннотаций имеют приоритет над словарём (позиции Twitch
/// точны), промежутки между ними токенизируются словарём как обычно.
pub fn segment_with_native(
	dictionary: &EmoteDictionary,
	text: &str,
	native: &[NativeEmote],
) -> Vec<MessageSegment> {
	if native.is_empty() {
		return dictionary.segment(text);
	}

	let chars: Vec<char> = text.chars().collect();
	// Валидные диапазоны по возрастанию начала; пересекающиеся — WARN
	// и пропуск (приоритет у более раннего).
	let mut ranges: Vec<&NativeEmote> = native
		.iter()
		.filter(|emote| emote.start < emote.end && emote.end <= chars.len())
		.collect();
	ranges.sort_by_key(|emote| (emote.start, emote.end));

	let mut segments: Vec<MessageSegment> = Vec::new();
	let mut cursor = 0usize;
	for emote in ranges {
		if emote.start < cursor {
			tracing::warn!(
				id = %emote.id,
				start = emote.start,
				"[emotes.tokenize] пересечение позиционных смайлов — пропущено"
			);
			continue;
		}
		if cursor < emote.start {
			let gap: String = chars[cursor..emote.start].iter().collect();
			segments.extend(dictionary.segment(&gap));
		}
		let code: String = chars[emote.start..emote.end].iter().collect();
		match native_emote_segment(emote, &code) {
			Some(segment) => segments.push(segment),
			// Не собрали картинку — код останется текстом.
			None => segments.push(MessageSegment::Text(code)),
		}
		cursor = emote.end;
	}
	if cursor < chars.len() {
		let tail: String = chars[cursor..].iter().collect();
		segments.extend(dictionary.segment(&tail));
	}

	tracing::debug!(
		segments = segments.len(),
		native = native.len(),
		"[emotes.tokenize] сегментация с родными смайлами выполнена"
	);
	segments
}

/// Сегмент родного смайла платформы:
/// - URL в аннотации → картинка напрямую со всеми масштабами (YouTube runs,
///   Kick emotes, VK small/medium/large = 1x/2x/3x);
/// - без URL → шаблон CDN Twitch по id (масштабы 1.0–3.0).
///
/// Битый код — WARN и None (требования логирования Task 15.1).
fn native_emote_segment(native: &NativeEmote, code: &str) -> Option<MessageSegment> {
	let built = if native.urls.is_empty() {
		let urls = (1..=3).map(|scale| {
			(
				scale,
				format!("{TWITCH_CDN_TEMPLATE}/{}/default/dark/{scale}.0", native.id),
			)
		});
		Emote::new(Provider::Twitch, native.id.clone(), code.to_owned(), urls)
	} else {
		Emote::new(
			Provider::Native,
			native.id.clone(),
			code.to_owned(),
			native.urls.iter().map(|(scale, url)| (*scale, url.clone())),
		)
	};
	match built {
		Ok(emote) => Some(MessageSegment::Emote(emote)),
		Err(err) => {
			tracing::warn!(
				id = %native.id,
				%err,
				"[emotes.tokenize] родной смайл не собран — останется текстом"
			);
			None
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::chat::models::NativeEmote;

	fn emote(code: &str) -> Emote {
		Emote::new(
			Provider::Bttv,
			format!("id-{code}"),
			code,
			[(1, format!("https://cdn.test/{code}.png"))],
		)
		.expect("тестовый смайл валиден")
	}

	fn dictionary(codes: &[&str]) -> EmoteDictionary {
		EmoteDictionary::from_emotes(codes.iter().map(|c| emote(c)))
	}

	/// Сегменты → коды для удобных assert'ов: текст как есть, смайл — код.
	fn codes(segments: &[MessageSegment]) -> Vec<String> {
		segments
			.iter()
			.map(|s| match s {
				MessageSegment::Text(t) => t.clone(),
				MessageSegment::Emote(e) => e.code().to_owned(),
			})
			.collect()
	}

	#[test]
	fn plain_text_without_matches_is_one_segment() {
		let dict = dictionary(&["ariW"]);
		let segments = dict.segment("просто текст без смайлов");
		assert_eq!(codes(&segments), ["просто текст без смайлов"]);
	}

	#[test]
	fn empty_dictionary_returns_text_verbatim() {
		let segments = EmoteDictionary::empty().segment("pajaDank привет");
		assert_eq!(codes(&segments), ["pajaDank привет"]);
	}

	#[test]
	fn emote_at_start_middle_and_end() {
		let dict = dictionary(&["ariW"]);
		assert_eq!(codes(&dict.segment("ariW привет")), ["ariW", " привет"]);
		assert_eq!(
			codes(&dict.segment("привет ariW конец")),
			["привет ", "ariW", " конец"]
		);
		assert_eq!(codes(&dict.segment("привет ariW")), ["привет ", "ariW"]);
	}

	#[test]
	fn repeated_emote_matches_every_occurrence() {
		let dict = dictionary(&["ariW"]);
		assert_eq!(codes(&dict.segment("ariW ariW")), ["ariW", " ", "ariW"]);
	}

	#[test]
	fn unknown_code_stays_text() {
		let dict = dictionary(&["ariW"]);
		assert_eq!(codes(&dict.segment("notAnEmote")), ["notAnEmote"]);
	}

	#[test]
	fn longest_code_wins_over_its_prefix() {
		let dict = dictionary(&["ariW", "ariWave"]);
		assert_eq!(codes(&dict.segment("ariWave!")), ["ariWave", "!"]);
		// Короткий по-прежнему работает там, где длинного нет.
		assert_eq!(codes(&dict.segment("ariW!")), ["ariW", "!"]);
	}

	#[test]
	fn word_boundaries_reject_inside_word() {
		let dict = dictionary(&["ariW"]);
		// Приклеено к буквам — не смайл.
		assert_eq!(codes(&dict.segment("xariW")), ["xariW"]);
		assert_eq!(codes(&dict.segment("ariWx")), ["ariWx"]);
		assert_eq!(codes(&dict.segment("приветpajaDank")), ["приветpajaDank"]);
	}

	#[test]
	fn cyrillic_and_emoji_are_valid_boundaries() {
		let dict = dictionary(&["pajaDank", "кек"]);
		// «кек» — тоже словарный смайл, пробел — граница, эмодзи после
		// pajaDank — граница (не буквенно-цифровой символ).
		assert_eq!(
			codes(&dict.segment("кек pajaDank🤠")),
			["кек", " ", "pajaDank", "🤠"]
		);
		// Цифра после кода — внутри слова, не совпадает.
		assert_eq!(codes(&dict.segment("кек1")), ["кек1"]);
	}

	#[test]
	fn lookup_is_case_sensitive() {
		let dict = dictionary(&["ariW"]);
		assert_eq!(codes(&dict.segment("ariW")), ["ariW"]);
		assert_eq!(codes(&dict.segment("ariw")), ["ariw"]);
	}

	#[test]
	fn native_annotations_take_priority_over_dictionary() {
		let dict = dictionary(&["ariW"]);
		let native = [NativeEmote::new("555", 0, 4).expect("диапазон валиден")];
		let segments = segment_with_native(&dict, "ariW привет", &native);

		assert_eq!(codes(&segments), ["ariW", " привет"]);
		// Первые 4 символа — родной смайл Twitch, а не словарный.
		match &segments[0] {
			MessageSegment::Emote(emote) => {
				assert_eq!(emote.provider(), Provider::Twitch);
				assert_eq!(emote.id(), "555");
				assert!(emote.url(3).unwrap().contains("static-cdn.jtvnw.net"));
			}
			other @ MessageSegment::Text(_) => panic!("ожидали Emote-сегмент, получили {other:?}"),
		}
	}

	#[test]
	fn url_annotation_uses_direct_provider() {
		// Платформенный эмодзи с прямым URL (YouTube/Kick): картинка ровно
		// та, что в аннотации; провайдер — Native.
		let dict = EmoteDictionary::empty();
		let native = [NativeEmote::new("emoji-1", 0, 7)
			.expect("диапазон валиден")
			.with_url("https://yt3.ggpht.com/emoji.png")];
		let segments = segment_with_native(&dict, ":party: конец", &native);

		assert_eq!(codes(&segments), [":party:", " конец"]);
		match &segments[0] {
			MessageSegment::Emote(emote) => {
				assert_eq!(emote.provider(), Provider::Native);
				assert_eq!(emote.url(1), Some("https://yt3.ggpht.com/emoji.png"));
				assert_eq!(emote.best_url(), Some("https://yt3.ggpht.com/emoji.png"));
			}
			other @ MessageSegment::Text(_) => panic!("ожидали Emote-сегмент, получили {other:?}"),
		}
	}

	#[test]
	fn native_scale_urls_map_all_scales() {
		// Смена 2026-12-24 («смайлы VK мыльные»): аннотация с small/medium/large
		// (28/56/112 px = 1x/2x/3x) — сегмент хранит все масштабы: строка
		// рендерится из url(2) (medium, чётко на HiDPI), тултип — best (large).
		let dict = EmoteDictionary::empty();
		let native = [NativeEmote::new("smile-uuid", 0, 5)
			.expect("диапазон валиден")
			.with_url("https://images.live.vkvideo.ru/smile/x/icon/size/small")
			.with_url_at(2, "https://images.live.vkvideo.ru/smile/x/icon/size/medium")
			.with_url_at(3, "https://images.live.vkvideo.ru/smile/x/icon/size/large")];
		let segments = segment_with_native(&dict, ":s40:", &native);

		match &segments[0] {
			MessageSegment::Emote(emote) => {
				assert_eq!(emote.provider(), Provider::Native);
				assert_eq!(
					emote.url(2),
					Some("https://images.live.vkvideo.ru/smile/x/icon/size/medium")
				);
				assert_eq!(
					emote.best_url(),
					Some("https://images.live.vkvideo.ru/smile/x/icon/size/large")
				);
			}
			other @ MessageSegment::Text(_) => panic!("ожидали Emote-сегмент, получили {other:?}"),
		}
	}

	#[test]
	fn native_range_replaces_dictionary_match_inside_it() {
		let dict = dictionary(&["ariW"]);
		// Словарь нашёл бы ariW на 4..8 — но позиция Twitch вырезает 0..8
		// целиком: приоритет у позиций.
		let native = [NativeEmote::new("777", 0, 8).expect("диапазон валиден")];
		let segments = segment_with_native(&dict, "testariW", &native);
		assert_eq!(codes(&segments), ["testariW"]);
	}

	#[test]
	fn native_gaps_are_tokenized_by_dictionary() {
		let dict = dictionary(&["ariW"]);
		let native = [NativeEmote::new("555", 0, 3).expect("диапазон валиден")];
		let segments = segment_with_native(&dict, "abcariW def", &native);
		assert_eq!(codes(&segments), ["abc", "ariW", " def"]);
	}

	#[test]
	fn overlapping_native_ranges_second_is_skipped() {
		let dict = EmoteDictionary::empty();
		let native = [
			NativeEmote::new("1", 0, 4).expect("диапазон валиден"),
			NativeEmote::new("2", 2, 6).expect("диапазон валиден"),
		];
		let segments = segment_with_native(&dict, "abcdefgh", &native);
		assert_eq!(codes(&segments), ["abcd", "efgh"]);
	}

	#[test]
	fn out_of_bounds_native_range_is_ignored() {
		let dict = EmoteDictionary::empty();
		let native = [NativeEmote::new("1", 2, 99).expect("start<end валиден")];
		// 99 > длина текста — фильтруется на этапе сегментации.
		let segments = segment_with_native(&dict, "ab", &native);
		assert_eq!(codes(&segments), ["ab"]);
	}
}
