use crate::ui::helloworld::HelloWorld;

use gpui_kit::*;

pub mod ui;

fn main() {
	application()
		.with_assets(gpui_kit::assets::Assets)
		.run(|cx| {
			init(cx);

			open_window(WindowOptions::default(), cx, |_, cx| {
				cx.new(|_| HelloWorld)
			})
			.detach_and_log_err(cx);
		})
}
