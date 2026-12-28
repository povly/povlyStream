use gpui_kit::*;
use crate::layout::view::LayoutView;

mod layout;

fn main() {
  application()
		.with_assets(assets::Assets)
		.run(|cx| {
			init(cx);

			open_window(WindowOptions::default(), cx, |_, cx|{
				cx.new(LayoutView::new)
			})
			.detach_and_log_err(cx);
		});
}
