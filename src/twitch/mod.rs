//! Модуль Twitch: IRC-транспорт чата на крейте `twitch-irc` +
//! Helix REST-клиент (данные досье зрителя, Фаза 4 плана).
//!
//! По ARCHITECTURE.md это единственный модуль, знающий `twitch_irc`
//! и контракты API Twitch; наружу — реализация порта `ChatTransport`
//! и Helix-клиент с типизированными ошибками.

pub mod badges_catalog;
pub mod eventsub;
pub mod helix;
pub mod transport;
