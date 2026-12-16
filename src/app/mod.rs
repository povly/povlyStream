//! Каркас приложения: запуск GPUI-платформы и создание окна.
//!
//! Composition Root по ARCHITECTURE.md: здесь собираются зависимости —
//! tokio-рантайм, хаб чата, состояние — и регистрируются как GPUI-глобалы,
//! чтобы UI и обработчики имели к ним доступ (`cx.global::<…>()`).
//! Конкретные адаптеры транспортов появляются в фабриках UI (`ui/main.rs`).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::{component::init, component::ThemeRegistry, component::TitleBar, *};

use crate::chat::hub::{Backoff, ChatHub};
use crate::emotes::bttv::BttvProvider;
use crate::emotes::cache::EmoteCache;
use crate::emotes::ffz::FfzProvider;
use crate::emotes::images::ImageCache;
use crate::emotes::provider::EmoteProvider;
use crate::emotes::seventv::SevenTvProvider;
use crate::infrastructure::http_client::ReqwestHttpClient;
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

/// Глобал смайлов: общий кеш наборов + собранные провайдеры + дисковый
/// кеш картинок. Провайдеры собираются только здесь (Composition Root,
/// ARCHITECTURE.md); UI работает с ними через трейт.
pub struct EmoteGlobal {
	pub cache: Arc<EmoteCache>,
	pub images: Arc<ImageCache>,
	pub providers: Vec<Arc<dyn EmoteProvider>>,
}

impl Global for EmoteGlobal {}

/// Сборка смайлового слоя: кеш, дисковый кеш картинок и провайдеры на
/// общем HTTP-клиенте. Клиент нужен и gpui (загрузка `img(url)`), и
/// провайдерам, и дисковому кешу — один на всех.
fn emote_global(http: &reqwest::Client) -> EmoteGlobal {
	let cache = Arc::new(EmoteCache::new());
	let images = Arc::new(ImageCache::new(http.clone()));

	let providers: Vec<Arc<dyn EmoteProvider>> = vec![
		Arc::new(BttvProvider::with_client(http.clone())),
		Arc::new(SevenTvProvider::with_client(http.clone())),
		Arc::new(FfzProvider::with_client(http.clone())),
	];
	tracing::debug!(
		count = providers.len(),
		"[app.init] провайдеры смайлов собраны"
	);

	EmoteGlobal {
		cache,
		images,
		providers,
	}
}

/// Каталог тем: cwd/themes → рядом с бинарником → корень проекта из
/// target/… Относительный путь ломается, если бинарник запущен не из
/// корня проекта (Task 15.9 — release-бинарник запускали не из каталога).
fn themes_dir() -> PathBuf {
	let mut candidates = vec![PathBuf::from("themes")];
	if let Ok(exe) = std::env::current_exe()
		&& let Some(dir) = exe.parent()
	{
		candidates.push(dir.join("themes"));
		candidates.push(dir.join("../../themes"));
	}
	for path in candidates {
		if path.is_dir() {
			tracing::info!("[app.init] каталог тем: {}", path.display());
			return path;
		}
	}
	tracing::warn!("[app.init] каталог тем не найден — только встроенные Default");
	PathBuf::from("themes")
}

/// Запуск приложения: платформа gpui → инициализация компонентов →
/// сборка зависимостей → окно.
pub fn run() {
	application()
		.with_assets(crate::assets::AppAssets)
		.run(|cx| {
			init(cx);

			// 0. Стандартные темы gpui-kit: каталог themes/ проекта грузится
			// в реестр (плюс встроенные Default Light/Dark всегда доступны).
			if let Err(err) = ThemeRegistry::watch_dir(
				themes_dir(),
				cx,
				// Task 15.9: диагностика — сколько тем реально в реестре и
				// какие файлы не загрузились (причины в failed_files).
				|cx| {
					let registry = ThemeRegistry::global(cx);
					for failure in registry.failed_files() {
						tracing::warn!("[app.init] файл тем не загрузился: {failure:?}");
					}
					tracing::info!(
						"[app.init] тем в реестре: {} (failed_files: {})",
						registry.themes().len(),
						registry.failed_files().len()
					);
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

			// 1.5. Общий HTTP-клиент: провайдеры смайлов + дисковый кеш
			// картинок + загрузка удалённых картинок gpui (`img(url)` без
			// зарегистрированного клиента падает с «No HttpClient available»
			// — наблюдение 2026-12-12). Сборка клиента практически не может
			// упасть (TLS-инициализация) — как и tokio runtime, expect.
			let shared_http = reqwest::Client::builder()
				.user_agent(concat!("povly-stream/", env!("CARGO_PKG_VERSION")))
				.timeout(Duration::from_secs(15))
				.build()
				.expect("reqwest-клиент должен собираться");
			let tokio = cx.global::<TokioGlobal>().0.handle().clone();
			cx.set_http_client(ReqwestHttpClient::new(shared_http.clone(), tokio));
			tracing::debug!("[app.init] HTTP-клиент gpui зарегистрирован");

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

			// 3.1. Смайлы: кеш + дисковый кеш картинок + провайдеры
			// (Composition Root). Сама загрузка глобальных наборов —
			// фоновая, в корневом view (ui/main.rs).
			cx.set_global(emote_global(&shared_http));

			tracing::info!("[app.init] зависимости собраны, открываем окно");

			// 4. Окно: корневой view получает приёмник событий хаба
			// и хендл окна (для уведомлений из pump-задачи).
			// Анимация GIF при неактивном окне (Task 15.2): снимаем лимит
			// ~30 fps для неактивного окна — иначе гифки замирают при
			// переключении на другое приложение.
			let mut window_options = TitleBar::window_options();
			window_options.inactive_frame_interval = None;
			open_window(window_options, cx, |window, cx| {
				cx.new(|cx| BaseRender::new(event_rx, window.window_handle(), cx))
			})
			.detach_and_log_err(cx);
		});
}
