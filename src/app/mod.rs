//! Каркас приложения: запуск GPUI-платформы и создание окна.
//!
//! Composition Root по ARCHITECTURE.md: здесь собираются зависимости —
//! tokio-рантайм, хаб чата, состояние — и регистрируются как GPUI-глобалы,
//! чтобы UI и обработчики имели к ним доступ (`cx.global::<…>()`).
//! Конкретные адаптеры транспортов появляются в фабриках UI (`ui/main.rs`).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::{component::TitleBar, component::init, *};

use futures::FutureExt as _;

use crate::chat::hub::{Backoff, ChatHub};
use crate::emotes::bttv::BttvProvider;
use crate::emotes::cache::EmoteCache;
use crate::emotes::ffz::FfzProvider;
use crate::emotes::goodgame::GoodGameProvider;
use crate::emotes::images::ImageCache;
use crate::emotes::provider::EmoteProvider;
use crate::emotes::seventv::SevenTvProvider;
use crate::infrastructure::http_client::ReqwestHttpClient;
use crate::state::{AppState, StateGlobal};
use crate::twitch::eventsub::{EventSubClient, SuspiciousStatus, discover as eventsub_discover};
use crate::twitch::helix::{HelixCredentials, HelixError};
use crate::ui::main::BaseRender;

/// Глобальный tokio-рантайм для транспортов (Runtime: Send + Sync).
/// Держится живым в глобале GPUI — дропать нельзя, умирят задачи хаба.
pub struct TokioGlobal(pub tokio::runtime::Runtime);

impl Global for TokioGlobal {}

/// Глобальный хаб чата. Методы хаба асинхронные, но это спавн-операции
/// (Task 4: UI больше не блокирует поток через block_on) — операции без
/// сети идут синхронно под коротким lock, ожидание ответа disconnect —
/// в gpui-задаче; Arc позволяет вызывать connect из задачи tokio-рантайма.
pub struct HubGlobal {
	pub hub: Arc<Mutex<ChatHub>>,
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

/// Ф4.7: единые HTTP-клиенты приложения: `app` — UA приложения
/// (gpui-картинки, Helix, YouTube, смайлы), `browser` — браузерный UA
/// (Kick realtime, GoodGame API). Клон дёшев (Arc внутри).
pub struct HttpGlobal {
	pub app: reqwest::Client,
	pub browser: reqwest::Client,
}

impl Global for HttpGlobal {}

/// Глобал досье (Task 19): общий HTTP-клиент + учётные данные Helix.
/// `credentials: None` — токен не настроен: карточка зрителя работает
/// в режиме деградации (только локальная история). Меняется из окна
/// настроек; контроллер досье подхватывает замену за один тик.
pub struct HelixGlobal {
	http: reqwest::Client,
	credentials: std::sync::RwLock<Option<Arc<HelixCredentials>>>,
}

impl Global for HelixGlobal {}

impl HelixGlobal {
	pub fn new(http: reqwest::Client) -> Self {
		Self {
			http,
			credentials: std::sync::RwLock::new(None),
		}
	}

	/// Клон общего HTTP-клиента (reqwest::Client — дешёвый Arc-клон).
	pub fn http(&self) -> reqwest::Client {
		self.http.clone()
	}

	pub fn credentials(&self) -> Option<Arc<HelixCredentials>> {
		self.credentials.read().unwrap().clone()
	}

	pub fn set_credentials(&self, credentials: HelixCredentials) {
		*self.credentials.write().unwrap() = Some(Arc::new(credentials));
	}
}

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
		Arc::new(GoodGameProvider::with_client(http.clone())),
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

/// Запуск приложения: платформа gpui → инициализация компонентов →
/// сборка зависимостей → окно.
pub fn run() {
	// Ф5.1: TLS-провайдер ring вместо дефолтного aws-lc-rs — заметно
	// меньше бинарь (C/asm-бэкенд aws-lc-sys не вэндорится). До первой
	// сборки HTTP-клиента; повторная установка невозможна (global once).
	// Deprecated в 0.23 «нет post-quantum» — осознанно: целевые серверы
	// (Twitch/Kick/VK/GG) работают на классическом обмене ключами.
	#[allow(deprecated)]
	rustls::crypto::ring::default_provider()
		.install_default()
		.expect("TLS-провайдер ring должен устанавливаться один раз");
	application()
		.with_assets(crate::assets::AppAssets)
		.run(|cx| {
			init(cx);

			// Отложенная замена бинарника от прошлого обновления (.old):
			// запущенный exe нельзя перезаписать — updater переименовывает.
			crate::infrastructure::updater::cleanup_old_binary();

			// 0. Темы: bootstrap из поставки themes/ (рядом с бинарником,
			// она же в релизных архивах) в каталог пользователя + слежение
			// за каталогом + восстановление последней выбранной темы.
			// Прежний watch_dir требовал каталог рядом и без него тем
			// не было (фикс «при билде не подключаются новые темы», 2026-12-19).
			crate::ui::theme::init_themes(cx);

			// 1. Tokio-рантайм: сетевые транспорты живут в нём (ARCHITECTURE.md).
			// Ф5.2: worker_threads — POVLY_TOKIO_WORKERS (если задан и
			// вменяем) или clamp(ядра, 2..=4): десктопному чату не нужны
			// воркеры на каждое ядро, свободные ядра — GPU/рендеру и ОС.
			let workers = std::env::var("POVLY_TOKIO_WORKERS")
				.ok()
				.and_then(|v| v.trim().parse::<usize>().ok())
				.filter(|workers| (1..=64).contains(workers))
				.unwrap_or_else(|| {
					std::thread::available_parallelism()
						.map(|n| n.get().clamp(2, 4))
						.unwrap_or(2)
				});
			let runtime = tokio::runtime::Builder::new_multi_thread()
				.worker_threads(workers)
				.enable_all()
				.build()
				.expect("tokio runtime должен создаваться");
			cx.set_global(TokioGlobal(runtime));
			tracing::debug!(workers, "[app.init] tokio-рантайм поднят");

			// 1.5. Единые HTTP-клиенты (Ф4.7): `app` — UA приложения
			// (провайдеры смайлов, дисковый кеш картинок, Helix, YouTube,
			// апдейтер), `browser` — браузерный UA (Kick realtime,
			// GoodGame API). Каждый строится ОДИН раз здесь — больше
			// client_builder в проде не вызывается. Клиент gpui для загрузки
			// удалённых картинок (`img(url)` без зарегистрированного клиента
			// падает с «No HttpClient available» — наблюдение 2026-12-12)
			// получает тот же `app`. Сборка клиента практически не может
			// упасть (TLS-инициализация) — как и tokio runtime, expect.
			let shared_http = crate::infrastructure::http::client_builder()
				.build()
				.expect("reqwest-клиент приложения должен собираться");
			let browser_http = crate::infrastructure::http::client_builder()
				.user_agent(crate::infrastructure::http::BROWSER_UA)
				.build()
				.expect("браузерный reqwest-клиент должен собираться");
			cx.set_global(HttpGlobal {
				app: shared_http.clone(),
				browser: browser_http,
			});
			let tokio = cx.global::<TokioGlobal>().0.handle().clone();
			// gpui-мост — тот же клиент приложения (HttpGlobal.app).
			cx.set_http_client(ReqwestHttpClient::new(shared_http.clone(), tokio));
			tracing::debug!("[app.init] HTTP-клиенты app+browser собраны, gpui зарегистрирован");

			// 2. Хаб: единый поток ChatEvent для UI.
			let (event_tx, event_rx) = tokio::sync::mpsc::channel(256);
			let hub = ChatHub::new(event_tx, Backoff::production());
			cx.set_global(HubGlobal {
				hub: Arc::new(Mutex::new(hub)),
			});
			tracing::debug!("[app.init] хаб чата создан");

			// 2.0. Шина оверлея (Plan Task 5): UI-pump публикует готовые
			// вьюхи/статусы; подписчик — сервер оверлея (Plan Task 6).
			// Получателей нет (сервер выключен) — send даёт Err, тихо.
			let (overlay_tx, _) =
				tokio::sync::broadcast::channel::<crate::overlay::models::OverlayEvent>(64);

			// 2.1. Graceful shutdown (Task 11): при закрытии приложения —
			// штатный disconnect всех связей с общим таймаутом 2 c:
			// WS close-фреймы (kick/vk/eventsub), IRC part (twitch).
			// Abort задач (ConnectionCtl::drop) остаётся страховкой.
			{
				let hub = cx.global::<HubGlobal>().hub.clone();
				let subscription = cx.on_app_quit(move |app| {
					let hub = hub.clone();
					// Таймер — исполнителя gpui (Task 4-фикс: tokio::time
					// в gpui-задаче паникует «no reactor running»).
					let bg = app.background_executor().clone();
					async move {
						tracing::info!("[app.shutdown] graceful-закрытие связей");
						let mut replies = Vec::new();
						{
							let mut guard = hub.lock().unwrap();
							for key in guard.connections() {
								match guard.disconnect_request(&key) {
									Ok(reply) => replies.push((key, reply)),
									Err(err) => tracing::warn!(
										"[app.shutdown] связь {} уже не отвечает: {err}",
										key.label()
									),
								}
							}
						}
						let deadline =
							std::time::Instant::now() + std::time::Duration::from_secs(2);
						for (key, reply) in replies {
							let remaining =
								deadline.saturating_duration_since(std::time::Instant::now());
							let mut timer = bg.timer(remaining).fuse();
							let mut reply = reply.fuse();
							futures::select! {
								res = reply => match res {
									Ok(Ok(())) => {
										tracing::info!("[app.shutdown] {} закрыта", key.label());
									}
									Ok(Err(err)) => tracing::warn!(
										"[app.shutdown] {}: транспорт сообщил об ошибке: {err}",
										key.label()
									),
									Err(_) => tracing::warn!(
										"[app.shutdown] {}: задача связи не ответила",
										key.label()
									),
								},
								() = timer => {
									tracing::warn!(
										"[app.shutdown] {}: таймаут закрытия — обрываем",
										key.label()
									);
								}
							}
						}
						tracing::info!("[app.shutdown] связи закрыты (или оборваны по таймауту)");
					}
				});
				// Подписка живёт до конца приложения — не отписываемся.
				std::mem::forget(subscription);
			}

			// 3. Состояние приложения: пустой журнал — живые сообщения
			// приходят от подключённых платформ (демо-чат убран,
			// фидбек 2026-12-22).
			let state_entity = cx.new(|_| AppState::new());
			cx.set_global(StateGlobal {
				state: state_entity,
			});

			// 3.1. Смайлы: кеш + дисковый кеш картинок + провайдеры
			// (Composition Root). Сама загрузка глобальных наборов —
			// фоновая, в корневом view (ui/main.rs). Чистка дискового
			// кеша при старте переехала в шаг 3.3 (Ф5.3: лимит берётся
			// из chat.json, а не из константы).
			cx.set_global(emote_global(&shared_http));

			// 3.2. Досье (Task 19): учётные данные Helix. Файла может не
			// быть — это норма: карточка деградирует до локальной истории;
			// токен, сохранённый из окна настроек, подхватывается на ходу.
			let helix_global = HelixGlobal::new(shared_http.clone());
			match HelixCredentials::load() {
				Ok(credentials) => {
					tracing::info!("[app.init] учётные данные Helix загружены — досье активно");
					helix_global.set_credentials(credentials);
				}
				Err(err) => {
					tracing::info!(
						"[app.init] токен Twitch не настроен ({err}) — карточка зрителя без профиля"
					);
				}
			}
			cx.set_global(helix_global);
			spawn_helix_controller(cx);

			// 3.3. Настройки чата (запрос 2026-12-22): ник упоминаний +
			// размер текста, отдельный глобал (ARCHITECTURE: state→ui
			// не тиражируем). chat.json может отсутствовать — норма.
			let chat_prefs = crate::ui::preferences::load();
			let chat_prefs_entity = cx.new(|_| chat_prefs.clone());
			cx.set_global(crate::ui::preferences::ChatPrefsGlobal {
				prefs: chat_prefs_entity,
			});
			tracing::debug!("[app.init] настройки чата загружены");

			// Ф5.3: бюджеты кешей из chat.json — бюджет декодированных
			// кадров движка gpui (vendor-патч image_cache) и чистка
			// дискового кеша картинок при старте (Task 9: spawn_blocking,
			// запуск не ждём). Дефолты chat.json = прежние константы,
			// поведение без настроек не меняется.
			crate::ui::preferences::apply_cache_budgets(
				cx,
				chat_prefs.image_cache_mb,
				chat_prefs.disk_cache_mb,
			);

			// 3.4. OBS-оверлей (Plan Task 6, запрос 2026-12-24): конфиг
			// overlay.json, пресеты тем, статус-глобал и сервер на
			// 127.0.0.1. Глобал регистрируется всегда — настройки читают
			// статус и при server_enabled: false.
			let overlay_prefs = crate::overlay::prefs::load();
			crate::overlay::presets::bootstrap_default_dir();
			let overlay_prefs_entity = cx.new(|_| overlay_prefs.clone());
			let overlay_status = Arc::new(std::sync::Mutex::new(
				crate::overlay::server::ServerStatus::Disabled,
			));
			let overlay_themes_dirs: Vec<std::path::PathBuf> = [
				crate::infrastructure::paths::config_dir().map(|d| d.join("themes")),
				std::env::current_dir().ok().map(|d| d.join("themes")),
				std::env::current_exe()
					.ok()
					.and_then(|e| e.parent().map(|p| p.join("themes"))),
				Some(std::path::PathBuf::from("/usr/share/povly-stream/themes")),
			]
			.into_iter()
			.flatten()
			.collect();
			cx.set_global(crate::overlay::server::OverlayGlobal {
				status: Arc::clone(&overlay_status),
				shutdown: Arc::new(std::sync::Mutex::new(None)),
				bus: overlay_tx.clone(),
				prefs: overlay_prefs_entity,
				paths: crate::overlay::server::OverlayPaths {
					prefs_path: crate::overlay::prefs::preference_path().unwrap_or_default(),
					presets_dir: crate::overlay::presets::user_presets_dir().unwrap_or_default(),
					cache_images_dir: crate::emotes::images::root_dir(),
					themes_dirs: overlay_themes_dirs.clone(),
				},
			});
			// Запуск/остановка — apply_from_global(): тот же путь, что и
			// из настроек при смене порта/тумблера (Plan Task 10).
			crate::overlay::server::apply_from_global(cx);

			// Graceful shutdown оверлея (Plan Task 6): сигнал watch-каналу
			// — axum завершает соединения штатно (pump и serve в tokio).
			{
				let overlay_shutdown = cx
					.global::<crate::overlay::server::OverlayGlobal>()
					.shutdown
					.clone();
				let overlay_quit = cx.on_app_quit(move |_app| {
					let shutdown = Arc::clone(&overlay_shutdown);
					async move {
						if let Ok(mut guard) = shutdown.lock()
							&& let Some(tx) = guard.take()
						{
							let _ = tx.send(());
							tracing::info!("[app.shutdown] сервер оверлея: сигнал остановки");
						}
					}
				});
				drop(overlay_quit);
			}

			// Смоулы — контент стримерского чата, а не декорация интерфейса:
			// системная настройка «уменьшить движение» (GNOME enable-animations,
			// Windows «эффекты анимации», macOS Reduce Motion) не должна
			// замораживать анимацию эмодзи. Allow снимает ownership у портала
			// (gpui-base::reduce_motion читает XDG-портал после gpui_component::init).
			gpui_kit::base::set_reduce_motion_preference(
				gpui_kit::base::ReduceMotionPreference::Allow,
				cx,
			);
			tracing::info!("[app.init] зависимости собраны, открываем окно");

			// 4. Окно: корневой view получает приёмник событий хаба
			// и хендл окна (для уведомлений из pump-задачи).
			// Анимация GIF при неактивном окне (Task 15.2): снимаем лимит
			// ~30 fps для неактивного окна — иначе гифки замирают при
			// переключении на другое приложение.
			let mut window_options = TitleBar::window_options();
			// Заголовок окна ОС (таскбар/alt-tab): window_options() ставит
			// title=None, приложение зовём PovlyStream.
			if let Some(titlebar) = window_options.titlebar.as_mut() {
				titlebar.title = Some("PovlyStream".into());
			}
			window_options.inactive_frame_interval = None;
			// Идентичность окна для таскбара: app_id (Wayland: xdg_toplevel,
			// X11: WM_CLASS) обязан совпадать со StartupWMClass в
			// packaging/linux/povly-stream.desktop — иначе композитор не
			// сопоставит окно с иконкой povly-stream из hicolor (2026-12-19).
			window_options.app_id = Some(crate::infrastructure::paths::APP_ID.into());
			open_window(window_options, cx, move |window, cx| {
				cx.new(|cx| {
					BaseRender::new(event_rx, overlay_tx.clone(), window.window_handle(), cx)
				})
			})
			.detach_and_log_err(cx);

			// CI/профилирование: POVLY_AUTOQUIT_SECS=N — штатный авто-выход
			// через N секунд. Нужен headless-сбору PGO-профиля
			// (.github/workflows/pgo.yml: Xvfb-прогон, profraw пишется только
			// при корректном завершении) и smoke-проверкам сборок.
			// Без переменной — не активна.
			if let Ok(secs) = std::env::var("POVLY_AUTOQUIT_SECS")
				&& let Ok(secs) = secs.parse::<u64>()
				&& secs > 0
			{
				tracing::info!("[app.init] авто-выход через {secs} c (POVLY_AUTOQUIT_SECS)");
				cx.spawn(async move |cx| {
					let executor = cx.update(|app| app.background_executor().clone());
					executor.timer(Duration::from_secs(secs)).await;
					cx.update(|app| app.quit());
					tracing::info!("[app.quit] авто-выход выполнен");
				})
				.detach();
			}

			// Проверка обновлений: тихо, раз за запуск; уведомление в
			// главное окно при новой версии. Самообновления нет — обновление
			// штатным способом платформы (infrastructure/update_check.rs,
			// docs/packaging.md).
			if let Some(main_window) = cx.windows().pop() {
				crate::infrastructure::update_check::spawn(
					cx,
					shared_http.clone(),
					cx.global::<TokioGlobal>().0.handle().clone(),
					main_window,
				);
			}
		});
}

/// Контроллер досье (Task 18/19): EventSub-подписки по известным
/// Twitch-каналам + перекачка событий suspicious в состояние.
///
/// Живёт в gpui-исполнителе: состояние трогает через `cx.update`,
/// сеть — только через tokio-рантайм (`tokio_handle.spawn`: reqwest и
/// WS требуют tokio-контекст), таймер — исполнителя gpui
/// (`tokio::time::sleep` в этой задаче недоступен). События дренируются
/// каждые 2с; тяжёлая секция (перечитывание каналов, пересборка
/// подписок) — раз в 10 тиков (~20с). Токен меняют из окна настроек —
/// контроллер замечает замену по Arc::ptr_eq и пересобирает клиента.
fn spawn_helix_controller(cx: &mut App) {
	cx.spawn(async move |cx| {
		// AsyncApp::update в этой сборке gpui инфоллабелен: возвращает
		// значение замыкания напрямую (см. pump в ui/main.rs).
		let tokio_handle = cx.update(|app| app.global::<TokioGlobal>().0.handle().clone());

		let (events_tx, mut events_rx) = tokio::sync::mpsc::channel::<SuspiciousStatus>(64);
		let mut runner: Option<tokio::task::JoinHandle<()>> = None;
		let mut subscribed_ids: Vec<String> = Vec::new();
		let mut eventsub_client: Option<Arc<EventSubClient>> = None;
		// Токен последней попытки сборки клиента: чтобы 401 не зацикливал
		// пересборки на каждом тяжёлом тике.
		let mut last_attempted: Option<Arc<HelixCredentials>> = None;
		let mut tick: u64 = 0;

		loop {
			cx.background_executor().timer(Duration::from_secs(2)).await;
			tick = tick.wrapping_add(1);

			// 1. Дренаж событий suspicious → состояние (каждый тик).
			loop {
				match events_rx.try_recv() {
					Ok(status) => {
						cx.update(|app| {
							let state = app.global::<StateGlobal>().state.clone();
							state.update(app, |s, s_cx| {
								s.set_suspicious(status.clone());
								s_cx.notify();
							});
						});
					}
					Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
					Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => break,
				}
			}

			// 2. Тяжёлая секция — раз в 10 тиков (~20с).
			if !tick.is_multiple_of(10) {
				continue;
			}

			// 2.1. Учётные данные.
			let Some(credentials) = cx.update(|app| app.global::<HelixGlobal>().credentials())
			else {
				continue;
			};

			// 2.2. Известные Twitch-каналы (user id — карта Task 15.7).
			let channel_ids = cx.update(|app| {
				app.global::<StateGlobal>()
					.state
					.read(app)
					.twitch_channel_ids()
			});

			// 2.3. Пересборка подписок: сменился токен или набор каналов.
			let creds_changed = last_attempted
				.as_ref()
				.map(|built| !Arc::ptr_eq(built, &credentials))
				.unwrap_or(true);
			if !creds_changed && channel_ids == subscribed_ids {
				continue;
			}

			if let Some(handle) = runner.take() {
				handle.abort();
			}
			subscribed_ids = channel_ids.clone();

			if channel_ids.is_empty() {
				tracing::debug!("[app.helix] известных Twitch-каналов нет — подписки отложены");
				continue;
			}

			// Клиент EventSub: строится под новый токен либо переиспользуется.
			let client = if creds_changed {
				last_attempted = Some(credentials.clone());
				let http = cx.update(|app| app.global::<HelixGlobal>().http());
				let http_for_discover = http.clone();
				let creds_for_discover = (*credentials).clone();
				match tokio_handle
					.spawn(
						async move { eventsub_discover(http_for_discover, creds_for_discover).await },
					)
					.await
				{
					Ok(Ok(client)) => Some(Arc::new(client)),
					Ok(Err(HelixError::Unauthorized)) => {
						tracing::warn!(
							"[app.helix] токен отклонён (401) — досье отключено до смены токена"
						);
						None
					}
					Ok(Err(err)) => {
						tracing::warn!("[app.helix] EventSub недоступен: {err}");
						None
					}
					Err(err) => {
						tracing::error!("[app.helix] задача discover прервана: {err}");
						None
					}
				}
			} else {
				eventsub_client.clone()
			};

			let Some(client) = client else {
				continue;
			};
			eventsub_client = Some(client.clone());

			let tx = events_tx.clone();
			let ids = channel_ids.clone();
			runner = Some(tokio_handle.spawn(async move { client.run(ids, tx).await }));
			tracing::info!(
				channels = subscribed_ids.len(),
				"[app.helix] подписки EventSub обновлены"
			);
		}
	})
	.detach();
}
