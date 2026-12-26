//! Карточка зрителя: клик по нику в чате → окно профиля (Task 19).
//!
//! Источники данных:
//! - профиль: `helix/users` (`twitch/helix.rs`, Task 17) — аватар, ник,
//!   id, дата создания аккаунта, описание. Только Twitch и только при
//!   настроенном токене ([`HelixGlobal`]); иначе — деградация;
//! - статус suspicious: данные EventSub (Task 18) из состояния
//!   (`AppState::suspicious_for`) — low-trust, метки Twitch, число банов
//!   в связанных каналах, оценка бан-евазии;
//! - история сообщений: локальная сессия (`AppState::messages`).
//!
//! Окно независимое (как настройки): карточек может быть несколько —
//! каждое со своим состоянием. Профиль грузится один раз при открытии;
//! в логи идёт только INFO с логином (описание/токен — никогда).
//!
//! Запрос профиля выполняется в tokio-рантайме (`TokioGlobal`), update
//! entity — из gpui-задачи (`cx.spawn`), как в pump-паттерне ui/main.rs.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{TitleBar, label::Label};
#[allow(clippy::wildcard_imports)]
// gpui-kit prelude: сознательный glob поверх UI-библиотеки (Ф8.5)
use gpui_kit::*;
use rust_i18n::t;

use crate::app::{HelixGlobal, TokioGlobal};
use crate::chat::models::{Badge, Platform};
use crate::state::{AppState, StateGlobal};
use crate::twitch::helix::{HelixClient, HelixError, TwitchUser};

/// Состояние загрузки профиля (запрос выполняется один раз при открытии).
#[derive(Debug)]
enum ProfileState {
	/// Токен не настроен — карточка показывает только локальные данные.
	NoCredentials,
	/// Запрос выполняется.
	Loading,
	/// Профиль получен.
	Loaded(TwitchUser),
	/// Ошибка запроса (401/429/сеть) с текстом для пользователя.
	Failed(String),
}

/// View карточки зрителя.
pub struct UserCardView {
	login: String,
	display: String,
	user_id: Option<String>,
	platform: Platform,
	profile: ProfileState,
	state: Entity<AppState>,
}

impl UserCardView {
	/// Карточка + фоновый запрос профиля (если токен настроен).
	pub fn new(
		login: String,
		display: String,
		user_id: Option<String>,
		platform: Platform,
		cx: &mut Context<Self>,
	) -> Self {
		tracing::info!(login = %login, "[ui.user_card] открытие карточки зрителя");

		let mut profile = ProfileState::NoCredentials;

		if platform == Platform::Twitch {
			match cx.global::<HelixGlobal>().credentials() {
				None => {
					tracing::debug!("[ui.user_card] токен не настроен — без профиля (деградация)");
				}
				Some(credentials) => {
					profile = ProfileState::Loading;

					let handle = cx.global::<TokioGlobal>().0.handle().clone();
					let http = cx.global::<HelixGlobal>().http();
					let fetch_login = login.clone();

					cx.spawn(async move |this, cx| {
						let client = HelixClient::with_client(http, (*credentials).clone());
						let query_login = fetch_login.clone();
						let outcome = handle
							.spawn(async move { client.users(&[query_login.as_str()], &[]).await })
							.await;

						let result = match outcome {
							Ok(Ok(users)) => match users.into_iter().next() {
								Some(user) => ProfileState::Loaded(user),
								None => ProfileState::Failed(
									t!("card.profile.error_not_found").to_string(),
								),
							},
							Ok(Err(HelixError::Unauthorized)) => ProfileState::Failed(
								t!("card.profile.error_unauthorized").to_string(),
							),
							Ok(Err(HelixError::RateLimited { retry_after })) => {
								ProfileState::Failed(match retry_after {
									Some(delay) => t!(
										"card.profile.error_rate_limited_retry",
										delay = format!("{delay:?}")
									)
									.to_string(),
									None => t!("card.profile.error_rate_limited").to_string(),
								})
							}
							Ok(Err(err)) => ProfileState::Failed(err.to_string()),
							Err(err) => ProfileState::Failed(
								t!("card.profile.error_task_aborted", err = err.to_string())
									.to_string(),
							),
						};

						tracing::debug!(
							login = %fetch_login,
							"[ui.user_card] профиль: {}",
							match &result {
								ProfileState::Loaded(_) => "получен",
								other => other_debug(other),
							}
						);

						let _ = this.update(cx, |card, card_cx| {
							card.profile = result;
							card_cx.notify();
						});
					})
					.detach();
				}
			}
		}

		Self {
			login,
			display,
			user_id,
			platform,
			profile,
			state: cx.global::<StateGlobal>().state.clone(),
		}
	}

	/// Принадлежит ли сообщение этому зрителю: по user id (точно) либо
	/// по логину без регистра (до узнавания id — эхо и ранние сообщения).
	/// Логика — в view_models ([`message_belongs_to_viewer`]), покрыта тестами.
	fn matches_message(&self, message: &crate::state::ChatMessageView) -> bool {
		crate::ui::view_models::message_belongs_to_viewer(
			message,
			self.user_id.as_deref(),
			&self.login,
		)
	}

	/// Блок статуса suspicious (Task 18): показывается, только если
	/// Twitch что-то знает — метки, баны в связанных каналах, restricted.
	fn suspicious_block(&self, cx: &App, border: Hsla) -> Option<AnyElement> {
		let status = self
			.user_id
			.as_deref()
			.and_then(|id| self.state.read(cx).suspicious_for(id))?;
		// Красный ошибок темы (запрос 2026-12-22): захардкоженный
		// 0xE06C5A выбивался из палитры активной темы.
		let red = cx.theme().colors.red;

		let mut facts = Vec::new();
		if status.shared_ban_channels > 0 {
			facts.push(
				t!(
					"card.suspicious.shared_bans",
					count = status.shared_ban_channels
				)
				.to_string(),
			);
		}
		if !status.types.is_empty() {
			facts.push(t!("card.suspicious.tags", types = status.types.join(", ")).to_string());
		}
		if status.low_trust_status == "restricted" {
			facts.push(t!("card.suspicious.status_restricted").to_string());
		} else if status.low_trust_status == "active_monitoring" {
			facts.push(t!("card.suspicious.status_active_monitoring").to_string());
		}
		if status.ban_evasion_evaluation == "likely" {
			facts.push(t!("card.suspicious.ban_evasion_likely").to_string());
		} else if status.ban_evasion_evaluation == "possible" {
			facts.push(t!("card.suspicious.ban_evasion_possible").to_string());
		}
		if facts.is_empty() {
			return None;
		}

		Some(
			div()
				.flex()
				.flex_col()
				.gap_px()
				.p_2()
				.border_1()
				.border_color(border)
				.rounded_md()
				.text_color(red)
				.child(Label::new(t!("card.suspicious.title").to_string()))
				.children(facts)
				.into_any_element(),
		)
	}
}

/// Короткая метка состояния для DEBUG-лога.
fn other_debug(state: &ProfileState) -> &'static str {
	match state {
		ProfileState::NoCredentials => "без токена",
		ProfileState::Loading => "загрузка",
		ProfileState::Failed(_) => "ошибка",
		ProfileState::Loaded(_) => "получен",
	}
}

impl Render for UserCardView {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme_colors = &cx.theme().colors;
		let panel = crate::ui::views::chat_panel::PanelColors::from_theme(theme_colors);
		let (background, foreground, border, muted) = (
			panel.background,
			panel.foreground,
			panel.border,
			panel.muted_foreground,
		);

		// История сообщений сессии: свежие сверху, до 20 строк. Снимок
		// собирается в render — данные уже готовы. Клон указателей (Arc),
		// не строк: карточка открывается на каждый клик по нику (запрос
		// 2026-12-19: история со смайлами и ссылками — полные сообщения,
		// рендер через общий message_body чата).
		// Снапшот истории на момент рендера — БЕЗ cx.observe (Ф3.10,
		// осознанный выбор): карточка открывается кликом по нику и
		// показывает статичную историю; подписка дёргала бы карточку
		// на каждое сообщение чата. Обновление — при следующем рендере.
		let history: Vec<std::sync::Arc<crate::state::ChatMessageView>> = {
			let state = self.state.read(cx);
			state
				.snapshot
				.iter()
				.rev()
				.filter(|m| !m.system && self.matches_message(m))
				.take(20)
				.cloned()
				.collect()
		};
		let images = cx.global::<crate::app::EmoteGlobal>().images.clone();

		// Бейджи зрителя (Task 18): из последнего его сообщения — иконки
		// с картинками, где набор разрешён; Twitch-only. Arc-клон — без
		// копирования Vec на кадр (Ф3.10).
		let viewer_badges: std::sync::Arc<Vec<Badge>> = if self.platform == Platform::Twitch {
			history
				.iter()
				.find(|m| !m.badges.is_empty())
				.map_or_default(|m| std::sync::Arc::clone(&m.badges))
		} else {
			std::sync::Arc::default()
		};
		let badges_row = if viewer_badges.is_empty() {
			None
		} else {
			crate::ui::views::chat_panel::badges_row(
				&viewer_badges,
				&format!("usercard-{}", self.login),
				border,
				muted,
				cx,
				&images,
			)
		};

		let title = if self.display.is_empty() {
			self.login.clone()
		} else {
			self.display.clone()
		};

		// Секция профиля по состоянию загрузки.
		let profile_section: AnyElement = match &self.profile {
			ProfileState::NoCredentials => div()
				.text_color(muted)
				.child(t!("card.profile.no_credentials").to_string())
				.into_any_element(),
			ProfileState::Loading => div()
				.text_color(muted)
				.child(t!("card.profile.loading").to_string())
				.into_any_element(),
			ProfileState::Failed(reason) => div()
				// Красный ошибок темы: захардкоженный 0xE06C5A не
				// согласовывался с палитрой (запрос 2026-12-22).
				.text_color(panel.red)
				.child(t!("card.profile.failed", reason = reason).to_string())
				.into_any_element(),
			ProfileState::Loaded(user) => {
				let mut rows = div().flex().flex_col().gap_px();
				rows = rows.child(div().child(user.display.clone()));
				rows = rows.child(div().text_color(muted).child(format!("@{}", user.login)));
				rows = rows.child(div().text_color(muted).child(format!("id: {}", user.id)));
				rows = rows.child(
					div().text_color(muted).child(
						t!(
							"card.profile.account_created",
							date = user.created_date(),
							at = user.created_at
						)
						.to_string(),
					),
				);
				if !user.description.is_empty() {
					rows = rows.child(div().child(user.description.clone()));
				}

				let avatar_url = user.profile_image_url.clone();
				let fallback = user.login.clone();
				let avatar: AnyElement = if avatar_url.is_empty() {
					div().size(px(96.)).into_any_element()
				} else {
					img(avatar_url)
						.id(format!("usercard-avatar-{}", self.login))
						.size(px(96.))
						.rounded_md()
						.with_fallback(move || {
							div()
								.size(px(96.))
								.flex()
								.items_center()
								.justify_center()
								.text_color(muted)
								.child(format!("@{fallback}"))
								.into_any_element()
						})
						.into_any_element()
				};

				div()
					.flex()
					.flex_row()
					.gap_2()
					.items_start()
					.child(avatar)
					.child(rows)
					.into_any_element()
			}
		};

		// История: скролл-контейнер требует .id() (docs/gpui-kit.md §7).
		// overflow_y_scrollbar — с видимой полосой (фидбек 2026-12-22:
		// overflow_y_scroll рисовал полосу невидимой; запрос 2026-12-23).
		let mut history_list = div()
			.id("usercard-history")
			.flex()
			.flex_col()
			.flex_1()
			.min_h_0()
			.overflow_y_scrollbar()
			.gap_px();
		if history.is_empty() {
			history_list = history_list.child(
				div()
					.text_color(muted)
					.child(t!("card.history.empty").to_string()),
			);
		} else {
			let chat_prefs = crate::ui::preferences::chat_render_prefs(cx);
			// Схлопывание дубликатов (Task 13): боты постят одну строку
			// десятки раз — одна запись + счётчик ×N; ботам — метка 🤖.
			for entry in crate::ui::view_models::dedupe_history(&history) {
				let bot = crate::ui::view_models::is_bot_author(
					&entry.message.author_login,
					&entry.message.author,
				);
				let mut row = div()
					.flex()
					.flex_row()
					.gap_1()
					.child(div().text_color(muted).child(entry.message.time.clone()));
				if bot {
					row = row.child(svg().path("icons/bot.svg").size(px(12.)).text_color(muted));
				}
				row = row.child(crate::ui::views::chat_panel::message_body(
					&entry.message,
					panel,
					&chat_prefs,
					crate::ui::views::chat_panel::space_width(window),
					cx,
					&images,
				));
				if entry.count > 1 {
					row = row.child(
						div()
							.flex_shrink_0()
							.text_color(muted)
							.child(format!("×{}", entry.count)),
					);
				}
				history_list = history_list.child(row);
			}
		}

		div()
			.flex()
			.flex_col()
			.size_full()
			.bg(background)
			.child(TitleBar::new().child(Label::new(
				t!("card.title.viewer", name = title).to_string(),
			)))
			.child(
				div()
					.flex()
					.flex_col()
					.flex_1()
					.min_h_0()
					.p_4()
					.gap_2()
					.text_color(foreground)
					.child(profile_section)
					.children(badges_row)
					.children(self.suspicious_block(cx, border))
					.child(Label::new(t!("card.history.section_title").to_string()))
					.child(history_list),
			)
	}
}

/// Открыть окно карточки зрителя (можно несколько — каждое независимо).
pub fn open_user_card_window(
	cx: &mut App,
	login: String,
	display: String,
	user_id: Option<String>,
	platform: Platform,
) {
	tracing::debug!(login = %login, "[ui.user_card] открытие окна");
	// Центрируем относительно главного окна (запрос 2026-12-23): окно
	// появляется по центру, но остаётся обычным — можно перетащить.
	let mut options = crate::ui::settings::centered_window_options(cx, 460.0, 640.0);
	options.app_id = Some(crate::infrastructure::paths::APP_ID.into());
	open_window(options, cx, move |_, cx| {
		cx.new(|cx| UserCardView::new(login, display, user_id, platform, cx))
	})
	.detach_and_log_err(cx);
}
