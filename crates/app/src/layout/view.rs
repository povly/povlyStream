use gpui_kit::*;
use crate::layout::model::LayoutModel;
use gpui_kit::component::label::Label;

pub struct LayoutView {
	model: Entity<LayoutModel>,
	_subscription: Subscription
}

impl LayoutView {
	pub fn new(cx: &mut Context<Self>) -> Self {
		let model = cx.new(|_| LayoutModel::new());
		let _subscription = cx.observe(&model, |_, _, cx| cx.notify());

		Self {
			model,
			_subscription
		}
	}
}

impl Render for LayoutView {
	fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let count = self.model.read(cx).platforms.len();

		div().flex().justify_center().items_center().size_full().child(Label::new(count.to_string()))
	}
}
