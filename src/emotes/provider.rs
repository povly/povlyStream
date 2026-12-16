//! Порт `EmoteProvider` — точка инверсии зависимостей модуля смайлов.
//!
//! Порт объявляет домен: один провайдер = один источник наборов
//! (глобальный + канальный). Реализации (`bttv.rs`, `seventv.rs`,
//! `ffz.rs`) знают HTTP-контракты своих API; кеш и UI работают только
//! с этим трейтом и моделями. Конкретные провайдеры собираются в
//! Composition Root по мере добавления (ARCHITECTURE.md).

use async_trait::async_trait;

use crate::emotes::models::{EmoteError, EmoteSet, Provider};

/// Порт провайдера смайлов: глобальный набор + набор канала.
/// Все методы сетевые — вызывать из фоновых tokio-задач, не из render().
#[async_trait]
pub trait EmoteProvider: Send + Sync {
	/// Идентификатор провайдера (ключ кеша и логов).
	fn provider(&self) -> Provider;

	/// Глобальный набор смайлов провайдера
	/// (`EmoteSet` с областью `EmoteScope::Global`).
	async fn global_set(&self) -> Result<EmoteSet, EmoteError>;

	/// Канальный набор смайлов по Twitch user id канала
	/// (`EmoteSet` с областью `EmoteScope::Channel`).
	async fn channel_set(&self, twitch_user_id: &str) -> Result<EmoteSet, EmoteError>;
}
