use gpui_kit::{component::init, component::TitleBar, *};

use crate::ui::main::BaseRender;

mod ui;

fn main() {
	env_logger::init();
  application()
		.with_assets(assets::Assets)
		.run(|cx| {
			init(cx);

			open_window(TitleBar::window_options(), cx, |_, cx| {
				cx.new(|_| BaseRender)
			}).detach_and_log_err(cx);
		});
}
