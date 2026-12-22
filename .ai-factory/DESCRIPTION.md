# Описание проекта — povly-stream

> Автоматически сгенерировано командой `/aif` на основе анализа репозитория. Редактируйте по мере развития проекта.

## Назначение

**povly-stream** — десктоп-приложение на Rust для просмотра чатов стримов нескольких платформ (Twitch, Kick, YouTube, VK Видео Live) в одном окне: мультичат с вкладками по платформам, карточки зрителей, родные смайлы (BTTV/7TV/FFZ + платформенные), статусы подключений, темы оформления.

## Стек

| Компонент | Технология | Версия |
|-----------|-----------|--------|
| Язык | Rust (edition 2024) | 0.1.0 |
| UI-фреймворк | gpui-kit (экосистема GPUI/Zed) | 1.0.0 |
| Движок UI | gpui + gpui_platform_linux — вендорятся с патчами (`vendor/`, диффы в `vendor/patches/`) | 0.3.0 |
| Чат Twitch | twitch-irc (IRC) + Helix REST + EventSub WS | 6.2.0 |
| Kick | публичный API канала + Centrifugo-WS (гостевой JWT, native-tls) | — |
| YouTube | innertube live_chat без токена | — |
| VK Видео Live | Centrifugo v2, анонимное чтение | — |
| HTTP-клиент | reqwest (rustls) + мост gpui→reqwest (`http_client`, alias `gpui_http_client`) | 0.13 / 0.3 |
| WebSocket | tokio-tungstenite: rustls (EventSub Twitch), native-tls/OpenSSL (Kick realtime) | 0.28 |
| Сериализация | serde / serde_json | 1.0 |
| Кеш путей | dirs (`cache_dir` для кеша смайлов) | 7.0 |
| Ресурсы | rust-embed (`assets/` в бинарнике); темы — файлами (поставка + каталог пользователя) | 8.14 |
| Логирование | tracing + tracing-subscriber + мост log→tracing (tracing-log) | 0.1 / 0.3 / 0.2 |
| Асинхронность | tokio (rt-multi-thread, macros, sync, time, process) | 1.54 |
| Ошибки | thiserror (домен) + anyhow (инфраструктура) | 2.0 / 1.0 |
| Сборка | Cargo; релизы — GitHub Actions (3 ОС × x86-64 v1–v4), PGO — pgo.yml | — |

## Структура

```
povly-stream/
├── src/
│   ├── main.rs           # точка входа: логирование → app (Composition Root)
│   ├── app/              # каркас приложения: tokio-рантайм, хаб, окно (глобалы GPUI)
│   ├── chat/             # ядро чата (фича): модели, порт ChatTransport, хаб
│   ├── emotes/           # смайлы BTTV/7TV/FFZ: модели, порт EmoteProvider, кеш (память+диск)
│   ├── infrastructure/   # кросс-модульная инфраструктура: логирование, HTTP-мост gpui→reqwest, открытие ссылок, обновления
│   ├── kick/             # адаптер Kick: публичный API канала + Centrifugo-транспорт чата (гостевой JWT)
│   ├── state/            # AppState: сообщения + статусы подключений (GPUI Entity)
│   ├── twitch/           # адаптер Twitch: IRC (twitch-irc), Helix REST, EventSub WS
│   ├── vk/               # адаптер VK Видео Live: Centrifugo v2, анонимно
│   ├── youtube/          # адаптер YouTube (innertube без токена): bootstrap, модели, транспорт
│   └── ui/               # UI (gpui-kit): корневой view, чат-панель, карточка зрителя, настройки
├── docs/                 # документация (integrations.md, src-reference.md, how-it-works.md, ...)
├── themes/               # темы UI (поставка + каталог пользователя)
├── assets/               # ресурсы (rust-embed)
├── vendor/               # вендорные gpui + gpui_platform_linux с патчами + patches/ (диффы)
├── .github/              # релизы: 3 ОС × уровни x86-64 v1–v4 + PGO (pgo.yml)
├── Cargo.toml            # манифест: пакет, зависимости, [patch] вендора gpui
└── opencode.json         # MCP-конфигурация (github, filesystem)
```

## Замеченные паттерны

- Composition Root в `main.rs`: конкретные адаптеры платформ создаются и связываются только там.
- Порты (traits) в доменных модулях: `ChatTransport` (`chat`), `EmoteProvider` (`emotes`); адаптеры `twitch`, `kick`, `youtube`, `vk` реализуют порты — UI сетевых API не знает.
- Состояние — GPUI `Entity` (`state::AppState`), мутации только через `entity.update`; сетевой поток пишет в состояние через UI-pump задачу.
- Настройки чата — `<config>/povly-stream/chat.json` (`ui/preferences.rs`, `ChatPrefsGlobal`): каждая категория предпочтений — отдельный файл конфиг-каталога (`theme.json`, `language.json`, `chat.json`); толерантная загрузка (нет файла/битый JSON → дефолты).
- Логирование: `tracing` с тегами `[module.tag]` в сообщениях; gpui пишет через `log`, мост `tracing-log` сводит всё в один подписчик.
- Форматирование: табы (`rustfmt.toml`, `hard_tabs = true`).
- Сборка/запуск через Cargo (`cargo build`, `cargo run`); `RUST_LOG` управляет уровнем логов (по умолчанию `debug`).

## Заметки по архитектуре

- Монолитное десктоп-приложение: UI (gpui-kit) + сетевые адаптеры платформ в одном процессе (tokio-рантайм).
- Паттерн Structured Modules: фичевые модули с публичным API в `mod.rs`; подробности — в `.ai-factory/ARCHITECTURE.md`.

## Архитектура

Подробные архитектурные правила и структура модулей — в `.ai-factory/ARCHITECTURE.md`.
Паттерн: Structured Modules (фичевые модули).
