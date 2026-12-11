//! Рендер панели сообщений: фильтрация по вкладке и строки чата.

use gpui_kit::*;

use crate::state::AppState;
use crate::ui::platforms::Platform;
use crate::ui::view_models::Tab;

/// Цвета панели, снятые с активной темы (`cx.theme().colors`) —
/// панель не ходит в тему сама, чтобы оставаться чистой функцией.
#[derive(Debug, Clone, Copy)]
pub struct PanelColors {
	pub background: Hsla,
	pub border: Hsla,
	pub foreground: Hsla,
}

/// Дерево элементов списка сообщений. `id("messages")` обязателен для
/// скролла (см. docs/gpui-kit.md §8); фильтрация — обычный `filter`
/// при построении дерева, отдельного состояния «по вкладкам» нет.
pub fn messages_list(state: &AppState, tab: Tab, colors: &PanelColors) -> Stateful<Div> {
	let mut list = div().flex().flex_col().gap_1().p_1().size_full();

	let mut shown = 0usize;
	for message in state.messages.iter().filter(|m| tab.matches(m.platform)) {
		shown += 1;
		list = list.child(message_row(message, colors));
	}

	if shown == 0 {
		list = list.child(
			div()
				.text_color(colors.foreground)
				.child("Сообщений пока нет — подключите платформу в сайдбаре"),
		);
	}

	div()
		.id("messages")
		.flex()
		.flex_col()
		.size_full()
		.overflow_y_scroll()
		.bg(colors.background)
		.border_1()
		.border_color(colors.border)
		.rounded_md()
		.child(list)
}

/// Одна строка чата: [время] [точка платформы] автор: текст.
fn message_row(message: &crate::state::ChatMessageView, colors: &PanelColors) -> Div {
	let dot = div()
		.size(px(8.))
		.rounded_full()
		.bg(rgb(message.platform.color()));

	let author_color = message
		.color
		.as_deref()
		.and_then(parse_hex_color)
		.map(|hex| Hsla::from(rgb(hex)))
		.unwrap_or(colors.foreground);

	let head = div()
		.flex()
		.flex_row()
		.items_center()
		.gap_1()
		.child(dot)
		.child(
			div()
				.text_color(if message.system { colors.border } else { author_color })
				.child(if message.system {
					"⚙ система".to_owned()
				} else {
					message.author.clone()
				}),
		)
		.child(div().text_color(colors.border).child(message.time.clone()));

	div()
		.flex()
		.flex_col()
		.gap_px()
		.child(head)
		.child(div().text_color(colors.foreground).child(message.text.clone()))
}

/// "#RRGGBB" → u32 для `rgb(...)`; невалидные значения → None (fallback).
fn parse_hex_color(hex: &str) -> Option<u32> {
	let raw = hex.strip_prefix('#')?;
	if raw.len() != 6 {
		return None;
	}
	u32::from_str_radix(raw, 16).ok()
}
