//! Рендер панели сообщений: виртуализированный `list` (только видимые
//! элементы в дереве — GIF-смайлы анимируются лишь у видимых сообщений,
//! Task 15.3). Текст сообщения токенизируется словарём смайлов
//! (`emotes::tokenize`) на сегменты: текст — как был, смайлы —
//! картинками `img()` (docs/gpui-kit.md §5).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;
use rust_i18n::t;

use crate::app::{EmoteGlobal, TokioGlobal};
use crate::chat::models::{Badge, BadgeImage};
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
			.text_color(colors.foreground)
			.child(t!("chat.empty.no_messages").to_string())
			.into_any_element();
	}

	let colors = *colors;
	// Дефолтные стили строк MessageScroller: px_3 по бокам и pb_8 (32px!)
	// снизу между сообщениями — переопределяем на чатовые отступы
	// (refinement применяется после дефолтов, Task 15.4).
	let row_style = StyleRefinement::default().pb(px(6.)).pl(px(4.)).pr(px(4.));
	let list_style = StyleRefinement::default().pt(px(4.)).pb(px(4.));
	MessageScroller::new("messages", scroller.clone(), move |ix, _window, cx| {
		let images = cx.global::<EmoteGlobal>().images.clone();
		message_row(&snapshot[indices[ix]], &colors, cx, &images).into_any_element()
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

/// Одна строка чата: [иконка платформы] автор: текст/смайлы.
fn message_row(
	message: &crate::state::ChatMessageView,
	colors: &PanelColors,
	cx: &mut App,
	images: &Arc<ImageCache>,
) -> Div {
	let author_color = message
		.color
		.as_deref()
		.and_then(parse_hex_color)
		.map(|hex| Hsla::from(rgb(hex)))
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
			colors.border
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

	// Бейджи автора с картинками (Task 18) — слева от ника, стиль
	// Chatterino; без разрешённой картинки бейдж не рисуем.
	let badges_row = badges_row(
		&message.badges,
		&message.id.to_string(),
		colors.border,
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
		.child(div().text_color(colors.border).child(message.time.clone()));

	// Тело: общая отрисовка сегментов (чат + карточка зрителя).
	let body = message_body(message, colors.foreground, colors.border, cx, images);
	div().flex().flex_col().gap_px().child(head).child(body)
}

/// Тело сообщения: сегменты Text (с кликабельными ссылками «как в
/// браузере») + Emote (картинки/скелетоны). Общая для чата и истории
/// карточки зрителя (запрос 2026-12-19 — смайлы и ссылки в карточке).
pub(crate) fn message_body(
	message: &crate::state::ChatMessageView,
	foreground: Hsla,
	skeleton: Hsla,
	cx: &mut App,
	images: &Arc<ImageCache>,
) -> Div {
	let mut body = div()
		.flex()
		.flex_row()
		.flex_wrap()
		.items_center()
		.gap_px()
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
							body = body.child(div().child(chunk));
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
			.bg(skeleton)
			.into_any_element();
	}

	let fallback_code = emote.code().to_owned();
	let tooltip_code = emote.code().to_owned();
	let tooltip_provider = emote.provider().slug().to_owned();
	let tooltip_url = emote.best_url().unwrap_or(url).to_owned();

	img(path)
		.id(format!("emote-{message_id}-{index}"))
		.size(px(28.))
		.with_loading(move || {
			div()
				.size(px(28.))
				.rounded_sm()
				.bg(skeleton)
				.into_any_element()
		})
		.with_fallback(move || {
			div()
				.text_color(rgb(0x808080))
				.child(fallback_code.clone())
				.into_any_element()
		})
		.tooltip(move |window, cx| {
			emote_tooltip(&tooltip_url, &tooltip_code, &tooltip_provider, window, cx)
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

/// Тултип-превью смайла: крупная картинка + код + провайдер (Task 15.2).
fn emote_tooltip(
	url: &str,
	code: &str,
	provider: &str,
	window: &mut Window,
	cx: &mut App,
) -> AnyView {
	let url = url.to_owned();
	let code = code.to_owned();
	let caption = format!("{code} · {provider}");

	Tooltip::element(move |_, _| {
		div()
			.flex()
			.flex_col()
			.items_center()
			.gap_1()
			.child(
				img(url.clone())
					.id(format!("emote-zoom-{code}"))
					.size(px(128.)),
			)
			.child(caption.clone())
			.into_any_element()
	})
	.build(window, cx)
}

/// Ряд картинок бейджей автора (Task 18): только бейджи с разрешённой
/// картинкой; слева от ника (стиль Chatterino), иконки 18px, тултип —
/// титул платформы. `None` — рисовать нечего.
pub(crate) fn badges_row(
	badges: &[Badge],
	unique_prefix: &str,
	skeleton: Hsla,
	cx: &mut App,
	images: &Arc<ImageCache>,
) -> Option<AnyElement> {
	let with_images: Vec<&BadgeImage> = badges.iter().filter_map(|b| b.image.as_ref()).collect();
	if with_images.is_empty() {
		return None;
	}
	let mut row = div().flex().flex_row().items_center().gap_px();
	for (ix, image) in with_images.into_iter().enumerate() {
		row = row.child(badge_image_element(
			image,
			&format!("{unique_prefix}-{ix}"),
			skeleton,
			cx,
			images,
		));
	}
	Some(row.into_any_element())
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
		.text_color(rgb(0xFFFFFF))
		.text_size(px(11.))
		.child(chip.amount.clone())
		.into_any_element()
}

/// Картинка одного бейджа (Task 18): паттерн `emote_element`, но без
/// ховер-зума — Helix даёт три масштаба, рендер-масштаб строки 18px
/// берёт файл 2x. Файл кеша: `twitch/<uuid>-2x.png` (uuid из URL —
/// дедупликация одинаковых бейджей между каналами).
fn badge_image_element(
	image: &BadgeImage,
	unique_id: &str,
	skeleton: Hsla,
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

	let tooltip_title = image.title.clone();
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
		.with_fallback(move || div().size(px(18.)).into_any_element())
		.tooltip(move |window, cx| {
			let title = tooltip_title.clone();
			Tooltip::element(move |_, _| div().child(title.clone()).into_any_element())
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
