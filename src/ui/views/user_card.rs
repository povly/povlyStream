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
use gpui_kit::component::{TitleBar, label::Label};
use gpui_kit::*;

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
									"Twitch не вернул профиль по этому логину".to_owned(),
								),
							},
							Ok(Err(HelixError::Unauthorized)) => ProfileState::Failed(
								"токен недействителен или не хватает scope (401)".to_owned(),
							),
							Ok(Err(HelixError::RateLimited { retry_after })) => {
								ProfileState::Failed(match retry_after {
									Some(delay) => {
										format!("rate limit Helix (429), повтор через {delay:?}")
									}
									None => "rate limit Helix (429)".to_owned(),
								})
							}
							Ok(Err(err)) => ProfileState::Failed(err.to_string()),
							Err(err) => {
								ProfileState::Failed(format!("задача запроса прервана: {err}"))
							}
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

		let mut facts = Vec::new();
		if status.shared_ban_channels > 0 {
			facts.push(format!(
				"забанен в {} связанных каналах",
				status.shared_ban_channels
			));
		}
		if !status.types.is_empty() {
			facts.push(format!("метки: {}", status.types.join(", ")));
		}
		if status.low_trust_status == "restricted" {
			facts.push("статус: restricted".to_owned());
		} else if status.low_trust_status == "active_monitoring" {
			facts.push("статус: active monitoring".to_owned());
		}
		if status.ban_evasion_evaluation == "likely" {
			facts.push("бан-евазия: likely".to_owned());
		} else if status.ban_evasion_evaluation == "possible" {
			facts.push("бан-евазия: possible".to_owned());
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
				.text_color(rgb(0xE06C5A))
				.child(Label::new("⚠️ Twitch: помечен как подозрительный"))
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
	fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme_colors = &cx.theme().colors;
		let (background, foreground, border, muted) = (
			theme_colors.background,
			theme_colors.foreground,
			theme_colors.border,
			theme_colors.muted_foreground,
		);

		// История сообщений сессии: свежие сверху, до 20 строк. Снимок
		// собирается в render — данные уже готовы (никаких вычислений
		// кроме фильтра/клона строк, Task 15.4 запрещает тяжёлое — тут его нет).
		// Task (запрос 2026-12-19): история со смайлами и ссылками —
		// полные сообщения, рендер через общий message_body чата.
		let history: Vec<crate::state::ChatMessageView> = {
			let state = self.state.read(cx);
			state
				.messages
				.iter()
				.rev()
				.filter(|m| !m.system && self.matches_message(m))
				.take(20)
				.cloned()
				.collect()
		};
		let images = cx.global::<crate::app::EmoteGlobal>().images.clone();

		// Бейджи зрителя (Task 18): из последнего его сообщения — иконки
		// с картинками, где набор разрешён; Twitch-only.
		let viewer_badges: Vec<Badge> = if self.platform == Platform::Twitch {
			history
				.iter()
				.find(|m| !m.badges.is_empty())
				.map(|m| m.badges.clone())
				.unwrap_or_default()
		} else {
			Vec::new()
		};
		let badges_row = if viewer_badges.is_empty() {
			None
		} else {
			crate::ui::views::chat_panel::badges_row(
				&viewer_badges,
				&format!("usercard-{}", self.login),
				border,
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
				.child(
					"Токен Twitch не настроен (файл povly-stream/twitch.json в каталоге конфига) — показана только локальная история.",
				)
				.into_any_element(),
			ProfileState::Loading => div()
				.text_color(muted)
				.child("Загрузка профиля…")
				.into_any_element(),
			ProfileState::Failed(reason) => div()
				.text_color(rgb(0xE06C5A))
				.child(format!("Профиль не получен: {reason}"))
				.into_any_element(),
			ProfileState::Loaded(user) => {
				let mut rows = div().flex().flex_col().gap_px();
				rows = rows.child(div().child(user.display.clone()));
				rows = rows.child(div().text_color(muted).child(format!("@{}", user.login)));
				rows = rows.child(div().text_color(muted).child(format!("id: {}", user.id)));
				rows = rows.child(div().text_color(muted).child(format!(
					"Аккаунт создан: {} ({})",
					user.created_date(),
					user.created_at
				)));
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
		let mut history_list = div()
			.id("usercard-history")
			.flex()
			.flex_col()
			.flex_1()
			.min_h_0()
			.overflow_y_scroll()
			.gap_px();
		if history.is_empty() {
			history_list = history_list.child(
				div()
					.text_color(muted)
					.child("Сообщений в этой сессии пока нет."),
			);
		} else {
			for message in history {
				history_list = history_list.child(
					div()
						.flex()
						.flex_row()
						.gap_1()
						.child(div().text_color(muted).child(message.time.clone()))
						.child(crate::ui::views::chat_panel::message_body(
							&message, foreground, border, cx, &images,
						)),
				);
			}
		}

		div()
			.flex()
			.flex_col()
			.size_full()
			.bg(background)
			.child(TitleBar::new().child(Label::new(format!("Зритель: {title}"))))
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
					.child(Label::new("Сообщения текущей сессии"))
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
	open_window(TitleBar::window_options(), cx, move |_, cx| {
		cx.new(|cx| UserCardView::new(login, display, user_id, platform, cx))
	})
	.detach_and_log_err(cx);
}
