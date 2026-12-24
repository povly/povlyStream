//! Bootstrap YouTube-чата: watch-страница → `ytInitialData`/`ytcfg` →
//! начальный continuation для polling (Task 21 / Фаза 2 плана youtube;
//! протокол — `docs/integrations.md` §3.1).
//!
//! Запрос: `GET youtube.com/watch?v=<id>` или `/@<handle>/live`
//! (редирект на активный стрим — reqwest следует по умолчанию); UA как
//! у браузера, cookie `CONSENT=YES+` для EU и `PREF=tz=`.
//!
//! Извлечение JSON — аккуратный скан сбалансированных `{…}` после
//! маркера (`extract_json_object`), **не** жадный regex: скобки внутри
//! строк, экранирование и вложенность учитываются. Лимит тела 16 МБ
//! (паттерн `infrastructure/http_client.rs`).
//!
//! Логирование (требования Task 21): `[youtube.bootstrap]` INFO найден
//! continuation (videoId); DEBUG факт наличия ключей ytcfg — **без
//! значений** (API-ключ никогда не логируется); WARN не найден live_chat;
//! ERROR ошибки сети/парсинга.

use crate::youtube::models::{MAX_HTML_BYTES, YoutubeError, YoutubeTarget, Ytcfg};

/// Реалистичный браузерный UA: innertube отдаёт полную watch-страницу
/// только браузероподобным клиентам. Переиспользуется и в poll-запросах
/// транспорта (Task 22).
pub(crate) const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Результат bootstrap: всё, что нужно транспорту (Task 22) для polling.
#[derive(Debug, Clone)]
pub struct Bootstrap {
	/// ID видео активного стрима (= channel_id сообщений, Task 22).
	pub video_id: String,
	/// Начальный continuation: `conversationBar → liveChatRenderer`.
	pub continuation: String,
	/// Конфигурация innertube (API-ключ + контекст клиента).
	pub ytcfg: Ytcfg,
}

/// Выполнить bootstrap по нормализованной цели.
/// Нормализация ввода пользователя — [`normalize_input`] (models).
pub async fn bootstrap(
	target: &YoutubeTarget,
	http: &reqwest::Client,
) -> Result<Bootstrap, YoutubeError> {
	let url = match target {
		YoutubeTarget::VideoId(id) => format!("https://www.youtube.com/watch?v={id}"),
		YoutubeTarget::Handle(handle) => {
			if handle.is_empty() {
				return Err(YoutubeError::BadInput(
					"empty channel handle - provide a video ID or @handle".to_owned(),
				));
			}
			format!("https://www.youtube.com/@{handle}/live")
		}
	};
	// Прямой ID — фолбэк video_id, если HTML его не отдал.
	let fallback_video_id = match target {
		YoutubeTarget::VideoId(id) => Some(id.as_str()),
		YoutubeTarget::Handle(_) => None,
	};

	tracing::debug!(url = %url, "[youtube.bootstrap] GET watch-страницы");

	let response = http
		.get(&url)
		.header("User-Agent", BROWSER_UA)
		// CONSENT=YES+ — EU-стена согласия; PREF=tz — без него часть
		// региональных ответов отличается (docs §3.1 п.1).
		.header("Cookie", "CONSENT=YES+; PREF=tz=Europe/Minsk")
		.header("Accept-Language", "ru-RU,ru;q=0.9,en;q=0.8")
		.send()
		.await
		.map_err(|err| {
			tracing::error!(url = %url, %err, "[youtube.bootstrap] ошибка сети");
			YoutubeError::Network(err.to_string())
		})?;

	// Лимит тела: по Content-Length и по факту (chunked без длины) —
	// защита памяти от гигантских ответов.
	if let Some(size) = response
		.content_length()
		.map(|len| len as usize)
		.filter(|&size| size > MAX_HTML_BYTES)
	{
		tracing::error!(
			size,
			limit = MAX_HTML_BYTES,
			"[youtube.bootstrap] страница больше лимита"
		);
		return Err(YoutubeError::TooLarge { size });
	}
	let html = response.text().await.map_err(|err| {
		tracing::error!(%err, "[youtube.bootstrap] чтение тела не удалось");
		YoutubeError::Network(err.to_string())
	})?;
	if html.len() > MAX_HTML_BYTES {
		tracing::error!(
			size = html.len(),
			limit = MAX_HTML_BYTES,
			"[youtube.bootstrap] страница больше лимита"
		);
		return Err(YoutubeError::TooLarge { size: html.len() });
	}

	parse_html(&html, fallback_video_id)
}

/// Парсинг HTML в [`Bootstrap`] — чистая функция: тесты гоняют её на
/// фикстурных копиях страниц (без сети), Task 21.
pub(crate) fn parse_html(
	html: &str,
	fallback_video_id: Option<&str>,
) -> Result<Bootstrap, YoutubeError> {
	// 1. ytInitialData = {…}; — первый кандидат, который разбирается.
	let initial_data = extract_json_candidates(html, "ytInitialData")
		.iter()
		.find_map(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
		.ok_or_else(|| {
			tracing::error!("[youtube.bootstrap] ytInitialData не найден или не разобран");
			YoutubeError::NoInitialData
		})?;

	// 2. ytcfg.set({…}) — маркер СО СКОБКОЙ: определение `ytcfg.set =
	// function(){…}` на реальных страницах встречается раньше вызова и
	// без скобки-вызова ловилось вместо конфига (наблюдение 2026-12-18).
	// Кандидаты по порядку: побеждает первый с обязательными ключами
	// (часть вызовов .set() несёт частичные конфиги).
	let mut last_ytcfg_error = YoutubeError::NoYtcfg;
	let mut ytcfg = None;
	for raw in extract_json_candidates(html, "ytcfg.set(") {
		match serde_json::from_str::<Ytcfg>(raw) {
			Ok(candidate) => match candidate.validate() {
				Ok(()) => {
					ytcfg = Some(candidate);
					break;
				}
				Err(err) => last_ytcfg_error = err,
			},
			Err(err) => last_ytcfg_error = YoutubeError::Parse(format!("ytcfg: {err}")),
		}
	}
	let Some(ytcfg) = ytcfg else {
		tracing::error!(
			"[youtube.bootstrap] ytcfg не разобран ни из одного кандидата: {last_ytcfg_error}"
		);
		return Err(last_ytcfg_error);
	};
	// Факт наличия ключей — в DEBUG; ЗНАЧЕНИЯ (особенно API-ключ) не логируются.
	tracing::debug!(
		"[youtube.bootstrap] ytcfg: INNERTUBE_API_KEY {}, INNERTUBE_CONTEXT {}",
		if ytcfg.api_key.is_empty() {
			"нет"
		} else {
			"есть"
		},
		if ytcfg.context.is_object() {
			"есть"
		} else {
			"нет"
		}
	);

	// 3. Начальный continuation: conversationBar → liveChatRenderer →
	// continuations[0] → reloadContinuationData → continuation.
	let continuation = json_path(
		&initial_data,
		&[
			"contents",
			"twoColumnWatchNextResults",
			"conversationBar",
			"liveChatRenderer",
			"continuations",
			"0",
			"reloadContinuationData",
			"continuation",
		],
	)
	.and_then(|value| value.as_str())
	.filter(|token| !token.is_empty());
	let Some(continuation) = continuation else {
		// Стрим не активен или чат отключён: WARN и типизированная ошибка —
		// хаб перезапустит транспорт с backoff.
		tracing::warn!(
			"[youtube.bootstrap] live_chat не найден — стрим не активен (или чат выключен)"
		);
		return Err(YoutubeError::LiveChatNotFound);
	};

	// 4. videoId активного видео: из HTML, иначе — запрошенный ID.
	let video_id = json_path(
		&initial_data,
		&["currentVideoEndpoint", "watchEndpoint", "videoId"],
	)
	.and_then(|value| value.as_str())
	.map(str::to_owned)
	.or_else(|| fallback_video_id.map(str::to_owned))
	.unwrap_or_default();

	tracing::info!(
		video_id = %video_id,
		"[youtube.bootstrap] continuation найден"
	);

	Ok(Bootstrap {
		video_id,
		continuation: continuation.to_owned(),
		ytcfg,
	})
}

/// Аккуратный скан JSON-объекта, начиная с байта `from`: первый `{` и его
/// парная `}` — с учётом строк (`"…"`), экранирования (`\" `, `\\`) и
/// вложенности. Жадный regex здесь неверен: внутри объекта и до него
/// полно скобок (требование Task 21).
fn scan_balanced_object(html: &str, from: usize) -> Option<&str> {
	let after = &html[from..];
	let brace_index = after.find('{')?;
	let start = from + brace_index;

	let bytes = html.as_bytes();
	let mut depth = 0usize;
	let mut in_string = false;
	let mut escaped = false;
	for (offset, byte) in bytes[start..].iter().enumerate() {
		if in_string {
			if escaped {
				escaped = false;
			} else if *byte == b'\\' {
				escaped = true;
			} else if *byte == b'"' {
				in_string = false;
			}
			continue;
		}
		match *byte {
			b'"' => in_string = true,
			b'{' => depth += 1,
			b'}' => {
				depth = depth.saturating_sub(1);
				if depth == 0 {
					let end = start + offset;
					return Some(&html[start..=end]);
				}
			}
			_ => {}
		}
	}
	None
}

/// Кандидаты JSON-объектов по всем вхождениям [`marker`] в порядке
/// появления (наблюдение 2026-12-18 на реальной странице: раньше
/// настоящего вызова встречается `ytcfg.set = function(){…}` —
/// одиночный скан зацепил тело shim-функции и падал на разборе).
fn extract_json_candidates<'a>(html: &'a str, marker: &str) -> Vec<&'a str> {
	let mut candidates = Vec::new();
	let mut search_from = 0;
	while let Some(found) = html[search_from..].find(marker) {
		let marker_end = search_from + found + marker.len();
		if let Some(object) = scan_balanced_object(html, marker_end) {
			candidates.push(object);
		}
		// Дальше — после конца текущего вхождения маркера.
		search_from = marker_end;
	}
	candidates
}

/// Навигация по JSON-пути: сегменты-строки — ключи объекта,
/// цифровые — индексы массива.
fn json_path<'a>(value: &'a serde_json::Value, path: &[&str]) -> Option<&'a serde_json::Value> {
	let mut current = value;
	for segment in path {
		current = match current {
			serde_json::Value::Object(map) => map.get(*segment)?,
			serde_json::Value::Array(array) => {
				let index: usize = segment.parse().ok()?;
				array.get(index)?
			}
			_ => return None,
		};
	}
	Some(current)
}

#[cfg(test)]
mod tests {
	use super::*;

	const WATCH_PAGE: &str = include_str!("tests/fixtures/watch-page.html");
	const HANDLE_PAGE: &str = include_str!("tests/fixtures/handle-live.html");

	#[test]
	fn watch_page_parses_full_bootstrap() {
		// Фолбэк-ID намеренно «чужой»: video_id должен прийти из HTML.
		let boot = parse_html(WATCH_PAGE, Some("AAAAAAAAAAA")).expect("страница разбирается");

		assert_eq!(boot.continuation, "cont-watch-abc123");
		assert_eq!(boot.video_id, "dQw4w9WgXcQ", "videoId берётся из HTML");
		assert_eq!(boot.ytcfg.api_key, "AIzaSy_fixture_key");
		// Контекст разобран как объект с клиентом innertube.
		let client = boot
			.ytcfg
			.context
			.get("client")
			.and_then(|client| client.get("clientName"))
			.and_then(|name| name.as_str());
		assert_eq!(client, Some("WEB"));
	}

	#[test]
	fn braces_inside_strings_do_not_confuse_the_scan() {
		// В фикстуре: декой-скрипт до данных, скобки в заголовке и строках —
		// скан обязан начать ровно от маркера и дойти до парной скобки.
		let boot = parse_html(WATCH_PAGE, None).expect("разбирается");
		assert_eq!(boot.continuation, "cont-watch-abc123");
	}

	#[test]
	fn handle_live_page_parses_without_fallback() {
		let boot = parse_html(HANDLE_PAGE, None).expect("страница разбирается");
		assert_eq!(boot.continuation, "cont-handle-xyz789");
		assert_eq!(boot.video_id, "jNQXAC9IVRw");
	}

	#[test]
	fn missing_conversation_bar_is_live_chat_not_found() {
		// Стрим не активен: conversationBar исчезает из разметки —
		// вырезаем его из фикстуры подменой ключа.
		let html = WATCH_PAGE.replace("conversationBar", "conversationBarX");
		let err = parse_html(&html, None).expect_err("ошибка ожидаема");
		assert!(matches!(err, YoutubeError::LiveChatNotFound), "{err}");
	}

	#[test]
	fn no_initial_data_is_typed_error() {
		let html = r#"<html><script>ytcfg.set({"INNERTUBE_API_KEY": "k", "INNERTUBE_CONTEXT": {}});</script></html>"#;
		let err = parse_html(html, None).expect_err("ошибка ожидаема");
		assert!(matches!(err, YoutubeError::NoInitialData), "{err}");
	}

	#[test]
	fn no_ytcfg_is_typed_error() {
		let html = r#"<html><script>var ytInitialData = {"a": 1};</script></html>"#;
		let err = parse_html(html, None).expect_err("ошибка ожидаема");
		assert!(matches!(err, YoutubeError::NoYtcfg), "{err}");
	}

	#[test]
	fn broken_ytcfg_json_is_parse_error() {
		let html = concat!(
			r#"<html><script>var ytInitialData = {"a": 1};</script>"#,
			r#"<script>ytcfg.set({"INNERTUBE_API_KEY": не-json});</script></html>"#
		);
		let err = parse_html(html, None).expect_err("ошибка ожидаема");
		assert!(matches!(err, YoutubeError::Parse(_)), "{err}");
	}

	#[test]
	fn missing_api_key_is_typed_error() {
		let html = concat!(
			r#"<html><script>var ytInitialData = {"a": 1};</script>"#,
			r#"<script>ytcfg.set({"INNERTUBE_CONTEXT": {"client": {}}});</script></html>"#
		);
		let err = parse_html(html, None).expect_err("ошибка ожидаема");
		assert!(
			matches!(err, YoutubeError::MissingYtcfgField("INNERTUBE_API_KEY")),
			"{err}"
		);
	}

	#[test]
	fn extractor_is_not_greedy_across_objects() {
		// Два объекта подряд: скан после маркера берёт ровно первый
		// объект, не «до конца строки/файла».
		let html = r#"prefix ytInitialData = {"a": {"b": 1}}; tail {"c": 2}"#;
		let extracted = extract_json_candidates(html, "ytInitialData")
			.pop()
			.expect("объект найден");
		assert_eq!(extracted, r#"{"a": {"b": 1}}"#);
	}

	#[test]
	fn shim_definition_is_skipped_in_favor_of_real_call() {
		// Реальная страница (наблюдение 2026-12-18): раньше вызова стоит
		// определение `ytcfg.set = function(){…}` — маркер со скобкой и
		// перебор кандидатов обязаны выбрать НАСТОЯЩИЙ конфиг.
		let html = concat!(
			r#"<script>window.ytcfg = {}; ytcfg.set = function(a){ window._c = a; };</script>"#,
			r#"<script>ytcfg.set({"INNERTUBE_API_KEY": "k", "INNERTUBE_CONTEXT": {"client": {}}});</script>"#,
			r#"<script>var ytInitialData = {"contents": {"twoColumnWatchNextResults": {"conversationBar": {"liveChatRenderer": {"continuations": [{"reloadContinuationData": {"continuation": "cont-shim", "timeoutMs": 10000}}]}}}}, "currentVideoEndpoint": {"watchEndpoint": {"videoId": "vid123"}}};</script>"#
		);
		let boot = parse_html(html, None).expect("страница разбирается");
		assert_eq!(boot.ytcfg.api_key, "k");
		assert_eq!(
			boot.continuation, "cont-shim",
			"continuation из настоящего вызова"
		);
		assert_eq!(boot.video_id, "vid123");
	}

	#[test]
	fn partial_set_call_is_skipped_for_full_config() {
		// Несколько вызовов .set(): первый без обязательных ключей,
		// второй — полный. Побеждает полный.
		let html = concat!(
			r#"<script>ytcfg.set({"EXPERIMENTS": []});</script>"#,
			r#"<script>ytcfg.set({"INNERTUBE_API_KEY": "k2", "INNERTUBE_CONTEXT": {"client": {}}});</script>"#,
			r#"<script>var ytInitialData = {"contents": {"twoColumnWatchNextResults": {"conversationBar": {"liveChatRenderer": {"continuations": [{"reloadContinuationData": {"continuation": "cont-partial", "timeoutMs": 10000}}]}}}}, "currentVideoEndpoint": {"watchEndpoint": {"videoId": "vid456"}}};</script>"#
		);
		let boot = parse_html(html, None).expect("страница разбирается");
		assert_eq!(boot.ytcfg.api_key, "k2");
		assert_eq!(boot.continuation, "cont-partial");
		assert_eq!(boot.video_id, "vid456");
	}
}
