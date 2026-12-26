//! Локальный HTTP+WS-сервер OBS-оверлея (Plan Task 6, запрос
//! 2026-12-24): страница Browser Source, фид сообщений по WebSocket,
//! API редактора стилей.
//!
//! Границы (Requirements Reconciliation плана): привязка только к
//! 127.0.0.1 — без авторизации, но и не в LAN; инъекция путей конфига
//! и пресетов — интеграционные тесты работают во временном каталоге
//! и на случайном порту (`127.0.0.1:0`), боевой спавн — из Composition
//! Root с реальными путями. Нормализация сообщений не повторяется:
//! сервер потребляет готовые `OverlayEvent` из шины (Task 5) и держит
//! кольцевой буфер истории для снапшота при подключении клиента
//! (перезапуск Browser Source не теряет сообщения).

use std::collections::{HashMap, VecDeque};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, watch};

use super::models::{
	OverlayEvent, OverlayMessage, OverlayPrefs, OverlayPreset, OverlayPush, OverlayStatus,
	platform_slug,
};
use super::prefs;
use super::presets::{list_presets, save_user_preset};
use crate::state::ChatMessageView;

/// Ёмкость кольцевого буфера истории: снапшот новому WS-клиенту.
/// Больше не нужно — оверлей показывает ограниченное число строк
/// (`max_visible` стиля), 100 покрывает любой разумный лимит.
const HISTORY_CAP: usize = 100;

/// Живой статус сервера: читают настройки (Plan Task 10), пишет сервер.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerStatus {
	/// Выключен (`server_enabled: false` или остановлен).
	Disabled,
	/// Прослушивает `http://127.0.0.1:порт`.
	Listening { port: u16 },
	/// Не поднялся (порт занят, конфиг невалиден) — причина для UI.
	Failed(String),
}

/// Пути окружения сервера: конфиг, пресеты, кеш картинок, темы.
/// Собираются в Composition Root, живут в [`OverlayGlobal`] —
/// настройки переиспользуют их при перезапуске сервера (Plan Task 10).
#[derive(Clone, Debug)]
pub struct OverlayPaths {
	pub prefs_path: PathBuf,
	pub presets_dir: PathBuf,
	pub cache_images_dir: Option<PathBuf>,
	pub themes_dirs: Vec<PathBuf>,
}

/// GPUI-глобал сервера оверлея: статус для секции настроек, канал
/// graceful-shutdown/restart, шина событий, entity конфига и пути
/// окружения (Plan Task 10: секция настроек управляет сервером).
/// Регистрируется в Composition Root всегда — настройки читают статус
/// даже при `server_enabled: false`.
pub struct OverlayGlobal {
	pub status: Arc<Mutex<ServerStatus>>,
	pub shutdown: Arc<Mutex<Option<watch::Sender<()>>>>,
	pub bus: broadcast::Sender<OverlayEvent>,
	pub prefs: gpui_kit::Entity<OverlayPrefs>,
	pub paths: OverlayPaths,
}

impl gpui_kit::Global for OverlayGlobal {}

/// Применить конфиг из глобала: сохранить overlay.json, остановить
/// старый сервер (watch-сигнал), запустить новый при включённом
/// тумблере. Из Composition Root при старте и из настроек при смене
/// порта/тумблера (Plan Task 10).
pub fn apply_from_global(cx: &mut gpui_kit::App) {
	let global = cx.global::<OverlayGlobal>();
	let prefs = global.prefs.read(cx).clone();
	// Ф3.6: при старте конфиг только что прочитан — save пропускает
	// перезапись, если sanitize-правок не было (файл уже соответствует).
	prefs::save(&prefs);
	if let Ok(mut guard) = global.shutdown.lock()
		&& let Some(tx) = guard.take()
	{
		let _ = tx.send(());
	}
	if !prefs.server_enabled {
		*global.status.lock().unwrap() = ServerStatus::Disabled;
		tracing::info!("[overlay.server] сервер выключен (настройки)");
		return;
	}
	let (tx, rx) = tokio::sync::watch::channel(());
	*global.shutdown.lock().unwrap() = Some(tx);
	let runtime = cx.global::<crate::app::TokioGlobal>().0.handle().clone();
	spawn(
		runtime,
		prefs,
		global.paths.prefs_path.clone(),
		global.paths.presets_dir.clone(),
		global.paths.cache_images_dir.clone(),
		global.paths.themes_dirs.clone(),
		global.bus.clone(),
		Arc::clone(&global.status),
		rx,
	);
}

/// Общее состояние сервера: конфиг (стиль для init/payload), пути
/// (инъекция для тестов), история и статусы, каналы клиентам.
pub(crate) struct ServerState {
	/// Конфиг: стиль уходит в init/Style-push, порт логируется.
	prefs: Mutex<OverlayPrefs>,
	/// Явный путь overlay.json — POST /api/prefs пишет сюда.
	prefs_path: PathBuf,
	/// Каталог пресетов пользователя (может не существовать — тогда
	/// только встроенные).
	presets_dir: PathBuf,
	/// Каталог кеша картинок смайлов (`emotes::images::root_dir`):
	/// `/cache-images/*` отдаёт файлы оттуда, `/api/preview-emotes`
	/// перечисляет их для превью. `None` — оба маршрута пустые.
	cache_images_dir: Option<PathBuf>,
	/// Каталоги тем приложения (поставка + пользовательский) — резолв
	/// палитры по имени варианта (Plan Task 8: «темы как в приложении»).
	themes_dirs: Vec<PathBuf>,
	/// Кеш палитр по имени варианта (Option: None = не нашлась).
	palette_cache: Mutex<HashMap<String, Option<super::models::ThemePalette>>>,
	/// Кольцевой буфер последних сообщений для снапшота.
	history: Mutex<VecDeque<Arc<ChatMessageView>>>,
	/// Карта активных связей `(платформа, канал) → online`.
	statuses: Mutex<HashMap<(crate::chat::models::Platform, String), bool>>,
	/// Логины подключённых Twitch-каналов — ключи упоминаний для
	/// разметки сегментов payload (план goodgame-chat C4; паритет
	/// `ChatRenderPrefs.mention_nicks` приложения). Обновляется в
	/// `run_pump` из Status-событий.
	mention_nicks: Mutex<Vec<String>>,
	/// Вход шины событий от UI-pump (Task 5); keepalive-приёмник —
	/// чтобы `send` не давал Err до старта pump-задачи (тесты).
	event_tx: broadcast::Sender<OverlayEvent>,
	_event_keepalive: broadcast::Receiver<OverlayEvent>,
	/// Прокси бейджей: клиент для скачивания (`/badge/{role}`);
	/// скачанное кладётся в дисковый кеш, переживает перезапуск.
	http: reqwest::Client,
	/// Исходящий фид страницам: живые события + Style-push редактора.
	/// H5: готовые JSON-толчки (Arc<str>) — сериализация один раз в
	/// насосе, клиенты бродкастят без повторной to_string.
	push_tx: broadcast::Sender<Arc<str>>,
}

impl ServerState {
	pub(crate) fn new(
		prefs: OverlayPrefs,
		prefs_path: PathBuf,
		presets_dir: PathBuf,
		cache_images_dir: Option<PathBuf>,
		themes_dirs: Vec<PathBuf>,
		event_tx: broadcast::Sender<OverlayEvent>,
	) -> Arc<Self> {
		let keepalive = event_tx.subscribe();
		let (push_tx, _) = broadcast::channel::<Arc<str>>(128);
		Arc::new(Self {
			prefs: Mutex::new(prefs),
			prefs_path,
			presets_dir,
			cache_images_dir,
			themes_dirs,
			palette_cache: Mutex::new(HashMap::new()),
			history: Mutex::new(VecDeque::new()),
			statuses: Mutex::new(HashMap::new()),
			mention_nicks: Mutex::new(Vec::new()),
			event_tx,
			_event_keepalive: keepalive,
			http: crate::infrastructure::http::client_builder()
				.build()
				.unwrap(),
			push_tx,
		})
	}

	/// Насос шины: события → история/статусы → фид страницам. Один на
	/// сервер (не на клиента): Lagged означает отставание сервера от
	/// pump — честно логируем, снапшоты клиентов уже разошлись.
	pub(crate) async fn run_pump(self: Arc<Self>, mut shutdown: watch::Receiver<()>) {
		let mut event_rx = self.event_tx.subscribe();
		loop {
			tokio::select! {
				_ = shutdown.changed() => {
					tracing::debug!("[overlay.server] pump остановлен");
					break;
				}
				event = event_rx.recv() => match event {
					Ok(OverlayEvent::Message(view)) => {
						let scale = self.prefs.lock().unwrap().style.emote_scale;
						{
							let mut history = self.history.lock().unwrap();
							history.push_back(Arc::clone(&view));
							while history.len() > HISTORY_CAP {
								history.pop_front();
							}
						}
						// H5: без WS-подписчиков не строим OverlayMessage
						// (клоны строк, локали) и не сериализуем впустую —
						// снапшот нового клиента соберётся из истории.
						if self.push_tx.receiver_count() > 0 {
							let mention_nicks = self.mention_nicks.lock().unwrap().clone();
							let push = OverlayPush::Message {
								message: OverlayMessage::from_view(&view, scale, &mention_nicks),
							};
							if let Ok(body) = serde_json::to_string(&push) {
								let _ = self.push_tx.send(Arc::from(body));
							}
						}
					}
					Ok(OverlayEvent::Status {
						platform,
						channel,
						online,
					}) => {
						self.statuses
							.lock()
							.unwrap()
							.insert((platform, channel.clone()), online);
						// H5: сериализуем и шлём только при живых клиентах.
						if self.push_tx.receiver_count() > 0 {
							let push = OverlayPush::Status {
								status: OverlayStatus {
									platform: platform_slug(platform).to_owned(),
									channel,
									online,
								},
							};
							if let Ok(body) = serde_json::to_string(&push) {
								let _ = self.push_tx.send(Arc::from(body));
							}
						}
					}
					Ok(OverlayEvent::Deleted {
						platform,
						message_id,
					}) => {
						// Паритет с приложением: удалённое сообщение уходит из
						// истории снапшота и с экранов подключённых клиентов.
						self.history.lock().unwrap().retain(|view| {
							!(view.platform == platform
								&& view.message_id.as_deref() == Some(message_id.as_str()))
						});
						// H5: шлём только при живых клиентах.
						if self.push_tx.receiver_count() > 0 {
							let push = OverlayPush::Delete {
								message_id: message_id.clone(),
							};
							if let Ok(body) = serde_json::to_string(&push) {
								let _ = self.push_tx.send(Arc::from(body));
							}
						}
					}
					Err(broadcast::error::RecvError::Lagged(n)) => {
						tracing::warn!("[overlay.server] pump отстал на {n} событий шины");
					}
					Err(broadcast::error::RecvError::Closed) => break,
				},
			}
		}
	}
}

/// Роутер сервера. pub(crate): интеграционные тесты поднимают его
/// на `127.0.0.1:0` с временной инъекцией путей.
pub(crate) fn router(state: Arc<ServerState>) -> Router {
	Router::new()
		.route("/overlay", get(overlay_page))
		.route("/editor", get(editor_page))
		.route("/favicon.ico", get(favicon))
		.route("/assets/overlay/{*rest}", get(asset))
		.route("/assets/icons/{*rest}", get(icon))
		.route("/cache-images/{*rest}", get(cache_image))
		.route("/api/preview-emotes", get(preview_emotes))
		.route("/badge/{role}", get(badge))
		.route("/api/themes", get(list_themes))
		.route("/api/theme-palette", get(theme_palette))
		.route("/ws", get(ws_handler))
		.route("/api/prefs", get(get_prefs).post(post_prefs))
		.route("/api/presets", get(get_presets).post(post_presets))
		.route("/api/health", get(health))
		.with_state(state)
}

// ─── Статика: вкомпилированные байты assets/ (Plan Task 4) ───

async fn overlay_page() -> Response {
	serve_key("overlay/index.html")
}

async fn editor_page() -> Response {
	serve_key("overlay/editor.html")
}

/// Иконка приложения во вкладке браузера (страницы оверлея/редактора
/// открываются как отдельные вкладки — без favicon шумный 404).
async fn favicon() -> Response {
	serve_key("icon/povly-stream.ico")
}

async fn asset(Path(rest): Path<String>) -> Response {
	serve_key(&format!("overlay/{rest}"))
}

/// Иконки платформ для бейджей страницы (assets/icons, Plan Task 7).
async fn icon(Path(rest): Path<String>) -> Response {
	serve_key(&format!("icons/{rest}"))
}

/// Отдать вкомпилированный файл по ключу rust-embed; mime — по
/// расширению. Пути с `..` просто не совпадут ни с одним ключом
/// встраивания — 404 без доступа к файловой системе.
fn serve_key(key: &str) -> Response {
	if let Some(bytes) = crate::assets::read(key) {
		(
			[
				(header::CONTENT_TYPE, mime_for(key)),
				// Ассеты вшиты в бинарник: после пересборки браузер не должен
				// жить по старому кэшу (фидбек 2026-12-24 «всё сбрасывается»).
				(header::CACHE_CONTROL, "no-cache"),
			],
			bytes.to_vec(),
		)
			.into_response()
	} else {
		tracing::warn!("[overlay.server] ассет не найден: {key}");
		StatusCode::NOT_FOUND.into_response()
	}
}

/// Mime по расширению ключа (страница и её ресурсы).
fn mime_for(key: &str) -> &'static str {
	let ext = key.rsplit('.').next().unwrap_or("");
	match ext {
		"html" => "text/html; charset=utf-8",
		"css" => "text/css; charset=utf-8",
		"js" => "text/javascript; charset=utf-8",
		"json" => "application/json",
		"svg" => "image/svg+xml",
		"png" => "image/png",
		"webp" => "image/webp",
		"gif" => "image/gif",
		_ => "application/octet-stream",
	}
}

// ─── WebSocket: фид сообщений ───

async fn ws_handler(State(state): State<Arc<ServerState>>, upgrade: WebSocketUpgrade) -> Response {
	// Капы входящих сообщений оверлея (Task 2 «снижение памяти»):
	// дефолты axum/tungstenite — 64 МиБ/сообщение и 16 МиБ/кадр —
	// избыточны для фида чата. Write-буфер на стороне axum не
	// настраивается (билдер даёт только max_* на вход); исходящие
	// у оверлея малы (фид сообщений, пинги).
	upgrade
		.max_message_size(crate::infrastructure::ws::WS_MAX_MESSAGE_SIZE)
		.max_frame_size(crate::infrastructure::ws::WS_MAX_FRAME_SIZE)
		.on_upgrade(move |socket| ws_conn(state, socket))
}

/// Жизненный цикл WS-клиента: init-снапшот (стиль + история + статусы),
/// затем прямая трансляция фида. Отставший клиент отключается —
/// страница переподключится и получит свежий снапшот (Plan Task 7:
/// авто-reconnect переживает перезапуск Browser Source).
async fn ws_conn(state: Arc<ServerState>, mut socket: WebSocket) {
	let (style, scale) = {
		let prefs = state.prefs.lock().unwrap();
		(prefs.style.clone(), prefs.style.emote_scale)
	};
	let mention_nicks = state.mention_nicks.lock().unwrap().clone();
	let init = OverlayPush::Init {
		palette: Some(palette_for(&state, &style)),
		style,
		history: state
			.history
			.lock()
			.unwrap()
			.iter()
			.map(|view| OverlayMessage::from_view(view, scale, &mention_nicks))
			.collect(),
		statuses: state
			.statuses
			.lock()
			.unwrap()
			.iter()
			.map(|((platform, channel), online)| OverlayStatus {
				platform: platform_slug(*platform).to_owned(),
				channel: channel.clone(),
				online: *online,
			})
			.collect(),
	};
	let Ok(body) = serde_json::to_string(&init) else {
		return;
	};
	if socket.send(Message::text(body)).await.is_err() {
		return;
	}
	let mut push_rx = state.push_tx.subscribe();
	tracing::info!(
		"[overlay.server] WS-клиент подключён: активных={}",
		state.push_tx.receiver_count()
	);
	loop {
		tokio::select! {
			push = push_rx.recv() => match push {
				Ok(body) => {
					// H5: JSON сериализован насосом один раз — клиенты
					// отправляют готовый Arc<str>.
					if socket.send(Message::text(body.as_ref())).await.is_err() {
						break;
					}
				}
				Err(broadcast::error::RecvError::Lagged(n)) => {
					tracing::warn!(
						"[overlay.server] клиент отстал на {n} — отключаю, reconnect подхватит снапшот"
					);
					break;
				}
				Err(broadcast::error::RecvError::Closed) => break,
			},
			incoming = socket.recv() => match incoming {
				None | Some(Err(_)) => break,
				Some(Ok(_)) => {
					// Входящее от страницы (ping/close-кадры) — v1 фид
					// однонаправленный, текст от клиента не ждём.
				}
			},
		}
	}
	tracing::info!(
		"[overlay.server] WS-клиент отключён: активных={}",
		state.push_tx.receiver_count().saturating_sub(1)
	);
}

// ─── API: конфиг и пресеты (редактор, Plan Task 8) ───

async fn get_prefs(State(state): State<Arc<ServerState>>) -> Response {
	Json(state.prefs.lock().unwrap().clone()).into_response()
}

/// Сохранить конфиг из редактора: санитизация → валидация порта →
/// overlay.json → обновить состояние → Style-push живым оверлеям
/// (OBS обновляется без перезагрузки источника). Смена порта
/// потребует restart — им управляет Task 10 из настроек.
async fn post_prefs(
	State(state): State<Arc<ServerState>>,
	Json(prefs): Json<OverlayPrefs>,
) -> Response {
	let mut prefs = prefs;
	// Порт — reject (редактор обязан показать ошибку), стиль — зажим:
	// порядок важен, sanitize сбросил бы невалидный порт на дефолт.
	if let Err(err) = prefs.validate_port() {
		return (
			StatusCode::UNPROCESSABLE_ENTITY,
			Json(json!({ "error": err.to_string() })),
		)
			.into_response();
	}
	prefs.sanitize();
	prefs::write_to(&state.prefs_path, &prefs);
	tracing::info!(
		"[overlay.server] конфиг обновлён через редактор: порт={}, сервер={}",
		prefs.port,
		if prefs.server_enabled {
			"вкл"
		} else {
			"выкл"
		}
	);
	let style = prefs.style.clone();
	*state.prefs.lock().unwrap() = prefs.clone();
	// H5: сериализуем и шлём только при живых клиентах.
	if state.push_tx.receiver_count() > 0 {
		let push = OverlayPush::Style {
			style: style.clone(),
			palette: Some(palette_for(&state, &style)),
		};
		if let Ok(body) = serde_json::to_string(&push) {
			let _ = state.push_tx.send(Arc::from(body));
		}
	}
	Json(prefs).into_response()
}

async fn get_presets(State(state): State<Arc<ServerState>>) -> Json<Vec<OverlayPreset>> {
	Json(list_presets(&state.presets_dir))
}

/// Сохранить пользовательский пресет («Сохранить как пресет» в
/// редакторе): только каталог пользователя, встроенные не трогаем.
async fn post_presets(
	State(state): State<Arc<ServerState>>,
	Json(preset): Json<OverlayPreset>,
) -> Response {
	match save_user_preset(&state.presets_dir, &preset.name, &preset.style) {
		Ok(path) => {
			tracing::info!(
				"[overlay.server] пресет «{}» сохранён: {}",
				preset.name,
				path.display()
			);
			Json(preset).into_response()
		}
		Err(err) => (
			StatusCode::UNPROCESSABLE_ENTITY,
			Json(json!({ "error": err.to_string() })),
		)
			.into_response(),
	}
}

async fn health() -> Json<serde_json::Value> {
	Json(json!({ "ok": true }))
}

// ─── Темы приложения: палитры для оверлея (Plan Task 8) ───

/// Имена вариантов тем из каталогов (поставка + пользователь):
/// обход *.json, сбор `themes[].name`. Детерминированный порядок.
fn theme_names(dirs: &[PathBuf]) -> Vec<String> {
	let mut names = Vec::new();
	for dir in dirs {
		let Ok(entries) = std::fs::read_dir(dir) else {
			continue;
		};
		let mut files: Vec<_> = entries
			.flatten()
			.map(|e| e.path())
			.filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
			.collect();
		files.sort();
		for file in files {
			let Ok(body) = std::fs::read_to_string(&file) else {
				continue;
			};
			let Ok(value) = serde_json::from_str::<serde_json::Value>(&body) else {
				continue;
			};
			if let Some(list) = value.get("themes").and_then(|t| t.as_array()) {
				for theme in list {
					if let Some(name) = theme.get("name").and_then(|n| n.as_str()) {
						names.push(name.to_owned());
					}
				}
			}
		}
	}
	names.sort();
	names.dedup();
	names
}

/// Палитра по имени варианта: те же каталоги, поиск `themes[].name`,
/// извлечение нужных цветов (`muted.foreground`, `accent.foreground`
/// или `ring`). Результат кешируется в состоянии сервера.
fn resolve_palette(
	dirs: &[PathBuf],
	name: &str,
	cache: &Mutex<HashMap<String, Option<super::models::ThemePalette>>>,
) -> Option<super::models::ThemePalette> {
	if let Some(cached) = cache.lock().unwrap().get(name) {
		return cached.clone();
	}
	let mut found = None;
	'outer: for dir in dirs {
		let Ok(entries) = std::fs::read_dir(dir) else {
			continue;
		};
		let mut files: Vec<_> = entries
			.flatten()
			.map(|e| e.path())
			.filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
			.collect();
		files.sort();
		for file in files {
			let Ok(body) = std::fs::read_to_string(&file) else {
				continue;
			};
			let Ok(value) = serde_json::from_str::<serde_json::Value>(&body) else {
				continue;
			};
			let Some(list) = value.get("themes").and_then(|t| t.as_array()) else {
				continue;
			};
			for theme in list {
				if theme.get("name").and_then(|n| n.as_str()) != Some(name) {
					continue;
				}
				let colors = theme.get("colors")?;
				let get = |key: &str| colors.get(key).and_then(|v| v.as_str()).map(str::to_owned);
				found = Some(super::models::ThemePalette {
					background: get("background")?,
					foreground: get("foreground")?,
					muted: get("muted.foreground")?,
					border: get("border")?,
					accent: get("accent.foreground")
						.or_else(|| get("ring"))
						.or_else(|| get("foreground"))?,
				});
				break 'outer;
			}
		}
	}
	cache.lock().unwrap().insert(name.to_owned(), found.clone());
	found
}

/// Палитра для текущего стиля: тема приложения по имени, без неё —
/// встроенная тёмная/светлая по `theme`.
fn palette_for(
	state: &ServerState,
	style: &super::models::OverlayStyle,
) -> super::models::ThemePalette {
	if !style.app_theme.is_empty()
		&& let Some(palette) =
			resolve_palette(&state.themes_dirs, &style.app_theme, &state.palette_cache)
	{
		return palette;
	}
	if style.theme == super::models::OverlayTheme::Light {
		super::models::ThemePalette::builtin_light()
	} else {
		super::models::ThemePalette::builtin_dark()
	}
}

/// Список вариантов тем приложения (для селекта редактора).
async fn list_themes(State(state): State<Arc<ServerState>>) -> Json<serde_json::Value> {
	Json(json!({ "themes": theme_names(&state.themes_dirs) }))
}

/// Палитра варианта: `?name=Catppuccin Latte`. Не нашлась — 404
/// (редактор вернётся к встроенной схеме).
async fn theme_palette(
	State(state): State<Arc<ServerState>>,
	axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
) -> Response {
	let Some(name) = params.get("name") else {
		return StatusCode::BAD_REQUEST.into_response();
	};
	match resolve_palette(&state.themes_dirs, name, &state.palette_cache) {
		Some(palette) => Json(palette).into_response(),
		None => StatusCode::NOT_FOUND.into_response(),
	}
}

// ─── Прокси бейджей Twitch (фидбек: «перед ником не показывается») ──

/// Глобальные бейджи Twitch: единственные разрешённые роли — allowlist
/// закрывает SSRF через параметр. URL проверены curl'ом на 200 OK.
fn badge_url(role: &str) -> Option<&'static str> {
	match role {
		"broadcaster" => {
			Some("https://static-cdn.jtvnw.net/badges/v1/5527c58c-fb7d-422d-b71b-f309dcb85cc1/2")
		}
		"moderator" => {
			Some("https://static-cdn.jtvnw.net/badges/v1/3267646d-33f0-4b17-b3df-f923a41db1d0/2")
		}
		"vip" => {
			Some("https://static-cdn.jtvnw.net/badges/v1/b817aba4-fad8-49e2-b88a-7cc744dfa6ec/2")
		}
		"prime" => {
			Some("https://static-cdn.jtvnw.net/badges/v1/511b78a9-ab37-472f-9569-457753bbe7d3/2")
		}
		_ => None,
	}
}

/// Картинка бейджа с нашего origin: браузер/OBS не зависит от
/// DNS/прокси до static-cdn (фидбек: curl с той же машины отдавал 200,
/// а браузер — нет). Скачивание один раз, кеш в памяти.
async fn badge(State(state): State<Arc<ServerState>>, Path(role): Path<String>) -> Response {
	let Some(url) = badge_url(&role) else {
		return StatusCode::NOT_FOUND.into_response();
	};
	let path = badges_dir().map(|dir| dir.join(format!("{role}.png")));
	if let Some(path) = &path
		&& let Ok(bytes) = std::fs::read(path)
	{
		return ([(header::CONTENT_TYPE, "image/png")], bytes).into_response();
	}
	let bytes = match state.http.get(url).send().await {
		Ok(resp) => match resp.bytes().await {
			Ok(bytes) => bytes.to_vec(),
			Err(err) => {
				tracing::warn!("[overlay.server] бейдж {role}: тело не прочитано: {err}");
				return StatusCode::BAD_GATEWAY.into_response();
			}
		},
		Err(err) => {
			tracing::warn!("[overlay.server] бейдж {role}: запрос не удался: {err}");
			return StatusCode::BAD_GATEWAY.into_response();
		}
	};
	tracing::debug!("[overlay.server] бейдж {role} скачан: {} байт", bytes.len());
	if let Some(path) = &path {
		if let Some(parent) = path.parent()
			&& let Err(err) = std::fs::create_dir_all(parent)
		{
			tracing::warn!("[overlay.server] каталог кеша бейджей: {err}");
		}
		if let Err(err) = std::fs::write(path, &bytes) {
			tracing::warn!("[overlay.server] бейдж {role}: запись в дисковый кеш: {err}");
		}
	}
	([(header::CONTENT_TYPE, "image/png")], bytes).into_response()
}

/// Каталог дискового кеша бейджей: `<cache_dir>/povly-stream/badges`.
/// Переживает перезапуск приложения (фидбек 2026-12-24: бейджи
/// перекачивались с CDN при каждом старте).
fn badges_dir() -> Option<PathBuf> {
	crate::infrastructure::paths::cache_dir().map(|dir| dir.join("badges"))
}

// ─── Кеш картинок: реальные смайлы в превью (запрос 2026-12-24) ───

/// Список картинок кеша для превью: детерминированный (сортировка по
/// провайдеру/имени), лимит 24 — странице достаточно. Пустой кеш /
/// недоступный каталог — пустой список, страница рисует заглушки.
async fn preview_emotes(State(state): State<Arc<ServerState>>) -> Json<serde_json::Value> {
	let Some(dir) = &state.cache_images_dir else {
		return Json(json!({ "emotes": [] }));
	};
	let mut urls: Vec<String> = Vec::new();
	if let Ok(entries) = std::fs::read_dir(dir) {
		let mut providers: Vec<_> = entries.flatten().filter(|e| e.path().is_dir()).collect();
		providers.sort_by_key(std::fs::DirEntry::file_name);
		for provider in providers {
			if let Ok(files) = std::fs::read_dir(provider.path()) {
				let mut files: Vec<_> = files.flatten().collect();
				files.sort_by_key(std::fs::DirEntry::file_name);
				for file in files {
					let path = file.path();
					let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
					if !matches!(ext, "png" | "gif" | "webp" | "jpg") {
						continue;
					}
					if let Ok(rel) = path.strip_prefix(dir) {
						urls.push(format!(
							"/cache-images/{}",
							rel.to_string_lossy().replace('\\', "/")
						));
					}
				}
			}
			if urls.len() >= 24 {
				break;
			}
		}
	}
	urls.truncate(24);
	Json(json!({ "emotes": urls }))
}

/// Картинка из кеша: пути формирует список выше, но от подделки URL
/// защита обязательна — `..` и пустые сегменты отклоняются явно.
async fn cache_image(State(state): State<Arc<ServerState>>, Path(rest): Path<String>) -> Response {
	let Some(dir) = &state.cache_images_dir else {
		return StatusCode::NOT_FOUND.into_response();
	};
	if rest
		.split(['/', '\\'])
		.any(|part| part == ".." || part.is_empty())
	{
		return StatusCode::BAD_REQUEST.into_response();
	}
	match std::fs::read(dir.join(&rest)) {
		Ok(bytes) => ([(header::CONTENT_TYPE, mime_for(&rest))], bytes).into_response(),
		Err(_) => StatusCode::NOT_FOUND.into_response(),
	}
}

// ─── Боевой спавн (Composition Root) ───

/// Поднять сервер в tokio-рантайме приложения. Не паникует: занятый
/// порт/невалидный конфиг — `ServerStatus::Failed` + error-лог,
/// приложение работает дальше (Plan Task 6, Requirements).
#[allow(clippy::too_many_arguments)]
pub fn spawn(
	tokio: tokio::runtime::Handle,
	prefs: OverlayPrefs,
	prefs_path: PathBuf,
	presets_dir: PathBuf,
	cache_images_dir: Option<PathBuf>,
	themes_dirs: Vec<PathBuf>,
	event_tx: broadcast::Sender<OverlayEvent>,
	status: Arc<Mutex<ServerStatus>>,
	mut shutdown_rx: watch::Receiver<()>,
) {
	tokio.spawn(async move {
		let Err(err) = prefs.validate_port() else {
			// Порт валиден — пробуем занять адрес.
			match TcpListener::bind((Ipv4Addr::LOCALHOST, prefs.port)).await {
				Ok(listener) => {
					*status.lock().unwrap() = ServerStatus::Listening { port: prefs.port };
					tracing::info!("[overlay.server] слушаю http://127.0.0.1:{}", prefs.port);
					let state = ServerState::new(
						prefs,
						prefs_path,
						presets_dir,
						cache_images_dir,
						themes_dirs,
						event_tx,
					);
					tokio::spawn(Arc::clone(&state).run_pump(shutdown_rx.clone()));
					let server =
						axum::serve(listener, router(state)).with_graceful_shutdown(async move {
							let _ = shutdown_rx.changed().await;
							tracing::debug!("[overlay.server] получен shutdown-сигнал");
						});
					if let Err(err) = server.await {
						tracing::error!("[overlay.server] сервер упал: {err}");
						*status.lock().unwrap() = ServerStatus::Failed(err.to_string());
					} else {
						tracing::info!("[overlay.server] сервер остановлен");
						*status.lock().unwrap() = ServerStatus::Disabled;
					}
				}
				Err(err) => {
					tracing::error!(
						"[overlay.server] адрес 127.0.0.1:{} занят: {err}",
						prefs.port
					);
					*status.lock().unwrap() =
						ServerStatus::Failed(format!("порт {} занят: {err}", prefs.port));
				}
			}
			return;
		};
		tracing::error!("[overlay.server] конфиг порта невалиден: {err}");
		*status.lock().unwrap() = ServerStatus::Failed(err.to_string());
	});
}

#[cfg(test)]
mod tests {
	use super::{ServerState, ServerStatus, router};
	use crate::chat::models::Platform;
	use crate::overlay::models::{OverlayEvent, OverlayPrefs, OverlayPreset};
	use crate::state::ChatMessageView;
	use std::net::{Ipv4Addr, SocketAddr};
	use std::path::PathBuf;
	use std::sync::Arc;
	use std::time::Duration;

	use futures::StreamExt;
	use tokio::net::TcpListener;
	use tokio::sync::{broadcast, watch};
	use tokio_tungstenite::connect_async;

	/// Минимальная вьюха для фида (полная — в тестах models.rs).
	fn demo_view(text: &str) -> ChatMessageView {
		ChatMessageView {
			id: 1,
			platform: Platform::Kick,
			channel: "povly".to_owned(),
			author: "Зритель".to_owned(),
			author_login: String::new(),
			author_id: None,
			color: None,
			nick_color: None,
			text: text.to_owned(),
			native_emotes: Vec::new(),
			segments: Vec::new(),
			time: "12:00".to_owned(),
			system: false,
			accent: false,
			message_id: Some("tw-1".to_owned()),
			badges: Vec::new().into(),
			superchat: None,
			highlights: Vec::new(),
			reply: None,
		}
	}

	/// Сервер на 127.0.0.1:0 с временными путями (инъекция по плану).
	/// Четвёртый элемент — shutdown-канал: тест обязан держать его
	/// живым, иначе watch закрывается и graceful shutdown гасит сервер
	/// мгновенно (урок первого прогона).
	async fn test_server(
		tag: &str,
	) -> (
		SocketAddr,
		PathBuf,
		broadcast::Sender<OverlayEvent>,
		watch::Sender<()>,
	) {
		let dir = std::env::temp_dir()
			.join(format!("povly-overlay-server-{}", std::process::id()))
			.join(tag);
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("временный каталог");
		let prefs_path = dir.join("overlay.json");
		let presets_dir = dir.join("presets");
		let (event_tx, _) = broadcast::channel(16);
		let state = ServerState::new(
			OverlayPrefs::default(),
			prefs_path.clone(),
			presets_dir,
			None,
			Vec::new(),
			event_tx.clone(),
		);
		let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
			.await
			.expect("бинд :0");
		let addr = listener.local_addr().expect("адрес");
		// Pump обязателен: без него event_tx.send уходит в keepalive и
		// живые кадры до WS-клиента не доходят (урок второго прогона).
		let (shutdown_tx, mut shutdown_rx) = watch::channel(());
		tokio::spawn(Arc::clone(&state).run_pump(shutdown_rx.clone()));
		let router = router(state);
		tokio::spawn(async move {
			let _ = axum::serve(listener, router)
				.with_graceful_shutdown(async move {
					let _ = shutdown_rx.changed().await;
				})
				.await;
		});
		(addr, prefs_path, event_tx, shutdown_tx)
	}

	/// Чтение текстового кадра с ретраями (общий бюджет 5 c): первый
	/// кадр после апгрейда может прийти с ленивым стартом на
	/// current_thread-рантайме — одиночный длинный таймаут ловил Elapsed
	/// до поллинга апгрейда (урок первого прогона).
	async fn read_ws_text(
		ws: &mut tokio_tungstenite::WebSocketStream<
			tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
		>,
	) -> String {
		for _ in 0..5 {
			match tokio::time::timeout(Duration::from_secs(1), ws.next()).await {
				Ok(Some(Ok(frame))) => {
					if let Ok(text) = frame.into_text() {
						return text.to_string();
					}
					// Нетекстовый кадр (ping/close) — ждём текст дальше.
				}
				Ok(Some(Err(err))) => panic!("кадр с ошибкой: {err}"),
				Ok(None) => panic!("поток закрыт сервером"),
				Err(_) => {} // сегмент тишины — в пределах общего бюджета
			}
		}
		panic!("кадр не пришёл за 5 c");
	}

	#[tokio::test]
	async fn http_static_and_health_ok() {
		// Plan Task 6: страницы и health на 200 c корректным mime.
		let (addr, _path, _tx, _shutdown) = test_server("http-ok").await;
		let client = crate::infrastructure::http::client_builder()
			.build()
			.unwrap();
		let page = client
			.get(format!("http://{addr}/overlay"))
			.send()
			.await
			.expect("GET");
		assert_eq!(page.status(), 200);
		assert!(
			page.headers()["content-type"]
				.to_str()
				.expect("mime")
				.starts_with("text/html"),
			"страница — text/html"
		);
		assert!(page.text().await.expect("тело").contains("id=\"chat\""));
		let css = client
			.get(format!("http://{addr}/assets/overlay/overlay.css"))
			.send()
			.await
			.expect("GET css");
		assert_eq!(css.status(), 200);
		assert!(
			css.headers()["content-type"]
				.to_str()
				.expect("mime")
				.starts_with("text/css"),
			"css — text/css"
		);
		let missing = client
			.get(format!("http://{addr}/assets/overlay/nope.js"))
			.send()
			.await
			.expect("GET 404");
		assert_eq!(missing.status(), 404, "нет ассета — 404");
		let health = client
			.get(format!("http://{addr}/api/health"))
			.send()
			.await
			.expect("GET health");
		assert_eq!(health.status(), 200);
	}

	#[tokio::test]
	async fn ws_init_then_live_message() {
		// Plan Task 6: init-снапшот при коннекте, живое сообщение из шины.
		let (addr, _path, event_tx, _shutdown) = test_server("ws-live").await;
		let (mut ws, resp) = connect_async(format!("ws://{addr}/ws"))
			.await
			.expect("WS-коннект");
		println!("[ws-test] handshake status: {}", resp.status());
		assert_eq!(
			resp.status(),
			101,
			"upgrade должен завершиться Switching Protocols"
		);
		let init = read_ws_text(&mut ws).await;
		let value: serde_json::Value = serde_json::from_str(&init).expect("init JSON");
		assert_eq!(value["type"], "init", "первый кадр — init");
		assert!(value["style"].is_object(), "стиль в снапшоте");
		assert!(value["history"].is_array());
		assert!(value["statuses"].is_array());

		event_tx
			.send(OverlayEvent::Message(Arc::new(demo_view("приват-фид"))))
			.expect("шина жива");
		let live = read_ws_text(&mut ws).await;
		let value: serde_json::Value = serde_json::from_str(&live).expect("live JSON");
		assert_eq!(value["type"], "message", "второй кадр — живое сообщение");
		// Текст живёт в segments (контракт Task 5); поле text в payload
		// отсутствует намеренно — страница рендерит сегменты.
		assert_eq!(value["message"]["author"], "Зритель");
		assert_eq!(value["message"]["platform"], "kick");

		// Plan Task 9: цикл правки — POST /api/prefs -> Style-push
		// с палитрой темы; удаление -> Delete-кадр.
		let client = crate::infrastructure::http::client_builder()
			.build()
			.unwrap();
		let resp = client
			.post(format!("http://{addr}/api/prefs"))
			.json(&serde_json::json!({
				"port": 8791,
				"server_enabled": true,
				"style": { "font_size_px": 20, "theme": "Light" }
			}))
			.send()
			.await
			.expect("POST prefs в ws-тесте");
		assert_eq!(resp.status(), 200);
		let style_frame = read_ws_text(&mut ws).await;
		let value: serde_json::Value = serde_json::from_str(&style_frame).expect("style JSON");
		assert_eq!(value["type"], "style", "третий кадр — Style-push");
		assert_eq!(value["style"]["font_size_px"], 20);
		assert!(
			value["palette"].is_object(),
			"палитра встроенной светлой темы в кадре"
		);

		event_tx
			.send(OverlayEvent::Deleted {
				platform: Platform::Kick,
				message_id: "tw-1".to_owned(),
			})
			.expect("шина жива");
		let del = read_ws_text(&mut ws).await;
		let value: serde_json::Value = serde_json::from_str(&del).expect("delete JSON");
		assert_eq!(value["type"], "delete", "четвёртый кадр — удаление");
		assert_eq!(value["message_id"], "tw-1");
	}

	#[tokio::test]
	async fn post_prefs_saves_and_updates_state() {
		// POST /api/prefs: файл записан + GET отдаёт новое + невалидный
		// порт отклонён (Requirements: порт валидируется до записи).
		let (addr, prefs_path, _tx, _shutdown) = test_server("post-prefs").await;
		let client = crate::infrastructure::http::client_builder()
			.build()
			.unwrap();
		let resp = client
			.post(format!("http://{addr}/api/prefs"))
			.json(&serde_json::json!({
				"port": 9001,
				"server_enabled": true,
				"style": { "font_size_px": 40 }
			}))
			.send()
			.await
			.expect("POST prefs");
		assert_eq!(resp.status(), 200);
		let saved: OverlayPrefs = resp.json().await.expect("эхо конфига");
		assert_eq!(saved.port, 9001);
		assert_eq!(saved.style.font_size_px, 40);
		let on_disk = std::fs::read_to_string(&prefs_path).expect("файл записан");
		assert!(on_disk.contains("9001"), "overlay.json содержит новый порт");
		let bad = client
			.post(format!("http://{addr}/api/prefs"))
			.json(&serde_json::json!({ "port": 80, "server_enabled": true }))
			.send()
			.await
			.expect("POST невалидный");
		assert_eq!(bad.status(), 422, "привилегированный порт отклонён");
	}

	#[tokio::test]
	async fn presets_get_post_roundtrip() {
		// Встроенные пресеты отдаются списком; пользовательский
		// сохраняется и появляется в списке (Plan Task 8 заготовка).
		let (addr, _path, _tx, _shutdown) = test_server("presets").await;
		let client = crate::infrastructure::http::client_builder()
			.build()
			.unwrap();
		let before: Vec<OverlayPreset> = client
			.get(format!("http://{addr}/api/presets"))
			.send()
			.await
			.expect("GET presets")
			.json()
			.await
			.expect("список");
		assert_eq!(before.len(), 4, "четыре встроенных");
		let resp = client
			.post(format!("http://{addr}/api/presets"))
			.json(&serde_json::json!({
				"name": "Мой неон",
				"style": { "font_size_px": 36, "theme": "Dark" }
			}))
			.send()
			.await
			.expect("POST preset");
		assert_eq!(resp.status(), 200);
		let after: Vec<OverlayPreset> = client
			.get(format!("http://{addr}/api/presets"))
			.send()
			.await
			.expect("GET presets 2")
			.json()
			.await
			.expect("список 2");
		assert_eq!(after.len(), before.len() + 1, "пользовательский добавлен");
		assert!(after.iter().any(|p| p.name == "Мой неон"));
	}

	#[tokio::test]
	async fn cache_images_served_and_listed() {
		// Кеш картинок: превью-список + отдача файла + отказ на обход
		// путей (запрос 2026-12-24 «почитай что есть в кеше»). Кеш пуст
		// у других тестов (None) — их маршруты отдают пустой список.
		let dir = std::env::temp_dir().join(format!("povly-overlay-cache-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		let provider = dir.join("twitch");
		std::fs::create_dir_all(&provider).expect("каталог провайдера");
		std::fs::write(provider.join("demo-2x.png"), b"\x89PNG\r\n").expect("файл кеша");

		let (event_tx, _) = broadcast::channel(16);
		let state = ServerState::new(
			OverlayPrefs::default(),
			dir.join("overlay.json"),
			dir.join("presets"),
			Some(dir.clone()),
			Vec::new(),
			event_tx.clone(),
		);
		let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
			.await
			.expect("бинд");
		let addr = listener.local_addr().expect("адрес");
		let router = router(Arc::clone(&state));
		let (_shutdown_tx, mut shutdown_rx) = watch::channel(());
		tokio::spawn(Arc::clone(&state).run_pump(shutdown_rx.clone()));
		tokio::spawn(async move {
			let _ = axum::serve(listener, router)
				.with_graceful_shutdown(async move {
					let _ = shutdown_rx.changed().await;
				})
				.await;
		});

		let client = crate::infrastructure::http::client_builder()
			.build()
			.unwrap();
		let list: serde_json::Value = client
			.get(format!("http://{addr}/api/preview-emotes"))
			.send()
			.await
			.expect("GET preview-emotes")
			.json()
			.await
			.expect("json");
		let emotes = list["emotes"].as_array().expect("массив");
		assert_eq!(emotes.len(), 1, "один файл кеша в списке");
		assert_eq!(emotes[0], "/cache-images/twitch/demo-2x.png");

		let img = client
			.get(format!("http://{addr}/cache-images/twitch/demo-2x.png"))
			.send()
			.await
			.expect("GET картинка");
		assert_eq!(img.status(), 200);
		assert!(
			img.headers()["content-type"]
				.to_str()
				.expect("mime")
				.starts_with("image/"),
			"mime картинки"
		);

		let missing = client
			.get(format!("http://{addr}/cache-images/twitch/nope.png"))
			.send()
			.await
			.expect("GET отсутствующий");
		assert_eq!(missing.status(), 404);
		let traversal = client
			.get(format!("http://{addr}/cache-images/..%2Foverlay.json"))
			.send()
			.await
			.expect("GET обход путей");
		assert_ne!(traversal.status(), 200, "обход путей отклоняется");
	}

	#[test]
	fn status_enum_is_debuggable() {
		// Статусы уходят в настройки (Task 10) — Debug обязателен.
		let failed = ServerStatus::Failed("порт занят".to_owned());
		assert!(format!("{failed:?}").contains("порт занят"));
		// OverlayGlobal с Entity проверяется в gpui-контексте приложения;
		// здесь — только статус-перечисление.
	}
}
