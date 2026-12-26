//! Общие константы и сборка HTTP-клиентов.
//!
//! UA приложения, `Duration::from_secs(15)` и вызовы
//! `reqwest::Client::builder()` копировались в ~8 местах (app, helix,
//! провайдеры смайлов, youtube, vk, goodgame, kick). Билдер теперь один:
//! [`client_builder()`] задаёт UA приложения и таймаут — вызывающий
//! добавляет только специфичные настройки и решает, что делать при
//! ошибке TLS (конвенция инфаллибельных конструкторов, Task 12).
//!
//! UA браузера — единая константа для WAF-чувствительных адаптеров
//! (Kick, VK, GoodGame, YouTube innertube): идентичная строка ранее
//! повторялась в четырёх модулях.

use std::time::Duration;

/// UA приложения (REST-клиенты: смайлы, Helix, YouTube-поллинг, апдейтер,
/// gpui `img(url)`). Паблик — строка попадает в диагностику.
pub const APP_USER_AGENT: &str = concat!("povly-stream/", env!("CARGO_PKG_VERSION"));

/// Таймаут REST-запросов по умолчанию (конвенция репозитория: 15 с).
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// UA браузера для адаптеров, где платформа за WAF/CDN (Kick — Cloudflare,
/// GoodGame, YouTube innertube): запрос должен выглядеть как из Chrome.
/// Значение синхронизировано с эмпирикой 2026-12-18 (kick/api.rs).
pub const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Ф5.1: TLS-провайдер ring — идемпотентная установка перед любой
/// сборкой клиента (прод и тесты; rustls-no-provider требует
/// установленного провайдера). Deprecated «нет post-quantum» —
/// осознанно: целевые серверы работают на классическом обмене ключами.
fn install_tls_provider() {
	#[allow(deprecated)]
	let _ = rustls::crypto::ring::default_provider().install_default();
}

/// Билдер HTTP-клиента приложения: UA + таймаут уже выставлены.
/// Пример: `client_builder().build()` / `.user_agent(BROWSER_UA).build()`
/// (повторный `.user_agent` перекрывает дефолт).
pub fn client_builder() -> reqwest::ClientBuilder {
	install_tls_provider();
	reqwest::Client::builder()
		.user_agent(APP_USER_AGENT)
		.timeout(REQUEST_TIMEOUT)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn app_user_agent_has_version() {
		assert!(APP_USER_AGENT.starts_with("povly-stream/"));
		assert!(!APP_USER_AGENT.ends_with('/')); // версия подставлена
	}

	#[test]
	fn browser_ua_is_chrome_like() {
		assert!(BROWSER_UA.starts_with("Mozilla/5.0"));
		assert!(BROWSER_UA.contains("Chrome/"));
	}
}
