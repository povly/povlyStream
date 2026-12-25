//! Модуль GoodGame: адаптер чата (план goodgame-chat-and-overlay-parity).
//!
//! Чтение чата гостем по открытому WS-протоколу v2 — авторизация не
//! нужна (гость readonly; отправка — будущая фаза авторизации, OAuth2
//! рекомендован платформой). Справочник живых проб и протокола:
//! `docs/research/goodgame-chat-api.md`; доки платформы — GitHub
//! `GoodGame/API` (`Chat/protocol2.md`, черновик — контракт могут
//! менять: неизвестные кадры деградируют в DEBUG/WARN, не роняя поток).
//!
//! Подключение: REST `getchannelstatus?id={key}` (XML `stream_id`;
//! канал не найден — пустой `<root/>`) → WS `wss://chat-1.goodgame.ru/chat2/`
//! → `join {channel_id}` → `success_join`. Сервер сам держит соединение
//! (`channel_counters` регулярно) — клиентский ping не нужен; тишина
//! дольше порога — watchdog обрывает связь, реконнект с backoff делает
//! хаб (`chat/hub.rs`).
//!
//! По ARCHITECTURE.md это единственный модуль, знающий контракты
//! GoodGame; наружу — только реализация порта `ChatTransport`.

pub mod api;
pub mod models;
pub mod transport;
