//! Модуль YouTube: чат через innertube **без токена** (Фаза 5 плана
//! мультичата; эталон протокола — `docs/integrations.md` §3.1).
//!
//! По ARCHITECTURE.md это единственный модуль, знающий innertube:
//! наружу — реализация порта `ChatTransport` (`transport.rs`, Task 22)
//! и модели ответов (`models.rs`). Bootstrap (`bootstrap.rs`) — вход
//! в стрим: watch-страница → `ytInitialData`/`ytcfg` → начальный
//! continuation для polling.
//!
//! Ограниченно = неофициально: YouTube может менять контракт в любой
//! момент; все формы ответов разбираются с `#[serde(default)]` —
//! новые поля не ломают разбор (паттерн `emotes/seventv.rs`).

pub mod bootstrap;
pub mod models;
pub mod transport;
