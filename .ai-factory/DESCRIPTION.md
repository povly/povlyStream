# Описание проекта — povly-stream

> Автоматически сгенерировано командой `/aif` на основе анализа репозитория. Редактируйте по мере развития проекта.

## Назначение

**povly-stream** — десктоп-приложение на Rust для работы со стримами Twitch (чат/оверлей/инструменты стримера). Точный охват функций будет уточняться по мере реализации.

## Стек

| Компонент | Технология | Версия |
|-----------|-----------|--------|
| Язык | Rust (edition 2024) | 0.1.0 |
| UI-фреймворк | gpui-kit (экосистема GPUI / Zed) | 1.0.0 |
| Интеграция | twitch-irc (клиент IRC-чата Twitch) | 6.2.0 |
| Кеш путей | dirs (`cache_dir` для кеша смайлов) | 6 |
| HTTP gpui-мост | http_client (алиас `gpui_http_client`) + http + bytes | 0.3 / 1 / 1 |
| Kick realtime | web.kick.com/api/v1/realtime/* → Centrifugo guest-JWT; токен-парсинг без uuid/base64 крейтов | — |
| WS-клиент | tokio-tungstenite — rustls (EventSub Twitch) + native-tls/OpenSSL (Kick realtime) | 0.28 |
| Сборка | Cargo | — |

## Структура

```
povly-stream/
├── src/
│   ├── main.rs           # точка входа: tracing-subscriber → app (Composition Root)
│   ├── app/              # запуск GPUI-платформы, окно
│   ├── chat/             # ядро чата: модели (models.rs), порт ChatTransport (transport.rs)
│   ├── emotes/           # смайлы BTTV/7TV/FFZ: модели, порт EmoteProvider, кеш (память+диск)
│   ├── infrastructure/   # logging.rs: tracing + мост log→tracing; http_client.rs: мост gpui→reqwest
│   └── ui/               # UI-модуль (каркас: сайдбар платформ)
├── target/               # артефакты сборки Cargo
├── docs/                 # документация
├── Cargo.toml            # манифест и зависимости
└── Cargo.lock
```

Каркас: ядро чата (модели, порт) готово к адаптерам платформ; UI — визуальный сайдбар. Репозиторий git: ветка `main`, remote `origin` (GitHub).

## Замеченные паттерны

- Сборка и запуск через стандартный Cargo (`cargo build`, `cargo run`).
- GUI-приложение на GPUI: ожидается событийная модель на основе `cx`/пoldownа, как принято в экосистеме GPUI.
- Сетевая часть — асинхронный IRC-клиент Twitch (twitch-irc построен на tokio).

## Заметки по архитектуре

- Монолитное десктоп-приложение: UI (gpui-kit) + сетевой слой (twitch-irc) в одном процессе.
- Разделение модулей будет формироваться по мере роста `src/` — целевые границы пока не выражены в коде.

## Архитектура

Подробные архитектурные правила и структура модулей — в `.ai-factory/ARCHITECTURE.md`.
Паттерн: Structured Modules (по техническим слоям).
