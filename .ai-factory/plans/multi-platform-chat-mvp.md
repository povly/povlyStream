# Implementation Plan: Мультичат (Twitch → YouTube → Kick → VK) + кастомные смайлы + досье зрителя + справочник gpui-kit

Branch: main (без создания ветки — `git.create_branches: false`)
Created: 2026-12-08
Updated: 2026-12-11 (уточнён запрос пользователя: чтение без официальных токенов, справочник gpui-kit в docs/, будущее — авторизация и бот-аккаунт povlyBot; фаза YouTube переписана на innertube; проверены свежие факты о Kick и VK)

## Original Request

поизучай мой проект, и я хочу создать мультичат. Пока основные платформы будут это Твич, Ютуб, Кик и Вк Лайв! у меня есть библиотека Твич! но вероятно и без него будем делать! кароче поизучай все библиотеки, возможности подключении без оффициального токена! пока будем просто читать чат! а в будущем настроим для авторизации платформы, чтобы могли отправлять сообщение! В будущем планируется создание команды, словно чатбот отвечает, и вот сделать так словно другой аккаунт - названиеканалаBot, тоесть у меня это povlyBot якобы. И включить поддержку смайликов better, 7tv и что-то еще! тоесть в теории кешировать где-то будем смайлики! значит надо поизучать документацию и все про gpui-kit, какие апишки, возможности и в доки запиши, чтобы не бегать туда! вот ютуб вроде как можно без токена, апи для чата, кик не знаю и вк лайв тоже. Если тут можно сделать как сбраузером словно через js отслеживаем, там есть какой-то обсервер и через добавление дочерних элементов у родителя следим! Потом еще посмотри какие сервисы, интеграции есть для чата? вот для твича я видел от расширении Chatterino plus что там показывает от профиля зрителя бан от нескольких канналов и плохие слова. Вроде это api eblo.id но это не точно, поизучай. И посмотри какие еще идеи, фишки будем делать

## Settings

- Testing: yes
- Logging: verbose
- Docs: yes  # yes => обязательный docs-чекпоинт в /aif-implement
- Commit strategy: incremental
- Development methodology: implementation-first

## Requirements Reconciliation

Authority: запрос пользователя от 2026-12-11 (сохранён дословно в `## Original Request`). Подтверждающие внешние факты: `docs/integrations.md` (веб-исследование 2026-12-08, закоммичено в `7443aca`) + свежая перепроверка 2026-12-11 (SearXNG/Context7). Иерархия: запрос пользователя > docs/integrations.md > ARCHITECTURE.md > rules/base.md.

| Решение / поддерживаемая комбинация | Источник | Проверка |
|--------------------------------------|----------|----------|
| MVP = только **чтение** чата всех платформ, без официальных токенов. Отправка — будущая фаза (Backlog): Twitch OAuth, YouTube OAuth, Kick официальный API (OAuth), VK DevAPI | Запрос пользователя («пока будем просто читать чат», «в будущем… чтобы могли отправлять») | `cargo test`; `send()` транспорта возвращает `Unsupported` до фазы авторизации |
| Twitch: крейт `twitch-irc` 6.2 остаётся (он есть у пользователя; сырой IRC-WS не нужен — крейт даёт анонимный вход, capabilities, rate-limit). «И без него» трактуем как «не обязателен», а не «запрещён» | Запрос пользователя + docs/integrations.md §2.1 | Тест парсинга IRC-строк; `twitch_irc` встречается только в `src/twitch/` |
| YouTube: чтение через **innertube без токена** (парсинг `ytInitialData` + polling `live_chat/get_live_chat`, sleep по `timeoutMs`). Официальный Data API/OAuth — не используется в MVP (нужен только для будущей отправки) | Запрос пользователя («ютуб вроде как можно без токена») + docs/integrations.md §3.1 (заменяет OAuth-фазу из редакции плана 2026-12-08) | Тесты на фикстурных HTML/JSON-ответах; ручное подключение к реальному стриму |
| Kick: MVP-чтение через неофициальный Pusher-WS (анонимно, ключ из веб-клиента). **Новое (2026-12-11): у Kick появился официальный публичный API** — `dev.kick.com`, `api.kick.com` (OAuth). Для анонимного чтения он не подходит → остаёмся на Pusher для MVP, миграция на официальный API — Backlog (вместе с отправкой) | SearXNG 2026-12-11: dev.kick.com, api.kick.com/swagger, KickEngineering/KickDevDocs | Тесты парсинга фикстурных WS-событий; ручное подключение |
| VK: сервис переехал под **VK Видео Live**, и появился официальный DevAPI (`dev.live.vkvideo.ru`, публичное API стриминга). При реализации — сначала исследовать официальный API на предмет чтения чата; fallback — неофициальный WS из `docs/integrations.md` §5. Модуль экспериментальный | SearXNG 2026-12-11: dev.live.vkvideo.ru, habr.com/ru/news/894268 | Тесты на фикстурах, тесты отключаемые флагом |
| Смайлы: **BTTV + 7TV + FrankerFaceZ** («и что-то еще» = FFZ — третий стандартный провайдер), кеш на диске (`dirs::cache_dir()`) + в памяти с TTL | Запрос пользователя + docs/integrations.md §6 | Тесты токенизатора и парсинга фикстур BTTV/7TV/FFZ |
| **eblo.id (Chatterino+) использовать нельзя** — ToS §11 запрещает сторонние клиенты. «Баны в нескольких каналах и плохие слова» — через официальный Twitch: Helix `moderation/banned` + EventSub WebSocket `channel.suspicious_user.*` (monitored/restricted, `banned_in_shared_channel`) | Веб-поиск 2026-12-08 (chat.eblo.id/chatterino/legal); docs/integrations.md §2.2–2.3, §7 | Юнит-тесты Helix/EventSub-клиентов на мок-ответах |
| **Наблюдатель через DOM/webview («как в браузере, JS observer»)** — исключён из плана по решению пользователя (2026-12-11, выбор «по рекомендации»): для всех 4 платформ есть прямые WS/HTTP пути; webview тяжел и хрупок. Оставлен в Backlog идей как крайний fallback | Решение пользователя в этой сессии | — |
| **gpui-kit 0.13**: факты для `docs/gpui-kit.md` собраны из актуальных доков (Context7 `/longbridge/gpui-kit`, 2026-12-11); индексация ведёт `main`, для 0.13 API сверять с docs.rs/crates.io на момент реализации | Context7 2026-12-11 | Реализация задач Фазы 2 сверяется с `docs/gpui-kit.md` и компиляцией |
| Расхождение доков и кода: незакоммиченные `docs/ui.md` и `docs/src-reference.md` описывают UI (вкладки, `messages`, `links`, `color()`), которого нет в `src/` (там каркас: unit-структура `BaseRender`, пустые `chat.rs`/`theme.rs`). Доки — целевой ориентир; обязательный docs-чекпоинт (Фаза 8) обязан свести доки с реализованным кодом | Diff `git diff` + чтение `src/`, 2026-12-11 | Docs-чекпоинт: каждый файл в `docs/` соответствует реальным символам кода |
| Поддерживаемые комбинации платформа × тип сообщений (MVP): Twitch {обычное, системное, смайлы BTTV/7TV/FFZ}; YouTube {обычное, суперчат/стикеры/мембершип → системные}; Kick {обычное, удаление/подписка → системные}; VK {обычное} | Запрос пользователя + ARCHITECTURE.md | Тесты маппинга сообщений каждой платформы |
| `base_branch: master` в `.ai-factory/config.yaml` устарел (фактическая ветка `main`). План ссылается на `main`; правка конфига — вне владения этого плана (владелец — `/aif`) | `git branch`, 2026-12-11 | — |
| Раскладка модулей: `chat/` — платформо-независимое ядро (модели + порт + хаб); `twitch/`, `youtube/`, `kick/`, `vk/` — адаптеры порта `ChatTransport`; `emotes/` — поставщики смайлов | ARCHITECTURE.md (Structured Modules, порт/адаптер) | `cargo build && cargo clippy`; grep-проверки границ модулей |

## Tasks

### Фаза 1: Каркас приложения и ядро чата

- [x] Task 1: Обновить зависимости в Cargo.toml: `tokio` (rt-multi-thread, macros, sync), `reqwest` (json, rustls-tls), `serde` + `serde_json`, `async-trait`, `thiserror`, `anyhow`, `tracing` + `tracing-subscriber` (env-filter), `futures`, `log`, `env_logger`. Проверить `cargo build`.
  LOGGING REQUIREMENTS: зависимостей логирования нет; убедиться, что `tracing-subscriber` добавлен для последующих задач.
  Files: Cargo.toml, Cargo.lock
- [ ] Task 2: Каркас GPUI-приложения и логирование. Сетевой слой появляется в этом же плане — переходим на `tracing-subscriber` (env-filter, `RUST_LOG`, по умолчанию DEBUG/verbose) как главный бэкенд, legacy-вызовы `log::` от gpui/компонентов мостим через `tracing-log` (добавить в Cargo.toml); `env_logger::init()` убрать из `src/main.rs`. Точка входа — Composition Root по ARCHITECTURE.md: создание `app/` и `infrastructure/logging.rs`, сборка зависимостей и передача их корневому view.
  LOGGING REQUIREMENTS: `[app.init]` INFO запуск/версия; DEBUG факт инициализации subscriber; ERROR при неудаче инициализации UI.
  Files: Cargo.toml, Cargo.lock, src/main.rs, src/app/mod.rs, src/infrastructure/mod.rs, src/infrastructure/logging.rs
- [ ] Task 3: Доменные модели ядра чата: `Platform` (Twitch/YouTube/Kick/VK — сверить с `src/ui/platforms.rs`, там вариант `VkLive`), `Author` (id, login, display, badges, color), `ChatMessage` (rich-модель с инвариантами и `MessageError`: пустой текст, слишком длинный, неизвестная платформа), `ChatEvent` (Message/System/Connected/Disconnected). Валидация внутри модели, не в сервисах. Замечание: `src/ui/platforms.rs` — UI-enum; доменный `Platform` живёт в `src/chat/models.rs`, UI-enum остаётся ключом отображения.
  LOGGING REQUIREMENTS: DEBUG создание модели с платформой и длиной текста; WARN при отбраковке сообщения с причиной `MessageError`.
  Files: src/chat/mod.rs, src/chat/models.rs
- [ ] Task 4: Порт `ChatTransport` (async-trait): `connect`, `disconnect`, `send`, `next_event`; мок-транспорт `MockTransport` (загружаемый скрипт событий) для тестов и UI без сети. До фазы авторизации адаптеры платформ отвечают на `send` ошибкой `TransportError::Unsupported` (MVP = только чтение).
  LOGGING REQUIREMENTS: DEBUG вызовы методов порта с platform/channel; ERROR — ошибки транспорта.
  Files: src/chat/transport.rs
- [ ] Task 5: Юнит-тесты домена: инварианты `ChatMessage` (валидный, пустой, длинный, границы Unicode), поведение `MockTransport` (последовательность событий, disconnect, `send` → Unsupported у мока по сценарию).
  LOGGING REQUIREMENTS: INFO запуск тестов; вывод логов по уровням внутри тестируемого кода.
  Files: src/chat/models.rs (#[cfg(test)]), src/chat/transport.rs (#[cfg(test)])

### Фаза 2: Справочник gpui-kit, Twitch-транспорт и UI чата

- [ ] Task 6: Справочник gpui-kit в docs/ (просил пользователь: «какие апишки, возможности и в доки запиши»). Создать `docs/gpui-kit.md` по актуальным докам (docs.rs, github.com/longbridge/gpui-kit — сайт и skills/references в репо; сверить расхождения main ↔ 0.13). Обязательные разделы, проверенные 2026-12-11 через Context7: (1) Bootstrap: `application().with_assets(...).run(...)` → `gpui_kit::init(cx)` **до** любого компонента → `open_window(opts, cx, |_, cx| cx.new(...))`; `open_window` монтирует Root (диалоги/листы/нотификации/тултипы/меню) — один Root на окно. (2) Модель: `Render::render(&mut self, &mut Window, &mut Context<Self>) -> impl IntoElement`; render чистый; `Entity<T>` (`cx.new`, `read`, `update`), `cx.entity()` + `move`-клон в замыкания. (3) Async → UI: `cx.spawn(async move |this, cx| …)`, `cx.background_spawn` для CPU-работы, `this.update(cx, |s, cx| { …; cx.notify(); })`; `Task::then` не существует. (4) Картинки (для смайлов): `img(url/путь)` + **обязательный `.id()`** для loading-состояния, `.with_loading(...)`/`.with_fallback(...)`, `ObjectFit`, `.rounded/.grayscale` — умеет грузить remote URL. (5) Ввод: `Input`/`InputState::new(window, cx)`, `.placeholder()`, `content()`, `set_value(v, window, cx)` (чистит undo, не шлёт `InputEvent::Change`). (6) Тема: `Theme::change(ThemeMode::Dark, None, cx)`, `Theme::update(cx, |t| …)` (держит colors/tokens/Base синхронно), трейт `ActiveTheme` → `cx.theme().primary/background/…`. (7) Скролл списка: `.id(...)` обязателен для `overflow_y_scroll`. (8) `TitleBar::window_options()` (прозрачный титлбар + drag). (9) Обзор компонентной библиотеки (кнопки, инпуты, свитчи, вкладки, dock, таблицы) — что пригодится мультичату. Сюда же — «кухонные грабли» из `docs/ui.md` §8.
  LOGGING REQUIREMENTS: не применимо (документация).
  Files: docs/gpui-kit.md
- [ ] Task 7: Модуль `twitch/`: `TwitchIrcTransport` реализует `ChatTransport` на крейте `twitch-irc` (анонимный вход `ANONYMOUS_LOGIN` для MVP; заложить OAuth-логин `RefreshingLoginCredentials` под future-фазу авторизации; токен никогда не логировать). Маппинг `ServerMessage::Privmsg`/`Notice`/`RoomState` → `ChatEvent`/`ChatMessage` (бейджи, цвет, display-name из tags).
  LOGGING REQUIREMENTS: `[twitch.connect]` INFO канал + режим входа (аноним/логин — без значений токена); DEBUG каждое входящее IRC-сообщение; WARN неизвестные типы сообщений; ERROR ошибки соединения.
  Files: src/twitch/mod.rs, src/twitch/transport.rs
- [ ] Task 8: Хаб `chat/hub.rs`: агрегатор — N транспортов (по одному на подключённый канал платформы), нормализация событий в единый поток `ChatEvent`, переподключение с экспоненциальным backoff, флаги подключённости. Отправка событий в UI-поток через `tokio::sync::mpsc` + паттерн gpui `cx.spawn`/`notify` (см. `docs/gpui-kit.md` §3) — никаких блокирующих `.await` в render.
  LOGGING REQUIREMENTS: INFO подключение/отключение канала; WARN переподключение с попыткой N и задержкой; DEBUG маршрутизация событий.
  Files: src/chat/hub.rs
- [ ] Task 9: Тесты twitch-транспорта и хаба: парсинг типовых IRC-строк (PRIVMSG с бейджами/цветом, system-события), сценарий хаба «два канала → один поток», переподключение (без реальной сети, через мок).
  LOGGING REQUIREMENTS: как в задачах 7–8.
  Files: src/twitch/transport.rs (#[cfg(test)]), src/chat/hub.rs (#[cfg(test)])
- [ ] Task 10: UI чата на gpui-kit (по образцу из `docs/gpui-kit.md`): панель сообщений (`.id("messages")` + `overflow_y_scroll`), ввод и отправка (`Input`/`InputState`), вкладки каналов, индикаторы платформ/подключения (`LinkState` уже есть в `src/ui/platforms.rs`). Точка старта транспорта — `LinkState::Connecting` (как описано в `docs/ui.md` §9). Данные — через состояние GPUI-entities, события из хаба по каналу в UI-поток.
  LOGGING REQUIREMENTS: DEBUG открытие/закрытие вкладки, отправка сообщения; ERROR — сбои рендера.
  Files: src/ui/mod.rs, src/ui/views/chat_panel.rs, src/ui/view_models.rs, src/state/mod.rs

### Фаза 3: Кастомные смайлы (BTTV, 7TV, FFZ)

- [ ] Task 11: Модуль `emotes/`: модели `Emote` (id, код, URL, провайдер, размеры), трейт `EmoteProvider` (набор смайлов канала + глобальные), `EmoteCache`: диск (`dirs::cache_dir()`, добавить крейт `dirs`) + память, TTL и инвалидация.
  LOGGING REQUIREMENTS: DEBUG попадание/промах кеша; INFO загрузка набора канала; ERROR ошибки провайдера.
  Files: src/emotes/mod.rs, src/emotes/models.rs, src/emotes/provider.rs, src/emotes/cache.rs, Cargo.toml
- [ ] Task 12: BTTV-провайдер: клиент `api.betterttv.net/3` (глобальные + канал по Twitch user id, `channelEmotes[]` + `sharedEmotes[]`), CDN-URL `cdn.betterttv.net/emote/<id>/<1|2|3>x.<png|gif|webp>`, маппинг в `Emote`.
  LOGGING REQUIREMENTS: `[emotes.bttv]` DEBUG запрос/ответ (число смайлов), WARN пустой набор, ERROR HTTP-ошибки.
  Files: src/emotes/bttv.rs
- [ ] Task 13: 7TV-провайдер: REST v3 (`7tv.io/v3/users/twitch/<userId>` → `emote_set.emotes[]`, глобальный `emote-sets/global`), CDN `cdn.7tv.app/emote/<id>/<1x..4x>.webp`, маппинг в `Emote`.
  LOGGING REQUIREMENTS: как Task 12, префикс `[emotes.7tv]`.
  Files: src/emotes/seventv.rs
- [ ] Task 14: FFZ-провайдер («и что-то еще»): `api.frankerfacez.com/v1/set/global` и `/v1/room/id/<userId>`, CDN `cdn.frankerfacez.com/emote/<id>/<1|2|4>`, маппинг в `Emote`.
  LOGGING REQUIREMENTS: как Task 12, префикс `[emotes.ffz]`.
  Files: src/emotes/ffz.rs
- [ ] Task 15: Токенизация сообщений: разбор текста на сегменты `Text`/`Emote` по словарю кодов (приоритет «длиннейший код», границы слов, кириллица/эмодзи); интеграция с рендером панели чата — картинки через `img()` из gpui-kit (Task 6, §4): `.id()` на каждый смайл, `with_fallback` при промахе кеша. Декод локальных файлов кеша — крейт `image` (webp/gif), добавить в Cargo.toml.
  LOGGING REQUIREMENTS: DEBUG сегментация (количество сегментов, найденные смайлы); WARN неизвестные коды.
  Files: src/emotes/tokenize.rs, src/ui/views/chat_panel.rs, Cargo.toml
- [ ] Task 16: Тесты модуля смайлов: парсинг фикстурных JSON-ответов BTTV/7TV/FFZ (записанные копии, без сети), токенизация (обычный текст, смайл в начале/середине/конце, повторы, кириллица, отсутствующий код, приоритет длиннейшего кода), hit/miss кеша.
  LOGGING REQUIREMENTS: как Tasks 11–15.
  Files: src/emotes/tests/fixtures/*.json, src/emotes/tokenize.rs (#[cfg(test)]), src/emotes/cache.rs (#[cfg(test)])

### Фаза 4: Досье зрителя (Twitch Helix + EventSub)

- [ ] Task 17: Helix-клиент `twitch/helix.rs`: app/user OAuth-токен из настроек (файл 0600; токен не логировать), `GET helix/users` (профиль, дата создания), `GET helix/moderation/banned` по каналам где пользователь модератор; типизированные ошибки + rate-limit (429).
  LOGGING REQUIREMENTS: `[twitch.helix]` DEBUG запросы (endpoint + числа, БЕЗ токена/заголовков); WARN 429 rate-limit; ERROR HTTP-ошибки.
  Files: src/twitch/helix.rs
- [ ] Task 18: EventSub WebSocket (`twitch/eventsub.rs`): `wss://eventsub-websockets.twitch.tv/ws` → `session_id` → подписка `channel.suspicious_user.update` / `channel.suspicious_user.message` (scope `moderator:read:suspicious_users`). Даёт официальный статус monitored/restricted и `banned_in_shared_channel` — легальную замену «общих банов» Chatterino+. Подключение через `tokio-tungstenite` (добавить крейт).
  LOGGING REQUIREMENTS: `[twitch.eventsub]` INFO статус WS/подписок; DEBUG события (тип, пользователь — без чувствительных данных); ERROR обрывы/реконнект.
  Files: src/twitch/eventsub.rs, Cargo.toml
- [ ] Task 19: Карточка зрителя: клик по нику в чате → панель-досье (профиль, дата создания, статус бана/таймаута в ваших каналах, monitored/restricted из EventSub, последние сообщения текущей сессии — локально).
  LOGGING REQUIREMENTS: INFO открытие карточки (логин); DEBUG источники данных; ERROR — сбои запросов.
  Files: src/ui/views/user_card.rs, src/ui/view_models.rs
- [ ] Task 20: Тесты досье: мок-ответы Helix (профиль, пустой/непустой список банов), фикстуры EventSub-событий, обработка 401/429; карточка на мок-данных.
  LOGGING REQUIREMENTS: как Tasks 17–19.
  Files: src/twitch/helix.rs (#[cfg(test)]), src/twitch/eventsub.rs (#[cfg(test)]), src/twitch/tests/fixtures/*.json

### Фаза 5: YouTube (innertube, без токена)

- [ ] Task 21: Bootstrap-модуль `youtube/bootstrap.rs`: `GET youtube.com/watch?v=<id>` (+ `/{handle}/live` редирект на активный стрим), UA как у браузера, cookie `CONSENT=YES+` для EU; извлечь `ytInitialData` и `ytcfg` (`INNERTUBE_API_KEY`, `INNERTUBE_CONTEXT`); начальный continuation из `conversationBar.liveChatRenderer`. JSON из HTML доставать аккуратным сканом `{...}` (не жадный regex). Тесты на сохранённых копиях HTML (без сети).
  LOGGING REQUIREMENTS: `[youtube.bootstrap]` INFO найден continuation (videoId); DEBUG ключевые поля ytcfg (без ключей API в значении — только факт наличия); WARN не найден live_chat; ERROR ошибки сети/парсинга.
  Files: src/youtube/mod.rs, src/youtube/bootstrap.rs, src/youtube/tests/fixtures/*.html
- [ ] Task 22: `YouTubeChatTransport` реализует `ChatTransport`: polling `POST youtubei/v1/live_chat/get_live_chat` (`prettyPrint=false`), sleep **ровно `timeoutMs`** из ответа; пустой `continuations` → конец стрима (Disconnected); невалидный continuation → повторный bootstrap; `addChatItemAction.liveChatTextMessageRenderer` → `ChatMessage` (автор + `message.runs[]`); суперчат/стикеры/мембершип (`liveChatPaidMessageRenderer` и др.) → системные сообщения. Тесты на фикстурных JSON.
  LOGGING REQUIREMENTS: `[youtube.chat]` INFO подключение; DEBUG batch-размер и интервал polling; WARN неизвестные renderer-типы; ERROR API-ошибки.
  Files: src/youtube/transport.rs, src/youtube/transport.rs (#[cfg(test)]), src/youtube/tests/fixtures/*.json

### Фаза 6: Kick

- [ ] Task 23: Kick-модуль: `GET kick.com/api/v2/channels/<slug>` → `chatroom.id` (реалистичный браузерный UA — API за Cloudflare); чат через Pusher-WS `wss://ws-us2.pusher.com/app/32cbd69e4b950bf97679?...` → `pusher:subscribe` `chatrooms.<id>.v2` → события `App\Events\ChatMessageEvent` / `DeleteMessageEvent` / `SubscriptionEvent` (JSON в поле `data`). Реконнект с backoff. Модуль под feature-флагом (API неофициальный). При реализации сверить: официальный публичный API Kick (`dev.kick.com`, `api.kick.com`) — не покрывает анонимное чтение чата, поэтому остаёмся на Pusher; зафиксировать дату сверки в докам модуля.
  LOGGING REQUIREMENTS: `[kick.connect]` INFO статус WS + chatroom id; DEBUG входящие события (тип); WARN смена контракта/неизвестные события; ERROR обрывы.
  Files: src/kick/mod.rs, src/kick/api.rs, src/kick/transport.rs
- [ ] Task 24: Тесты Kick: парсинг фикстурных WS-событий (обычное сообщение, подписка, удаление), реконнект-логика на мок-сокете.
  LOGGING REQUIREMENTS: как Task 23.
  Files: src/kick/transport.rs (#[cfg(test)]), src/kick/tests/fixtures/*.json

### Фаза 7: VK Видео Live (экспериментально)

- [ ] Task 25: Сначала исследование **официального DevAPI** (`dev.live.vkvideo.ru/docs/index` — публичное API VK Видео Live, появилось недавно; покрывает ли чтение чата — проверить на момент реализации, заметки в `docs/research/vk-live-chat-api.md`). Затем транспорт: официальный API, если покрывает чтение; иначе неофициальная схема из `docs/integrations.md` §5 (WS-адрес и `chatToken` из конфига страницы `live.vkplay.ru/<channel>/`, протокол `hello`/`message`/`subscribe`). Маппинг → `ChatEvent`. Модуль под feature-флагом, пометка «экспериментальный» в коде.
  LOGGING REQUIREMENTS: `[vk.connect]` INFO статус; DEBUG события; ERROR обрывы + WARN смена контракта.
  Files: src/vk/mod.rs, src/vk/transport.rs, docs/research/vk-live-chat-api.md
- [ ] Task 26: Тесты VK: парсинг фикстурных событий; отключаемые по флагу, чтобы нестабильный контракт не ломал CI.
  LOGGING REQUIREMENTS: как Task 25.
  Files: src/vk/transport.rs (#[cfg(test)])

### Фаза 8: Документация (обязательный чекпоинт /aif-docs)

- [ ] Task 27: Документация: (1) README.md — что это, сборка/запуск, `RUST_LOG`, настройка токенов платформ (только переменные окружения/файлы 0600, без реальных токенов); (2) **свести доки с кодом**: `docs/ui.md` и `docs/src-reference.md` переписать под фактически реализованные модули (сейчас они описывают несуществующий UI — см. Requirements Reconciliation); `docs/how-it-works.md` обновить (переход на tracing-subscriber, новые модули); (3) `docs/integrations.md` — актуализировать статусы: YouTube innertube как основной путь, Kick — официальный API появился (дата сверки), VK — официальный DevAPI (результат исследования Task 25), eblo.id — нельзя по ToS; (4) проверить `docs/gpui-kit.md` на актуальность после реализации.
  LOGGING REQUIREMENTS: не применимо (документация).
  Files: README.md, docs/ui.md, docs/src-reference.md, docs/how-it-works.md, docs/integrations.md, docs/gpui-kit.md

## Commit Plan

- **Commit 1** (после задач 1–5): "feat: app skeleton, chat domain models and transport port"
- **Commit 2** (после задач 6–10): "docs: gpui-kit api reference; feat: twitch transport, hub and chat UI"
- **Commit 3** (после задач 11–16): "feat: custom emotes via BTTV, 7TV and FFZ"
- **Commit 4** (после задач 17–20): "feat: viewer dossier via Twitch Helix and EventSub"
- **Commit 5** (после задач 21–22): "feat: youtube live chat via innertube (tokenless)"
- **Commit 6** (после задач 23–24): "feat: kick chat transport"
- **Commit 7** (после задач 25–26): "feat: vk video live chat transport (experimental)"
- **Commit 8** (после задачи 27): "docs: readme, docs reconciliation and platform notes"

## Future / Backlog (не задачи текущего плана — отдельное планирование)

Из запроса пользователя («в будущем») и идей на вырост:

1. **Авторизация платформ → отправка сообщений**: Twitch OAuth (Authorization Code + PKCE, `RefreshingLoginCredentials`, refresh-токен в файле 0600); YouTube OAuth (`youtube.force-ssl`) для отправки в чат; Kick — миграция на официальный API (OAuth: отправка + больше данных профиля); VK — токен/DevAPI. Тогда `send()` адаптеров включается вместо `Unsupported`.
2. **Бот-аккаунт povlyBot** (названиеканалаBot): отдельный бот-аккаунт канала, команда («словно чатбот отвечает»), командный движок (`!commands`), авто-ответы, таймеры, счётчики. Требует фазы авторизации.
3. **DOM/webview-наблюдатель** («как в браузере, JS observer за дочерними элементами») — крайний fallback для платформ без API; исключён из MVP по решению пользователя (2026-12-11).
4. **Смайлы дальше**: живые обновления 7TV EventAPI (`wss://events.7tv.app/v1/channel-events/<channelId>`), анимированные GIF-смайлы (кадровый таймер), пикер смайлов в UI.
5. **Чат-UX**: подсветка упоминаний (@ник), мерж последовательных сообщений одного автора, суперчат с акцентом, закреплённые сообщения, поиск/фильтр, уведомления о стримах.
6. **Модерация**: кнопки timeout/ban из карточки зрителя (после авторизации), фильтр плохих слов локальным словарём (официальной замены «списку плохих слов» eblo.id нет — только свои словари + suspicious-статусы).
7. **Статистика**: счётчик активных зрителей по платформам, топ-чатеры сессии, экспорт логов.

## Источники исследования (2026-12-11)

- API платформ и смайлов: `docs/integrations.md` (коммит `7443aca`, веб-исследование 2026-12-08).
- Kick: официальный публичный API — `dev.kick.com`, `api.kick.com/swagger/index.html`, `github.com/KickEngineering/KickDevDocs` (SearXNG, 2026-12-11).
- VK: официальный DevAPI VK Видео Live — `dev.live.vkvideo.ru`, habr.com/ru/news/894268 (SearXNG, 2026-12-11).
- gpui-kit: Context7 `/longbridge/gpui-kit` (актуальные доки: README, website/docs, skills/references; bootstrap, img/Input/Theme/async-паттерны, 2026-12-11).
- eblo.id ToS §11 (запрет сторонних клиентов) — веб-поиск 2026-12-08, `chat.eblo.id/chatterino/legal`.
