use crate::assets::AppAssets;
use crate::layout::view::LayoutView;
use gpui_kit::*;

mod assets;
mod layout;

rust_i18n::i18n!("locales", fallback = "en");

fn main() {
    application().with_assets(AppAssets).run(|cx| {
        use gpui_kit::component as gpui_component;
        rust_i18n::extend!(gpui_component);
        init(cx);

        open_window(WindowOptions::default(), cx, |_, cx| {
            cx.new(LayoutView::new)
        })
        .detach_and_log_err(cx);
    });
}
