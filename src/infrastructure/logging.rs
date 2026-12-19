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
use std::path::PathBuf;
use std::sync::Mutex;

use tracing_subscriber::{EnvFilter, fmt, prelude::*};

/// Ёмкость кольцевого буфера логов (Task 25): последние 500 строк.
const LOG_BUFFER_CAPACITY: usize = 500;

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
/// ОС, уровень `RUST_LOG`) + кольцевой буфер целиком.
pub fn export_logs() -> String {
	let rust_log =
		std::env::var("RUST_LOG").unwrap_or_else(|_| "не задан (по умолчанию debug)".to_owned());
	let mut text = format!(
		"povly-stream {} · ОС: {} · RUST_LOG: {}\n—\n",
		env!("CARGO_PKG_VERSION"),
		std::env::consts::OS,
		rust_log,
	);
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
pub fn init() {
	// Мост log → tracing: сначала он, чтобы не терять записи между init().
	if let Err(err) = tracing_log::LogTracer::init() {
		eprintln!("[logging] LogTracer уже установлен: {err}");
	}

	let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("debug"));

	let subscriber = tracing_subscriber::registry()
		.with(filter)
		.with(fmt::layer().with_writer(DiagnosticsWriter));

	if let Err(err) = tracing::subscriber::set_global_default(subscriber) {
		eprintln!("[logging] не удалось установить глобальный подписчик: {err}");
	}

	tracing::debug!("[logging] subscriber инициализирован (RUST_LOG, default=debug)");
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
		assert!(
			text.contains("[test] экспортируемая строка"),
			"буфер в экспорте"
		);
	}
}
