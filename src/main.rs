//! Точка входа povly-stream: логирование → приложение (Composition Root).

mod app;
mod assets;
mod chat;
mod emotes;
mod infrastructure;
mod state;
mod twitch;
mod ui;

fn main() {
	infrastructure::logging::init();
	tracing::info!(
		"[app.init] запуск povly-stream v{}",
		env!("CARGO_PKG_VERSION")
	);

	app::run();
}
