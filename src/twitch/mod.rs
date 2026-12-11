//! Модуль Twitch: IRC-транспорт чата на крейте `twitch-irc`.
//!
//! По ARCHITECTURE.md это единственный модуль, знающий `twitch_irc`;
//! наружу — только реализация порта `ChatTransport`.

pub mod transport;
