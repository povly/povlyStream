//! AssetSource приложения: наши файлы (`assets/`) + полный каталог
//! Lucide из gpui-kit (`AllAssets`, 1830 иконок). Кастомные иконки
//! кладутся в `assets/icons/…` и обращаются по тому же пути — например
//! иконки платформ `icons/platform/twitch.svg` (Task 15.9).
//!
//! Внимание (фикс 2026-12-22): дефолтный `Assets` gpui-kit вшивает
//! только поднабор иконок самих компонентов (star-fill/heart/search…)
//! — ролевые иконки чата (crown/shield-check/badge-check/…) в него
//! НЕ входят и рендерились пустотой. Полный каталог — `AllAssets`.

use gpui_kit::gpui::{AssetSource, SharedString};
use std::borrow::Cow;

/// Файлы из каталога `assets/` репозитория, вкомпилированные в бинарник.
#[derive(rust_embed::RustEmbed)]
#[folder = "assets/"]
struct Embedded;

/// Прямое чтение вкомпилированного файла из `assets/` — для HTTP-сервера
/// оверлея (Plan Task 4, запрос 2026-12-24): страницу и пресеты отдаёт
/// axum из этих байтов, mime определяет сервер по расширению. Только
/// наши файлы; каталог gpui-kit наружу не отдаётся. `None` — пути нет
/// (404 сервера).
pub fn read(path: &str) -> Option<Cow<'static, [u8]>> {
	Embedded::get(path).map(|file| file.data)
}

/// Делегирующий источник: сначала наши ресурсы, затем каталог gpui-kit.
pub struct AppAssets;

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn overlay_page_assets_embedded() {
		// Plan Task 4: страница оверлея и пресеты тем вшиты в бинарь и
		// доступны серверу через read() (Prevention пача №3: новый путь
		// ассетов — в тест резолва).
		for path in [
			"overlay/index.html",
			"overlay/editor.html",
			"overlay/overlay.css",
			"overlay/overlay.js",
			"overlay/editor.css",
			"overlay/editor.js",
			"overlay/presets/dark-classic.json",
			"overlay/presets/light.json",
			"overlay/presets/neon.json",
			"overlay/presets/compact.json",
		] {
			let bytes = read(path).unwrap_or_else(|| panic!("{path} не вшит в бинарь"));
			assert!(!bytes.is_empty(), "{path} пуст");
		}
	}

	#[test]
	fn role_icons_resolve_through_kit_catalog() {
		// Фикс 2026-12-22: иконки ролей рисуются путями `icons/<lucide>.svg`
		// и должны резолвиться через каталог gpui-kit (пустой рендер —
		// бейдж YouTube «пустота перед ником»).
		for path in [
			"icons/crown.svg",
			"icons/shield-check.svg",
			"icons/gem.svg",
			"icons/star-fill.svg",
			"icons/gift.svg",
			"icons/medal.svg",
			"icons/flame.svg",
			"icons/badge-check.svg",
			"icons/heart.svg",
			"icons/award.svg",
			// Замена эмодзи-глифов на Lucide (запрос 2026-12-22):
			// вкладка-зрители, Kick-шапка (фолловеры/live), empty state.
			"icons/users.svg",
			"icons/radio.svg",
			"icons/messages-square.svg",
			// Кнопка окна подключения (план platform-connect-modal, Task 4;
			// Prevention пача №3: новый svg-путь — в тест резолва ассетов).
			"icons/plug-zap.svg",
			// Метка бота в истории карточки зрителя (Task 13).
			"icons/bot.svg",
			// Строка цитаты ответа VK (реплай, запрос 2026-12-24).
			"icons/corner-up-left.svg",
		] {
			let resolved = AppAssets.load(path).expect("load не должен ошибаться");
			assert!(
				resolved.is_some(),
				"{path} не найден ни в наших, ни в каталоге gpui-kit"
			);
			assert!(!resolved.unwrap().is_empty(), "{path} пуст");
		}
	}
}

impl AssetSource for AppAssets {
	fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
		if let Some(file) = Embedded::get(path) {
			return Ok(Some(file.data));
		}
		match gpui_kit::assets::AllAssets.load(path) {
			Ok(resolved) => Ok(resolved),
			// Отсутствующий ассет — штатная ситуация (None), не ошибка:
			// gpui молча пропустит такой элемент.
			Err(_) => Ok(None),
		}
	}

	fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
		let mut all = gpui_kit::assets::AllAssets.list(path)?;
		all.extend(Embedded::iter().filter_map(|name| name.starts_with(path).then(|| name.into())));
		Ok(all)
	}
}
