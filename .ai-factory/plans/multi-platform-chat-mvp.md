# Implementation Plan: Мультичат (Twitch → YouTube → Kick → VK Play) + кастомные смайлы + досье зрителя

Branch: master (без создания ветки — `git.create_branches: false`)
Created: 2026-12-08

## Original Request
хочу сделать мультичат с интегарцией Ютуба, Твича, Кика. ВкЛайв, возможно в будущем что-то новое будет еще! и при этом в чате будет поддерживаться кастомные смайлики типо bettertv, 7tv. Также я помню из Chatterino plus был какая-то интеграция с твичом, чтобы узнать человека, токсичный он, в бане? Помоему там eblo.id интеграция

## Settings
- Testing: yes
- Logging: verbose
- Docs: yes  # yes => обязательный docs-чекпоинт в /aif-implement
- Commit strategy: incremental
- Development methodology: implementation-first

## Requirements Reconciliation
Authority: единственный источник требований — запрос пользователя (сохранён дословно в `## Original Request`); внешние ограничения проверены веб-поиском в этой сессии (2026-12-08). Иерархия: запрос пользователя > ARCHITECTURE.md > rules/base.md.

| Решение / поддерживаемая комбинация | Источник | Проверка |
|--------------------------------------|----------|----------|
| API Chatterino+ (chat.eblo.id) для «общих банов» использовать НЕЛЬЗЯ — ToS §11 запрещает подключение сторонних клиентов. Досье строится на официальном Twitch Helix (`moderation/banned`, suspicious users) | Веб-поиск: chat.eblo.id/chatterino/legal, §11 «Правила пользования» | Юнит-тесты Helix-клиента на мок-ответах; ручная проверка карточки зрителя |
| Платформы фазами: MVP = Twitch (уже в Cargo.toml), затем YouTube, Kick, VK Play Live. Одна платформа = один модуль-адаптер порта `ChatTransport` | Запрос пользователя («возможно в будущем что-то новое будет еще») + подтверждённый в сессии выбор фазирования | `cargo test` на каждый платформенный модуль; ручное подключение к реальному чату платформы |
| Поддерживаемые комбинации платформа × тип сообщения: MVP — Twitch {обычное, системное, с кастомными смайлами BTTV/7TV}; YouTube/Kick/VK — только обычные текстовые сообщения в своей фазе (смайлы платформы — последующие итерации) | Запрос пользователя + ARCHITECTURE.md «Правила зависимостей» | Тест токенизатора на Twitch-сообщении с BTTV/7TV-кодами; тесты парсинга сообщений каждой платформы |
| Раскладка модулей: `chat/` — платформо-независимое ядро (модели + порт + хаб); `twitch/`, `youtube/`, `kick/`, `vkplay/` — адаптеры, реализующие порт; `emotes/` — поставщики смайлов | ARCHITECTURE.md (Structured Modules, порт/адаптер) — уточнение: модуль `chat/` становится ядром вместо «модуля Twitch» из примера; паттерн и направление зависимостей сохранены | `cargo build && cargo clippy`; проверка, что `twitch_irc` встречается только в `src/twitch/` |

## Tasks

### Фаза 1: Каркас приложения и ядро чата
- [x] Task 1: Обновить зависимости в Cargo.toml: `tokio` (rt-multi-thread, macros, sync), `reqwest` (json, rustls-tls), `serde` + `serde_json`, `async-trait`, `thiserror`, `anyhow`, `tracing` + `tracing-subscriber` (env-filter), `futures`. Проверить `cargo build`.
  LOGGING REQUIREMENTS: зависимостей логирования нет; убедиться, что `tracing-subscriber` добавлен для последующих задач.
  Files: Cargo.toml, Cargo.lock
- [ ] Task 2: Каркас GPUI-приложения и логирование: инициализация `tracing_subscriber` с `RUST_LOG`/env-filter (verbose DEBUG по умолчанию), создание окна, минимальный App-state. Точка входа собирает зависимости (Composition Root по ARCHITECTURE.md).
  LOGGING REQUIREMENTS: `[app.init]` INFO запуск/версия; DEBUG факт инициализации subscriber; ERROR при неудаче инициализации UI.
  Files: src/main.rs, src/app/mod.rs, src/infrastructure/logging.rs, src/infrastructure/mod.rs
- [ ] Task 3: Доменные модели ядра чата: `Platform` (Twitch/YouTube/Kick/VkPlay), `Author` (id, login, display, badges, color), `ChatMessage` (rich-модель с инвариантами и `MessageError`: пустой текст, слишком длинный, неизвестная платформа), `ChatEvent` (Message/System/Connected/Disconnected). Валидация внутри модели, не в сервисах.
  LOGGING REQUIREMENTS: DEBUG создание модели с платформой и длиной текста; WARN при отбраковке сообщения с причиной `MessageError`.
  Files: src/chat/mod.rs, src/chat/models.rs
- [ ] Task 4: Порт `ChatTransport` (async-trait): `connect`, `disconnect`, `send`, `next_event`; мок-транспорт `MockTransport` (загружаемый скрипт событий) для тестов и UI без сети.
  LOGGING REQUIREMENTS: DEBUG вызовы методов порта с platform/channel; ERROR — ошибки транспорта.
  Files: src/chat/transport.rs
- [ ] Task 5: Юнит-тесты домена: инварианты `ChatMessage` (валидный, пустой, длинный, границы Unicode), поведение `MockTransport` (последовательность событий, disconnect).
  LOGGING REQUIREMENTS: INFO запуск тестов; вывод логов по уровням внутри тестируемого кода.
  Files: src/chat/models.rs (#[cfg(test)]), src/chat/transport.rs (#[cfg(test)])

### Фаза 2: Twitch-транспорт и UI чата
- [ ] Task 6: Модуль `twitch/`: `TwitchIrcTransport` реализует `ChatTransport` на крейте `twitch-irc` (анонимный вход + логин через OAuth-токен из настроек; токен никогда не логировать). Маппинг IRC-сообщений → `ChatEvent`/`ChatMessage`.
  LOGGING REQUIREMENTS: `[twitch.connect]` INFO канал + режим входа (без токена); DEBUG каждое входящее IRC-сообщение; WARN неизвестные типы сообщений; ERROR ошибки соединения. Никогда не логировать токен.
  Files: src/twitch/mod.rs, src/twitch/transport.rs
- [ ] Task 7: Хаб `chat/hub.rs`: агрегатор — N транспортов (по одному на подключённый канал платформы), нормализация событий в единый поток `ChatEvent`, переподключение с backoff, флаги подключённости.
  LOGGING REQUIREMENTS: INFO подключение/отключение канала; WARN переподключение с попыткой N и задержкой; DEBUG маршрутизация событий.
  Files: src/chat/hub.rs
- [ ] Task 8: Тесты twitch-транспорта и хаба: парсинг типовых IRC-строк (PRIVMSG с бейджами/цветом, system-события), сценарий хаба «два канала → один поток», переподключение (без реальной сети, через мок).
  LOGGING REQUIREMENTS: как в задачах 6-7.
  Files: src/twitch/transport.rs (#[cfg(test)]), src/chat/hub.rs (#[cfg(test)])
- [ ] Task 9: UI чата: панель сообщений (виртуализованный список), ввод и отправка, вкладки каналов, индикаторы платформ/подключения. Данные через `state/` (GPUI entities), события из хаба по каналу в UI-поток (никакого блокирующего `.await` в рендере).
  LOGGING REQUIREMENTS: DEBUG открытие/закрытие вкладки, отправка сообщения; ERROR — сбои рендера.
  Files: src/ui/mod.rs, src/ui/views/chat_panel.rs, src/ui/view_models.rs, src/state/mod.rs

### Фаза 3: Кастомные смайлы (BTTV, 7TV)
- [ ] Task 10: Модуль `emotes/`: модели `Emote` (id, код, URL, провайдер, размеры), трейт `EmoteProvider` (получить набор смайлов канала + глобальные), `EmoteCache` (TTL, invalidation).
  LOGGING REQUIREMENTS: DEBUG попадание/промах кеша; INFO загрузка набора канала; ERROR ошибки провайдера.
  Files: src/emotes/mod.rs, src/emotes/models.rs, src/emotes/provider.rs, src/emotes/cache.rs
- [ ] Task 11: BTTV-провайдер: клиент `api.betterttv.net/3` (глобальные + канал по Twitch user id), маппинг в `Emote`.
  LOGGING REQUIREMENTS: `[emotes.bttv]` DEBUG запрос/ответ (число смайлов), WARN пустой набор, ERROR HTTP-ошибки.
  Files: src/emotes/bttv.rs
- [ ] Task 12: 7TV-провайдер: REST v3 (наборы канала/глобальные), маппинг в `Emote`.
  LOGGING REQUIREMENTS: как Task 11, префикс `[emotes.7tv]`.
  Files: src/emotes/seventv.rs
- [ ] Task 13: Токенизация сообщений: разбор текста на сегменты Text/Emote по кодам смайлов (с учётом порядка и повторов), интеграция с рендером панели чата; рендер эмодзи-картинок в GPUI.
  LOGGING REQUIREMENTS: DEBUG сегментация (количество сегментов, найденные смайлы); WARN неизвестные коды.
  Files: src/emotes/tokenize.rs, src/ui/views/chat_panel.rs
- [ ] Task 14: Тесты модуля смайлов: парсинг фикстурных JSON-ответов BTTV/7TV (записанные копии, без сети), токенизация (обычный текст, смайл в начале/середине/конце, повторы, кириллица, отсутствующий код).
  LOGGING REQUIREMENTS: как Tasks 10-13.
  Files: src/emotes/tests/fixtures/*.json, src/emotes/tokenize.rs (#[cfg(test)])

### Фаза 4: Досье зрителя (Twitch Helix)
- [ ] Task 15: Helix-клиент `twitch/helix.rs`: OAuth user token (из настроек; токен не логировать), `GET helix/users`, `GET helix/moderation/banned` по каналам где пользователь модератор; типизированные ошибки + rate-limit.
  LOGGING REQUIREMENTS: `[twitch.helix]` DEBUG запросы (endpoint + числа, БЕЗ токена/заголовков); WARN 429 rate-limit; ERROR HTTP-ошибки.
  Files: src/twitch/helix.rs
- [ ] Task 16: Карточка зрителя: клик по нику в чате → панель-досье (профиль, дата создания, статус бана/таймаута в ваших каналах, последние сообщения из текущей сессии).
  LOGGING REQUIREMENTS: INFO открытие карточки (логин); DEBUG источники данных; ERROR — сбои запросов.
  Files: src/ui/views/user_card.rs, src/ui/view_models.rs
- [ ] Task 17: Тесты досье: мок-ответы Helix (профиль, пустой/непустой список банов), обработка 401/429; карточка на мок-данных.
  LOGGING REQUIREMENTS: как Tasks 15-16.
  Files: src/twitch/helix.rs (#[cfg(test)]), src/twitch/tests/fixtures/*.json

### Фаза 5: YouTube
- [ ] Task 18: YouTube-модуль: OAuth2 (installed-app flow, refresh token хранится в файле прав 0600 в каталоге конфига; токены и логи запросов не логировать), клиент Data API v3 `liveChatMessages.list` (polling, интервал с учётом quota и `timeout` из ответа).
  LOGGING REQUIREMENTS: `[youtube.auth]` INFO статусы авторизации (без значений токенов); DEBUG интервал polling; ERROR API-ошибки с кодом.
  Files: src/youtube/mod.rs, src/youtube/auth.rs, src/youtube/api.rs
- [ ] Task 19: `YouTubeChatTransport` реализует `ChatTransport` (polling → ChatEvent), маппинг автора/сообщения/суперчатов в текст; тесты парсинга фикстурных ответов и интервального планировщика (без сети).
  LOGGING REQUIREMENTS: как Task 18.
  Files: src/youtube/transport.rs, src/youtube/transport.rs (#[cfg(test)])

### Фаза 6: Kick
- [ ] Task 20: Kick-модуль: получение channel id через публичный API kick.com, чат через WebSocket (Pusher-протокол, официальный app key), маппинг событий чата → ChatEvent. Модуль под feature-флагом: API неофициальный, зафиксировать версию контракта в докам модуля.
  LOGGING REQUIREMENTS: `[kick.connect]` INFO статус WS; DEBUG входящие события (тип); WARN смена контракта/неизвестные события; ERROR обрывы.
  Files: src/kick/mod.rs, src/kick/api.rs, src/kick/transport.rs
- [ ] Task 21: Тесты Kick: парсинг фикстурных WS-событий чата (обычное сообщение, подписка, удаление), реконнект-логика на мок-сокете.
  LOGGING REQUIREMENTS: как Task 20.
  Files: src/kick/transport.rs (#[cfg(test)]), src/kick/tests/fixtures/*.json

### Фаза 7: VK Play Live (экспериментально)
- [ ] Task 22: VK Play Live: исследование актуального публичного API чата (live.vkplay.ru / VK Видео Live, WebSocket) в момент реализации, затем транспорт с маппингом → ChatEvent. Пометить в коде и в README как экспериментальный (API неофициальный и может меняться).
  LOGGING REQUIREMENTS: `[vkplay.connect]` INFO статус; DEBUG события; ERROR обрывы + WARN смена контракта.
  Files: src/vkplay/mod.rs, src/vkplay/transport.rs, docs/research/vkplay-chat-api.md (заметки исследования)
- [ ] Task 23: Тесты VK Play: парсинг фикстурных событий; отключаемый по флагу, чтобы нестабильный контракт не ломал CI.
  LOGGING REQUIREMENTS: как Task 22.
  Files: src/vkplay/transport.rs (#[cfg(test)])

### Фаза 8: Документация (обязательный чекпоинт /aif-docs)
- [ ] Task 24: Документация: README.md (что это, скриншоты-плейсхолдеры, сборка/запуск, настройка токенов платформ — только переменные окружения/файлы конфига, без примеров реальных токенов), docs/platforms.md (статус и ограничения каждой платформы, Kick/VK — неофициальные API), docs/architecture.md (краткое изложение ARCHITECTURE.md для пользователей).
  LOGGING REQUIREMENTS: не применимо (документация).
  Files: README.md, docs/platforms.md, docs/architecture.md, docs/research/vkplay-chat-api.md

## Commit Plan
- **Commit 1** (после задач 1-5): "feat: app skeleton, chat domain models and transport port"
- **Commit 2** (после задач 6-9): "feat: twitch chat transport, hub and chat UI"
- **Commit 3** (после задач 10-14): "feat: custom emotes via BTTV and 7TV"
- **Commit 4** (после задач 15-17): "feat: viewer dossier via Twitch Helix"
- **Commit 5** (после задач 18-19): "feat: youtube live chat transport"
- **Commit 6** (после задачи 20-21): "feat: kick chat transport"
- **Commit 7** (после задачи 22-23): "feat: vk play live transport (experimental)"
- **Commit 8** (после задачи 24): "docs: project documentation and platform notes"
