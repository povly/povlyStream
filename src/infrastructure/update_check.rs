//! Проверка обновлений: раз за запуск приложение тихо спрашивает
//! последний релиз в публичном репозитории и при новой версии
//! показывает уведомление. Установка — из окна настроек (раздел
//! «Обновления», `infrastructure/updater.rs`) или штатным способом
//! платформы; здесь только информирование.

use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::NotificationType;
use gpui_kit::{AnyWindowHandle, App, AppContext as _};

use crate::infrastructure::updater;

/// Запустить фоновую проверку: через паузу после старта — запрос
/// последнего релиза, сравнение с текущей версией, уведомление.
/// Все сбои тихие (debug-лог): сеть не гарантирована.
pub fn spawn(
	cx: &mut App,
	http: reqwest::Client,
	tokio_handle: tokio::runtime::Handle,
	window_handle: AnyWindowHandle,
) {
	cx.spawn(async move |cx| {
		// Небольшая пауза: приложение сначала спокойно стартует,
		// запрос последнего релиза — не на критическом пути.
		let executor = cx.update(|app| app.background_executor().clone());
		executor.timer(Duration::from_secs(30)).await;

		let latest = tokio_handle
			.spawn(async move { updater::fetch_latest_tag(&http).await })
			.await;
		let latest = match latest {
			Ok(Ok(tag)) => tag,
			Ok(Err(err)) => {
				tracing::debug!("[update-check] последний релиз не получен: {err:#}");
				return;
			}
			Err(err) => {
				tracing::debug!("[update-check] задача проверки прервана: {err}");
				return;
			}
		};

		let current = env!("CARGO_PKG_VERSION");
		if !updater::is_newer(&latest, current) {
			tracing::debug!(
				latest = %latest,
				current = %current,
				"[update-check] новая версия не найдена"
			);
			return;
		}
		tracing::info!(
			latest = %latest,
			current = %current,
			"[update-check] доступна новая версия"
		);
		// Индикатор в шапке главного окна (см. ui/main.rs TitleBar).
		let _ = cx.update(|app| {
			app.set_global(updater::UpdateGlobal {
				latest: Some(latest.clone().into()),
			});
		});
		let _ = cx.update_window(window_handle, |_, window, cx| {
			window.push_notification(
				(
					NotificationType::Info,
					format!(
						"Доступна новая версия povly-stream {latest} — установить можно в настройках, раздел «Обновления»"
					),
				),
				cx,
			);
		});
	})
	.detach();
}
