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

// Task 4 (память, A/B): фичи аллокаторов взаимоисключающие —
// каждая определяет #[global_allocator], две сразу = ошибка компиляции.
#[cfg(all(feature = "jemalloc", feature = "mimalloc"))]
compile_error!("фичи jemalloc и mimalloc взаимоисключающие (два global_allocator)");

fn main() {
	// Ф5.5 (M2, эксперимент): аллокатор mimalloc — только за флагом
	// (--features mimalloc); A/B замер RSS, дефолтная сборка — std.
	#[cfg(feature = "mimalloc")]
	{
		#[global_allocator]
		static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
	}

	// Task 4 (память, A/B): jemalloc — за флагом, гейт linux-gnu;
	// пресет memory-priority — malloc_tune::init_allocator_preset().
	#[cfg(all(feature = "jemalloc", target_os = "linux", target_env = "gnu"))]
	{
		#[global_allocator]
		static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;
	}

	crate::ui::locale::restore();
	infrastructure::logging::init();
	// Ф5.4 (M4): Linux/glibc — лимит арен (M_ARENA_MAX, дефолт 2,
	// override POVLY_MALLOC_ARENA_MAX) и malloc_trim раз в минуту.
	// До спавна воркеров gpui/tokio: mallopt действует на будущие арены.
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	infrastructure::malloc_tune::init();
	tracing::info!(
		"[app.init] запуск povly-stream v{}",
		env!("CARGO_PKG_VERSION")
	);

	app::run();
}
