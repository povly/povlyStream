//! Точка входа povly-stream: логирование → приложение (Composition Root).

// GUI-приложение: в release-сборках Windows без консольного окна
// (в debug консоль остаётся — там живёт вывод логов).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// Локализация: en — дефолт, ru — перевод. Обе локали вшиваются в бинарь.
rust_i18n::i18n!("locales", fallback = "en");
mod app;
mod assets;
mod chat;
mod emotes;
mod goodgame;
mod infrastructure;
mod kick;
mod overlay;
mod state;
mod twitch;
mod ui;
mod vk;
mod youtube;

fn main() {
	// Ф5.5 (M2, эксперимент): аллокатор mimalloc — только за флагом
	// (--features mimalloc); A/B замер RSS, дефолтная сборка — std.
	#[cfg(feature = "mimalloc")]
	{
		#[global_allocator]
		static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
	}

	crate::ui::locale::restore();
	infrastructure::logging::init();
	tracing::info!(
		"[app.init] запуск povly-stream v{}",
		env!("CARGO_PKG_VERSION")
	);

	app::run();
}
