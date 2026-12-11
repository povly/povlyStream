use gpui_kit::component::{
	button::{Button, ButtonVariants},
	label::Label,
};

use gpui_kit::*;

use crate::ui::platforms::Platform;

pub struct BaseRender;


impl BaseRender {
	fn sidebar(&self) -> Div {
		let mut block = div()
			.flex()
			.flex_col()
			.p_2()
			.gap_2()
			.child(Label::new("Test"));

		for platform in Platform::ALL {
			block = block.child(Label::new(platform.label()));
		}

		block
	}
}

impl Render for BaseRender {
	fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
		div()
			.flex()
			.flex_row()
			.size_full()
			.child(self.sidebar())
	}
}
