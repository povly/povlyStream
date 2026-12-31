use crate::layout::model::LayoutModel;
use gpui_kit::component::Icon;
use gpui_kit::component::label::Label;
use gpui_kit::*;

pub struct LayoutView {
    model: Entity<LayoutModel>,
    _subscription: Subscription,
}

impl LayoutView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let model = cx.new(|_| LayoutModel::new());
        let _subscription = cx.observe(&model, |_, _, cx| cx.notify());

        Self {
            model,
            _subscription,
        }
    }
}

impl Render for LayoutView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.model.read(cx).platforms.len();

        div()
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .size_full()
            .child(Label::new(count.to_string()))
            .child(rust_i18n::t!("test"))
            .child(Icon::default().path("icon/platforms/twitch.svg"))
            .child(Icon::default().path("icon/platforms/youtube.svg"))
    }
}
