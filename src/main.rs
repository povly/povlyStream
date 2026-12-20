//! Точка входа povly-stream: логирование → приложение (Composition Root).


// Локализация: en — дефолт, ru — перевод. Обе локали вшиваются в бинарь.
rust_i18n::i18n!("locales", fallback = "en");
mod app;
mod assets;
mod chat;
mod emotes;
mod infrastructure;
mod kick;
mod state;
mod twitch;
mod ui;
mod vk;
mod youtube;

fn main() {
	crate::ui::locale::restore();
	infrastructure::logging::init();
	tracing::info!(
		"[app.init] запуск povly-stream v{}",
		env!("CARGO_PKG_VERSION")
	);

	app::run();
}
