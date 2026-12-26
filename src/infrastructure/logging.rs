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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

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

/// Ф3.5: кеш переключателя. `is_enabled()` дёргают экспорт логов и
/// рендер настроек — чтение `logging.json` на каждый вызов было лишним
/// IO; флаг обновляется при старте (`init`) и переключении
/// (`set_enabled`), истина остаётся в `logging.json`.
static LOG_ENABLED: AtomicBool = AtomicBool::new(false);

/// Ротация экспортов логов (Ф3.5): при создании нового файла удаляются
/// экспорты старше N дней — каталог `<cache>/logs` не растёт бесконечно.
const LOG_RETENTION_DAYS: u64 = 14;

/// Состояние переключателя логирования, живущее в `logging.json`.
/// По умолчанию выключено: логи — инструмент разбора багов, а не
/// постоянный режим.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LoggingPrefs {
	#[serde(default)]
	pub enabled: bool,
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
	let rust_log = std::env::var("RUST_LOG").unwrap_or_else(|_| "не задан".to_owned());
	let mut text = format!(
		"povly-stream {} · ОС: {} · RUST_LOG: {} · логирование: {}\n—\n",
		env!("CARGO_PKG_VERSION"),
		std::env::consts::OS,
		rust_log,
		if is_enabled() { "вкл" } else { "выкл" },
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
/// Ф3.5: при создании нового файла — ротация каталога (старые экспорты
/// старше `LOG_RETENTION_DAYS` дней удаляются).
pub fn save_logs() -> std::io::Result<PathBuf> {
	let dir = crate::infrastructure::paths::cache_dir()
		.map(|base| base.join("logs"))
		.unwrap_or_else(std::env::temp_dir);
	std::fs::create_dir_all(&dir)?;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|d| d.as_nanos())
		.unwrap_or(0);
	let path = dir.join(format!(
		"{}-{stamp}.log",
		crate::infrastructure::paths::APP_ID
	));
	std::fs::write(&path, export_logs())?;
	// Ф3.5: ротация — старые экспорты удаляются при создании нового
	// файла; текущий (`keep`) не трогается.
	evict_old_logs(&dir, &path);
	Ok(path)
}

/// Файл экспорта лога для ротации (Ф3.5): путь и время модификации.
struct LogFile {
	path: PathBuf,
	modified: SystemTime,
}

/// Чистая функция ротации (паттерн `eviction_plan` из
/// `emotes/images.rs`): файлы старше `retention` — к удалению.
/// Метка времени из будущего (сбитые часы) считается свежей —
/// ничего не удаляем.
fn rotation_plan(files: Vec<LogFile>, now: SystemTime, retention: Duration) -> Vec<PathBuf> {
	files
		.into_iter()
		.filter(|file| now.duration_since(file.modified).unwrap_or_default() > retention)
		.map(|file| file.path)
		.collect()
}

/// Ротация каталога экспорта (Ф3.5): удалить логи старше
/// `LOG_RETENTION_DAYS` дней. Текущий файл (`keep`) не трогаем;
/// совпадение — только по имени экспорта приложения
/// (`<APP_ID>-<штамп>.log`), чужие файлы каталога не удаляются.
/// Ошибки — warn: чистка не должна ронять экспорт.
fn evict_old_logs(dir: &Path, keep: &Path) {
	let Ok(entries) = std::fs::read_dir(dir) else {
		return;
	};
	let prefix = format!("{}-", crate::infrastructure::paths::APP_ID);
	let mut files = Vec::new();
	for entry in entries.flatten() {
		let path = entry.path();
		if path == keep {
			continue;
		}
		if path.extension().and_then(|ext| ext.to_str()) != Some("log") {
			continue;
		}
		let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
			continue;
		};
		if !name.starts_with(&prefix) {
			continue;
		}
		if let Ok(meta) = entry.metadata()
			&& let Ok(modified) = meta.modified()
		{
			files.push(LogFile { path, modified });
		}
	}
	let now = SystemTime::now();
	let retention = Duration::from_secs(LOG_RETENTION_DAYS * 24 * 60 * 60);
	for path in rotation_plan(files, now, retention) {
		match std::fs::remove_file(&path) {
			Ok(()) => tracing::debug!("[logging] ротация: удалён старый лог {}", path.display()),
			Err(err) => tracing::warn!("[logging] ротация: не удалён {}: {err}", path.display()),
		}
	}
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
	// Ф3.5: кеш переключателя синхронизируется при старте.
	LOG_ENABLED.store(enabled, Ordering::Relaxed);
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
	if enabled { ENABLED_DIRECTIVE } else { "off" }
}

/// Переключить логирование (окно настроек): перезагрузка фильтра на
/// лету + сохранение в `logging.json` (переживает перезапуск).
/// Возвращает `false`, если живой фильтр не изменён — задан `RUST_LOG`,
/// который перекрывает переключатель.
pub fn set_enabled(enabled: bool) -> bool {
	persist(enabled);
	// Ф3.5: кеш зеркалит logging.json — независимо от RUST_LOG
	// (переключатель отражает сохранённое состояние, а не живой фильтр).
	LOG_ENABLED.store(enabled, Ordering::Relaxed);
	if std::env::var("RUST_LOG").is_ok() {
		tracing::debug!("[logging] RUST_LOG задан — переключатель не влияет на уровень");
		return false;
	}
	if let Some(handle) = FILTER_HANDLE.get() {
		let _ = handle.reload(EnvFilter::new(default_directive(enabled)));
		tracing::debug!("[logging] логирование переключено: {enabled} (live, без перезапуска)");
		return true;
	}
	false
}

/// Текущее состояние переключателя (для свитча в настройках).
/// Ф3.5: чтение кеша (AtomicBool) вместо `logging.json` на каждый вызов.
pub fn is_enabled() -> bool {
	LOG_ENABLED.load(Ordering::Relaxed)
}

/// Путь `logging.json` (None — config_dir недоступен).
fn logging_path() -> Option<PathBuf> {
	crate::infrastructure::paths::config_dir().map(|dir| dir.join(LOGGING_FILE))
}

/// Толерантное чтение из файла: нет файла — дефолт (выключено, тихо,
/// первый запуск), битый JSON — warn + дефолт. Ф3.3: разбор через общий
/// `config::read_json` вместо собственной копии паттерна.
fn read_from(path: &Path) -> LoggingPrefs {
	crate::infrastructure::config::read_json::<LoggingPrefs>(path, "logging").unwrap_or_default()
}

/// Запись в файл с созданием каталога; ошибки логируются, не паникуют.
/// Ф3.2: атомарная запись (`config::write_json_atomic`, tmp + rename).
fn write_to(path: &Path, prefs: &LoggingPrefs) {
	if let Some(dir) = path.parent()
		&& let Err(err) = std::fs::create_dir_all(dir)
	{
		tracing::warn!("[logging] каталог конфига {}: {err}", dir.display());
		return;
	}
	if let Err(err) = crate::infrastructure::config::write_json_atomic(path, prefs, "logging") {
		tracing::warn!("[logging] запись {}: {err}", path.display());
	} else {
		tracing::debug!(
			"[logging] настройки логирования сохранены: {}",
			path.display()
		);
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

	/// Установить mtime файла N дней назад (`File::set_times`, std).
	fn set_mtime_days_ago(path: &Path, days: u64) {
		let ago = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
		let file = std::fs::OpenOptions::new()
			.write(true)
			.open(path)
			.expect("файл открыт для установки mtime");
		file.set_times(std::fs::FileTimes::new().set_modified(ago))
			.expect("mtime установлен");
	}

	#[test]
	fn rotation_plan_deletes_only_expired() {
		// Ф3.5: чистая функция ротации — старше retention удаляются,
		// свежие и «из будущего» (сбитые часы) остаются.
		let now = SystemTime::now();
		let files = vec![
			LogFile {
				path: PathBuf::from("old.log"),
				modified: now - Duration::from_secs((LOG_RETENTION_DAYS + 1) * 24 * 60 * 60),
			},
			LogFile {
				path: PathBuf::from("fresh.log"),
				modified: now - Duration::from_secs(60),
			},
			LogFile {
				path: PathBuf::from("future.log"),
				modified: now + Duration::from_secs(60),
			},
		];
		let doomed = rotation_plan(
			files,
			now,
			Duration::from_secs(LOG_RETENTION_DAYS * 24 * 60 * 60),
		);
		assert_eq!(doomed, vec![PathBuf::from("old.log")]);
	}

	#[test]
	fn evict_old_logs_removes_expired_and_keeps_current() {
		// Ф3.5: ротация каталога — просроченный экспорт удалён, свежий
		// и текущий не тронуты, чужой файл без префикса APP_ID не удалён.
		let dir = std::env::temp_dir().join(format!("povly-logging-rotate-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("временный каталог создан");

		let old_path = dir.join(format!("{}-111.log", crate::infrastructure::paths::APP_ID));
		std::fs::write(&old_path, "старый экспорт").expect("старый лог записан");
		set_mtime_days_ago(&old_path, LOG_RETENTION_DAYS + 1);

		let fresh_path = dir.join(format!("{}-222.log", crate::infrastructure::paths::APP_ID));
		std::fs::write(&fresh_path, "свежий экспорт").expect("свежий лог записан");
		let stranger = dir.join("stranger.log");
		std::fs::write(&stranger, "чужой файл").expect("чужой файл записан");

		let current = dir.join(format!("{}-333.log", crate::infrastructure::paths::APP_ID));
		std::fs::write(&current, "текущий экспорт").expect("текущий лог записан");

		evict_old_logs(&dir, &current);

		assert!(!old_path.exists(), "просроченный экспорт удалён");
		assert!(fresh_path.exists(), "свежий экспорт остался");
		assert!(current.exists(), "текущий файл не удалён");
		assert!(stranger.exists(), "чужой файл не удалён");
		let _ = std::fs::remove_dir_all(&dir);
	}
}
