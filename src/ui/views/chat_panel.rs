//! Рендер панели сообщений: виртуализированный `list` (только видимые
//! элементы в дереве — GIF-смайлы анимируются лишь у видимых сообщений,
//! Task 15.3). Текст сообщения токенизируется словарём смайлов
//! (`emotes::tokenize`) на сегменты: текст — как был, смайлы —
//! картинками `img()` (docs/gpui-kit.md §5).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;
use rust_i18n::t;

use crate::app::{EmoteGlobal, TokioGlobal};
use crate::chat::models::{Badge, BadgeImage, BadgeKind, MessageHighlight};
use crate::emotes::images::{ImageCache, ImageRequest, ext_from_url};
use crate::emotes::models::{Emote, Provider};
use crate::emotes::tokenize::MessageSegment;
use crate::state::AppState;
use crate::state::StateGlobal;
use crate::state::SuperChatChip;
use crate::ui::view_models::Tab;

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
) -> AnyElement {
	// Rc-снапшот истории: клонируем только указатель, не сами сообщения
	// (Task 15.4 — без клона всех текстов/сегментов на каждый кадр).
	let snapshot = Rc::clone(&state.snapshot);
	let indices: Rc<Vec<usize>> = Rc::new(
		snapshot
			.iter()
			.enumerate()
			.filter(|(_, m)| tab.matches(m.platform))
			.map(|(ix, _)| ix)
			.collect(),
	);

	if indices.is_empty() {
		return div()
			.id("messages-empty")
			.flex()
			.flex_col()
			.size_full()
			.bg(colors.background)
			.border_1()
			.border_color(colors.border)
			.rounded_md()
			.p_1()
			.text_color(colors.muted_foreground)
			.child(t!("chat.empty.no_messages").to_string())
			.into_any_element();
	}

	let colors = *colors;
	// Дефолтные стили строк MessageScroller: px_3 по бокам и pb_8 (32px!)
	// снизу между сообщениями — переопределяем на чатовые отступы
	// (refinement применяется после дефолтов, Task 15.4). +2px по бокам
	// и сверху — контенту не хватало воздуха (запрос 2026-12-21).
	// Зазор между сообщениями вдвое меньше (запрос 2026-12-21):
	// было 8px (6+2), стало 4px (3+1).
	let row_style = StyleRefinement::default()
		.pb(px(3.))
		.pt(px(1.))
		.pl(px(6.))
		.pr(px(6.));
	let list_style = StyleRefinement::default().pt(px(4.)).pb(px(4.));
	MessageScroller::new("messages", scroller.clone(), move |ix, window, cx| {
		let images = cx.global::<EmoteGlobal>().images.clone();
		// Ширина пробела — зазор между словными чанками (перенос строк,
		// запрос 2026-12-21); меряется на строку: window доступен только
		// здесь, шейпинг пробела кешируется системой текста.
		let space = space_width(window);
		message_row(&snapshot[indices[ix]], &colors, space, cx, &images).into_any_element()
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
) -> Div {
	let author_color = message
		.color
		.as_deref()
		.and_then(parse_hex_color)
		.map(|hex| readable_nick_color(colors.background, Hsla::from(rgb(hex))))
		.unwrap_or(colors.foreground);

	// Ник зрителя: клик открывает карточку (Task 19). Системные строки (⚙)
	// не кликабельны — автора у них нет; акцентные (Task 19: подарки,
	// награды, пины Kick) — цветом платформы вместо серого.
	let author_text = if message.system {
		if message.accent {
			"🎁".to_owned()
		} else {
			t!("chat.author.system").to_string()
		}
	} else {
		message.author.clone()
	};
	let author_color_line = if message.system {
		if message.accent {
			Hsla::from(rgb(message.platform.color()))
		} else {
			colors.muted_foreground
		}
	} else {
		author_color
	};
	let author_line: AnyElement = if message.system {
		div()
			.text_color(author_color_line)
			.child(author_text)
			.into_any_element()
	} else {
		let card_login = message.author_login.clone();
		let card_display = message.author.clone();
		let card_user_id = message.author_id.clone();
		let card_platform = message.platform;
		div()
			.text_color(author_color_line)
			.child(author_text)
			.id(format!("author-{}", message.id))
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

	let head = div()
		.flex()
		.flex_row()
		.items_center()
		.gap_1()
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
				.text_color(colors.muted_foreground)
				.child(message.time.clone()),
		);

	// Тело: общая отрисовка сегментов (чат + карточка зрителя).
	let body = message_body(message, colors.foreground, colors.border, space, cx, images);
	let content = div().flex().flex_col().gap_px().child(head).child(body);

	// Хайлайты (запрос 2026-12-21): подсветка строки цветом события +
	// плашки справа наверху («Первое сообщение», «Возвращается», чир).
	if message.highlights.is_empty() {
		return content;
	}
	let tint = highlight_color(&message.highlights);
	div()
		.flex()
		.flex_row()
		.items_start()
		.gap_1()
		.rounded_md()
		.px(px(6.))
		.py(px(3.))
		.bg(gpui::rgba((tint << 8) | 0x1C))
		.child(content.flex_1().min_w_0())
		.child(highlight_chips(&message.highlights, message.id))
}

/// Акцентный цвет хайлайта (запрос 2026-12-21): первый в списке
/// задаёт тон подсветки строки; плашки красятся каждый своим цветом.
fn highlight_color(highlights: &[MessageHighlight]) -> u32 {
	match highlights.first() {
		Some(MessageHighlight::ReturningChatter) => 0x8B_5C_F6,
		Some(MessageHighlight::Cheer { .. }) => 0x91_46_FF,
		_ => 0xF5_9E_0B,
	}
}

/// Плашки хайлайтов (запрос 2026-12-21): справа наверху строки,
/// стиль суперчат-плашки — сплошной цвет события, белый текст 11px.
fn highlight_chips(highlights: &[MessageHighlight], message_id: usize) -> AnyElement {
	let mut col = div().flex().flex_col().items_end().gap_px();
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
		};
		col = col.child(
			div()
				.id(format!("highlight-{message_id}-{ix}"))
				.px_1()
				.rounded_sm()
				.bg(Hsla::from(rgb(color)))
				.text_color(rgb(chip_text_color(color)))
				.text_size(px(11.))
				.child(label),
		);
	}
	col.into_any_element()
}

/// Тело сообщения: сегменты Text (с кликабельными ссылками «как в
/// браузере») + Emote (картинки/скелетоны). Общая для чата и истории
/// карточки зрителя (запрос 2026-12-19 — смайлы и ссылки в карточке).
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
	foreground: Hsla,
	skeleton: Hsla,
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
		.text_color(foreground);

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
								body = body.child(div().child(word.to_owned()));
							}
						}
						TextPart::Link(url) => {
							let open_url = if url.starts_with("www.") {
								format!("https://{url}")
							} else {
								url.clone()
							};
							// Стиль «как в браузере»: синяя, подчёркнутая,
							// при ховере — лёгкая подсветка.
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
									.text_color(rgb(0x3B82F6))
									.underline()
									.hover(|style| style.bg(gpui::rgba(0x3B82F620)))
									.child(url),
							);
						}
					}
				}
			}
			MessageSegment::Emote(emote) => {
				body = body.child(emote_element(
					emote, index, message.id, skeleton, cx, images,
				));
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
	skeleton: Hsla,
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
		return loading_skeleton(format!("emote-skel-{message_id}-{index}"), 28., skeleton);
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
			loading_skeleton(format!("emote-load-{message_id}-{index}"), 28., skeleton)
		})
		.with_fallback(move || {
			div()
				.text_color(rgb(0x808080))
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

/// Заглушка-скелетон на время загрузки картинки/эмодзи: мягкая пульсация
/// прозрачности вместо статичного бокса (запрос 2026-12-22). Фаза синхронна
/// у всех заглушек (`repeat_synced`), перерисовки ограничены 30 fps; при
/// включённом `reduce_motion` анимация отключается сама (gpui).
fn loading_skeleton(id: impl Into<ElementId>, size: f32, skeleton: Hsla) -> AnyElement {
	div()
		.size(px(size))
		.rounded_sm()
		.bg(skeleton)
		.with_animation(
			id,
			Animation::new(Duration::from_millis(1200))
				.repeat_synced()
				.with_max_fps(30.),
			move |el, delta| el.opacity(0.45 + 0.4 * (delta * std::f32::consts::PI).sin().abs()),
		)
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
/// YouTube (таблица `superchat_color`); белый текст — контраст на
/// всех уровнях таблицы.
fn superchat_chip(chip: &SuperChatChip, message_id: usize) -> AnyElement {
	div()
		.id(format!("superchat-{message_id}"))
		.px_1()
		.rounded_sm()
		.bg(Hsla::from(rgb(chip.color)))
		.text_color(rgb(chip_text_color(chip.color)))
		.text_size(px(11.))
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
		return loading_skeleton(format!("badge-skel-{unique_id}"), 18., skeleton);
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
	let load_id = format!("badge-load-{unique_id}");
	img(path)
		.id(format!("badge-{unique_id}"))
		.size(px(18.))
		.with_loading(move || loading_skeleton(load_id.clone(), 18., skeleton))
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

/// Стабильный id файла кеша из URL бейджа: uuid — предпоследний сегмент
/// (`https://static-cdn.jtvnw.net/badges/v1/<uuid>/2`); неожиданный
/// формат — FNV-хэш URL (детерминированный между запусками).
fn badge_cache_id(url: &str) -> String {
	let candidate = url.rsplit('/').nth(1).unwrap_or(url);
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
}
