//! Рендер панели сообщений: виртуализированный `list` (только видимые
//! элементы в дереве — GIF-смайлы анимируются лишь у видимых сообщений,
//! Task 15.3). Текст сообщения токенизируется словарём смайлов
//! (`emotes::tokenize`) на сегменты: текст — как был, смайлы —
//! картинками `img()` (docs/gpui-kit.md §5).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use futures::FutureExt as _;
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;
use rust_i18n::t;

use crate::app::{EmoteGlobal, TokioGlobal};
use crate::chat::models::{Badge, BadgeImage, BadgeKind, MessageHighlight, ReplyContext};
use crate::emotes::images::{ImageCache, ImageRequest, ext_from_url};
use crate::emotes::models::{Emote, Provider};
use crate::emotes::tokenize::MessageSegment;
use crate::state::AppState;
use crate::state::StateGlobal;
use crate::state::SuperChatChip;
use crate::ui::main::BaseRender;
use crate::ui::view_models::Tab;
use gpui_kit::component::theme::ThemeColor;

/// Колбэк клика по реплай-цитате: (parent_id, window, app) →
/// скролл к родителю и подсветка (зеркало reply_flash).
type QuoteClickFn = Rc<dyn Fn(Option<&str>, &mut Window, &mut App)>;

/// Цвета панели, снятые с активной темы (`cx.theme().colors`) —
/// панель не ходит в тему сама, чтобы оставаться чистой функцией.
#[derive(Debug, Clone, Copy)]
pub struct PanelColors {
	pub background: Hsla,
	pub border: Hsla,
	pub foreground: Hsla,
	/// Приглушённый текст темы (время, система): border на тёмных
	/// темах сливался с фоном — дата была нечитаема (запрос 2026-12-21).
	pub muted_foreground: Hsla,
	/// Цвет ссылок темы (`link.foreground`): захардкоженный `0x3B82F6`
	/// темнее тематического и выбивался из палитры (запрос 2026-12-22).
	pub link_foreground: Hsla,
	/// Цвет ссылки при наведении (`link.hover.foreground`).
	pub link_hover_foreground: Hsla,
	/// Красный ошибок темы (`base.red`): захардкоженный `0xE06C5A`
	/// в карточке зрителя не согласовывался с темой (запрос 2026-12-22).
	pub red: Hsla,
	/// Акцент темы (`accent`): фон плашки @упоминания (запрос 2026-12-22).
	pub accent: Hsla,
}

impl PanelColors {
	/// Снимок цветов с активной темы. Чистая функция от токенов темы
	/// (без `cx`) — покрывается тестами; панель не ходит в тему сама,
	/// чтобы оставаться чистой функцией рендера.
	pub(crate) fn from_theme(colors: &ThemeColor) -> Self {
		Self {
			background: colors.background,
			border: colors.border,
			foreground: colors.foreground,
			muted_foreground: colors.muted_foreground,
			link_foreground: colors.link,
			link_hover_foreground: colors.link_hover,
			red: colors.red,
			accent: colors.accent,
		}
	}
}

/// Список сообщений: `MessageScroller` из gpui-component — виртуализация
/// (строятся только элементы в вьюпорте + overdraw: GIF-смайлы анимируются
/// лишь у видимых сообщений), видимая полоса прокрутки, follow-tail и
/// кнопка «вниз» из коробки (Task 15.4).
pub fn messages_list(
	state: &AppState,
	tab: Tab,
	colors: &PanelColors,
	scroller: &Entity<MessageScrollerState>,
	hide_bots: bool,
	flash: Option<usize>,
	root: WeakEntity<BaseRender>,
) -> AnyElement {
	// Rc-снапшот истории: клонируем только указатель, не сами сообщения
	// (Task 15.4 — без клона всех текстов/сегментов на каждый кадр).
	let snapshot = Rc::clone(&state.snapshot);
	// Индексы — по общей функции фильтрации (`view_models::visible_indices`):
	// счётчик строк скроллера синхронизируется по ней же в ui/main —
	// рассинхрон фильтров = паника индексов (репорт 2026-12-24).
	let indices: Rc<Vec<usize>> = Rc::new(crate::ui::view_models::visible_indices(
		&snapshot, tab, hide_bots,
	));

	if indices.is_empty() {
		// Пустой чат (запрос 2026-12-22): иконка + подсказка вместо
		// одной строки — понятно, что канал просто ещё молчит. Текст
		// центрируется и при переносе на две строки (фидбек 2026-12-22;
		// text-wrap: balance в gpui нет — две отдельные строки дают
		// тот же аккуратный вид).
		return div()
			.id("messages-empty")
			.flex()
			.flex_col()
			.items_center()
			.justify_center()
			.gap_2()
			.size_full()
			.bg(colors.background)
			.border_1()
			.border_color(colors.border)
			.rounded_md()
			.p_1()
			.text_center()
			.text_color(colors.muted_foreground)
			.child(
				svg()
					.path("icons/messages-square.svg")
					.size(px(24.))
					.text_color(colors.muted_foreground),
			)
			.child(t!("chat.empty.no_messages").to_string())
			.child(
				div()
					.text_size(px(12.))
					.child(t!("chat.empty.hint").to_string()),
			)
			.into_any_element();
	}

	let colors = *colors;
	// Дефолтные стили строк MessageScroller: px_3 по бокам и pb_8 (32px!)
	// снизу между сообщениями — переопределяем на чатовые отступы
	// (refinement применяется после дефолтов, Task 15.4). +2px по бокам
	// и сверху — контенту не хватало воздуха (запрос 2026-12-21).
	// Зазор между сообщениями: 6px + тонкий разделитель (фидбек
	// 2026-12-22: после компактного line_height строки сливались;
	// фидбек 2026-12-22 — снизу перед линией 10px).
	let row_style = StyleRefinement::default()
		.pb(px(10.))
		.pt(px(2.))
		.pl(px(6.))
		.pr(px(6.))
		.border_b(px(1.))
		.border_color(Hsla {
			a: colors.border.a * 0.35,
			..colors.border
		});
	let list_style = StyleRefinement::default().pt(px(4.)).pb(px(4.));
	// Клик по цитате (запрос 2026-12-24): скролл к родительскому
	// сообщению и подсветка на 2 с. Родителя нет в истории (старше 3000
	// или до старта приложения) — тихо ничего не делаем.
	let on_quote_click: QuoteClickFn = {
		let snapshot = Rc::clone(&snapshot);
		let indices = Rc::clone(&indices);
		let scroller = scroller.clone();
		let root = root.clone();
		Rc::new(
			move |parent_id: Option<&str>, _window: &mut Window, cx: &mut App| {
				let Some(parent_id) = parent_id else {
					return;
				};
				// Родитель ищем с конца: чаще всего недавний.
				let Some(target_ix) = snapshot
					.iter()
					.rposition(|m| m.message_id.as_deref() == Some(parent_id))
				else {
					return;
				};
				let Some(row) = indices.iter().position(|&ix| ix == target_ix) else {
					return;
				};
				let view_id = snapshot[target_ix].id;
				scroller.update(cx, |s, s_cx| {
					s.scroll_to_item(row, s_cx);
				});
				let Some(root) = root.upgrade() else {
					return;
				};
				// Подсветка строки на 2 с: поколение не даёт старому таймеру
				// снять подсветку нового клика. (`gen` — зарезервированное
				// слово edition 2024, потому `generation`.)
				let generation = root.read(cx).reply_flash_gen.wrapping_add(1);
				root.update(cx, |r, rcx| {
					r.reply_flash = Some(view_id);
					r.reply_flash_gen = generation;
					rcx.notify();
				});
				cx.spawn(async move |cx| {
					let timer = cx
						.update(|app| {
							app.background_executor()
								.timer(std::time::Duration::from_secs(2))
						})
						.fuse();
					timer.await;
					root.update(cx, |r, rcx| {
						if r.reply_flash_gen == generation {
							r.reply_flash = None;
							rcx.notify();
						}
					});
				})
				.detach();
			},
		)
	};
	MessageScroller::new("messages", scroller.clone(), move |ix, window, cx| {
		let images = cx.global::<EmoteGlobal>().images.clone();
		// Ширина пробела — зазор между словными чанками (перенос строк,
		// запрос 2026-12-21); меряется на строку: window доступен только
		// здесь, шейпинг пробела кешируется системой текста.
		let space = space_width(window);
		let message = &snapshot[indices[ix]];
		let flash = flash == Some(message.id);
		message_row(
			message,
			&colors,
			space,
			cx,
			&images,
			flash,
			Some(on_quote_click.clone()),
		)
		.into_any_element()
	})
	.with_jump_button_label(t!("chat.scroll.jump_to_latest").to_string())
	.with_row_style(row_style)
	.with_list_style(list_style)
	.scrollbar(true)
	.flex_1()
	.bg(colors.background)
	.border_1()
	.border_color(colors.border)
	.rounded_md()
	.into_any_element()
}

/// Одна строка чата: [иконка платформы] [роли] автор: текст/смайлы.
fn message_row(
	message: &crate::state::ChatMessageView,
	colors: &PanelColors,
	space: Pixels,
	cx: &mut App,
	images: &Arc<ImageCache>,
	flash: bool,
	on_quote_click: Option<QuoteClickFn>,
) -> Div {
	let author_color = message
		.color
		.as_deref()
		.and_then(parse_hex_color)
		.map(|hex| readable_nick_color(colors.background, Hsla::from(rgb(hex))))
		.unwrap_or(colors.foreground);

	// Ник зрителя: клик открывает карточку (Task 19). Системные строки
	// не кликабельны — автора у них нет; акцентные (Task 19: подарки,
	// награды, пины Kick) — Lucide gift вместо эмодзи-глифа 🎁 (запрос
	// 2026-12-22), цвет платформы вместо серого.
	let author_color_line = if message.system {
		colors.muted_foreground
	} else {
		author_color
	};
	let author_text = if message.system {
		t!("chat.author.system").to_string()
	} else {
		message.author.clone()
	};
	let author_line: AnyElement = if message.system && message.accent {
		let accent_color = Hsla::from(rgb(message.platform.color()));
		div()
			.child(
				svg()
					.path("icons/gift.svg")
					.size(px(14.))
					.text_color(accent_color),
			)
			.into_any_element()
	} else if message.system {
		div()
			.min_w_0()
			.text_color(author_color_line)
			.child(author_text)
			.into_any_element()
	} else {
		let card_login = message.author_login.clone();
		let card_display = message.author.clone();
		let card_user_id = message.author_id.clone();
		let card_platform = message.platform;
		let full_name = message.author.clone();
		div()
			// Ник сжимается первым (фидбек 2026-12-22): многоточие при
			// нехватке места, полное имя — в тултипе.
			.min_w_0()
			.whitespace_nowrap()
			.text_ellipsis()
			.text_color(author_color_line)
			.child(author_text)
			.id(format!("author-{}", message.id))
			.tooltip(move |window, cx| Tooltip::new(full_name.clone()).build(window, cx))
			// Аффорданс кликабельности (запрос 2026-12-22): при наведении
			// подчёркивание + hover-цвет ссылки темы — видно, что ник
			// открывает карточку зрителя.
			.hover(move |style| style.text_color(colors.link_hover_foreground).underline())
			.on_click(move |_, _window, cx| {
				tracing::info!(login = %card_login, "[ui.user_card] клик по нику зрителя");
				crate::ui::views::user_card::open_user_card_window(
					cx,
					card_login.clone(),
					card_display.clone(),
					card_user_id.clone(),
					card_platform,
				);
			})
			.into_any_element()
	};

	// Бейджи автора с картинками/иконками ролей (Task 18 + роли); в
	// роли без картинки идёт читаемый foreground темы (border —
	// невидимое «пустое поле», запрос 2026-12-21).
	let badges_row = badges_row(
		&message.badges,
		&message.id.to_string(),
		colors.border,
		colors.foreground,
		cx,
		images,
	);
	// Плашка суперчата (Task 20): сумма на фоне цвета уровня YouTube.
	let superchat_chip = message
		.superchat
		.as_ref()
		.map(|chip| superchat_chip(chip, message.id));

	// Сжимаемость заголовка (фидбек 2026-12-22: при широкой плашке
	// баллов/чира контент сжимается, и жёсткая строка заголовка
	// вылезала за границы): ник обрезается многоточием (клик по нему
	// работает, полное имя — в тултипе), время и бейджи не сжимаются.
	let head = div()
		.flex()
		.flex_row()
		.items_center()
		.gap_1()
		.min_w_0()
		.child(
			// Иконка платформы в фирменном цвете (Task 15.9) вместо точки.
			svg()
				.path(message.platform.icon_path())
				.text_color(rgb(message.platform.color()))
				.size(px(14.)),
		)
		.children(superchat_chip)
		.children(badges_row)
		.child(author_line)
		.child(
			// Время — приглушённый текст темы (запрос 2026-12-21): border
			// на тёмных темах сливался с фоном, дата была нечитаема.
			div()
				.flex_shrink_0()
				.text_color(colors.muted_foreground)
				.child(message.time.clone()),
		);

	// Тело: общая отрисовка сегментов (чат + карточка зрителя). Снимок
	// настроек чата — ник упоминаний + размер текста (запрос 2026-12-22).
	let chat_prefs = crate::ui::preferences::chat_render_prefs(cx);
	let body = message_body(message, *colors, &chat_prefs, space, cx, images);
	// Цитата ответа (запрос 2026-12-24 «ответ на кого-то как на твиче»):
	// приглушённая строка над текстом — реплай VK (`parent`); клик —
	// скролл к родителю + подсветка (запрос 2026-12-24).
	let quote = message
		.reply
		.as_ref()
		.map(|reply| reply_quote(message.id, reply, colors, on_quote_click.as_ref()));
	let content = div()
		.flex()
		.flex_col()
		.gap_px()
		.child(head)
		.children(quote)
		.child(body);

	// Подсветка после клика по цитате (запрос 2026-12-24 «чтобы было
	// заметнее»): вся строка акцентом активной темы + полоса слева —
	// заметность как у хайлайтов; снимается таймером за 2 с. Приоритет
	// над хайлайтами сообщения: строка мигает ровно при переходе.
	// Геометрия — как у хайлайтов: отступ сверху, воздух слева/снизу
	// (фидбек 2026-12-24: «слева отступы и снизу не хватает»).
	if flash {
		let bg_hex = hsla_to_hex(colors.accent);
		return div()
			.flex()
			.flex_row()
			.items_stretch()
			.rounded_md()
			.overflow_hidden()
			.mt(px(5.))
			.bg(gpui::rgba((bg_hex << 8) | 0x38))
			.child(div().w(px(3.)).bg(colors.accent))
			.child(
				div()
					.flex()
					.flex_row()
					.items_start()
					.gap_1()
					.flex_1()
					.min_w_0()
					.px(px(6.))
					.pt(px(3.))
					.pb(px(10.))
					.child(content.flex_1().min_w_0()),
			);
	}

	// Хайлайты (запрос 2026-12-21): подсветка строки цветом события +
	// плашки справа наверху («Первое сообщение», «Возвращается», чир).
	if message.highlights.is_empty() {
		return content;
	}
	let tint = highlight_color(&message.highlights);
	// Заметность хайлайтов (запрос 2026-12-22): tint ярче (0x1C → 0x2E)
	// и вертикальная полоса 3px слева цветом события — строку видно
	// периферийным зрением при скролле, не только мелкой плашкой справа.
	// Внешний отступ сверху 5px и внутренний снизу 10px (фидбек
	// 2026-12-22) — выделенная строка дышит так же, как обычная.
	div()
		.flex()
		.flex_row()
		.items_stretch()
		.rounded_md()
		.overflow_hidden()
		.mt(px(5.))
		.bg(gpui::rgba((tint << 8) | 0x2E))
		.child(div().w(px(3.)).bg(Hsla::from(rgb(tint))))
		.child(
			div()
				.flex()
				.flex_row()
				.items_start()
				.gap_1()
				.flex_1()
				.min_w_0()
				.px(px(6.))
				.pt(px(3.))
				.pb(px(10.))
				.child(content.flex_1().min_w_0())
				.child(highlight_chips(&message.highlights, message.id)),
		)
}

/// Строка цитаты ответа (запрос 2026-12-24 «ответ на кого-то как на
/// твиче»; реплай VK — `parent`): «↩ @ник текст…» приглушённым мелким
/// текстом, одна строка с многоточием; полный текст цитаты — в тултипе.
/// Удалённый родитель — локализованное «Сообщение удалено» (как в
/// веб-чате VK). Клик (есть `parent_id` и колбэк) — скролл чата к
/// родителю; подсветка строки — в `message_row` (flash).
fn reply_quote(
	message_id: usize,
	reply: &ReplyContext,
	colors: &PanelColors,
	on_click: Option<&QuoteClickFn>,
) -> AnyElement {
	let body = if reply.deleted {
		t!("chat.reply.deleted").to_string()
	} else {
		format!("@{}: {}", reply.author, reply.text)
	};
	let tooltip = if reply.deleted {
		body.clone()
	} else {
		format!("{}: {}", reply.author, reply.text)
	};
	let mut quote = div()
		.id(format!("reply-{message_id}"))
		.flex()
		.flex_row()
		.items_center()
		.gap_1()
		.min_w_0()
		.max_w_full()
		.text_size(px(12.))
		.text_color(colors.muted_foreground)
		.tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
		.child(
			svg()
				.path("icons/corner-up-left.svg")
				.size(px(12.))
				.text_color(colors.muted_foreground),
		)
		.child(
			div()
				.min_w_0()
				.whitespace_nowrap()
				.text_ellipsis()
				.child(body),
		);
	if let Some(on_click) = on_click
		&& reply.parent_id.is_some()
	{
		let on_click = on_click.clone();
		// Захватываем id родителя (строка жить дольше рендера не может).
		let parent_id = reply.parent_id.clone();
		quote = quote
			// Аффорданс кликабельности (как у ника): курсор + подсветка.
			.cursor(gpui::CursorStyle::PointingHand)
			.hover(move |style| style.text_color(colors.foreground))
			.on_click(move |_, window, cx| on_click(parent_id.as_deref(), window, cx));
	}
	quote.into_any_element()
}

/// Акцентный цвет хайлайта (запрос 2026-12-21): первый в списке
/// задаёт тон подсветки строки; плашки красятся каждый своим цветом.
fn highlight_color(highlights: &[MessageHighlight]) -> u32 {
	match highlights.first() {
		Some(MessageHighlight::ReturningChatter) => 0x8B_5C_F6,
		Some(MessageHighlight::Cheer { .. }) | Some(MessageHighlight::Reward) => 0x91_46_FF,
		_ => 0xF5_9E_0B,
	}
}

/// Плашки хайлайтов (запрос 2026-12-21): справа наверху строки,
/// стиль суперчат-плашки — сплошной цвет события, текст 12px (было
/// 11px — мелко для критичного сигнала, запрос 2026-12-22), цвет
/// текста по яркости фона ([`chip_text_color`]).
fn highlight_chips(highlights: &[MessageHighlight], message_id: usize) -> AnyElement {
	let mut col = div()
		.flex()
		.flex_col()
		.items_end()
		.gap_px()
		// Плашки не сжимаются: контентная часть сжимается первой
		// (ник многоточием, тело переносом), фидбек 2026-12-22.
		.flex_shrink_0();
	for (ix, highlight) in highlights.iter().enumerate() {
		let (label, color) = match highlight {
			MessageHighlight::FirstMessage => {
				(t!("chat.highlight.first_message").to_string(), 0xF5_9E_0B)
			}
			MessageHighlight::ReturningChatter => (
				t!("chat.highlight.returning_chatter").to_string(),
				0x8B_5C_F6,
			),
			MessageHighlight::Cheer { bits } => (
				t!("chat.highlight.cheer", bits = bits).to_string(),
				0x91_46_FF,
			),
			// Награда за баллы канала (запрос 2026-12-22): имя награды
			// IRC не передаёт — только её UUID, поэтому плашка общая.
			MessageHighlight::Reward => (t!("chat.highlight.reward").to_string(), 0x91_46_FF),
		};
		col = col.child(
			div()
				.id(format!("highlight-{message_id}-{ix}"))
				.px_1()
				.rounded_sm()
				.bg(Hsla::from(rgb(color)))
				.text_color(rgb(chip_text_color(color)))
				.text_size(px(12.))
				.child(label),
		);
	}
	col.into_any_element()
}

/// Полупрозрачный фон ссылки при наведении (запрос 2026-12-22): tint
/// цвета ссылки темы с фиксированной альфой (~0x20/255) вместо
/// захардкоженного rgba(0x3B82F620). Чистая функция — покрывается тестами.
/// Публична внутри ui: переиспользуется настройками для контактов.
pub(crate) fn link_hover_bg(link: Hsla) -> Hsla {
	Hsla { a: 0.125, ..link }
}

/// Тело сообщения: сегменты Text (с кликабельными ссылками «как в
/// браузере») + Emote (картинки/скелетоны). Общая для чата и истории
/// карточки зрителя (запрос 2026-12-19 — смайлы и ссылки в карточке).
///
/// Тело сообщения: сегменты Text (с кликабельными ссылками «как в
/// браузере») + Emote (картинки/скелетоны). Общая для чата и истории
/// карточки зрителя (запрос 2026-12-19 — смайлы и ссылки в карточке).
///
/// Цвета — снимок темы `colors` (панель не ходит в тему сама): текст
/// сообщения, скелетоны, приглушённый фолбэк смайлов, цвет ссылок и их
/// hover (запрос 2026-12-22 — ссылки и серые тексты темы вместо хардкода).
/// `chat_prefs` — снимок настроек чата: подсветка @упоминаний и размер
/// текста (запрос 2026-12-22).
///
/// Перенос строк (запрос 2026-12-21): gpui не переносит текст внутри
/// флекс-элемента — min-content текста равен ширине всей строки без
/// переносов, поэтому флекс-элемент не сжимается и длинное сообщение
/// выезжало за границы блока. Теперь текст разбивается на слова —
/// отдельные флекс-элементы, `flex_wrap` раскладывает их по ширине
/// блока; пробелы между словами заменяет `gap` шириной реального
/// пробела шрифта ([`space_width`]).
pub(crate) fn message_body(
	message: &crate::state::ChatMessageView,
	colors: PanelColors,
	chat_prefs: &crate::ui::preferences::ChatRenderPrefs,
	space: Pixels,
	cx: &mut App,
	images: &Arc<ImageCache>,
) -> Div {
	let mut body = div()
		.flex()
		.flex_row()
		.flex_wrap()
		.items_center()
		.gap(space)
		// Компактный межстрочный интервал (фидбек 2026-12-22): дефолт
		// gpui — φ ≈ 1.618 × кегль, строки казались раздутыми; 1.0 —
		// плотно, но хвосты букв (р, у, д) не наезжают на соседнюю строку.
		.line_height(relative(1.0))
		.text_size(px(crate::ui::preferences::CHAT_TEXT_PX))
		.text_color(colors.foreground);

	// В сообщении есть чир (bits > 0, запрос 2026-12-22): токены
	// «Cheer100» в теле рисуются плашками с суммой. Гейт по хайлайту
	// отсекает ложные срабатывания в обычных сообщениях без bits-тега.
	let cheer_message = message
		.highlights
		.iter()
		.any(|h| matches!(h, MessageHighlight::Cheer { .. }));

	for (index, segment) in message.segments.iter().enumerate() {
		match segment {
			MessageSegment::Text(text) => {
				// Кликабельные ссылки (запрос 2026-12-19): http(s)/www →
				// системный браузер; обычный текст — как раньше.
				let parts = split_links(text);
				for (part_index, part) in parts.into_iter().enumerate() {
					match part {
						TextPart::Plain(chunk) => {
							// Каждое слово — отдельный флекс-элемент (перенос
							// строк, запрос 2026-12-21): пробелы внутри чанка
							// исчезают, расстояние между словами даёт gap тела.
							for word in chunk.split_whitespace() {
								// @упоминание подключённого канала (фидбек
								// 2026-12-22): плашка акцентом темы,
								// контраст по WCAG (`chip_text_color`).
								if chat_prefs.mention_nicks.iter().any(|nick| {
									crate::ui::view_models::is_mention_token(word, nick)
								}) {
									let bg_hex = hsla_to_hex(colors.accent);
									body = body.child(
										div()
											.px_1()
											.rounded_sm()
											.bg(Hsla::from(rgb(bg_hex)))
											.text_color(rgb(chip_text_color(bg_hex)))
											.child(word.to_owned()),
									);
								} else if cheer_message && let Some(bits) = cheer_bits(word) {
									// Чир-токен «Cheer100» (запрос 2026-12-22):
									// плашка с суммой баллов в цвете чиера —
									// в стиле выделения первого сообщения;
									// тултип «Чир N» как у плашки справа.
									body = body.child(
										div()
											.id(format!(
												"cheer-{}-{index}-{part_index}",
												message.id
											))
											.px_1()
											.rounded_sm()
											.bg(Hsla::from(rgb(0x91_46_FF)))
											.text_color(rgb(chip_text_color(0x91_46_FF)))
											.tooltip(move |window, cx| {
												Tooltip::new(
													t!("chat.highlight.cheer", bits = bits)
														.to_string(),
												)
												.build(window, cx)
											})
											.child(
												word.chars()
													.skip_while(|c| !c.is_ascii_digit())
													.collect::<String>(),
											),
									);
								} else {
									body = body.child(word_element(word));
								}
							}
						}
						TextPart::Link(url) => {
							let open_url = if url.starts_with("www.") {
								format!("https://{url}")
							} else {
								url.clone()
							};
							// Стиль «как в браузере»: цвет ссылки темы,
							// подчёркнутая, при ховере — цвет hover темы и
							// лёгкая подсветка (запрос 2026-12-22).
							body = body.child(
								div()
									.id(format!("link-{}-{index}-{part_index}", message.id))
									.on_click(move |_, _, _| {
										tracing::info!(
											url = %open_url,
											"[ui.links] клик по ссылке — открытие в браузере"
										);
										crate::infrastructure::opener::open_in_browser(&open_url);
									})
									.text_color(colors.link_foreground)
									.underline()
									.hover(move |style| {
										style
											.text_color(colors.link_hover_foreground)
											.bg(link_hover_bg(colors.link_foreground))
									})
									// Отображение — через word_element: длинные
									// URL рубятся на сегменты и переносятся
									// (запрос 2026-12-22); клик открывает
									// исходный url целиком.
									.child(word_element(&url)),
							);
						}
					}
				}
			}
			MessageSegment::Emote(emote) => {
				body = body.child(emote_element(emote, index, message.id, colors, cx, images));
			}
		}
	}
	body
}

/// Часть текста: обычная строка или ссылка (клик → браузер).
#[derive(Debug, PartialEq, Eq)]
enum TextPart {
	Plain(String),
	Link(String),
}

/// Порог «длинного слова» в символах (запрос 2026-12-22): URL и коды
/// длиннее не помещаются в строку — gpui не умеет переносить внутри
/// слова (UAX14 не режет `a.b`), поэтому рубим на сегменты и переносим
/// контейнером.
const LONG_WORD_CHUNK: usize = 16;

/// Разбить слово на сегменты по [`LONG_WORD_CHUNK`] символов; `None` —
/// слово короткое, рубить не надо. Чистая функция — покрывается тестами.
fn split_long_word(word: &str) -> Option<Vec<String>> {
	let len = word.chars().count();
	if len <= LONG_WORD_CHUNK {
		return None;
	}
	let mut segments = Vec::with_capacity(len / LONG_WORD_CHUNK + 1);
	let mut current = String::new();
	for c in word.chars() {
		current.push(c);
		if current.chars().count() == LONG_WORD_CHUNK {
			segments.push(std::mem::take(&mut current));
		}
	}
	if !current.is_empty() {
		segments.push(current);
	}
	Some(segments)
}

/// Сумма баллов в чир-токене «Cheer100» → 100 (запрос 2026-12-22).
/// Правила Твича: имя чиера с заглавной буквы, хвост — 1–7 цифр,
/// сумма > 0. Чистая функция — покрывается тестами.
fn cheer_bits(token: &str) -> Option<u64> {
	let chars: Vec<char> = token.chars().collect();
	if chars.len() < 2 || chars.len() > 12 || !chars[0].is_ascii_uppercase() {
		return None;
	}
	// Хвост из цифр: последняя не-цифра + 1 (если цифр нет вовсе — None).
	let digits_start = chars.iter().rposition(|c| !c.is_ascii_digit())? + 1;
	if digits_start == 0 || chars.len() - digits_start > 7 {
		return None;
	}
	let digits: String = chars[digits_start..].iter().collect();
	digits.parse::<u64>().ok().filter(|bits| *bits > 0)
}

/// Элемент слова в теле сообщения: короткие — как раньше; длинные
/// (URL/коды) — сегменты во вложенном flex-контейнере с нулевым
/// зазором: переносится по ширине строки, пробелы внутри слова не
/// появляются (запрос 2026-12-22).
fn word_element(word: &str) -> Div {
	match split_long_word(word) {
		None => div().child(word.to_owned()),
		Some(segments) => {
			let mut inner = div().flex().flex_row().flex_wrap().min_w_0();
			for segment in segments {
				inner = inner.child(segment);
			}
			inner
		}
	}
}

/// Начало URL-токена (http://, https://, www.) в строке.
fn find_url_start(text: &str) -> Option<usize> {
	text.char_indices().find_map(|(i, _)| {
		let rest = &text[i..];
		// www. — только в начале слова («awww.» не ссылка).
		let at_word_start = i == 0 || !text[..i].ends_with(char::is_alphanumeric);
		let is_url = rest.starts_with("http://")
			|| rest.starts_with("https://")
			|| (at_word_start && rest.starts_with("www."));
		if is_url { Some(i) } else { None }
	})
}

/// Разбить текст на Plain/Link (запрос 2026-12-19): токен начинается
/// с http(s):// или www. и идёт до ближайшего пробела; хвостовая
/// пунктуация (.,!?;) не часть ссылки.
fn split_links(text: &str) -> Vec<TextPart> {
	let mut parts = Vec::new();
	let mut rest = text;
	while let Some(start) = find_url_start(rest) {
		if start > 0 {
			parts.push(TextPart::Plain(rest[..start].to_owned()));
		}
		let tail = &rest[start..];
		let end = tail
			.char_indices()
			.find(|(_, c)| c.is_whitespace())
			.map(|(i, _)| i)
			.unwrap_or(tail.len());
		let mut url = tail[..end].to_owned();
		while url.ends_with([',', '.', '!', '?', ')', ';']) {
			url.pop();
		}
		if url.ends_with("://") || url == "www." {
			parts.push(TextPart::Plain(tail[..end].to_owned()));
		} else {
			parts.push(TextPart::Link(url));
		}
		rest = &tail[end..];
	}
	if !rest.is_empty() {
		parts.push(TextPart::Plain(rest.to_owned()));
	}
	parts
}

/// Элемент смайла (Task 15.8): картинка из дискового кеша по пути
/// `images/<provider>/<id>-2x.<ext>` — качается лениво один раз, дальше
/// рендер без сети. Пока файла нет — скелетон и фоновая загрузка (после
/// неё notify → перерисовка уже с файлом). Ошибка загрузки — код текстом.
/// Масштаб строки 2x (28px хватает и на HiDPI; decoded-кадры в памяти
/// в разы меньше 4x). Ховер — тултип с крупным превью по URL (max-scale).
/// Element-id строится от id сообщения — дубликаты в окне ломают
/// ховер/тултип (Task 15.4).
fn emote_element(
	emote: &Emote,
	index: usize,
	message_id: usize,
	colors: PanelColors,
	cx: &mut App,
	images: &Arc<ImageCache>,
) -> AnyElement {
	// Нативные эмодзи-символы (стандарт Unicode, YouTube): рисуются
	// шрифтом — картинка и загрузка не нужны; крупный глиф в строке и
	// тултип с символом (A, 2026-12-22). Кастомные (":party:") — картинкой.
	if emote.provider() == Provider::Native && is_emoji_char(emote.code()) {
		let tooltip_code = emote.code().to_owned();
		let tooltip_provider = t!("emote.tooltip.native").to_string();
		return div()
			.id(format!("emoji-{message_id}-{index}"))
			.flex()
			.items_center()
			.text_size(px(26.))
			.child(emote.code().to_owned())
			.tooltip(move |window, cx| {
				emote_tooltip(None, &tooltip_code, &tooltip_provider, window, cx)
			})
			.into_any_element();
	}

	// Строка рендерится в 28px — хватает масштаба 2x (56px на HiDPI).
	// Декодированные кадры гифки живут в памяти всё время (RGBA на кадр):
	// 4x-вариант (256px) — это ~8МБ на одну гифку против ~0.5МБ у 2x.
	// Максимум берём только для ховер-превью (грузится по требованию).
	let url = emote.url(2).or_else(|| emote.best_url());
	let Some(url) = url else {
		return div().child(emote.code().to_owned()).into_any_element();
	};

	let scale = 2u8;
	let ext = ext_from_url(url);
	let path = images.path_for(emote.provider(), emote.id(), scale, ext);

	// Фикс 2026-12-19: загрузку спавним только когда она стартовала этим
	// вызовом (Started). Pending = уже летит/в backoff — каждый кадр рендера
	// иначе порождал дубликаты закачек одного URL (шторм + гонка .part).
	let request = images.request(url, &path);
	if request != ImageRequest::Ready {
		if request == ImageRequest::Started {
			start_image_download(cx, images, url, path);
		}
		return div()
			.size(px(28.))
			.rounded_sm()
			.bg(colors.border)
			.into_any_element();
	}

	let fallback_code = emote.code().to_owned();
	let tooltip_code = emote.code().to_owned();
	let tooltip_provider = match emote.provider() {
		Provider::Native => t!("emote.tooltip.native").to_string(),
		other => other.slug().to_owned(),
	};
	let tooltip_url = emote.best_url().unwrap_or(url).to_owned();

	img(path)
		.id(format!("emote-{message_id}-{index}"))
		.size(px(28.))
		.with_loading(move || {
			div()
				.size(px(28.))
				.rounded_sm()
				.bg(colors.border)
				.into_any_element()
		})
		.with_fallback(move || {
			div()
				// Фолбэк-код смайла — muted темы: захардкоженный 0x808080
				// нечитаем на светлых темах (запрос 2026-12-22).
				.text_color(colors.muted_foreground)
				.child(fallback_code.clone())
				.into_any_element()
		})
		.tooltip(move |window, cx| {
			emote_tooltip(
				Some(&tooltip_url),
				&tooltip_code,
				&tooltip_provider,
				window,
				cx,
			)
		})
		.into_any_element()
}

/// Фоновая загрузка картинки в дисковый кеш: скачивание — в tokio
/// (reqwest требует tokio-контекст), по завершении — notify состояния,
/// чтобы перерисоваться уже с файлом. Дедупликация — в ImageCache.
fn start_image_download(cx: &mut App, images: &Arc<ImageCache>, url: &str, path: PathBuf) {
	let images = Arc::clone(images);
	let url = url.to_owned();
	let tokio = cx.global::<TokioGlobal>().0.handle().clone();

	cx.spawn(async move |cx| {
		let task_images = Arc::clone(&images);
		let task_url = url.clone();
		let outcome = match tokio
			.spawn(async move { task_images.download(&task_url, path).await })
			.await
		{
			Ok(Ok(())) => {
				images.mark_done(&url);
				tracing::debug!(url, "[emotes.images] картинка закеширована");
				true
			}
			Ok(Err(err)) => {
				images.mark_failed(&url);
				tracing::warn!(url, %err, "[emotes.images] загрузка не удалась");
				false
			}
			Err(err) => {
				images.mark_failed(&url);
				tracing::warn!(url, %err, "[emotes.images] задача загрузки упала");
				false
			}
		};

		if outcome {
			cx.update(|app| {
				let state = app.global::<StateGlobal>().state.clone();
				state.update(app, |_, s_cx| s_cx.notify());
			});
		}
	})
	.detach();
}

/// Тултип-превью смайла: крупная картинка (или символ эмодзи шрифтом —
/// нативные Unicode-эмодзи, A 2026-12-22) + код + провайдер (Task 15.2).
fn emote_tooltip(
	url: Option<&str>,
	code: &str,
	provider: &str,
	window: &mut Window,
	cx: &mut App,
) -> AnyView {
	let url = url.map(str::to_owned);
	let code = code.to_owned();
	let caption = format!("{code} · {provider}");

	Tooltip::element(move |_, _| {
		let mut col = div().flex().flex_col().items_center().gap_1();
		if let Some(url) = &url {
			col = col.child(
				img(url.clone())
					.id(format!("emote-zoom-{code}"))
					.size(px(128.)),
			);
		} else {
			// Символьное превью: эмодзи рисуется шрифтом, без загрузки.
			col = col.child(div().text_size(px(72.)).child(code.clone()));
		}
		col.child(caption.clone()).into_any_element()
	})
	.build(window, cx)
}

/// Код — одиночный эмодзи-символ Unicode (стандартные эмодзи платформ):
/// блоки Symbols/Pictographs + до пары селекторов. Для превью шрифтом.
fn is_emoji_char(code: &str) -> bool {
	let mut chars = code.chars();
	let Some(first) = chars.next() else {
		return false;
	};
	let symbolic = ('\u{1F000}'..='\u{1FAFF}').contains(&first)
		|| ('\u{2600}'..='\u{27BF}').contains(&first)
		|| ('\u{2B00}'..='\u{2BFF}').contains(&first);
	symbolic && chars.count() <= 2
}

/// Ряд бейджей автора (Task 18 + роли 2026-12-21): слева от ника
/// (стиль Chatterino). Бейдж с разрешённой картинкой платформы —
/// картинкой (18px, тултип — титул платформы); без картинки — иконкой
/// роли Lucide (покрывает Kick/YouTube/VK и Twitch без резолва Helix).
/// `None` — рисовать нечего.
pub(crate) fn badges_row(
	badges: &[Badge],
	unique_prefix: &str,
	skeleton: Hsla,
	muted: Hsla,
	cx: &mut App,
	images: &Arc<ImageCache>,
) -> Option<AnyElement> {
	if badges.is_empty() {
		return None;
	}
	let mut row = div().flex().flex_row().items_center().gap_px();
	for (ix, badge) in badges.iter().enumerate() {
		let id = format!("{unique_prefix}-{ix}");
		row = row.child(match &badge.image {
			Some(image) => badge_image_element(badge, image, &id, skeleton, muted, cx, images),
			None => role_icon_element(badge, &id, muted),
		});
	}
	Some(row.into_any_element())
}

/// Иконка роли без картинки платформы (запрос 2026-12-21): Lucide-глиф
/// в фирменном цвете роли, при ховере — тултип с названием роли
/// («Модератор», «VIP», у сабов Twitch — месяцы из версии бейджа).
/// Незнакомые роли — нейтральная медаль с сырым именем из события.
/// Спецификация иконки роли: путь Lucide-глифа, цвет и подпись
/// тултипа (запрос 2026-12-21). Одна для значков без картинки
/// платформы и для фолбэка неудачной картинки бейджа.
fn role_icon_specs(badge: &Badge, muted: Hsla) -> (&'static str, Hsla, String) {
	match &badge.kind {
		BadgeKind::Broadcaster => (
			"icons/crown.svg",
			Hsla::from(rgb(0xF5_9E_0B)),
			t!("chat.role.broadcaster").to_string(),
		),
		BadgeKind::Moderator => (
			"icons/shield-check.svg",
			Hsla::from(rgb(0x22_C5_5E)),
			t!("chat.role.moderator").to_string(),
		),
		BadgeKind::Vip => (
			"icons/gem.svg",
			Hsla::from(rgb(0xEC_48_99)),
			t!("chat.role.vip").to_string(),
		),
		BadgeKind::Subscriber => {
			// Месяцы подписки: badge-info (`Badge::months`, фикс
			// 2026-12-22) приоритетнее версии картинки — у Twitch
			// `badges=subscriber/0` у 2-месячного подписчика; фолбэк —
			// версия (у Kick она и есть месяцы), но версия «0» — базовый
			// бейдж без счётчика, а не ноль месяцев.
			let months = badge.months.or_else(|| {
				badge
					.version
					.as_deref()
					.and_then(|v| v.parse::<u64>().ok())
					.filter(|months| *months > 0)
			});
			let title = match months {
				Some(months) => t!("chat.role.subscriber_months", months = months).to_string(),
				None => t!("chat.role.subscriber").to_string(),
			};
			("icons/star-fill.svg", Hsla::from(rgb(0x3B_82_F6)), title)
		}
		BadgeKind::Other(name) => {
			// Уровень зрителя Kick (фидбек 2026-12-22): картинку уровня
			// API не отдаёт — медаль + «Уровень N» (kind = level-52).
			if let Some(level) = name
				.strip_prefix("level-")
				.and_then(|l| l.parse::<u64>().ok())
			{
				return (
					"icons/medal.svg",
					Hsla::from(rgb(0x6F_87_FF)),
					t!("chat.level", level = level).to_string(),
				);
			}
			// Знакомые наборы Twitch/YouTube/Kick без картинки — свои
			// глифы и локальные названия (сырые ключи вида sub-gifter
			// выглядят как мусор в тултипе); незнакомые — медаль с
			// сырым именем.
			match name.as_str() {
				"sub-gifter" | "sub_gifter" => (
					"icons/gift.svg",
					Hsla::from(rgb(0xF4_7F_D0)),
					t!("chat.role.sub_gifter").to_string(),
				),
				"premium" => (
					"icons/gem.svg",
					Hsla::from(rgb(0x0E_9B_E8)),
					t!("chat.role.premium").to_string(),
				),
				"founder" => (
					"icons/medal.svg",
					Hsla::from(rgb(0xEA_B3_08)),
					t!("chat.role.founder").to_string(),
				),
				"hype-train" => (
					"icons/flame.svg",
					Hsla::from(rgb(0xFB_92_3C)),
					t!("chat.role.hype_train").to_string(),
				),
				// YouTube VERIFIED / Kick verified.
				"verified" => (
					"icons/badge-check.svg",
					Hsla::from(rgb(0x1D_9B_F0)),
					t!("chat.role.verified").to_string(),
				),
				// YouTube MEMBER|SPONSOR.
				"sponsor" | "member" => (
					"icons/heart.svg",
					Hsla::from(rgb(0x2D_D4_BF)),
					t!("chat.role.sponsor").to_string(),
				),
				_ => (
					"icons/award.svg",
					muted,
					t!("chat.role.other", name = name).to_string(),
				),
			}
		}
	}
}

fn role_icon_element(badge: &Badge, unique_id: &str, muted: Hsla) -> AnyElement {
	let (path, color, title) = role_icon_specs(badge, muted);

	svg()
		.path(path)
		.text_color(color)
		.size(px(16.))
		.id(format!("role-{unique_id}"))
		.tooltip(move |window, cx| {
			// Крупное превью как у смайлов (запрос 2026-12-21): 64px —
			// 4x рендер-размера строки + название роли.
			let title = title.clone();
			Tooltip::element(move |_, _| {
				div()
					.flex()
					.flex_col()
					.items_center()
					.gap_1()
					.child(svg().path(path).text_color(color).size(px(64.)))
					.child(title.clone())
					.into_any_element()
			})
			.build(window, cx)
		})
		.into_any_element()
}

/// Ширина пробела текущим стилем окна (перенос строк, запрос
/// 2026-12-21): точный межсловный зазор для словных чанков тела
/// сообщения. Пробел шейпится одним раном; неудача или ноль —
/// запасные 4px (≈0.25em при 16px).
pub(crate) fn space_width(window: &mut Window) -> Pixels {
	let style = window.text_style();
	let run = TextRun {
		len: " ".len(),
		font: style.font(),
		color: black(),
		background_color: None,
		underline: None,
		strikethrough: None,
	};
	window
		.text_system()
		.shape_text(
			" ".into(),
			style.font_size.to_pixels(window.rem_size()),
			&[run],
			None,
			None,
		)
		.ok()
		.and_then(|lines| lines.first().map(|line| line.width()))
		.filter(|width| *width > px(0.))
		.unwrap_or(px(4.))
}

/// Плашка суперчата (Task 20): сумма на сплошном фоне цвета уровня
/// YouTube (таблица `superchat_color`); текст 12px (было 11px — мелко,
/// запрос 2026-12-22), цвет по яркости фона — контраст на всех уровнях.
fn superchat_chip(chip: &SuperChatChip, message_id: usize) -> AnyElement {
	div()
		.id(format!("superchat-{message_id}"))
		.px_1()
		.rounded_sm()
		.bg(Hsla::from(rgb(chip.color)))
		.text_color(rgb(chip_text_color(chip.color)))
		.text_size(px(12.))
		.child(chip.amount.clone())
		.into_any_element()
}

/// Цвет текста на цветной плашке по яркости фона (запрос 2026-12-21):
/// на ярких фонах (янтарь хайлайта, жёлтый суперчата) — тёмный, на
/// тёмных — белый. Порог 0.20 по относительной яркости WCAG: белый
/// на жёлтом/синем суперчата давал контраст ~2:1 — нечитаемо.
fn chip_text_color(background: u32) -> u32 {
	let channel = |byte: u8| {
		let c = f64::from(byte) / 255.0;
		if c <= 0.03928 {
			c / 12.92
		} else {
			((c + 0.055) / 1.055).powf(2.4)
		}
	};
	let luminance = 0.2126 * channel((background >> 16) as u8)
		+ 0.7152 * channel((background >> 8) as u8)
		+ 0.0722 * channel(background as u8);
	if luminance >= 0.20 {
		0x1F_1F_1F
	} else {
		0xFF_FF_FF
	}
}

/// Hsla → hex RGB (u32) для палитро-независимых вычислений контраста
/// (`chip_text_color` принимает u32; запрос 2026-12-22). Чистая функция.
fn hsla_to_hex(color: Hsla) -> u32 {
	let rgba = color.to_rgb();
	let channel = |c: f32| -> u32 { (c * 255.0).round() as u32 & 0xFF };
	(channel(rgba.r) << 16) | (channel(rgba.g) << 8) | channel(rgba.b)
}

/// Относительная яркость WCAG цвета (линеаризованные каналы RGB).
fn relative_luminance(color: Hsla) -> f64 {
	let rgba = color.to_rgb();
	let channel = |c: f32| -> f64 {
		let c = f64::from(c);
		if c <= 0.03928 {
			c / 12.92
		} else {
			((c + 0.055) / 1.055).powf(2.4)
		}
	};
	0.2126 * channel(rgba.r) + 0.7152 * channel(rgba.g) + 0.0722 * channel(rgba.b)
}

/// Ник, читаемый на фоне темы (запрос 2026-12-21): цвет зритель
/// выбирает под тёмный Twitch — на светлой теме тёмно-синий ник
/// теряется. Контраст ниже 3:1 (WCAG large text) — подмешиваем
/// белый на тёмном фоне / чёрный на светлом (60%), сохраняя оттенок.
fn readable_nick_color(background: Hsla, nick: Hsla) -> Hsla {
	let bg_l = relative_luminance(background);
	let nick_l = relative_luminance(nick);
	let contrast = if bg_l > nick_l {
		(bg_l + 0.05) / (nick_l + 0.05)
	} else {
		(nick_l + 0.05) / (bg_l + 0.05)
	};
	if contrast >= 3.0 {
		return nick;
	}

	let rgba = nick.to_rgb();
	let target = if bg_l < 0.5 { 1.0 } else { 0.0 };
	let mix = |c: f32| -> f32 { (c * 0.4 + target * 0.6).clamp(0.0, 1.0) };
	Hsla::from(Rgba {
		r: mix(rgba.r),
		g: mix(rgba.g),
		b: mix(rgba.b),
		a: rgba.a,
	})
}

/// Картинка одного бейджа (Task 18): паттерн `emote_element`, но без
/// ховер-зума — Helix даёт три масштаба, рендер-масштаб строки 18px
/// берёт файл 2x. Файл кеша: `twitch/<uuid>-2x.png` (uuid из URL —
/// дедупликация одинаковых бейджей между каналами).
fn badge_image_element(
	badge: &Badge,
	image: &BadgeImage,
	unique_id: &str,
	skeleton: Hsla,
	muted: Hsla,
	cx: &mut App,
	images: &Arc<ImageCache>,
) -> AnyElement {
	let url = image.url.clone();
	let path = images.path_for(Provider::Twitch, &badge_cache_id(&url), 2, "png");

	// Дедупликация как у смайлов (фикс 2026-12-19): загрузку спавнит
	// только Started — Pending уже летит или в окне backoff.
	let request = images.request(&url, &path);
	if request != ImageRequest::Ready {
		if request == ImageRequest::Started {
			start_image_download(cx, images, &url, path);
		}
		return div()
			.size(px(18.))
			.rounded_sm()
			.bg(skeleton)
			.into_any_element();
	}

	// Фолбэк неудачной картинки — иконка роли (запрос 2026-12-21):
	// пустое место в ряду бейджей не оставляем; цвет — читаемый
	// foreground темы, не border (иконка «пустое поле» не видна).
	// Тултип: у сабов Twitch месяцы из badge-info (фикс 2026-12-22 —
	// каталог Helix месяцы не показывает), у остальных — титул каталога.
	let (fallback_path, fallback_color, fallback_title) = role_icon_specs(badge, muted);
	let tooltip_title = match badge.kind {
		BadgeKind::Subscriber if badge.months.is_some() => fallback_title,
		_ => image.title.clone(),
	};
	let tooltip_url = url.clone();
	let zoom_id = badge_cache_id(&url);
	img(path)
		.id(format!("badge-{unique_id}"))
		.size(px(18.))
		.with_loading(move || {
			div()
				.size(px(18.))
				.rounded_sm()
				.bg(skeleton)
				.into_any_element()
		})
		.with_fallback(move || {
			svg()
				.path(fallback_path)
				.text_color(fallback_color)
				.size(px(18.))
				.into_any_element()
		})
		.tooltip(move |window, cx| {
			// Крупное превью как у смайлов (запрос 2026-12-21): 72px —
			// 4x рендер-размера строки; CDN-URL уже лучший масштаб.
			let url = tooltip_url.clone();
			let zoom_id = zoom_id.clone();
			let title = tooltip_title.clone();
			Tooltip::element(move |_, _| {
				div()
					.flex()
					.flex_col()
					.items_center()
					.gap_1()
					.child(
						img(url.clone())
							.id(format!("badge-zoom-{zoom_id}"))
							.size(px(72.)),
					)
					.child(title.clone())
					.into_any_element()
			})
			.build(window, cx)
		})
		.into_any_element()
}

/// Стабильный id файла кеша из URL бейджа: uuid-подобный сегмент пути
/// (Twitch `…/badges/v1/<uuid>/2` — предпоследний; VK
/// `…/badge/<uuid>/icon/size/medium?change_time=N` — uuid глубже, query
/// отсекается — репорт 2026-12-24: без этого все VK-бейджи делили один
/// файл кеша `size-2x.png`). Неожиданный формат — FNV-хэш URL
/// (детерминированный между запусками).
fn badge_cache_id(url: &str) -> String {
	// Query (VK `?change_time=…`) не участвует ни в сегментах, ни в хэше.
	let path = url.split('?').next().unwrap_or(url);
	let looks_like_uuid = |segment: &str| {
		segment.len() == 36 && segment.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
	};
	if let Some(candidate) = path.rsplit('/').find(|segment| looks_like_uuid(segment)) {
		return candidate.to_owned();
	}
	// Прежнее поведение для форматов без uuid: предпоследний сегмент.
	let candidate = path.rsplit('/').nth(1).unwrap_or(path);
	let filename_safe = !candidate.is_empty()
		&& candidate
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || c == '-');
	if filename_safe {
		candidate.to_owned()
	} else {
		format!("badge-{:x}", fnv1a(url))
	}
}

/// FNV-1a 64: стабильный хэш для имён файлов кеша.
fn fnv1a(value: &str) -> u64 {
	let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
	for byte in value.as_bytes() {
		hash ^= u64::from(*byte);
		hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
	}
	hash
}

/// "#RRGGBB" → u32 для `rgb(...)`; невалидные значения → None (fallback).
fn parse_hex_color(hex: &str) -> Option<u32> {
	let raw = hex.strip_prefix('#')?;
	if raw.len() != 6 {
		return None;
	}
	u32::from_str_radix(raw, 16).ok()
}

#[cfg(test)]
mod tests {
	// Без glob `use super::*`: он тянет re-exports gpui_kit, и раскрытие
	// #[test] в этом модуле падает по recursion limit (наблюдение Task 18).
	use super::badge_cache_id;
	use gpui_kit::{Hsla, rgb};
	use rust_i18n::t;

	/// Колбэк клика по реплай-цитате: (parent_id, window, app) →
	/// скролл к родителю и подсветка (зеркало reply_flash).
	type QuoteClickFn = super::QuoteClickFn;

	#[test]
	fn subscriber_role_title_uses_months_over_version() {
		// Фикс 2026-12-22: месяцы подписки из badge-info (`Badge::months`)
		// приоритетнее версии картинки — у 2-месячного подписчика Twitch
		// шлёт `badges=subscriber/0`; фолбэк — версия (у Kick она и есть
		// месяцы). `role_icon_specs` приватна — тот же модуль.
		use super::role_icon_specs;
		use crate::chat::models::{Badge, BadgeKind};

		let mut badge = Badge {
			kind: BadgeKind::Subscriber,
			version: Some("0".to_owned()),
			months: Some(2),
			image: None,
		};
		let (_, _, title) = role_icon_specs(&badge, Hsla::from(rgb(0x00_00_00)));
		assert_eq!(
			title,
			t!("chat.role.subscriber_months", months = 2).to_string(),
			"месяцы из badge-info"
		);

		badge.months = None;
		let (_, _, title) = role_icon_specs(&badge, Hsla::from(rgb(0x00_00_00)));
		assert_eq!(
			title,
			t!("chat.role.subscriber").to_string(),
			"без месяцев (версии 0 нет в теге) — без счётчика"
		);

		badge.version = Some("12".to_owned());
		let (_, _, title) = role_icon_specs(&badge, Hsla::from(rgb(0x00_00_00)));
		assert_eq!(
			title,
			t!("chat.role.subscriber_months", months = 12).to_string(),
			"фолбэк: месяцы из версии бейджа"
		);
	}

	#[test]
	fn chip_text_color_picks_dark_on_bright_backgrounds() {
		use super::chip_text_color;
		// Запрос 2026-12-21: белый на янтаре/жёлтом суперчата был ~2:1.
		assert_eq!(
			chip_text_color(0xF5_9E_0B),
			0x1F_1F_1F,
			"янтарь — тёмный текст"
		);
		assert_eq!(
			chip_text_color(0xF9_A8_25),
			0x1F_1F_1F,
			"жёлтый суперчата — тёмный текст"
		);
		assert_eq!(
			chip_text_color(0x1E_88_E5),
			0x1F_1F_1F,
			"синий — тёмный текст"
		);
		assert_eq!(
			chip_text_color(0xC2_18_5B),
			0xFF_FF_FF,
			"магента — белый текст"
		);
		assert_eq!(
			chip_text_color(0x91_46_FF),
			0xFF_FF_FF,
			"Twitch-фиолетовый — белый текст"
		);
	}

	#[test]
	fn readable_nick_color_blends_only_low_contrast_nicks() {
		use super::readable_nick_color;
		use gpui_kit::gpui::{Hsla, rgb};
		let dark_theme_bg = Hsla::from(rgb(0x1E_1E_1E));

		// Тёмно-синий ник на тёмной теме — подмешан к белому.
		let dark_nick = Hsla::from(rgb(0x00_00_8B));
		let fixed = readable_nick_color(dark_theme_bg, dark_nick);
		assert_ne!(fixed, dark_nick, "низкий контраст подмешивается");

		// Обычный яркий ник (доджер-синий) на тёмной теме — не тронут.
		let good_nick = Hsla::from(rgb(0x1E_90_FF));
		assert_eq!(
			readable_nick_color(dark_theme_bg, good_nick),
			good_nick,
			"контраст ≥3:1 — цвет сохранён"
		);
	}

	#[test]
	fn badge_cache_id_handles_vk_url_with_query() {
		// Репорт 2026-12-24 («бейджи перед ником не рисуются»): VK-URL
		// `…/badge/<uuid>/icon/size/medium?change_time=N` — uuid глубже,
		// query отсекается; прежде id = "size" для всех VK-бейджей — все
		// делили один файл кеша.
		let badge = badge_cache_id(
			"https://images.live.vkvideo.ru/badge/641467e6-6a9a-477d-8e7b-b54d0575ea76/icon/size/medium?change_time=1733399768",
		);
		assert_eq!(badge, "641467e6-6a9a-477d-8e7b-b54d0575ea76");
		let role = badge_cache_id(
			"https://images.live.vkvideo.ru/role/959750ab-3c7e-489e-9cbb-617007593318/icon/size/medium?change_time=1777487674",
		);
		assert_eq!(role, "959750ab-3c7e-489e-9cbb-617007593318");
		assert_ne!(badge, role, "разные значки — разные файлы кеша");
	}

	#[test]
	fn badge_cache_id_extracts_uuid_from_cdn_url() {
		// Task 18: uuid — предпоследний сегмент URL CDN бейджей.
		let url = "https://static-cdn.jtvnw.net/badges/v1/25774ab3-86fc-4d0c-b452-4d04942ad8fd/2";
		let id = badge_cache_id(url);
		assert_eq!(id, "25774ab3-86fc-4d0c-b452-4d04942ad8fd");

		// Одинаковый uuid у 1x/2x/3x — один файл кеша (дедупликация).
		let scale3 =
			"https://static-cdn.jtvnw.net/badges/v1/25774ab3-86fc-4d0c-b452-4d04942ad8fd/3";
		assert_eq!(badge_cache_id(scale3), id);
	}

	#[test]
	fn badge_cache_id_falls_back_to_stable_hash() {
		// Неожиданный формат URL — детерминированный хэш, а не мусор в имени.
		let weird = "https://cdn.example/odd path/badge?.png";
		let id = badge_cache_id(weird);
		assert!(id.starts_with("badge-"), "id: {id}");
		assert_eq!(id, badge_cache_id(weird), "хэш стабилен");
		assert!(!id.contains('/'));
	}

	#[test]
	fn link_hover_bg_keeps_hue_and_sets_alpha() {
		// Запрос 2026-12-22: hover-фон ссылки — tint цвета ссылки темы
		// с альфой ~0x20/255 вместо захардкоженного rgba(0x3B82F620):
		// подмешивается тот же цвет, меняется только прозрачность.
		use super::link_hover_bg;

		let link = Hsla::from(rgb(0x7A_A2_F7));
		let hover = link_hover_bg(link);
		assert!((hover.a - 0.125).abs() < 1e-6, "альфа: {}", hover.a);
		assert_eq!(hover.h, link.h, "тон сохранён");
		assert_eq!(hover.s, link.s, "насыщенность сохранена");
		assert_eq!(hover.l, link.l, "светлота сохранена");
	}

	#[test]
	fn panel_colors_snapshot_maps_theme_tokens() {
		// Запрос 2026-12-22: снимок панели — прямое отображение токенов
		// темы (link/link_hover/red), без перекраски и инверсии.
		use super::PanelColors;
		use gpui_kit::component::theme::ThemeColor;

		let mut theme = ThemeColor::default();
		// non_exhaustive-структуру нельзя собрать литералом извне крейта —
		// заменяем поля присваиванием после default().
		theme.link = Hsla::from(rgb(0x7A_A2_F7));
		theme.link_hover = Hsla::from(rgb(0x8B_A8_FF));
		theme.red = Hsla::from(rgb(0xE0_6C_5A));
		let panel = PanelColors::from_theme(&theme);
		assert_eq!(panel.link_foreground, theme.link, "цвет ссылок темы");
		assert_eq!(
			panel.link_hover_foreground, theme.link_hover,
			"hover ссылок темы"
		);
		assert_eq!(panel.red, theme.red, "красный ошибок темы");
		assert_eq!(panel.foreground, theme.foreground, "основной текст темы");
	}

	#[test]
	fn hsla_to_hex_roundtrips_rgb_values() {
		// Запрос 2026-12-22: конвертация для chip_text_color — без искажений
		// каналов (допуск ±1 на округление HSL-преобразований gpui).
		use super::hsla_to_hex;

		let expected =
			|color: u32| -> (u32, u32, u32) { (color >> 16, (color >> 8) & 0xFF, color & 0xFF) };
		for source in [0x8B_5C_F6_u32, 0x00_00_00, 0xFF_FF_FF, 0x3B_82_F6] {
			let got = hsla_to_hex(Hsla::from(rgb(source)));
			let (want_r, want_g, want_b) = expected(source);
			let (got_r, got_g, got_b) = expected(got);
			assert!(
				want_r.abs_diff(got_r) <= 1
					&& want_g.abs_diff(got_g) <= 1
					&& want_b.abs_diff(got_b) <= 1,
				"{source:#x} → {got:#x}: каналы разошлись больше чем на 1"
			);
		}
	}

	#[test]
	fn cheer_bits_extracts_amount_from_tokens() {
		// Запрос 2026-12-22: чир-токен «Cheer100» — имя с заглавной,
		// хвост 1–7 цифр, сумма > 0; иначе — обычное слово.
		use super::cheer_bits;

		assert_eq!(cheer_bits("Cheer100"), Some(100));
		assert_eq!(cheer_bits("Kappa9000"), Some(9000));
		assert_eq!(
			cheer_bits("Cheer1000000"),
			Some(1_000_000),
			"7 цифр — максимум Твича"
		);
		assert_eq!(cheer_bits("cheer100"), None, "имя с маленькой буквы");
		assert_eq!(cheer_bits("Cheer"), None, "нет цифр");
		assert_eq!(cheer_bits("100"), None, "нет имени");
		assert_eq!(cheer_bits("Cheer0"), None, "нулевая сумма");
		assert_eq!(cheer_bits("Cheer10000000"), None, "8 цифр — больше лимита");
	}

	#[test]
	fn split_long_word_chunks_by_char_count() {
		// Запрос 2026-12-22: длинные слова (URL/коды) рубятся на сегменты
		// по LONG_WORD_CHUNK символов; короткие — не трогаются. Кириллица
		// считается по символам, не по байтам.
		use super::{LONG_WORD_CHUNK, split_long_word};

		assert_eq!(split_long_word("котик"), None, "короткое слово");
		assert_eq!(
			split_long_word("a".repeat(16).as_str()),
			None,
			"ровно порог"
		);
		let long = "a".repeat(17);
		let segments = split_long_word(&long).expect("длинное слово рубится");
		assert_eq!(segments.len(), 2, "17 символов → 2 сегмента");
		assert_eq!(segments[0].chars().count(), LONG_WORD_CHUNK);

		let cyrillic = "по".repeat(12); // 24 символа кириллицей
		let segments = split_long_word(&cyrillic).expect("кириллица рубится");
		assert_eq!(
			segments.iter().map(|s| s.chars().count()).sum::<usize>(),
			24,
			"сумма сегментов = исходной длине"
		);
	}

	#[test]
	fn mention_chip_text_stays_readable_on_accent() {
		// Запрос 2026-12-22: плашка @упоминания — контраст как у хайлайтов:
		// на ярком акценте тёмный текст, на тёмном — белый.
		use super::{chip_text_color, hsla_to_hex};

		let bright = hsla_to_hex(Hsla::from(rgb(0xFF_D6_00)));
		assert_eq!(
			chip_text_color(bright),
			0x1F_1F_1F,
			"на ярком акценте — тёмный текст"
		);
		let dark = hsla_to_hex(Hsla::from(rgb(0x3B_2E_83)));
		assert_eq!(
			chip_text_color(dark),
			0xFF_FF_FF,
			"на тёмном акценте — белый текст"
		);
	}
}
