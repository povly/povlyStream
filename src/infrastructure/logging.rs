//! Логирование: `tracing` — главный фасад приложения, `log` — мост для gpui.
//!
//! Экосистема расколота на два фасада: gpui и компоненты пишут через `log`,
//! наш сетевой/UI-код — через `tracing`. Мост `tracing-log` собирает всё
//! в один бэкенд `tracing-subscriber`. Уровень управляется `RUST_LOG`;
//! по умолчанию — `debug` (verbose-режим разработки, см. настройки плана).
//!
//! Экспорт для разработчика (Task 25): fmt-слой пишет через кастомный
//! `MakeWriter` — событие уходит и в stdout, и в кольцевой буфер
//! (последние `LOG_BUFFER_CAPACITY` строк); кнопки окна настроек
//! копируют буфер в буфер обмена или сохраняют в `<cache>/logs/`.

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use tracing_subscriber::{EnvFilter, fmt, prelude::*, reload};

/// Ёмкость кольцевого буфера логов (Task 25): последние 500 строк.
const LOG_BUFFER_CAPACITY: usize = 500;

/// Файл переключателя логирования (запрос 2026-12-24: «логи нужны
/// только при разборе багов») — по образцу `theme.json`/`chat.json`.
const LOGGING_FILE: &str = "logging.json";

/// Директива фильтра при включённом логировании (verbose-режим
/// разработки; прежний дефолт `init()`).
const ENABLED_DIRECTIVE: &str = "debug";

/// Глобальный хендл reload-слоя фильтра: переключение логирования на
/// лету из окна настроек, без перезапуска приложения. `init()` один —
/// повторная установка игнорируется.
static FILTER_HANDLE: OnceLock<reload::Handle<EnvFilter, tracing_subscriber::Registry>> =
	OnceLock::new();

/// Состояние переключателя логирования, живущее в `logging.json`.
/// По умолчанию выключено: логи — инструмент разбора багов, а не
/// постоянный режим.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoggingPrefs {
	#[serde(default)]
	pub enabled: bool,
}

impl Default for LoggingPrefs {
	fn default() -> Self {
		Self { enabled: false }
	}
}

/// Кольцевой буфер последних строк логов — источник экспорта для
/// разработчика. Потоки пишут под мьютексом; отравление замка не
/// фатально — берём его как есть (паттерн `emotes/images.rs`).
static LOG_BUFFER: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// MakeWriter fmt-слоя: каждое событие — новый `DiagnosticsSink`,
/// который пишет и в stdout, и в буфер.
struct DiagnosticsWriter;

impl<'a> fmt::MakeWriter<'a> for DiagnosticsWriter {
	type Writer = DiagnosticsSink;

	fn make_writer(&'a self) -> Self::Writer {
		DiagnosticsSink {
			line: String::new(),
		}
	}
}

/// Аккумулятор одного события: fmt пишет его несколькими `write()`,
/// завершая переводом строки; на drop строка целиком уходит в буфер.
struct DiagnosticsSink {
	line: String,
}

impl Write for DiagnosticsSink {
	fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
		// stdout — прежнее поведение дефолтного fmt::layer().
		let _ = std::io::stdout().write_all(buf);
		self.line.push_str(&String::from_utf8_lossy(buf));
		Ok(buf.len())
	}

	fn flush(&mut self) -> std::io::Result<()> {
		let _ = std::io::stdout().flush();
		Ok(())
	}
}

impl Drop for DiagnosticsSink {
	fn drop(&mut self) {
		let mut buffer = LOG_BUFFER
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		while buffer.len() >= LOG_BUFFER_CAPACITY {
			buffer.pop_front();
		}
		buffer.push_back(std::mem::take(&mut self.line));
	}
}

/// Экспорт логов для разработчика (Task 25): шапка (версия приложения,
/// ОС, уровень `RUST_LOG`, состояние переключателя) + кольцевой буфер
/// целиком.
pub fn export_logs() -> String {
	let rust_log =
		std::env::var("RUST_LOG").unwrap_or_else(|_| "не задан".to_owned());
	let mut text = format!(
		"povly-stream {} · ОС: {} · RUST_LOG: {} · логирование: {}\n—\n",
		env!("CARGO_PKG_VERSION"),
		std::env::consts::OS,
		rust_log,
		if is_enabled() {
			"вкл"
		} else {
			"выкл"
		},
	);
	// Логи выключены по умолчанию (запрос 2026-12-24: «только при разборе
	// багов») — пустой буфер экспорта неочевиден: подсказываем workflow.
	if !is_enabled() {
		text.push_str(
			"логирование выключено — включите в настройках (Диагностика), воспроизведите баг и экспортируйте снова\n—\n",
		);
	}
	let buffer = LOG_BUFFER
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner);
	for (index, line) in buffer.iter().enumerate() {
		if index > 0 {
			text.push('\n');
		}
		text.push_str(line);
	}
	text.push('\n');
	text
}

/// Сохранить логи в `<cache>/povly-stream/logs/<штамп>.log`;
/// возвращает путь файла (кнопка «Сохранить в файл», Task 25).
pub fn save_logs() -> std::io::Result<PathBuf> {
	let dir = dirs::cache_dir()
		.map(|base| base.join("povly-stream").join("logs"))
		.unwrap_or_else(std::env::temp_dir);
	std::fs::create_dir_all(&dir)?;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|d| d.as_nanos())
		.unwrap_or(0);
	let path = dir.join(format!("povly-stream-{stamp}.log"));
	std::fs::write(&path, export_logs())?;
	Ok(path)
}

/// Инициализация глобального подписчика `tracing`. Вызывается один раз
/// в `main()` до старта GUI — иначе ранние записи gpui будут потеряны.
/// Фильтр — reload-слой: переключатель логирования в настройках меняет
/// уровень на лету (запрос 2026-12-24). `RUST_LOG` перекрывает
/// переключатель (явная команда разработчика).
pub fn init() {
	// Мост log → tracing: сначала он, чтобы не терять записи между init().
	if let Err(err) = tracing_log::LogTracer::init() {
		eprintln!("[logging] LogTracer уже установлен: {err}");
	}

	let enabled = load().enabled;
	let filter = EnvFilter::try_from_default_env()
		.unwrap_or_else(|_| EnvFilter::new(default_directive(enabled)));
	let (filter_layer, handle) = reload::Layer::new(filter);
	if FILTER_HANDLE.set(handle).is_err() {
		eprintln!("[logging] подписчик уже инициализирован — reload-хендл не заменён");
	}

	let subscriber = tracing_subscriber::registry()
		.with(filter_layer)
		.with(fmt::layer().with_writer(DiagnosticsWriter));

	if let Err(err) = tracing::subscriber::set_global_default(subscriber) {
		eprintln!("[logging] не удалось установить глобальный подписчик: {err}");
	}

	if enabled {
		tracing::debug!("[logging] subscriber инициализирован (логирование включено)");
	}
}

/// Базовая директива фильтра при отсутствии `RUST_LOG` (запрос
/// 2026-12-24: логи — только при разборе багов).
fn default_directive(enabled: bool) -> &'static str {
	if enabled {
		ENABLED_DIRECTIVE
	} else {
		"off"
	}
}

/// Переключить логирование (окно настроек): перезагрузка фильтра на
/// лету + сохранение в `logging.json` (переживает перезапуск).
/// Возвращает `false`, если живой фильтр не изменён — задан `RUST_LOG`,
/// который перекрывает переключатель.
pub fn set_enabled(enabled: bool) -> bool {
	persist(enabled);
	if std::env::var("RUST_LOG").is_ok() {
		tracing::debug!("[logging] RUST_LOG задан — переключатель не влияет на уровень");
		return false;
	}
	if let Some(handle) = FILTER_HANDLE.get() {
		let _ = handle.reload(EnvFilter::new(default_directive(enabled)));
		tracing::debug!(
			"[logging] логирование переключено: {enabled} (live, без перезапуска)"
		);
		return true;
	}
	false
}

/// Текущее состояние переключателя (для свитча в настройках).
pub fn is_enabled() -> bool {
	load().enabled
}

/// Путь `logging.json` (None — config_dir недоступен).
fn logging_path() -> Option<PathBuf> {
	dirs::config_dir().map(|dir| dir.join("povly-stream").join(LOGGING_FILE))
}

/// Толерантное чтение из файла: нет файла — дефолт (выключено, тихо,
/// первый запуск), битый JSON — warn + дефолт.
fn read_from(path: &Path) -> LoggingPrefs {
	let Ok(body) = std::fs::read_to_string(path) else {
		return LoggingPrefs::default();
	};
	match serde_json::from_str::<LoggingPrefs>(&body) {
		Ok(prefs) => prefs,
		Err(err) => {
			tracing::warn!(
				"[logging] разбор {}: {err} — настройки по умолчанию",
				path.display()
			);
			LoggingPrefs::default()
		}
	}
}

/// Запись в файл с созданием каталога; ошибки логируются, не паникуют.
fn write_to(path: &Path, prefs: &LoggingPrefs) {
	if let Some(dir) = path.parent()
		&& let Err(err) = std::fs::create_dir_all(dir)
	{
		tracing::warn!("[logging] каталог конфига {}: {err}", dir.display());
		return;
	}
	let body = match serde_json::to_string_pretty(prefs) {
		Ok(json) => json,
		Err(err) => {
			tracing::warn!("[logging] сериализация настроек логирования: {err}");
			return;
		}
	};
	match std::fs::write(path, body + "\n") {
		Ok(()) => tracing::debug!("[logging] настройки логирования сохранены: {}", path.display()),
		Err(err) => tracing::warn!("[logging] запись {}: {err}", path.display()),
	}
}

/// Загрузить состояние переключателя (старт приложения, окно настроек).
pub fn load() -> LoggingPrefs {
	let Some(path) = logging_path() else {
		return LoggingPrefs::default();
	};
	read_from(&path)
}

/// Сохранить состояние переключателя (кнопка в настройках).
fn persist(enabled: bool) {
	let Some(path) = logging_path() else {
		return;
	};
	write_to(&path, &LoggingPrefs { enabled });
}

#[cfg(test)]
mod tests {
	use super::*;
	use tracing_subscriber::fmt::MakeWriter as _;

	/// Буфер глобальный — тесты сериализуем общим замком (без deadlock:
	/// guard держим только между drop'ами sink'ов).
	static TEST_SERIALIZER: Mutex<()> = Mutex::new(());

	fn clear_buffer() {
		LOG_BUFFER
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.clear();
	}

	fn write_line(text: &str) {
		let mut sink = DiagnosticsWriter.make_writer();
		sink.write_all(text.as_bytes()).expect("запись в sink");
		drop(sink);
	}

	#[test]
	fn diagnostics_writer_fills_ring_buffer() {
		// Task 25 (приёмка): буфер наполняется записями fmt-слоя.
		let _guard = TEST_SERIALIZER
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		clear_buffer();

		write_line("[test] строка 1\n");
		write_line("[test] строка 2\n");

		let buffer = LOG_BUFFER
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		assert_eq!(buffer.len(), 2, "обе строки в буфере");
		assert_eq!(buffer.back().unwrap(), "[test] строка 2\n");
	}

	#[test]
	fn ring_buffer_evicts_oldest_beyond_capacity() {
		let _guard = TEST_SERIALIZER
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		clear_buffer();

		for i in 0..(LOG_BUFFER_CAPACITY + 10) {
			write_line(&format!("[test] строка {i}\n"));
		}

		let buffer = LOG_BUFFER
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		assert_eq!(buffer.len(), LOG_BUFFER_CAPACITY, "ёмкость соблюдена");
		assert_eq!(
			buffer.front().unwrap(),
			"[test] строка 10\n",
			"старейшие вытеснены с головы"
		);
		assert_eq!(
			buffer.back().map(String::as_str),
			Some(format!("[test] строка {}\n", LOG_BUFFER_CAPACITY + 9).as_str())
		);
	}

	#[test]
	fn export_contains_header_and_buffer() {
		let _guard = TEST_SERIALIZER
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		clear_buffer();
		write_line("[test] экспортируемая строка\n");

		let text = export_logs();
		assert!(text.contains("povly-stream"), "версия в шапке: {text}");
		assert!(text.contains("ОС:"), "ОС в шапке");
		assert!(text.contains("RUST_LOG:"), "уровень в шапке");
		assert!(text.contains("логирование:"), "переключатель в шапке");
		assert!(
			text.contains("[test] экспортируемая строка"),
			"буфер в экспорте"
		);
	}

	fn temp_prefs_path(tag: &str) -> std::path::PathBuf {
		let dir = std::env::temp_dir().join(format!("povly-logging-test-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("временный каталог создан");
		dir.join(format!("{tag}.json"))
	}

	#[test]
	fn logging_prefs_roundtrip_keeps_enabled() {
		// Запрос 2026-12-24: переключатель логирования переживает
		// запись/чтение (logging.json).
		let path = temp_prefs_path("roundtrip");
		write_to(&path, &LoggingPrefs { enabled: true });
		assert_eq!(read_from(&path), LoggingPrefs { enabled: true });
		let _ = std::fs::remove_file(&path);
	}

	#[test]
	fn corrupt_logging_prefs_falls_back_to_disabled() {
		// Битый logging.json — выключено и warn, не паника.
		let path = temp_prefs_path("corrupt");
		std::fs::write(&path, "{ not json").expect("битый файл записан");
		assert_eq!(read_from(&path), LoggingPrefs::default());
		let _ = std::fs::remove_file(&path);
	}

	#[test]
	fn missing_logging_prefs_is_quiet_default() {
		// Первого запуска файла ещё нет — выключено без warn.
		let path = temp_prefs_path("missing-does-not-exist");
		let _ = std::fs::remove_file(&path);
		assert_eq!(read_from(&path), LoggingPrefs::default());
	}
}
