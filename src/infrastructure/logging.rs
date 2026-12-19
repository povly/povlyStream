//! Логирование: `tracing` — главный фасад приложения, `log` — мост для gpui.
//!
//! Экосистема расколота на два фасада: gpui и компоненты пишут через `log`,
//! наш сетевой/UI-код — через `tracing`. Мост `tracing-log` собирает всё
//! в один бэкенд `tracing-subscriber`. Уровень управляется `RUST_LOG`;
//! по умолчанию — `debug` (verbose-режим разработки, см. настройки плана).

use tracing_subscriber::{EnvFilter, fmt, prelude::*};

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
		.with(fmt::layer());

	if let Err(err) = tracing::subscriber::set_global_default(subscriber) {
		eprintln!("[logging] не удалось установить глобальный подписчик: {err}");
	}

	tracing::debug!("[logging] subscriber инициализирован (RUST_LOG, default=debug)");
}
