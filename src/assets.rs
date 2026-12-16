//! AssetSource приложения: наши файлы (`assets/`) + встроенные иконки
//! gpui-kit (Lucide-каталог). Кастомные иконки кладутся в `assets/icons/…`
//! и обращаются по тому же пути — например иконки платформ
//! `icons/platform/twitch.svg` (Task 15.9).

use gpui_kit::gpui::{AssetSource, SharedString};
use std::borrow::Cow;

/// Файлы из каталога `assets/` репозитория, вкомпилированные в бинарник.
#[derive(rust_embed::RustEmbed)]
#[folder = "assets/"]
struct Embedded;

/// Делегирующий источник: сначала наши ресурсы, затем каталог gpui-kit.
pub struct AppAssets;

impl AssetSource for AppAssets {
	fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
		if let Some(file) = Embedded::get(path) {
			return Ok(Some(file.data));
		}
		match gpui_kit::assets::Assets.load(path) {
			Ok(resolved) => Ok(resolved),
			// Отсутствующий ассет — штатная ситуация (None), не ошибка:
			// gpui молча пропустит такой элемент.
			Err(_) => Ok(None),
		}
	}

	fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
		let mut all = gpui_kit::assets::Assets.list(path)?;
		all.extend(Embedded::iter().filter_map(|name| name.starts_with(path).then(|| name.into())));
		Ok(all)
	}
}
