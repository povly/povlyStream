//! Открытие ссылок в системном браузере (клик по URL в чате).
//!
//! `Command` без shell — аргументы передаются напрямую (инъекции нет);
//! до вызова валидируется схема http/https (схемы `file:`/`javascript:` не открываем).

use std::process::Command;

#[cfg(target_os = "windows")]
use super::no_window;

/// Открыть URL в браузере по умолчанию (клик по ссылке в чате).
/// Неблокирующий spawn без ожидания завершения браузера.
pub fn open_in_browser(raw_url: &str) {
	let url = raw_url.trim();
	if !(url.starts_with("http://") || url.starts_with("https://")) {
		tracing::warn!("[opener] отказ: не-http(s) ссылка отклонена");
		return;
	}

	// Linux — xdg-open; Windows — explorer (без cmd: у `start` проблемы
	// с `&` в URL); macOS — open.
	#[cfg(target_os = "linux")]
	let result = Command::new("xdg-open").arg(url).spawn();
	#[cfg(target_os = "windows")]
	let result = {
		// explorer — GUI-подсистема, вспышек консоли не даёт; флаг «для
		// порядка» — защита от краевых конфигураций (переназначенные
		// обработчики, сторонние шеллы).
		let mut cmd = Command::new("explorer");
		cmd.arg(url);
		no_window(&mut cmd);
		cmd.spawn()
	};
	#[cfg(target_os = "macos")]
	let result = Command::new("open").arg(url).spawn();

	match result {
		Ok(_) => tracing::info!("[opener] ссылка передана системному браузеру"),
		Err(err) => tracing::error!("[opener] не удалось запустить браузер: {err}"),
	}
}
