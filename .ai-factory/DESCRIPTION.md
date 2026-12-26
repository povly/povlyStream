# Описание проекта — povly-stream

> Автоматически сгенерировано командой `/aif` на основе анализа репозитория. Редактируйте по мере развития проекта.

## Назначение

**povly-stream** — десктоп-приложение на Rust для просмотра чатов стримов нескольких платформ (Twitch, Kick, YouTube, VK Видео Live, GoodGame) в одном окне: мультичат с вкладками по платформам, карточки зрителей, родные смайлы (BTTV/7TV/FFZ + платформенные), статусы подключений, темы оформления.

## Стек

| Компонент | Технология | Версия |
|-----------|-----------|--------|
| Язык | Rust (edition 2024); версия приложения — `Cargo.toml` | 0.3.0 |
| UI-фреймворк | gpui-kit (экосистема GPUI/Zed) | 1.1.0 |
| Движок UI | gpui + gpui_platform_linux/windows — вендорятся с патчами (`vendor/`, диффы в `vendor/patches/`) | 0.3.0 |
| Чат Twitch | twitch-irc (IRC) + Helix REST + EventSub WS | 6.2.0 |
| Kick | публичный API канала + Centrifugo-WS (гостевой JWT, native-tls) | — |
| GoodGame | чат WS v2 (`wss://chat-1.goodgame.ru/chat2/`, гость) + REST-резолв канала + `global.json` смайлы | — |
| YouTube | innertube live_chat без токена | — |
| VK Видео Live | Centrifugo v2, анонимное чтение | — |
| HTTP-клиент | reqwest (`rustls-no-provider`) + rustls ring (TLS-провайдер задан явно, tls12) + мост gpui→reqwest (`http_client`, alias `gpui_http_client`); общие клиенты — `HttpGlobal { app, browser }` | 0.13 / 0.23 / 0.3 |
| WebSocket | tokio-tungstenite: rustls (EventSub Twitch), native-tls/OpenSSL (Kick realtime), серверная сторона — оверлей | 0.30 |
| HTTP-сервер | axum (ws) — OBS-оверлей: /overlay, /editor, /ws, бейджи-прокси | 0.8 |
| Сериализация | serde / serde_json | 1.0 |
| Локализация | rust-i18n (`locales/en.yml`, `locales/ru.yml`; переключение EN⇄RU) | 4 |
| Кеш путей | dirs (`cache_dir` для кеша смайлов) | 7.0 |
| Ресурсы | rust-embed (`assets/` в бинарнике); темы — файлами (поставка + каталог пользователя) | 8.14 |
| Логирование | tracing + tracing-subscriber + мост log→tracing (tracing-log) | 0.1 / 0.3 / 0.2 |
| Асинхронность | tokio (rt-multi-thread, macros, sync, time, process); воркеры — `POVLY_TOKIO_WORKERS` или clamp(ядра, 2..=4) | 1.54 |
| Аллокатор | mimalloc — опциональная фича `mimalloc` (сборка по умолчанию — std) | 3.7.3 |
| Ошибки | thiserror (домен) + anyhow (инфраструктура) | 2.0 / 1.0 |
| Windows-ресурсы | embed-resource (`build.rs` → `packaging/windows/povly-stream.rc`: иконка + VERSIONINFO) | 3.0 |
| Сборка | Cargo; релизы — GitHub Actions (`release.yml`: 3 ОС × x86-64 v1–v4; каналы — `package-managers.yml`; PGO — `pgo.yml`) | — |

## Структура

```
povly-stream/
├── src/
│   ├── main.rs           # точка входа: логирование → app (Composition Root)
│   ├── app/              # каркас приложения: tokio-рантайм, хаб, окно (глобалы GPUI)
│   ├── chat/             # ядро чата (фича): модели, порт ChatTransport, хаб
│   ├── emotes/           # смайлы BTTV/7TV/FFZ/GoodGame: модели, порт EmoteProvider, кеш (память+диск)
│   ├── overlay/          # OBS-оверлей: HTTP+WS-сервер (axum), редактор, пресеты тем
│   ├── infrastructure/   # кросс-модульная инфраструктура: логирование, HTTP-мост gpui→reqwest, общие пути (paths), сборка HTTP-клиентов (http), JSON-конфиги (config), WS-хелперы (ws), открытие ссылок, обновления, авто-тюнинг glibc malloc (malloc_tune)
│   ├── kick/             # адаптер Kick: публичный API канала + Centrifugo-транспорт чата (гостевой JWT)
│   ├── state/            # AppState: сообщения + статусы подключений (GPUI Entity)
│   ├── twitch/           # адаптер Twitch: IRC (twitch-irc), Helix REST, EventSub WS
│   ├── vk/               # адаптер VK Видео Live: Centrifugo v2, анонимно
│   ├── goodgame/         # адаптер GoodGame: WS v2 (гость), api-резолв канала, фикстуры
│   ├── youtube/          # адаптер YouTube (innertube без токена): bootstrap, модели, транспорт
│   └── ui/               # UI (gpui-kit): корневой view, чат-панель, карточка зрителя, настройки
├── docs/                 # документация (integrations.md, src-reference.md, how-it-works.md, releases.md, ...)
├── themes/               # темы UI (поставка + каталог пользователя)
├── assets/               # ресурсы (rust-embed); assets/icon/ — иконка приложения (PNG-мастер + PNG/ICO)
├── vendor/               # вендорные gpui + gpui_platform_linux/windows с патчами + patches/ (диффы)
├── packaging/            # каналы: aur/ apt/ rpm/ nix/ flathub/ website/ (HTML-лендинг), windows/ (rc, installer.iss),
│                         #   linux/ (install.sh, nfpm, metainfo), common/ (release_meta.sh, publish_pages.sh), new-release.sh
├── nix/                  # Nix flake (version + hash обновляет CI после релиза)
├── locales/              # переводы UI (rust-i18n): en.yml, ru.yml
├── .github/              # workflows: release.yml (3 ОС × x86-64 v1–v4), package-managers.yml (каналы), pgo.yml (PGO)
├── build.rs              # Windows-ресурсы: иконка + VERSIONINFO через embed-resource (no-op вне Windows)
├── Cargo.toml            # манифест: пакет, зависимости, [patch] вендора gpui
├── README.md / README.ru.md # лендинг EN/RU (держать синхронно)
└── opencode.json         # MCP-конфигурация (github, filesystem)
```

## Замеченные паттерны

- Composition Root в `main.rs`: конкретные адаптеры платформ создаются и связываются только там.
- Порты (traits) в доменных модулях: `ChatTransport` (`chat`), `EmoteProvider` (`emotes`); адаптеры `twitch`, `kick`, `youtube`, `vk` реализуют порты — UI сетевых API не знает.
- Состояние — GPUI `Entity` (`state::AppState`), мутации только через `entity.update`; сетевой поток пишет в состояние через UI-pump задачу.
- Настройки чата — `<config>/povly-stream/chat.json` (`ui/preferences.rs`, `ChatPrefsGlobal`): каждая категория предпочтений — отдельный файл конфиг-каталога (`theme.json`, `language.json`, `chat.json`, `connections.json` — сохранённые каналы платформ, `logging.json` — переключатель логирования, `ui/connections.rs`); толерантная загрузка (нет файла/битый JSON → дефолты).
- Логирование: `tracing` с тегами `[module.tag]` в сообщениях; gpui пишет через `log`, мост `tracing-log` сводит всё в один подписчик.
- Форматирование: табы (`rustfmt.toml`, `hard_tabs = true`).
- Сборка/запуск через Cargo (`cargo build`, `cargo run`); `RUST_LOG` управляет уровнем логов (по умолчанию `debug`).

## Заметки по архитектуре

- Монолитное десктоп-приложение: UI (gpui-kit) + сетевые адаптеры платформ в одном процессе (tokio-рантайм).
- Паттерн Structured Modules: фичевые модули с публичным API в `mod.rs`; подробности — в `.ai-factory/ARCHITECTURE.md`.

## Архитектура

Подробные архитектурные правила и структура модулей — в `.ai-factory/ARCHITECTURE.md`.
Паттерн: Structured Modules (фичевые модули).
