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
| Поддерживаемые комбинации платформа × тип сообщений (MVP): Twitch {обычное, системное, смайлы BTTV/7TV/FFZ, родные смайлы Twitch — позиции из тега `emotes`, CDN static-cdn.jtvnw.net (добавлено решением пользователя 2026-12-12, Task 15.1)}; YouTube {обычное, суперчат/стикеры/мембершип → системные}; Kick {обычное, удаление/подписка → системные}; VK {обычное} | Запрос пользователя + ARCHITECTURE.md | Тесты маппинга сообщений каждой платформы |
| `base_branch: master` в `.ai-factory/config.yaml` устарел (фактическая ветка `main`). План ссылается на `main`; правка конфига — вне владения этого плана (владелец — `/aif`) | `git branch`, 2026-12-11 | — |
| Раскладка модулей: `chat/` — платформо-независимое ядро (модели + порт + хаб); `twitch/`, `youtube/`, `kick/`, `vk/` — адаптеры порта `ChatTransport`; `emotes/` — поставщики смайлов | ARCHITECTURE.md (Structured Modules, порт/адаптер) | `cargo build && cargo clippy`; grep-проверки границ модулей |
| **Досье без банов** (решение пользователя 2026-12-17): карточка = профиль `helix/users` + локальная история сессии; баны в своих каналах (Helix moderation/banned), EventSub и eblo.id исключены из MVP | Запрос пользователя («без бана, делай карточку профиля») + перепроверка ToS eblo.id §11 (ред. 03.12.2026) и отсутствия публичных API общих банов | — |
| **Досье, финал — вариант «всё»** (решение пользователя 2026-12-17, уточнение «как в Chatterino, но легально»): профиль + история сессии + флаг Twitch `banned_in_shared_channel` (EventSub, без числа) + своя база плохих слов из просматриваемых каналов (растёт с нуля). Отклонено пользователем: счётчик банов «в ваших каналах» («в моем канале никак не связан»). Глобальная база Chatterino+ недоступна (ToS §11 + подпись подлинности клиента) — подтверждено дважды (2026-12-08, 2026-12-17) | Запрос пользователя | — |
| **Накопление плохих слов отменено** (решение пользователя 2026-12-18: «нет апишки, сервисов»): Task 19.1 закрыта — без внешнего источника локальная база не даёт ценности | Запрос пользователя | — |

## Tasks

### Фаза 1: Каркас приложения и ядро чата

- [x] Task 1: Обновить зависимости в Cargo.toml: `tokio` (rt-multi-thread, macros, sync), `reqwest` (json, rustls-tls), `serde` + `serde_json`, `async-trait`, `thiserror`, `anyhow`, `tracing` + `tracing-subscriber` (env-filter), `futures`, `log`, `env_logger`. Проверить `cargo build`.
  LOGGING REQUIREMENTS: зависимостей логирования нет; убедиться, что `tracing-subscriber` добавлен для последующих задач.
  Files: Cargo.toml, Cargo.lock
- [x] Task 2: Каркас GPUI-приложения и логирование. Сетевой слой появляется в этом же плане — переходим на `tracing-subscriber` (env-filter, `RUST_LOG`, по умолчанию DEBUG/verbose) как главный бэкенд, legacy-вызовы `log::` от gpui/компонентов мостим через `tracing-log` (добавить в Cargo.toml); `env_logger::init()` убрать из `src/main.rs`. Точка входа — Composition Root по ARCHITECTURE.md: создание `app/` и `infrastructure/logging.rs`, сборка зависимостей и передача их корневому view.
  LOGGING REQUIREMENTS: `[app.init]` INFO запуск/версия; DEBUG факт инициализации subscriber; ERROR при неудаче инициализации UI.
  Files: Cargo.toml, Cargo.lock, src/main.rs, src/app/mod.rs, src/infrastructure/mod.rs, src/infrastructure/logging.rs
- [x] Task 3: Доменные модели ядра чата: `Platform` (Twitch/YouTube/Kick/VK — сверить с `src/ui/platforms.rs`, там вариант `VkLive`), `Author` (id, login, display, badges, color), `ChatMessage` (rich-модель с инвариантами и `MessageError`: пустой текст, слишком длинный, неизвестная платформа), `ChatEvent` (Message/System/Connected/Disconnected). Валидация внутри модели, не в сервисах. Замечание: `src/ui/platforms.rs` — UI-enum; доменный `Platform` живёт в `src/chat/models.rs`, UI-enum остаётся ключом отображения.
  LOGGING REQUIREMENTS: DEBUG создание модели с платформой и длиной текста; WARN при отбраковке сообщения с причиной `MessageError`.
  Files: src/chat/mod.rs, src/chat/models.rs
- [x] Task 4: Порт `ChatTransport` (async-trait): `connect`, `disconnect`, `send`, `next_event`; мок-транспорт `MockTransport` (загружаемый скрипт событий) для тестов и UI без сети. До фазы авторизации адаптеры платформ отвечают на `send` ошибкой `TransportError::Unsupported` (MVP = только чтение).
  LOGGING REQUIREMENTS: DEBUG вызовы методов порта с platform/channel; ERROR — ошибки транспорта.
  Files: src/chat/transport.rs
- [x] Task 5: Юнит-тесты домена: инварианты `ChatMessage` (валидный, пустой, длинный, границы Unicode), поведение `MockTransport` (последовательность событий, disconnect, `send` → Unsupported у мока по сценарию).
  LOGGING REQUIREMENTS: INFO запуск тестов; вывод логов по уровням внутри тестируемого кода.
  Files: src/chat/models.rs (#[cfg(test)]), src/chat/transport.rs (#[cfg(test)])

### Фаза 2: Справочник gpui-kit, Twitch-транспорт и UI чата

- [x] Task 6: Справочник gpui-kit в docs/ (просил пользователь: «какие апишки, возможности и в доки запиши»). Создать `docs/gpui-kit.md` по актуальным докам (docs.rs, github.com/longbridge/gpui-kit — сайт и skills/references в репо; сверить расхождения main ↔ 0.13). Обязательные разделы, проверенные 2026-12-11 через Context7: (1) Bootstrap: `application().with_assets(...).run(...)` → `gpui_kit::init(cx)` **до** любого компонента → `open_window(opts, cx, |_, cx| cx.new(...))`; `open_window` монтирует Root (диалоги/листы/нотификации/тултипы/меню) — один Root на окно. (2) Модель: `Render::render(&mut self, &mut Window, &mut Context<Self>) -> impl IntoElement`; render чистый; `Entity<T>` (`cx.new`, `read`, `update`), `cx.entity()` + `move`-клон в замыкания. (3) Async → UI: `cx.spawn(async move |this, cx| …)`, `cx.background_spawn` для CPU-работы, `this.update(cx, |s, cx| { …; cx.notify(); })`; `Task::then` не существует. (4) Картинки (для смайлов): `img(url/путь)` + **обязательный `.id()`** для loading-состояния, `.with_loading(...)`/`.with_fallback(...)`, `ObjectFit`, `.rounded/.grayscale` — умеет грузить remote URL. (5) Ввод: `Input`/`InputState::new(window, cx)`, `.placeholder()`, `content()`, `set_value(v, window, cx)` (чистит undo, не шлёт `InputEvent::Change`). (6) Тема: `Theme::change(ThemeMode::Dark, None, cx)`, `Theme::update(cx, |t| …)` (держит colors/tokens/Base синхронно), трейт `ActiveTheme` → `cx.theme().primary/background/…`. (7) Скролл списка: `.id(...)` обязателен для `overflow_y_scroll`. (8) `TitleBar::window_options()` (прозрачный титлбар + drag). (9) Обзор компонентной библиотеки (кнопки, инпуты, свитчи, вкладки, dock, таблицы) — что пригодится мультичату. Сюда же — «кухонные грабли» из `docs/ui.md` §8.
  LOGGING REQUIREMENTS: не применимо (документация).
  Files: docs/gpui-kit.md
- [x] Task 7: Модуль `twitch/`: `TwitchIrcTransport` реализует `ChatTransport` на крейте `twitch-irc` (анонимный вход `ANONYMOUS_LOGIN` для MVP; заложить OAuth-логин `RefreshingLoginCredentials` под future-фазу авторизации; токен никогда не логировать). Маппинг `ServerMessage::Privmsg`/`Notice`/`RoomState` → `ChatEvent`/`ChatMessage` (бейджи, цвет, display-name из tags).
  LOGGING REQUIREMENTS: `[twitch.connect]` INFO канал + режим входа (аноним/логин — без значений токена); DEBUG каждое входящее IRC-сообщение; WARN неизвестные типы сообщений; ERROR ошибки соединения.
  Files: src/twitch/mod.rs, src/twitch/transport.rs
- [x] Task 8: Хаб `chat/hub.rs`: агрегатор — N транспортов (по одному на подключённый канал платформы), нормализация событий в единый поток `ChatEvent`, переподключение с экспоненциальным backoff, флаги подключённости. Отправка событий в UI-поток через `tokio::sync::mpsc` + паттерн gpui `cx.spawn`/`notify` (см. `docs/gpui-kit.md` §3) — никаких блокирующих `.await` в render.
  LOGGING REQUIREMENTS: INFO подключение/отключение канала; WARN переподключение с попыткой N и задержкой; DEBUG маршрутизация событий.
  Files: src/chat/hub.rs
- [x] Task 9: Тесты twitch-транспорта и хаба: парсинг типовых IRC-строк (PRIVMSG с бейджами/цветом, system-события), сценарий хаба «два канала → один поток», переподключение (без реальной сети, через мок).
  LOGGING REQUIREMENTS: как в задачах 7–8.
  Files: src/twitch/transport.rs (#[cfg(test)]), src/chat/hub.rs (#[cfg(test)])
- [x] Task 10: UI чата на gpui-kit (по образцу из `docs/gpui-kit.md`): панель сообщений (`.id("messages")` + `overflow_y_scroll`), ввод и отправка (`Input`/`InputState`), вкладки каналов, индикаторы платформ/подключения (`LinkState` уже есть в `src/ui/platforms.rs`). Точка старта транспорта — `LinkState::Connecting` (как описано в `docs/ui.md` §9). Данные — через состояние GPUI-entities, события из хаба по каналу в UI-поток.
  LOGGING REQUIREMENTS: DEBUG открытие/закрытие вкладки, отправка сообщения; ERROR — сбои рендера.
  Files: src/ui/mod.rs, src/ui/views/chat_panel.rs, src/ui/view_models.rs, src/state/mod.rs

### Фаза 3: Кастомные смайлы (BTTV, 7TV, FFZ)

- [x] Task 11: Модуль `emotes/`: модели `Emote` (id, код, URL, провайдер, размеры), трейт `EmoteProvider` (набор смайлов канала + глобальные), `EmoteCache`: диск (`dirs::cache_dir()`, добавить крейт `dirs`) + память, TTL и инвалидация.
  LOGGING REQUIREMENTS: DEBUG попадание/промах кеша; INFO загрузка набора канала; ERROR ошибки провайдера.
  Files: src/emotes/mod.rs, src/emotes/models.rs, src/emotes/provider.rs, src/emotes/cache.rs, Cargo.toml
- [x] Task 12: BTTV-провайдер: клиент `api.betterttv.net/3` (глобальные + канал по Twitch user id, `channelEmotes[]` + `sharedEmotes[]`), CDN-URL `cdn.betterttv.net/emote/<id>/<1|2|3>x.<png|gif|webp>`, маппинг в `Emote`.
  LOGGING REQUIREMENTS: `[emotes.bttv]` DEBUG запрос/ответ (число смайлов), WARN пустой набор, ERROR HTTP-ошибки.
  Files: src/emotes/bttv.rs
- [x] Task 13: 7TV-провайдер: REST v3 (`7tv.io/v3/users/twitch/<userId>` → `emote_set.emotes[]`, глобальный `emote-sets/global`), CDN `cdn.7tv.app/emote/<id>/<1x..4x>.webp`, маппинг в `Emote`.
  LOGGING REQUIREMENTS: как Task 12, префикс `[emotes.7tv]`.
  Files: src/emotes/seventv.rs
- [x] Task 14: FFZ-провайдер («и что-то еще»): `api.frankerfacez.com/v1/set/global` и `/v1/room/id/<userId>`, CDN `cdn.frankerfacez.com/emote/<id>/<1|2|4>`, маппинг в `Emote`.
  LOGGING REQUIREMENTS: как Task 12, префикс `[emotes.ffz]`.
  Files: src/emotes/ffz.rs
- [x] Task 15: Токенизация сообщений: разбор текста на сегменты `Text`/`Emote` по словарю кодов (приоритет «длиннейший код», границы слов, кириллица/эмодзи); интеграция с рендером панели чата — картинки через `img()` из gpui-kit (Task 6, §4): `.id()` на каждый смайл, `with_fallback` при промахе кеша. Декод локальных файлов кеша — крейт `image` (webp/gif), добавить в Cargo.toml.
  Отступление от буквы задачи (2026-12-12): рендер идёт по CDN-URL через `img()` (gpui декодирует сам), крейт `image` не добавлен; проводка словаря потребовала `state/mod.rs` (поле словаря), `app/mod.rs` (глобал `EmoteGlobal` + сборка провайдеров) и фоновую загрузку в `ui/main.rs` — отдельной задачи-проводки в плане не было. Доработки по итогам живого запуска: зарегистрирован HTTP-клиент gpui (мост `infrastructure/http_client.rs` → reqwest; иначе `img(url)` падает с «No HttpClient available»), токенизация перенесена из render в state (анти-паттерн «тяжёлый парсинг в render»).
  LOGGING REQUIREMENTS: DEBUG сегментация (количество сегментов, найденные смайлы); WARN неизвестные коды.
  Files: src/emotes/tokenize.rs, src/ui/views/chat_panel.rs, Cargo.toml
- [x] Task 15.1: Родные смайлы Twitch (глобальные и канальные, решение пользователя 2026-12-12): TwitchTransport переносит разобранный twitch-irc тег `emotes` (id + позиции) в `ChatMessage` (новое опциональное поле позиционных аннотаций); токенизатор строит сегменты `Text`/`Emote` по позициям — позиции имеют приоритет над словарным поиском; URL картинок — `https://static-cdn.jtvnw.net/emoticons/v2/<id>/default/dark/<1|2|3>.0` (анонимный CDN, без провайдера и кеша наборов). Рендер — общий путь Task 15 (`img()`, `.id()`, fallback).
  Файлы также `src/state/mod.rs` (хранение аннотаций в view + пересборка сегментов) — потребовано проводкой словаря из Task 15.
  LOGGING REQUIREMENTS: DEBUG число позиционных смайлов в сообщении; WARN битая позиция/пустой id.
  Files: src/chat/models.rs, src/twitch/transport.rs, src/emotes/tokenize.rs, src/ui/views/chat_panel.rs
- [x] Task 15.2: UX смайлов (решение пользователя 2026-12-12): (1) превью загрузки — скелетон 24×24 в цвет границы темы вместо «…» в `with_loading`; (2) ховер-превью — тултип gpui с крупной картинкой (96px), кодом и провайдером (`Img` — `StatefulInteractiveElement`, `.tooltip` + `Tooltip::element`); (3) анимация GIF при неактивном окне — `WindowOptions.inactive_frame_interval = None` (снятие лимита ~30 fps; если платформа не доставляет кадры невидимому окну — задокументировать как ограничение gpui); (4) кроссплатформенность — код без платформенных развилок (gpui/reqwest-rustls/dirs абстрагируют ОС), рантайм-проверка Windows/macOS — вручную пользователем (локально установлен только linux-таргет).
  LOGGING REQUIREMENTS: не применимо (UI).
  Files: src/ui/views/chat_panel.rs, src/app/mod.rs
  Проверка пункта (3) — за пользователем: если гифка в фоне всё равно стоит, кадры не доставляются невидимому окну на уровне платформы gpui (не лечится из приложения); анимация возобновляется при возврате фокуса.
  Итог проверки (2026-12-12, пользователь): (3) — подтверждено, гифка в неактивном окне стоит; это платформенное поведение gpui (кадры не доставляются окну без фокуса), не лечится из приложения — анимация возобновляется при фокусе. Пикселизация иконок: размер увеличен 24→28 px (чат) и 96→128 px (превью), FFZ-провайдер переведён на реальные пути из `urls` ответа API (шаблон — только fallback).
  Финал по (3) после повторного требования пользователя «заставить работать всегда»: найдены ТРИ платформенных/движковых места. Движок `gpui-pre 0.3.16` (crate `gpui`): `elements/img.rs` — кадры GIF продвигаются только при `window.is_window_active()` (гейт убран, wall-clock — главная причина замирания, подтверждена пользователем: фокус → возобновление). Платформа `gpui-pre-linux 0.3.16`: x11 `client.rs:update_refresh_loop` — таймер кадров не снимается для скрытого окна; wayland `window.rs:complete_frame` — локальный retry вместо ожидания compositor-колбэка (для перекрытой поверхности не приходит). Оба крейта вендорены (`vendor/gpui-pre`, `vendor/gpui-pre-linux`) + `[patch.crates-io]` с пометками `PATCH(povly-stream)`. Сопровождение: при обновлении gpui-стека патчи переносятся в новые вендорные копии; цена — рендер в фоне (осознанное решение пользователя). Кросс-ОС: код нейтрален, патчится только linux-слой; macOS/Windows-проверка вручную (таргеты не установлены).
- [x] Task 15.3: Виртуализированный список сообщений (решение пользователя 2026-12-12: «анимируются только видимые по высоте, при скролле отслеживать»): панель чата переводится с div-перечисления всех сообщений на `list()`/`ListState` gpui (`ListAlignment::Bottom`, `FollowMode::Tail` — автоскролл хвоста, overdraw 600px) — элементы вне вьюпорта не строятся, GIF-смайлы анимируются только у видимых сообщений; синхронизация количества через `splice`; смена вкладки — `scroll_to_end`.
- [x] Task 15.4: Полировка чата (замечания пользователя 2026-12-12): (1) видимая полоса прокрутки — переход с голого `list()` на `MessageScroller` из gpui-component (скроллбар, jump-to-latest, follow-tail из коробки); (2) «рандомный» ховер тултипов — причина: дублирующиеся element-id у одинаковых смайлов в разных сообщениях (`emote-{id}-{index}`); fix — стабильный `id` сообщения в `ChatMessageView`, уникальный в окне; (3) CPU ~4% при анимации — по исследованию (zed.dev/blog/videogame, SearXNG 2026-12-12) painting на GPU, но CPU пересобирает сцену каждый кадр на частоте композитора; виртуализация (15.3) + скроллер снижают нагрузку; следующий рычаг при необходимости — темп кадров = задержке GIF-фрейма вместо частоты композитора.
  LOGGING REQUIREMENTS: не применимо (UI).
  Files: src/ui/main.rs, src/ui/views/chat_panel.rs, src/state/mod.rs
  Дополнение (2026-12-12, «отступы 30–50px»): причина — дефолтные стили строк MessageScroller (`px_3` + `pb_8` = 32px снизу между сообщениями); переопределены через `with_row_style` (pb 6px, pl/pr 4px) и `with_list_style` (pt/pb 4px) — refinement применяется после дефолтов.
- [x] Task 15.5: Темпирование GIF-анимации по собственной задержке кадров (решение пользователя 2026-12-12 «давай, сделаем»): перерисовки окна падают с частоты композитора (60–144fps) до частоты самой гифки (~10–20fps) — `request_animation_frame` только при фактическом продвижении кадра, иначе таймер-будильник (`App::spawn` + `background_executor().timer` + `update_window` → `refresh()`) ровно на срок следующего кадра. Предпосылки: 15.2 (непрерывный цикл), 15.3 (только видимые гифки). Ожидаемый эффект: CPU непрерывной анимации ↓ в ~3–6 раз. Референс: Chatterino темпирует анимацию тиком 20мс (issue #7075).
  Реализация: `frame_advanced`/`frame_due_in` в layout img.rs; первый paint гифки тоже ставит будильник (иначе замирала бы до ввода). Вендорный импорт: `AppContext as _`.
  Фикс краша (2026-12-12, живой запуск: «добавил смайлик — приложение закрылось», паника в `window.rs current_view`): будильник звал `request_animation_frame()` вне кадровой фазы (метод читает `current_view()`, фаза-gate) — заменён на `window.refresh()` (безопасный wake, гифка продвигается в layout следующего кадра).
  Фикс темпа (2026-12-12, пользователь: «3.2% вместо ~1%»): после продвижения кадра следующий paint запрашивался на vsync-частоте и был холостым (гифка ещё не созрела) — 2 paint на кадр. Убрано: будильник всегда на точный срок следующего кадра, vsync не используется вовсе.
  Аудит-оптимизация (2026-12-12): `messages_list` клонировала все видимые сообщения (тексты+сегменты) на каждый кадр рендера — заменено на `Rc<Vec<ChatMessageView>>`-снапшот в `AppState` (`rebuild_snapshot` при push/обновлении словаря), рендер клонирует только Rc + вектор индексов.
- [x] Task 15.6: Надёжность и память (инженерный аудит + решение пользователя «давай всё из таблицы», 2026-12-12): (1) лимит истории `MAX_HISTORY=3000` — батчевый prune с головы, `next_message_id`-счётчик (len перестаёт быть уникальным после prune), `pruned_total` + splice-синхронизация скроллера (`splice(0..dropped,0)` + `append`); (2) честное эхо отправки: попытка отправки ДО эха, статус в авторе — «вы» / «вы (не отправлено)» / «вы (нет подключения)»; (3) кнопка «К свежим» вместо «Jump to latest»; (4) retry bootstrap словаря — 3 попытки с backoff 15/30/60с (сеть могла быть недоступна при старте); (5) лимит тела ответа 16МБ в HTTP-мосте (защита памяти от кривого CDN).
  Решения по таблице аудита: item 4 (USERNOTICE emotes) — не делаем осознанно: позиции emotes относятся к `message_text` юзера, а не к `system_message` — размазка была бы неверной; item 6 — resolved: gpui декодирует webp (`decode_webp_image` в движке), 7TV работает; item 7 — остаётся в Backlog плана (7TV EventAPI, статичный кадр до ховера, лимит одновременных анимаций).
  LOGGING REQUIREMENTS: WARN при prune и неудачах retry; ERROR при превышении лимита тела.
  Files: src/state/mod.rs, src/ui/main.rs, src/ui/views/chat_panel.rs, src/chat/models.rs, src/infrastructure/http_client.rs
- [x] Task 15.7: Канальные наборы BTTV/7TV/FFZ (таблица аудита, item 2): Privmsg несёт `channel_id` (Twitch user id) → `ChatMessage::with_channel_id` → `state` запоминает `login → user_id` и ставит канал в очередь; pump фоново грузит `provider.channel_set(user_id)` (кеш → сеть), канальные коды **перезаписывают** глобальные в словаре (`extend_from_sets`), сегменты истории пересобираются. Кеш: scope `Channel(user_id)`.
  LOGGING REQUIREMENTS: DEBUG добавление канала/набора; ERROR ошибки провайдера (без retry — канал переподхватится со следующим сообщением канала).
  Files: src/chat/models.rs, src/twitch/transport.rs, src/emotes/tokenize.rs, src/emotes/mod.rs, src/state/mod.rs, src/ui/main.rs
- [x] Task 15.8: Дисковый кеш картинок (решение пользователя 2026-12-12 «если полезно — давай»): ленивая загрузка картинки один раз в `<cache_dir()>/povly-stream/images/<provider>/<id>-2x.<ext>`, рендер по локальному пути (`img()` умеет путь). Даёт: трафик один раз, офлайн для виденного, быстрый рестарт. НЕ снижает RAM (декодированные кадры видимых гифок живут в памяти — иначе не анимировать). Детали: путь детерминирован (провайдер+id+масштаб+расширение из URL), in-flight dedup, atomic write (temp→rename), лимит 16МБ, только BTTV/7TV/FFZ (у Twitch URL без расширения — остаются через HTTP), рост каталога — чистить руками (LRU в Backlog). Тултип остаётся URL-based (масштаб max, по требованию).
  QA (2026-12-12): тест `ready_or_started` поймал инвертированную логику dedup (in-flight возвращал «готов») — исправлено до мержа.
- [x] Task 15.10: Expiration pool — жёсткий потолок RAM на декодированные картинки (исследование 2026-12-12: подход Chatterino; триггер — наблюдение пользователя «рано или поздно будет 100+ и растёт»): upstream `RetainAllImageCache` хранит декодированные кадры всех встреченных картинок навсегда (док-комментарий обещает LRU — реализации нет). Патч вендора `image_cache.rs`: бюджет `IMAGE_CACHE_BUDGET_BYTES=96МБ`, учёт объёма кадров (RGBA × кадры), LRU-выгрузка старше 30с с освобождением GPU-текстур (`drop_image`); вытесненное мгновенно возвращается с дискового кеша (15.8). Тултип-URL также проходит через кеш → под потолком.
  LOGGING REQUIREMENTS: DEBUG при выгрузке (освобождено/осталось).
  Files: vendor/gpui-pre/src/elements/image_cache.rs (патч вендора)
- [x] Task 16: Тесты модуля смайлов: парсинг фикстурных JSON-ответов BTTV/7TV/FFZ (записанные копии, без сети), токенизация (обычный текст, смайл в начале/середине/конце, повторы, кириллица, отсутствующий код, приоритет длиннейшего кода), hit/miss кеша.
  LOGGING REQUIREMENTS: как Tasks 11–15.
  Files: src/emotes/tests/fixtures/*.json, src/emotes/tokenize.rs (#[cfg(test)]), src/emotes/cache.rs (#[cfg(test)])
  Дополнение (2026-12-12, режим тестировщика): тесты также покрывают позиционные аннотации Twitch (приоритет над словарём, пересечения, битые диапазоны) и парсеры провайдеров (#[cfg(test)] в bttv/seventv/ffz.rs против фикстур).
- [x] Task 15.9: Иконки платформ и полировка UI (запрос пользователя 2026-12-12 «иконки платформ сделать — везде практически»): (1) 4 монотонных SVG-глифа в `assets/icons/platform/` (временные, пользователь заменит скачанными с cdn.simpleicons.org — те же имена файлов); (2) `src/assets.rs` — AssetSource-обёртка: свои файлы (RustEmbed `assets/`) + делегирование в каталог gpui-kit (1830 Lucide); (3) `ui/platforms.rs` — `icon_path()`; (4) UI: строки чата — иконка 14px в фирменном цвете вместо точки, вкладки каналов — иконка в кнопке, сайдбар — иконка 16px; (5) активная вкладка — состояние самой кнопки (`.primary()`), не подчёркивание (пользователь: «не Underline а как кнопка сам tab»); (6) темы: каталог themes/ не регистрировался в реестре — добавлена диагностика on_load (`тем в реестре: N`, failed_files с причинами; watch_dir грузит асинхронно после старта).
  Дополнение (2026-12-12, «темы не грузятся»): причина найдена пользователем — каталог `themes/` не включается в билд, путь относительный: release-бинарник запускался не из корня проекта. Фикс: `themes_dir()` (cwd → рядом с бинарником → корень проекта из target/…) + лог выбранного каталога. Замечен рост RAM 100→131МБ без активности — триггер Task 15.10.
  Дополнение (2026-12-12, reqwest 0.13.5 в Cargo.toml пользователя): фича `rustls-tls` переименована в 0.13 в `rustls` — адаптировано.
  Files: src/emotes/images.rs (новый), src/app/mod.rs, src/ui/views/chat_panel.rs
  QA (2026-12-12): тест `ready_or_started` поймал инвертированную логику dedup (in-flight возвращал «готов») — исправлено до мержа.
- [x] Task 15.11: Релизы: GitHub Actions на 3 ОС + два репозитория (решение пользователя 2026-12-12, вариант «код приватный, релизы публичные», docs/releases.md): (1) workflow `.github/workflows/release.yml` — по тегу `v*` матрица ubuntu/windows/macos (`cargo build --release`), упаковка бинарник + `themes/*.json` (рантайм-каталог!), архивы tar.gz/zip; (2) publish-джоб: softprops/action-gh-release в ПУБЛИЧНЫЙ репозиторий-релизов (`vars.POVLY_RELEASES_REPO` + `secrets.POVLY_RELEASES_TOKEN`); (3) `docs/releases.md` — разовая настройка (2 репо, fine-grained PAT), выпуск тегом, ссылки для сайта; (4) `[profile.release]` lto/strip. Код в публичный репозиторий не попадает.
  LOGGING REQUIREMENTS: не применимо (CI).
  Files: .github/workflows/release.yml (новый), docs/releases.md (новая), Cargo.toml ([profile.release]), AGENTS.md

### Фаза 4: Досье зрителя (Twitch Helix + EventSub)

- [x] Task 17: Helix-клиент `twitch/helix.rs`: app/user OAuth-токен из настроек (файл 0600; токен не логировать), `GET helix/users` (профиль, дата создания), `GET helix/moderation/banned` по каналам где пользователь модератор; типизированные ошибки + rate-limit (429).
  LOGGING REQUIREMENTS: `[twitch.helix]` DEBUG запросы (endpoint + числа, БЕЗ токена/заголовков); WARN 429 rate-limit; ERROR HTTP-ошибки.
  Files: src/twitch/helix.rs
  Примечание (2026-12-17, решение пользователя «без банов»): метод `banned_users` остаётся в коде неиспользуемым — задел на Backlog (`banned_in_shared_channel`); карточка его не вызывает.
- [x] Task 18 (восстановлена 2026-12-17, решение пользователя — вариант «всё»; ранее отменялась тем же числом): EventSub WebSocket `twitch/eventsub.rs`: `wss://eventsub.wss.twitch.tv/ws` (актуальный URL, docs/integrations.md §2.3) → `session_welcome` → подписка `channel.suspicious_user.message` / `channel.suspicious_user.update` (scope `moderator:read:suspicious_users`; POST `/helix/eventsub/subscriptions` c `transport.session_id`, токен — из `HelixCredentials`). Даёт официальный статус monitored/restricted и ФЛАГ `banned_in_shared_channel` («забанен в связанных каналах»; без числа — Twitch число не раскрывает). Крейт `tokio-tungstenite` (rustls) — добавить. Статусы → `AppState` (по user id/login) → карточка (Task 19) и подсветка в чате. Подписки — для каналов, где владелец токена стример/модератор; 403 → WARN и пропуск (канал не наш).
  История решения: eblo.id/Chatterino+ — ToS §11 (ред. 03.12.2026) запрещает сторонние клиенты, сервер требует подпись подлинности; публичного API «общих банов» нет ни у кого. `banned_in_shared_channel` — максимум официального от Twitch (без списка/числа каналов).
  LOGGING REQUIREMENTS: `[twitch.eventsub]` INFO статус WS/подписок; DEBUG события (тип, пользователь — без чувствительных данных); ERROR обрывы/реконнект.
  Files: src/twitch/eventsub.rs, Cargo.toml, src/state/mod.rs
- [x] Task 19 (расширена 2026-12-17: + статус suspicious): Карточка зрителя: клик по нику в чате → панель профиля: аватар, display/login/id, дата создания аккаунта (`TwitchUser::created_date`), описание — через `helix/users` (`twitch/helix.rs`, Task 17) + последние сообщения текущей сессии (локально, из истории чата) + статус suspicious из EventSub (Task 18), если получен. Без настроенного токена — деградация: только локальная история. Окно настроек: поля Client-Id и OAuth-токен, сохранение через `HelixCredentials::save()` (файл 0600; токен не логировать), загрузка через `load()`.
  LOGGING REQUIREMENTS: INFO открытие карточки (логин); DEBUG источники данных; ERROR — сбои запросов.
  Files: src/ui/views/user_card.rs, src/ui/view_models.rs, src/ui/settings.rs, src/app/mod.rs
- [x] Task 19.1: ОТМЕНЕНА (решение пользователя 2026-12-18: «своё накопление убрать — нет апишки, сервисов»). Без внешнего источника данных локальное накопление истории плохих слов ценности не даёт — идея закрыта до появления сервиса (см. Backlog).
- [x] Task 20 (скорректирована 2026-12-18 — без слов-матчера): Тесты досье: разбор фикстурных ответов `helix/users` (валидный профиль, лишние поля API, пустые необязательные поля), нормализация токена (префикс `oauth:`), типизированные ошибки 401/429 (тексты `HelixError`); фикстуры EventSub (`session_welcome`, `notification` suspicious_user.message с `shared_ban_channel_ids`/`types`, `notification` update, `ping`, `reconnect`/`revocation`/`keepalive`/неизвестный тип, битый JSON); карточка на мок-данных (принадлежность сообщения зрителю: по user id, fallback по логину).
  LOGGING REQUIREMENTS: как Tasks 17–19.
  Files: src/twitch/helix.rs (#[cfg(test)]), src/twitch/eventsub.rs (#[cfg(test)]), src/ui/view_models.rs (#[cfg(test)]), src/twitch/tests/fixtures/*.json

### Фаза 5: YouTube (innertube, без токена)

- [x] Task 21: Bootstrap-модуль `youtube/bootstrap.rs` (выполнена вместе с Task 1 детального плана `youtube-innertube-chat-transport.md`: модели + нормализатор входа — его Task 1): `GET youtube.com/watch?v=<id>` (+ `/{handle}/live` редирект на активный стрим), UA как у браузера, cookie `CONSENT=YES+` для EU; извлечь `ytInitialData` и `ytcfg` (`INNERTUBE_API_KEY`, `INNERTUBE_CONTEXT`); начальный continuation из `conversationBar.liveChatRenderer`. JSON из HTML доставать аккуратным сканом `{...}` (не жадный regex). Тесты на сохранённых копиях HTML (без сети).
  LOGGING REQUIREMENTS: `[youtube.bootstrap]` INFO найден continuation (videoId); DEBUG ключевые поля ytcfg (без ключей API в значении — только факт наличия); WARN не найден live_chat; ERROR ошибки сети/парсинга.
  Files: src/youtube/mod.rs, src/youtube/bootstrap.rs, src/youtube/tests/fixtures/*.html
- [x] Task 22: `YouTubeChatTransport` реализует `ChatTransport`: polling `POST youtubei/v1/live_chat/get_live_chat` (`prettyPrint=false`), sleep **ровно `timeoutMs`** из ответа; пустой `continuations` → конец стрима (Disconnected); невалидный continuation → повторный bootstrap; `addChatItemAction.liveChatTextMessageRenderer` → `ChatMessage` (автор + `message.runs[]`); суперчат/стикеры/мембершип (`liveChatPaidMessageRenderer` и др.) → системные сообщения. Тесты на фикстурных JSON.
  LOGGING REQUIREMENTS: `[youtube.chat]` INFO подключение; DEBUG batch-размер и интервал polling; WARN неизвестные renderer-типы; ERROR API-ошибки.
  Files: src/youtube/transport.rs, src/youtube/transport.rs (#[cfg(test)]), src/youtube/tests/fixtures/*.json

### Фаза 6: Kick

- [x] Task 23: Kick-модуль (выполнено без cargo feature-флага — отступление: неофициальность задокументирована в доках модуля + дата сверки 2026-12-18).
  Отступление от буквы задачи (2026-12-18, живой запуск): WAF Kick блокирует reqwest целиком (403 «Request blocked by security policy») при любом TLS-стеке (rustls/native-tls) и любых заголовках — системный curl проходит; REST-слой переведён на curl-подпроцесс (эмпирика: минимальный запрос = 200, частичный «браузерный» набор = 403). Плюс добавлены нативные эмодзи сообщений Kick (позиции + files.kick.com) и YouTube (emoji-runs с картинками) — решение пользователя «смайлики именно в сообщениях» на всех платформах.
  Отступление от буквы задачи (2026-12-18, живой запуск): WAF Kick блокирует reqwest целиком (403 «Request blocked by security policy») при любом TLS-стеке (rustls/native-tls) и любых заголовках — системный curl проходит; REST-слой переведён на curl-подпроцесс (эмпирика заголовков: минимальный запрос = 200, частичный «браузерный» = 403). Плюс добавлены нативные эмодзи сообщений Kick (позиции + files.kick.com) и YouTube (emoji-runs с картинками) — решение пользователя «смайлики именно в сообщениях» на всех платформах.
  **БЛОКИРОВКА ЧАТА (2026-12-18, вечер):** Kick перевёл чат на собственный Centrifugo-сервис `wss://websockets.kick.com/viewer/v1/connect` + авторизация `POST /v1/realtime/auth/connection {client_id}` — **оба endpoint-а блокируют не-браузерные клиенты по TLS-отпечатку** (curl → 403 на всё хоста). Старый Pusher-ключ `32cbd69e4b950bf97679` отозван на ВСЕХ кластерах (проверено 28 endpoint-ов пробником `pusher_cluster_probe`). Каналы/события не изменились (`chatrooms.<id>.v2`, `App\Events\ChatMessageEvent` — подтверждено бандлами) — transport.rs готов, стартует сразу, как доступ откроется (смена WAF, обход сообществом или фаза авторизации). До тех пор Kick в статусе «REST работает, WS заблокирован Kick-ом».: `GET kick.com/api/v2/channels/<slug>` → `chatroom.id` (реалистичный браузерный UA — API за Cloudflare); чат через Pusher-WS `wss://ws-us2.pusher.com/app/32cbd69e4b950bf97679?...` → `pusher:subscribe` `chatrooms.<id>.v2` → события `App\Events\ChatMessageEvent` / `DeleteMessageEvent` / `SubscriptionEvent` (JSON в поле `data`). Реконнект с backoff. Модуль под feature-флагом (API неофициальный). При реализации сверить: официальный публичный API Kick (`dev.kick.com`, `api.kick.com`) — не покрывает анонимное чтение чата, поэтому остаёмся на Pusher; зафиксировать дату сверки в докам модуля.
  LOGGING REQUIREMENTS: `[kick.connect]` INFO статус WS + chatroom id; DEBUG входящие события (тип); WARN смена контракта/неизвестные события; ERROR обрывы.
  Files: src/kick/mod.rs, src/kick/api.rs, src/kick/transport.rs
- [x] Task 24: Тесты Kick: парсинг фикстурных WS-событий (обычное сообщение, подписка, удаление), реконнект-логика на мок-сокете.
  LOGGING REQUIREMENTS: как Task 23.
  Files: src/kick/transport.rs (#[cfg(test)]), src/kick/tests/fixtures/*.json
- [x] Task 24.1 (новая, 2026-12-18 — исследование по запросу пользователя): Комплексное исследование API и реализаций чата в ЧУЖИХ приложениях (всё, что работает без токена):
  - **Twitch**: весь спектр без-токеных возможностей — анонимный IRC (✓ реализован), неофициальный GraphQL API сайта (gql.twitch.tv, публичный web client-id): статусы стримов, профили, badges — что даёт и что стабильно;
  - **YouTube**: innertube-спектр — чат ✓, эмодзи-runs ✓; что ещё доступно (id канала в bootstrap, детали суперчатов/ранги) — для будущих задач;
  - **Kick**: как ЧУЖИЕ приложения читают чат ПОСЛЕ миграции на Centrifugo (`wss://websockets.kick.com/viewer/v1/connect`) — Chatterino7, kick.com.py, Social Stream Ninja, свежие обёртки: рабочий обход WAF? новые эндпоинты? актуальный ключ/провайдер чата;
  - **VK Видео Live**: официальный DevAPI (dev.live.vkvideo.ru — покрывает ли чтение чата анонимно?) + как реализовано в чужих мультичатах/OBS-плагинах (например, Social Stream Ninja).
  Результат: заметки в `docs/research/api-notes.md` (платформа → что доступно → что внедряем) + фиксация выводов в этом плане.
  Итог (2026-12-19): заметки созданы. Twitch GQL — публичный Client-ID ротирован (`…wki5h1ko`, эмпирически проверен), анонимные публичные операции работают. Kick — сторонние читают чат только браузерным контекстом (DOM/Electron), для Rust-клиента ждём смену WAF (transport.rs готов). VK — DevAPI не покрывает анонимное чтение чата (hook-события без сообщений, forceAuth); чтение — неофициальный Centrifugo v2 (`/v1/ws/connect` анонимно → `wss://pubsub.live.vkvideo.ru` → `public-chat:<id>` без токена), схема подтверждена кодом vklive-message-client 5.3.2; §5 integrations.md устарела — актуализировать в Task 25.
  LOGGING REQUIREMENTS: не применимо (исследование).
  Files: docs/research/api-notes.md

### Фаза 7: VK Видео Live (экспериментально)

- [x] Task 25: Сначала исследование **официального DevAPI** (`dev.live.vkvideo.ru/docs/index` — публичное API VK Видео Live, появилось недавно; покрывает ли чтение чата — проверить на момент реализации, заметки в `docs/research/vk-live-chat-api.md`). Затем транспорт: официальный API, если покрывает чтение; иначе неофициальная схема из `docs/integrations.md` §5 (WS-адрес и `chatToken` из конфига страницы `live.vkplay.ru/<channel>/`, протокол `hello`/`message`/`subscribe`). Маппинг → `ChatEvent`. Модуль под feature-флагом, пометка «экспериментальный» в коде.
  LOGGING REQUIREMENTS: `[vk.connect]` INFO статус; DEBUG события; ERROR обрывы + WARN смена контракта.
  Files: src/vk/mod.rs, src/vk/transport.rs, docs/research/vk-live-chat-api.md
  Итог (2026-12-19): DevAPI исследован — анонимного чтения чата не даёт (hook-события без сообщений, forceAuth); транспорт реализован по неофициальной схеме Centrifugo v2 (справочник docs/research/vk-live-chat-api.md, источники — vklive-message-client 5.3.2 + эмпирика REST). Отступление от буквы задачи (по прецеденту Task 23): без cargo feature-флага — неофициальность задокументирована в коде модуля и доках; wiring в transport_factory добавлен (src/ui/main.rs, src/main.rs). Верификация: cargo build/test зелёные, clippy по src/vk 0 предупреждений; REST-эндпоинты проверены живыми запросами (/v1/blog/<channel> → publicWebSocketChannel, /v1/ws/connect → token анонимно).
- [x] Task 26: Тесты VK: парсинг фикстурных событий; отключаемые по флагу, чтобы нестабильный контракт не ломал CI.
  LOGGING REQUIREMENTS: как Task 25.
  Files: src/vk/transport.rs (#[cfg(test)])
  Итог (2026-12-19): 3 теста на фикстурах (маппинг блоков/автора, отбраковка приватных, пропуск неизвестных блоков). Отступление: cargo-флаг не введён — тесты полностью офлайновые (фикстуры без сети), CI по построению не ломают (прецедент Task 23). cargo test: 106 passed.

### Фаза 8: Документация (обязательный чекпоинт /aif-docs)

## Backlog (после MVP)

- Плохие слова (накопление истории или фильтр чата) — вернуть, только если появится легальный источник данных; локальное накопление отклонено пользователем 2026-12-18 («нет апишки, сервисов»).
- Счётчик «забанен в N ваших каналах» через Helix `moderation/banned` (метод готов в `twitch/helix.rs`, Task 17) — отклонён пользователем 2026-12-17 («в моем канале никак не связан»), вернуть по запросу.

- [x] Task 27: Документация: (1) README.md — что это, сборка/запуск, `RUST_LOG`, настройка токенов платформ (только переменные окружения/файлы 0600, без реальных токенов); (2) **свести доки с кодом**: `docs/ui.md` и `docs/src-reference.md` переписать под фактически реализованные модули (сейчас они описывают несуществующий UI — см. Requirements Reconciliation); `docs/how-it-works.md` обновить (переход на tracing-subscriber, новые модули); (3) `docs/integrations.md` — актуализировать статусы: YouTube innertube как основной путь, Kick — официальный API появился (дата сверки), VK — официальный DevAPI (результат исследования Task 25), eblo.id — нельзя по ToS; (4) проверить `docs/gpui-kit.md` на актуальность после реализации.
  LOGGING REQUIREMENTS: не применимо (документация).
  Files: README.md, docs/ui.md, docs/src-reference.md, docs/how-it-works.md, docs/integrations.md, docs/gpui-kit.md
  Итог (2026-12-19): README создан (лендинг: сборка/запуск, RUST_LOG, токены 0600, ссылки); ui.md переписан под фактический UI (карточка зрителя, отмена подключения, все 4 адаптера в фабрике, Helix-токен в настройках); src-reference.md переписан по всем 39 файлам src/ (включая emotes/twitch-helix-eventsub/youtube/kick/vk); integrations.md — статусы Kick (curl/WAF/WS-блокировка) и VK (Centrifugo v2, DevAPI отклонён); how-it-works.md — FAQ README; gpui-kit.md — пометка о миграции на 1.0 (API-факты подтверждены кодом); AGENTS.md — README/ресёрч в таблице доков, vk в дереве и точках входа.

## Commit Plan

> Примечание (2026-12-11): Commits 1–2 выполнены объединённым коммитом
> `6c55237` "feat: multichat foundation with twitch transport and chat UI"
> — файлы фаз пересекались (src/main.rs, Cargo.toml), сплит хунками
> признан нецелесообразным (решение пользователя). Вошли также UX-раунды
> вне групп плана: состояния LinkState, уведомления, TitleBar, темы и
> настройки, режим «только чат», переписанные docs/. Следующие группы —
> Commit 3 и далее — идут по плану.

- **Commit 1** (после задач 1–5): "feat: app skeleton, chat domain models and transport port"
- **Commit 2** (после задач 6–10): "docs: gpui-kit api reference; feat: twitch transport, hub and chat UI"
- **Commit 3** (после задач 11–16, включая 15.1–15.7): "feat: custom emotes via BTTV, 7TV and FFZ"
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
5. **Чат-UX**: подсветка упоминаний (@ник), мерж последовательных сообщений одного автора, суперчат с акцентом, закреплённые сообщения, поиск/фильтр, уведомления о стримах; активное состояние вкладок — на самой кнопке (Button с состоянием «активная», вместо убранного подчёркивания — решение пользователя 2026-12-12).
6. **Модерация**: кнопки timeout/ban из карточки зрителя (после авторизации), фильтр плохих слов локальным словарём (официальной замены «списку плохих слов» eblo.id нет — только свои словари + suspicious-статусы).
7. **Статистика**: счётчик активных зрителей по платформам, топ-чатеры сессии, экспорт логов.

## Источники исследования (2026-12-11)

- API платформ и смайлов: `docs/integrations.md` (коммит `7443aca`, веб-исследование 2026-12-08).
- Kick: официальный публичный API — `dev.kick.com`, `api.kick.com/swagger/index.html`, `github.com/KickEngineering/KickDevDocs` (SearXNG, 2026-12-11).
- VK: официальный DevAPI VK Видео Live — `dev.live.vkvideo.ru`, habr.com/ru/news/894268 (SearXNG, 2026-12-11).
- gpui-kit: Context7 `/longbridge/gpui-kit` (актуальные доки: README, website/docs, skills/references; bootstrap, img/Input/Theme/async-паттерны, 2026-12-11).
- eblo.id ToS §11 (запрет сторонних клиентов) — веб-поиск 2026-12-08, `chat.eblo.id/chatterino/legal`.
