//! Каркас приложения: запуск GPUI-платформы и создание окна.
//!
//! Composition Root по ARCHITECTURE.md: здесь собираются зависимости —
//! tokio-рантайм, хаб чата, состояние — и регистрируются как GPUI-глобалы,
//! чтобы UI и обработчики имели к ним доступ (`cx.global::<…>()`).
//! Конкретные адаптеры транспортов появляются в фабриках UI (`ui/main.rs`).

use std::sync::Mutex;

use gpui_kit::{component::init, component::ThemeRegistry, component::TitleBar, *};

use crate::chat::hub::{Backoff, ChatHub};
use crate::state::{AppState, StateGlobal};
use crate::ui::main::BaseRender;

/// Глобальный tokio-рантайм для транспортов (Runtime: Send + Sync).
/// Держится живым в глобале GPUI — дропать нельзя, умирят задачи хаба.
pub struct TokioGlobal(pub tokio::runtime::Runtime);

impl Global for TokioGlobal {}

/// Глобальный хаб чата. Методы хаба асинхронные, но это спавн-операции
/// (быстрые, без сетевого IO на вызывающем потоке) — UI вызывает их
/// через `handle.block_on`.
pub struct HubGlobal {
	pub hub: Mutex<ChatHub>,
}

impl Global for HubGlobal {}

/// Запуск приложения: платформа gpui → инициализация компонентов →
/// сборка зависимостей → окно.
pub fn run() {
	application()
		.with_assets(assets::Assets)
		.run(|cx| {
			init(cx);

			// 0. Стандартные темы gpui-kit: каталог themes/ проекта грузится
			// в реестр (плюс встроенные Default Light/Dark всегда доступны).
			if let Err(err) = ThemeRegistry::watch_dir(
				std::path::PathBuf::from("themes"),
				cx,
				|_cx| {
					tracing::debug!("[app.init] каталог themes перечитан");
				},
			) {
				tracing::warn!("[app.init] не удалось подключить каталог themes/: {err}");
			}

			// 1. Tokio-рантайм: сетевые транспорты живут в нём (ARCHITECTURE.md).
			let runtime = tokio::runtime::Builder::new_multi_thread()
				.enable_all()
				.build()
				.expect("tokio runtime должен создаваться");
			cx.set_global(TokioGlobal(runtime));
			tracing::debug!("[app.init] tokio-рантайм поднят");

			// 2. Хаб: единый поток ChatEvent для UI.
			let (event_tx, event_rx) = tokio::sync::mpsc::channel(256);
			let hub = ChatHub::new(event_tx, Backoff::production());
			cx.set_global(HubGlobal {
				hub: Mutex::new(hub),
			});
			tracing::debug!("[app.init] хаб чата создан");

			// 3. Состояние приложения (демо-сообщения до первого подключения).
			let state_entity = cx.new(|_| AppState::new().with_demo());
			cx.set_global(StateGlobal { state: state_entity });

			tracing::info!("[app.init] зависимости собраны, открываем окно");

			// 4. Окно: корневой view получает приёмник событий хаба
			// и хендл окна (для уведомлений из pump-задачи).
			open_window(TitleBar::window_options(), cx, |window, cx| {
				cx.new(|cx| BaseRender::new(event_rx, window.window_handle(), cx))
			})
			.detach_and_log_err(cx);
		});
}
