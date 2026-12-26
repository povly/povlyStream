# Референс исходников — каждый файл `src/` по элементам

> Соответствует коду на **2026-12-26** (после включения всех платформ и OBS-оверлея). Потоки и
> архитектура — `docs/ui.md` (§6 «Как работает подключение»), запуск/сборка —
> `docs/how-it-works.md`, внешние API — `docs/integrations.md`.

```
src/
├── main.rs                — точка входа
├── app/mod.rs             — Composition Root: глобалы (tokio, HTTP-клиенты, хаб, emotes, Helix), окно
├── chat/                  — платформо-независимое ядро чата
│   ├── models.rs          — домен: Platform, Author, ChatMessage/MessageParts, NativeEmote, ChatEvent
│   ├── transport.rs       — порт ChatTransport + TransportError + MockTransport
│   └── hub.rs             — хаб: актор на связь, backoff
├── state/mod.rs           — AppState (сообщения + связи + suspicious), ChatMessageView
├── twitch/                — адаптер Twitch: IRC + Helix + EventSub
│   ├── transport.rs       — TwitchIrcTransport (крейт twitch-irc)
│   ├── helix.rs           — HelixClient (досье), HelixCredentials (файл 0600)
│   └── eventsub.rs        — EventSubClient (WS), suspicious-статусы
├── youtube/               — адаптер YouTube (innertube, без токена)
│   ├── bootstrap.rs       — GET страницы → ytInitialData/ytcfg → continuation
│   ├── models.rs          — serde-модели innertube + нормализация ввода
│   └── transport.rs       — polling get_live_chat, пейсинг timeoutMs
├── kick/                  — адаптер Kick (REST + Centrifugo-WS, гостевой токен)
│   ├── api.rs             — KickApi: REST через системный curl (WAF), TTL-кеш channel_ids
│   ├── realtime.rs        — KickRealtimeApi: WS-URL + guest-JWT
│   └── transport.rs       — Centrifugo-подписка chatrooms.<id>.v2
├── vk/                    — адаптер VK Видео Live
│   └── transport.rs       — Centrifugo v2: /ws/connect → public-chat:<id>
├── emotes/                — смайлы BTTV/7TV/FFZ + токенизация
│   ├── models.rs          — Emote, EmoteSet, EmoteScope
│   ├── provider.rs        — порт EmoteProvider
│   ├── bttv.rs / seventv.rs / ffz.rs — провайдеры
│   ├── http_util.rs       — общие GET-хелперы провайдеров (ретраи транзиентных сбоев)
│   ├── cache.rs           — двухуровневый кеш (память + диск, TTL)
│   ├── images.rs          — дисковый кеш картинок, дедупликация загрузок (InFlightGuard)
│   └── tokenize.rs        — EmoteDictionary → MessageSegment (смайлы в тексте)
├── overlay/               — OBS-оверлей: HTTP+WS-сервер, редактор, пресеты тем
│   ├── models.rs          — OverlayStyle/OverlayPrefs/OverlayPreset + ThemePalette
│   ├── prefs.rs           — толерантный IO overlay.json
│   ├── presets.rs         — встроенные пресеты + каталог пользователя (bootstrap)
│   └── server.rs          — axum: /overlay /editor /ws /api/*, бейджи-прокси
├── infrastructure/
│   ├── logging.rs         — tracing-subscriber + мост log→tracing, переключатель на лету, ротация
│   ├── http_client.rs     — мост gpui http_client → reqwest
│   ├── http.rs            — общие UA/таймауты + client_builder (единые HTTP-клиенты)
│   ├── paths.rs           — APP_ID + каталоги конфига/кеша/данных (единая точка)
│   ├── config.rs          — read_json/write_json_atomic: общий IO JSON-конфигов
│   ├── ws.rs              — конфиг tungstenite (капы буферов, Task 2 память) + watchdog-чтение кадров WS (vk/goodgame)
│   ├── malloc_tune.rs     — (linux-gnu) авто-тюнинг glibc malloc: THP/арены/trim
│   ├── updater.rs         — установка обновлений (стриминг чанками, откат бинарника)
│   └── update_check.rs / opener.rs / process.rs
└── ui/
    ├── main.rs            — корневой view BaseRender: сайдбар, вкладки, чат
    ├── platforms.rs       — реэкспорт Platform + цвета/подсказки + LinkState
    ├── view_models.rs     — Tab (вкладки), CardHistoryEntry, принадлежность зрителю
    ├── views/chat_panel.rs — рендер списка сообщений
    ├── views/user_card.rs — карточка зрителя (досье)
    ├── preferences.rs     — настройки чата (chat.json): фильтр ботов + бюджеты кешей
    ├── settings.rs        — окно настроек: темы, фильтр ботов, бюджеты кешей, живая диагностика
    ├── locale.rs          — локализация (language.json), общая кнопка EN⇄RU шапок
    └── theme.rs           — хелперы ThemeRegistry
```
Фикстуры тестов — `src/<модуль>/tests/fixtures/` (у всех адаптеров и emotes).

---

## `src/main.rs` — точка входа

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `mod app/chat/emotes/infrastructure/kick/overlay/state/twitch/ui/vk` | объявления модулей | модуль без `mod` компилятор молча игнорирует |
| `infrastructure::logging::init()` | лог-бэкенд до окна | gpui пишет в `log` — ранние ошибки не теряются |
| `app::run()` | Composition Root | конкретные типы — только здесь |

## `src/app/mod.rs` — Composition Root

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `TokioGlobal(Runtime)` | GPUI-глобал с tokio-рантаймом; воркеры — `POVLY_TOKIO_WORKERS` (1..=64) или `clamp(ядра, 2..=4)` | дроп рантайма убил бы задачи хаба; десктопному чату не нужны воркеры на каждое ядро — свободные ядра рендеру и ОС |
| `HttpGlobal { app, browser }` | два общих reqwest-клиента, собранных один раз в `run()`: `app` — UA приложения (gpui-картинки, Helix, YouTube, смайлы, апдейтер), `browser` — браузерный UA (Kick realtime, VK, GoodGame API) | один TLS-контекст на процесс; фабрика соединений и адаптеры берут дешёвые клоны, каждый reconnect не собирает клиент заново |
| TLS-провайдер ring (`install_default`) | устанавливается один раз до первой сборки HTTP-клиента | reqwest на `rustls-no-provider` требует установленного провайдера; ring без aws-lc-sys (C/asm) — заметно меньше бинарь |
| `preferences::apply_cache_budgets(cx, …)` | бюджеты кешей из chat.json при старте: override бюджета декодированных кадров движка (vendor-патч image_cache) + чистка дискового кеша картинок | дефолты chat.json = прежние константы — поведение без настроек не меняется; смена настройки применяется на лету (settings.rs) |
| `HubGlobal { hub: Mutex<ChatHub> }` | глобальный хаб | UI зовёт через `handle.block_on` (только спавн-операции) |
| `EmoteGlobal` / `emote_global(&shared_http)` | кеш + провайдеры смайлов на общем клиенте | один reqwest на gpui-картинки, провайдеры и диск |
| `HelixGlobal { http, credentials: RwLock<Option<Arc<HelixCredentials>>> }` | учётные данные досье | `None` — деградация карточки до локальной истории; замена из окна настроек подхватывается за тик |
| `spawn_helix_controller(cx)` | фоновая задача досье | подписка EventSub по узнанным каналам, pump suspicious |
| `mpsc::channel(256)` | поток ChatEvent: хаб → UI | сеть не блокируется медленным UI |
| `BaseRender::new(event_rx, window_handle, cx)` | корневой view | pump + хендл для toast из pump |

## `src/chat/models.rs` — домен

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `Platform` (Twitch/YouTube/Kick/VkLive) | единственный enum платформ; `label` (&'static str для UI/локалей) + `FromStr` («vk», «vkplay» → VkLive, Ф8.1) + `Display` (= `label`) | UI реэкспортит; два enum'а = вечные маппинги; разбор — стандартный трейт вместо метода `from_label`, форматирование — `Display` вместо ручного `format!` |
| `MAX_MESSAGE_LEN = 500`, `MessageError` | Empty / TooLong / UnknownPlatform | самый строгий лимит; unicode по символам |
| `ChatMessage::new(...)` + `with_channel_id`/`with_channel` | единственный конструктор с инвариантами; channel_id платформенный (ключ канальных наборов смайлов), `with_channel` — логин канала | правила в модели, не в адаптерах |
| `MessageParts` + `From<ChatMessage>` (односторонний) | разборка owned-сообщения на поля для `state::apply`: перенос move'ом вместо клонов ~6–8 значений (badges.clone, to_vec) | обратной конверсии `From<MessageParts>` нет намеренно — она обходила бы валидацию `ChatMessage::new`; поля `ChatMessage` приватные, геттеры — `cfg_attr(not(test))`; `Debug` derive — консистентность доменных структур (поля не секретны, Ф8.2) |
| `parse_hex_color` / `badge_cache_id` / `fnv1a` | hex-строка → u32 (цвет ника); id файла кеша из URL бейджа (uuid-сегмент пути, VK-квери отсекается, неожиданный формат — детерминированный FNV-1a) | считается один раз при создании `BadgeImage`/вьюхи, не на каждый кадр (без него все VK-бейджи делили один файл кеша) |
| `NativeEmote { id, start, end, urls }` + `with_url`/`with_url_at` | родной смайл в тексте; `urls` — прямые ссылки по масштабам `1x..=3x` для платформ без CDN-шаблона (YouTube emoji-runs, Kick; VK — small/medium/large = 28/56/112 px, смена 2026-12-24: рендер строки берёт 2x, тултип — лучший; кривой масштаб — WARN и пропуск) | решение 2026-12-18: смайлы в сообщениях всех платформ; качество VK-смайлов (репорт «мыльные» 2026-12-24) |
| `ChatMessage::with_id` | платформенный id сообщения (Twitch msg-id, Kick uuid, YouTube renderer id) | ключ реальных удалений (Task 17/20) |
| `ReplyContext` + `ChatMessage::with_reply` | цитата ответа (запрос 2026-12-24 «ответ на кого-то как на твиче»): ник автора + текст родителя (≤120 символов) или маркер deleted; рендер — приглушённая строка над текстом, как в веб-чате VK | VK несёт `parent` (v1 — форма `message`, v8 — `chatMessageSend.message`); удалённый родитель — `isDeleted` → локализованное «Сообщение удалено» |
| `Author` (`display_name()`, `is_moderator()`) | богатая модель автора | бейджи/цвет приходят из адаптеров |
| `Badge { kind, version, months, image }` / `BadgeImage` | бейдж автора: тип + версия тега (`subscriber/12` — тиры сабов 1–24) + накопленные месяцы подписки (`badge-info`, они расходятся с версией картинки — фикс 2026-12-22) + картинка/тултип; `BadgeImage.cache_id` — id файла кеша из URL | Task 18: rich-структура вместо плоского enum; тултип саба — месяцы из badge-info; cache_id — ключ дискового кеша картинок бейджей |
| `BadgeSet`/`BadgeVersion`, `resolve_badge_image` | наборы бейджей платформы (Helix `chat/badges/*`); резолв: канальные перекрывают глобальные, точная версия — иначе первая | чистая функция — тесты без сети |
| `BadgeKind::set_name()` / `Display` | каноническое имя набора (`set_id` Helix; у `Other` — сам payload); `Display` = `set_name` (Ф8.2) — строки для логов не собираются вручную | строки в `Other(...)` кладут адаптеры как данные платформы (`gg-{icon}`, `level-{N}`) — это payload, а не форматирование |
| `ChatEvent` | Message / System (+ `accent`) / Connected / Disconnected / `MessageDeleted` / `PlatformStatus` / `SuperChat` / `Ended` | lifecycle синтезирует хаб; SuperChat (Task 20) — структурированная сумма с цветом уровня YouTube; `Ended` — терминальный сигнал транспорта (стрим завершён платформой), хаб закрывает связь без переподключения |

## `src/chat/transport.rs` — порт

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `trait ChatTransport` (`connect`/`disconnect`/`send`/`next_event`) | порт; `send` → `Unsupported` до фазы авторизации | DIP; `next_event` блокируется — только из tokio-задачи |
| `TransportError` | Unsupported / NotConnected / AlreadyConnected / Connection | типизированные ошибки адаптеров |
| `next_event → None` | поток завершён | хаб перезапускает связь с backoff |
| `next_event → Ended` | терминальное событие перед `None` (стрим завершён платформой) | содержательный конец стрима: хаб завершает связь **без** переподключения (фабрика не вызывается); `Connected`/`Disconnected` по-прежнему синтезирует хаб |
| `MockTransport` | мок-скрипт для тестов | тесты без сети |

## `src/chat/hub.rs` — хаб

Актор на связь: задача-владелец транспорта `select`-ит команды (Send/Disconnect) и
`next_event`. `Connected/Disconnected` синтезирует хаб (парность гарантируется);
обрыв/неудачный connect → backoff (1 c → ×2 → 30 c, `Backoff::test` — 10 мс в тестах).
Исключение — `Ended` (стрим завершён платформой): терминальное событие форвардится
в UI, за ним парный `Disconnected`, связь закрывается без переподключения.
`handle_cmd_while_offline` — Disconnect в offline-фазе не теряется. События идут в UI
через `try_send`: заполненный буфер канала — WARN и дроп события (медленный UI не
блокирует сетевые задачи), закрытый приёмник — завершение задачи. Ключ связи
`ConnectionKey` печатается через `Display` (`twitch#канал`, Ф8.1) — метод `label()`
с ручным `format!` убран: логи форматируют `{key}` без аллокации, ошибки хаба берут
`key.to_string()`. Подробная схема — `docs/ui.md` §6.

## `src/twitch/` — Twitch (IRC + Helix + EventSub)

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `transport.rs::TwitchIrcTransport` | анонимный вход (`ClientConfig::default()`), `server_message_to_event`: Privmsg → модель (с id сообщения и бейджами из тега), Notice/UserNotice → System, `ClearMsg` → MessageDeleted, служебные IRC — тихо; **реплай** — теги `reply-parent-*` → `ReplyContext` (цитата над текстом + клик к родителю, запрос 2026-12-24 «везде как в VK») | чтение без токена; twitch-irc 6.2 парсит CLEARMSG в отдельный вариант (Task 21), строгие теги учтены в фикстурах; `reply_parent` приходит готовым |
| `helix.rs::HelixClient` | `users`/`me`, `global/channel_chat_badges` (Task 18), `moderation/banned` (метод готов, вызов — фаза авторизации) | досье зрителя и бейджи; Bearer из `HelixCredentials` |
| `helix.rs::HelixCredentials::load()/save()` | токен в файле 0600 | безопасность токенов (integrations §9) |
| `eventsub.rs::EventSubClient` | WS `eventsub.wss.twitch.tv`: welcome/ping/keepalive, подписки каналов; подключение с таймаутом (`connect_ws_with_timeout` — зависание DNS/TLS не подвешивает контроллер досье); доставка статусов — `deliver_status`: закрытый приёмник канала завершает сессию (контроллер пересобирает подписки) | suspicious-статусы (low-trust, баны в связанных каналах) |
| `eventsub.rs::SuspiciousStatus` | `user_id`/`user_login`/`shared_ban_channels` | ключ карты `AppState::suspicious` |

## `src/youtube/` — YouTube (innertube)

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `bootstrap.rs::bootstrap(target, http)` | GET `watch?v=` или `/@handle/live`; скан `ytInitialData`/`ytcfg` подсчётом скобок (не жадный regex); cookie `CONSENT=YES+` | без токена; лимит тела 16 МБ |
| `models.rs::normalize_input` → `FromStr for YoutubeTarget` | video id (11 симв.) / `@хэндл` / URL → `YoutubeTarget`; `normalize_input` — инфаллибельная обёртка над `from_str` (`Err = Infallible`, Ф8.2), транспорт принимает `&str` без смены контракта | три формы ввода пользователя; разбор — стандартный трейт |
| `Ytcfg` — ручной `Debug` | derive снят: в `{:?}` `api_key` маскируется (`<redacted>`) | Task 21: значение API-ключа никогда не логируется — даже выводом всей структуры |
| `models.rs` (renderer'ы) | `LiveChatTextMessageRenderer` (+header-форма), PaidMessage/PaidSticker/Membership — `#[serde(default)]`; `id` renderer'а + `authorBadges`/`badges` (Task 20); `actions[]` разбираются поэлементно — незнакомая форма действия даёт WARN и пропуск, а не смерть страницы (урок 2026-12-22: строковый `tooltip` бейджа ронял разбор и гонял связь по кругу) | неполные ответы не роняют парсер; бейджи → доменный `Badge` |
| `transport.rs::YouTubeChatTransport` | polling `get_live_chat`, пауза **ровно `timeoutMs`** (дедлайн между `next_event`); суперчат/стикер → `SuperChat` (сумма + цвет уровня `superchat_color`), мембершип → System; пустой `continuations` → `Ended` затем `None` (без переподключения); временные ошибки poll — in-place retry (`RetryPolicy` 1с/2с/4с, бюджет 3), невалидный токен → re-bootstrap (лимит 3 подряд, пауза после = последний `timeoutMs`); события страницы собираются `page_events` с дедупом `seen_new` — повторные id после re-bootstrap не дублируют сообщения; кириллица + битая emoji-аннотация (пустой emojiId при живой картинке) не паникуют — аннотация отбраковывается целиком; общий HTTP-клиент фабрики (`with_client`) вместо сборки на каждый reconnect | темпом управляет сервер YouTube; обрыв сети переживается без «переподключено» в UI |

## `src/kick/` — Kick

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `api.rs::KickApi` | `channel_ids` + `channel_profile` (`GET /api/v2/channels/<slug>`: аватар, followers, livestream); **через системный curl** (`tokio::process`, флаг `CREATE_NO_WINDOW` — без вспышки консоли на Windows); `channel_ids` кешируется с TTL 10 мин — реконнект-бэкофф не дёргает curl на каждую попытку, 404 инвалидирует; общий хвост запросов — `curl_status_body` | WAF Kick блокирует reqwest на kick.com по TLS-отпечатку (эмпирика 2026-12-18/19); `KickApi` — дешёвый клон (кеш за `Arc<Mutex>`): фабрика создаёт один экземпляр на все соединения и реконнекты |
| `realtime.rs::KickRealtimeApi` | `resolve_connection` (WS-URL) + `guest_token` (JWT 45 мин) — `web.kick.com/api/v1/realtime/*`; reqwest-основной (общий браузерный клиент, `with_client`), curl-fallback (с `CREATE_NO_WINDOW`); uuid client_id без зависимостей; JWT не логируется | web.kick.com reqwest пропускает (проба 2026-12-19); full-протокол — `docs/research/api-notes.md` |
| `transport.rs::KickChatTransport` | Centrifugo-WS: connect/subscribe `chatrooms.<id>.v2` (fatal) + `channel.<id>` (live) + `chatroom_<id>` (подарки/награды) — подписка фида единым `subscribe_feed` (fatal-фид валидит подключение, отказ лояльного фида не роняет чат; публикации до ack — в `pending`), ping `{}`↔`{}`, refresh JWT, коды закрытия; `ChatMessageEvent`/`MessageDeleted`/`Subscription`/`UserBanned` + подарки/пины → System с акцентом (lenient-парсеры); emote-токены `[emote:<id>:<name>]` → `fullsize`; Origin+UA на handshake | гостевой протокол без аккаунта (KICK.md §6.1, живая проба 2026-12-19); native-tls для WS (kickterino); TLS-коннектор — один на процесс (`OnceLock`) |

## `src/vk/` — VK Видео Live

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `transport.rs::VkChatTransport` | `/v1/blog/<ch>` → `publicWebSocketChannel` (числовой хвост) → `/v1/ws/connect` (анонимно) → WS `pubsub.live.vkvideo.ru` (Origin) → `connect` → `subscribe public-chat:<id>`; REST — общий браузерный клиент из Composition Root (`with_client`), UA — X11-вариант Chromium на каждом запросе (осознанное отличие от общего `BROWSER_UA`: Windows-вариант на 403-поведение VK не проверялся — не менять без пробы); фид-сверка 2026-12-19 | официальный DevAPI анонимного чтения не даёт (Task 25); протокол — `docs/research/vk-live-chat-api.md` |
| `wait_method_reply` (хендшейк) | connect → `connect{token}` → ack с таймаутом кадра (`HANDSHAKE_FRAME_TIMEOUT` 15 c); публикации, прилетевшие до ack, буферизуются в `pending` — не выбрасываются | молчащий сервер больше не вешает подключение навсегда; фид стартует сразу после subscribe — первые реплики не теряются |
| `next_frame_with_watchdog` (из `infrastructure::ws`) | чтение кадра с watchdog неактивности: тишина 90 c — `Timeout`, WARN и `None` (реконнект на хабе); общий хелпер vk/goodgame | Centrifugo пингует пустыми кадрами регулярно — тишина означает мёртвый сокет (NAT timeout, тихий обрыв) |
| `finish_message` | общий хвост разбора v1/v8: `Author` + бейджи + ReplyContext → `ChatEvent::Message` | единая точка маппинга — v1 и v8 не расходятся в авторе/цитате |
| `handle_event` | разбор `push.pub.data` по `type` (message/message_v8/stream_*/прочие); дедуп v1+v8 по id; вынесен из `next_event` для юнит-тестов без живого WS | одна реплика приходит дважды (v1 + v8) — вторая копия отбрасывается |
| `seen_new` / `seen_forget` | дедуп: пометка id до разбора; **откат при serde-ошибке** (репорт 2026-12-24 «не все сообщения приходят»: упавший v1-парсинг «съедал» id — v8-реплика той же реплики уходила как «дубликат», сообщение терялось целиком). Откат только на serde-ошибке: осознанная отбраковка маппингом (приватные, пустой текст) остаётся липкой — реплика в другом формате не воскрешает спрятанное; кадр дампится в WARN для диагностики контракта | дедуп помечает до разбора — без отката смена контракта теряла сообщения массово (20 из 24 живых кадров 2026-12-24) |
| `VkRole` (untagged Str/Obj) + `vk_badges` | роли автора: строки старого контракта и объекты нового (v1 `{name, priority, urls}`, v8 `{title, priority, image}`); owner/moderator — булевы поля автора (`isOwner`/`isChatModerator`/`isChannelModerator`) как псевдо-роли; бейджи и роли несут **иконки** (medium → BadgeImage, тултип — имя) — значки перед ником, как в веб-чате VK (порядок: бейджи, затем роли) | смена контракта 2026-12-24: роли были `["owner"]`, стали объектами; `Vec<String>` падал с `invalid type: map, expected a string`; иконки — запрос « insignia перед ником» |
| Ответы (`parent` → `ReplyContext`) | реплай VK: `parent` — полный payload родителя (v1 — форма `message`, v8 — `chatMessageSend.message`) → цитата «↩ @автор: текст» над ответом (рендер chat_panel); удалённый родитель (`isDeleted`) — «Сообщение удалено» | запрос 2026-12-24 «не видно, что это ответ на кого-то — как на твиче»; в живой пробе 16 из 24 сообщений — реплаи |
| `render_blocks` / `decode_content` | text → текст (content бывает JSON-массив-строкой — lenient-декод), smile → `:имя:` + NativeEmote со всеми масштабами (small/medium/large = 1x/2x/3x, ключ кеша — uuid смайла), mention → `@ник`, link → content/url; неизвестные блоки — DEBUG | живые сообщения 2026-12-19 шлют массив-строку; смайлы VK — репорт «мыльные» 2026-12-24 |
| `map_message_v8` / `VkMessageV8Data` | новый формат `message_v8` (`chatMessageSend.message.textData`) → тот же `ChatEvent::Message`; v8-смайл — код в `fullName`/`baseName` (поля `name` нет), анимированные — webp | сервер шлёт оба формата параллельно; фикс-дрифт 2026-12-19; контракт смайлов 2026-12-24 |
| ping/pong | пустые кадры `{}` в обе стороны | конвенция Centrifugo v2 |

## `src/goodgame/` — GoodGame (WS v2, гость)

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `api.rs::resolve_channel` | `GET getchannelstatus?id=<key>` → XML `<stream_id>` (числовой id для join); **пустой `<root/>`** → `ChannelNotFound` | `/api/4/channel/<key>` → 404 (проба 2026-12-25); парсинг тега — без новых зависимостей; WAF нет — обычный reqwest (в отличие от Kick) |
| `models.rs::Frame` (конверт `{type, data}`) | двухступенчатый разбор кадров: конверт → точечный `data`; `Flag` (`1|true`) и `JsonId` (число|строка) — толерантные обёртки | GG непоследователен в типах между кадрами; неизвестные типы — WARN «смена контракта», поток не рвём |
| `transport.rs::handshake` | `welcome {protocolVersion: 2}` → `join {channel_id}` → `success_join` (`channel_key` — каноническое имя); кадры до подтверждения — в `pending`; после подтверждения события ремапятся на канонический канал (`remap_pending_channel` — иначе pending-события уходили с вводным `key` в несуществующую вкладку); таймаут WS-подключения `CONNECT_TIMEOUT` 15 c — зависание DNS/TLS не подвешивает «подключается…» | гость readonly, auth не нужен; Origin не проверяется (проба), UA браузерный |
| `GoodGameChatTransport::with_api` / `GoodGameApi::with_client` | API-клиент на общем браузерном клиенте инъецируется транспорту (`with_api`), по одному экземпляру на все соединения | каждый reconnect не собирает новый клиент; REST-резолв — один на все соединения |
| `transport.rs::next_event` (watchdog 90 c) | `message` → `ChatEvent::Message`; `error` → System; `channel_counters` — keepalive-активность; Close/таймаут → `None` (реконнект на хабе) | сервер сам держит соединение счётчиками — клиентский ping не нужен (проба 2026-12-25) |
| `status_color` / `author_badges` | `color` v2 — имя статуса → своя палитра (premium→золото и т.д.), фолбэк — `user_rights`; бейджи: права 10/20/30+/50, `premium`, `staff` | v2 отдаёт имена, не hex; права GG: casual 0 / stream_moder 10 / streamer 20 / moderator 30 / smoderator 40 / admin 50 |
| `tests/` (4 фикстуры живых проб) | welcome/message/success_join/error + тесты маппинга, цветов, бейджей, normalize | паттерн `kick/tests/fixtures` |
## `src/emotes/` — смайлы

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `provider.rs::EmoteProvider` | порт: глобальный + канальный наборы | BTTV/7TV/FFZ взаимозаменяемы |
| `bttv.rs / seventv.rs / ffz.rs / goodgame.rs` | провайдеры (`new()` + `with_client`); канальный 404 — **пустой набор** (`fetch_json_optional`), не ERROR; GG — `global.json` один раз (OnceCell), коды **в двоеточиях** `:имя:` (проба 2026-12-25: 11/11), масштабы img/img_big/img_gif, канальный ключ — числовой channel_id GG | общий HTTP-клиент из Composition Root; у канала без смайлов BTTV/FFZ 404 спамил ERROR и дёргал сеть на каждое сообщение (репорт 2026-12-24); двоеточия GG исключают коллизии кодов с BTTV/7TV/FFZ |
| `http_util.rs::get_json` / `get_json_optional` | общие GET-хелперы провайдеров: JSON и `Option<JSON>` (404 — штатное отсутствие канала, без ERROR); транзиентные сбои (обрыв соединения/тела, декод, 5xx) ретраятся — 3 попытки с паузой 400 мс × номер попытки | копия паттерна была в каждом провайдере; VK CDN рвёт keep-alive — один сбой не должен уводить набор в ошибку |
| `cache.rs::EmoteCache` | двухуровневый кеш (память LRU + диск, TTL); `memory_entries()` — число записей памяти (живая диагностика в настройках) | CPU/RAM-оптимизация — `docs/emotes.md` |
| `images.rs` | дисковый кеш картинок; дедупликация одновременных загрузок (`Started`/`Pending`) — RAII-гвард `InFlightGuard` уезжает в задачу-загрузчик: паника/отмена будущего снимают URL из in-flight деструктором (вечный скелетон невозможен); запись файла — `spawn_blocking` (tokio-воркер не блокируется); кеш подтверждённых путей — stat на кадр заменён lookup'ом множества (инвалидация при чистке); негативный кеш упавших URL с экспоненциальным backoff 60 c → 10 мин (Task 6) и потолком 1024 записей; лимит тела 16 МБ чанками (Task 7); eviction диска — бюджет из chat.json (`diskCacheMb`, дефолт 512 МБ) по mtime (Task 9); **ретрай транзиентных сбоев на месте** (обрыв соединения/тела, 5xx — VK CDN рвёт keep-alive; репорт 2026-12-24: один сбой уводил бейджи в негативный кеш на минуту) | упавший URL не дёргает сеть каждый кадр; сломанный CDN не всплеснет RAM и не раздуёт карту неудач; сетевой моргает — ретрай, не негативный кеш |
| `tokenize.rs::EmoteDictionary → segment_with_native` | текст → сегменты с смайлами (позиции); аннотация с URL-масштабами (VK small/medium/large) → `Emote` со всеми масштабами, без URL — CDN-шаблон Twitch (1.0–3.0) | рендер подставляет `img()`; строка берёт `url(2)`, тултип — `best_url` |

## `src/overlay/` — OBS-оверлей

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `models.rs::OverlayStyle` | стиль страницы: шрифт (10 пресетов), размер, тема, акценты, порядок, лимит, авто-скрытие, `hide_bots` (паритет с приложением, план goodgame-chat C1), масштаб смайлов, бейджи, анимация, фон чата, `app_theme` | согласованный набор v1; санитизация зажимает значения с WARN — файл не роняет запуск |
| `models.rs::OverlayReply` + `reply` в `OverlayMessage` | цитата ответа в payload (зеркало `ReplyContext`): автор/текст/удалён + готовая локаль «Сообщение удалено» + `parent_id` для клик-скролла | реплаи уже были в `ChatMessageView` (VK), но `from_view` их терял — пользователь: «в чате есть реплай, а в OBS-чате нет» (план C2) |
| `models.rs::ThemePalette` (builtin_dark/light) | палитра страницы: background/foreground/muted/border/accent | приоритет — палитра темы приложения (`app_theme`), фолбэк — встроенные схемы |
| `prefs.rs` | `overlay.json` толерантно (нет файла/битый JSON → дефолты); IO — общий `infrastructure::config` (read_json/write_json_atomic); `save` пропускает перезапись, если конфиг не изменился (старт не трогает mtime файла); `preset_name` — последний пресет | паттерн `ui/preferences.rs`: предпочтения пользователя не роняют запуск |
| `presets.rs` | 4 встроенных пресета (dark-classic/light/neon/compact) + каталог пользователя (сохранение — атомарная запись); bootstrap копирует только отсутствующие | паттерн `ui/theme.rs`: правки пользователя обновления не затирают |
| `server.rs::router` (axum) | `/overlay`, `/editor`, `/assets/*`, `/badge/{role}` (прокси глобальных бейджей Twitch, allowlist), `/cache-images/*` (реальные смайлы из кеша), `/api/prefs|presets|themes|theme-palette|preview-emotes|health` | страница и редактор обслуживаются самим приложением; bind только 127.0.0.1 |
| `server.rs::OverlayEvent/OverlayPush` | шина из UI-pump: Message/Status/Deleted → страницы; Init (снапшот истории + палитра + статусы) / Style-push (живое обновление без перезагрузки) / Delete; толчки WS-клиентам — готовые JSON-строки (`Arc<str>`): сериализация один раз в насосе, без подписчиков OverlayMessage не строится | нормализация одна — в `AppState::apply`; сервер потребляет готовые вьюхи |
| `server.rs::apply_from_global` | сохранение конфига + остановка старого + спавн нового сервера | один путь запуска/рестарта из старта приложения и настроек |
| `OverlayGlobal` | статус, shutdown, шина, entity `OverlayPrefs`, `OverlayPaths` | настройки управляют сервером через глобал |

## `src/state/mod.rs` — состояние приложения

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `ChatMessageView` | строка UI: платформа, канал, автор, `author_login`/`author_id` (досье), `color` + `nick_color` (hex разобран в u32 при apply — render не конвертирует на каждом кадре), текст, сегменты смайлов, время, system, `badges` — `Arc<Vec<Badge>>` (карточка зрителя клонирует указатель без клона Vec, ленивый резолв истории — через `Arc::make_mut`), `superchat` (Task 20), `message_id` (Task 17), `reply` (цитата ответа VK — запрос 2026-12-24) | render только отрисовывает — всё подготовлено заранее |
| `AppState::snapshot: Rc<Vec<Arc<ChatMessageView>>>` | журнал — единственное хранилище истории; рендер берёт `Rc`-клон указателя, мутации — `Rc::make_mut` (COW) через `journal_mut`/`push_message` | раньше журнал и снапшот жили раздельно: каждый push делал глубокий клон всей истории (× 3000 строк); теперь — копия вектора указателей (~24 КБ), а при свободном журнале — ноль копий |
| `AppState::apply(ChatEvent)` (по значению) | единственная точка входа сетевых данных (включая удаление по id, суперчат-плашки и `Ended` → системное «Стрим завершён» без смены статуса связи); Message разбирается move'ом через `MessageParts::from` — клоны полей в apply больше не делаются | фильтрация по вкладкам — при построении дерева |
| `set_global_badges / set_channel_badges` | кеш наборов бейджей Twitch (Task 18); история перевычисляет картинки | паттерн `set_emote_dictionary` — наборы приходят позже сообщений; редкие правки строк — `Arc::make_mut` (клон только строк, что держит прошлый кадр) |
| `set_suspicious / suspicious_for / twitch_channel_ids` | статусы EventSub → карточка; карта ограничена 1000 записями (`SUSPICIOUS_CAP` — шторм/дрейф вытесняет произвольную запись, деградация безопасная); дренаж узнанных каналов | контроллер досье в `app/mod.rs` |
| `links: [LinkState; N]` | статусы связей сайдбара | точка честная: из pump, не по факту клика |
| `debug_dump()` | JSON-снимок состояния (Ф9.1): журнал (`journal`: платформа/канал/автор/бейджи с картинками/текст целиком/highlight-теги/реплай) + метаданные (`total`, `pruned_total`, `links`, `suspicious_count`, `generated_at`) | сборка через `json!` без derive Serialize — одноразовый путь не раздувает модели ripple'ом; файл пишет кнопка «Экспорт состояния» в настройках (`ui/settings.rs`) |

## `src/infrastructure/`

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `logging.rs` | `LogTracer` + `EnvFilter` (`RUST_LOG`) + `set_global_default`; **reload-слой фильтра** — переключатель логирования в настройках меняет уровень на лету (`logging.json`, по умолчанию выключено — логи только при разборе багов; `RUST_LOG` перекрывает); кеш переключателя — `AtomicBool` (`is_enabled()` без чтения файла на каждый вызов); экспорт — кольцевой буфер 500 строк; `save_logs` с ротацией: экспорты старше 14 дней (`LOG_RETENTION_DAYS`) удаляются при создании нового — `rotation_plan`/`evict_old_logs` | один бэкенд на gpui-`log` и наш `tracing`; логи нужны не всегда (запрос 2026-12-24); каталог `<cache>/logs` не растёт бесконечно |
| `http.rs` | общие константы и сборка клиентов: `APP_USER_AGENT` (`povly-stream/<версия>`), `REQUEST_TIMEOUT` 15 с, `BROWSER_UA` (Chrome-строка для WAF-чувствительных адаптеров — Kick, VK, GG, YouTube innertube), `client_builder()` — UA и таймаут уже выставлены, вызывающий добавляет только специфичные настройки; идемпотентная установка TLS-провайдера ring перед сборкой | UA/таймаут/`Client::builder()` копировались в ~8 местах; rustls-no-provider требует установленного провайдера (ring без aws-lc-sys — меньше бинарь) |
| `paths.rs` | `APP_ID` = `"povly-stream"` — единая точка имён: подкаталоги конфигов/кеша/данных, app_id окон (Wayland/X11), связь со `StartupWMClass` .desktop; `config_dir()`/`cache_dir()`/`data_dir()` строятся только здесь | литерал `"povly-stream"` и `dirs::*_dir().join(...)` повторялись в ~15 местах; смена имени — правка одной константы |
| `config.rs` (pub(crate)) | `read_json` — толерантное чтение JSON-конфига: файла нет → `None` + DEBUG (штатный первый запуск), битый JSON/IO-ошибка → `None` + WARN; `write_json_atomic` — pretty-JSON → `<path>.tmp` → `rename` (параллельный читатель — страница оверлея, второй инстанс — никогда не видит полфайла) | паттерн read/write копировался во всех конфиг-файлах; прежний `fs::write` при обрыве оставлял обрезанный JSON, деградировавший при старте до дефолтов |
| `ws.rs` (pub) | `ws_config()` → `tungstenite::WebSocketConfig` — единые капы всех WS-соединений (Task 2 «память»): read-буфер 8 КиБ (дефолт 128), message 2 МиБ (64), frame 1 МиБ (16), write-кап 1 МиБ (безлимит), write-буфер 128 КиБ; INFO-лог один раз на процесс, DEBUG на каждое соединение. Константы `WS_*` публичные. Применение: vk/goodgame (`connect_async_with_config`), kick (`connect_async_tls_with_config`), twitch/eventsub, оверлей — сервер axum капится билдером `WebSocketUpgrade::max_message_size/max_frame_size` (write-буфер на axum не настраивается). | общий конфиг vk/goodgame/kick/eventsub/overlay |
| `ws.rs` (pub(crate)) | `next_frame_with_watchdog(stream, timeout, tag)` → `FrameOrTimeout` (Frame/Closed/Timeout) — чтение кадра WS с watchdog неактивности, WARN при истечении и WARN при отклонении кадра капом (`Error::Capacity`) | общий хвост vk/goodgame (Task 3); EventSub держит свой вариант — другой тип ошибок сессии |
| `malloc_tune.rs` (linux-gnu) | `init()` в начале `main()`: `prctl(PR_SET_THP_DISABLE)` — THP глушится для процесса (−150 МБ на системах `[always]`, рут не нужен); `mallopt(M_ARENA_MAX=2)` до спавна воркеров (без лимита арены держат freed-страницы пиков гифок: 530+ МБ против плато 393); `mallopt(M_MMAP_THRESHOLD=512 КБ)` + `M_TOP_PAD=64 КБ` — гасят динамический mmap-порог glibc, из-за которого кадры 1–8 МБ оседали в куче (main-heap 76→148 МБ за вечер) вместо возврата ОС на free; поток `malloc-trim` — `malloc_trim(0)` по таймеру (дефолт 60 с); overrides `POVLY_THP_DISABLE=0`, `POVLY_MALLOC_ARENA_MAX`, `POVLY_MMAP_THRESHOLD_KB` (0 — динамика glibc), `POVLY_MALLOC_TRIM_SECS` (0 — выключить trim); сбои — в лог, не паника | полевые данные 2026-12-26: THP=`[always]` + uncapped-арены = 530+ МБ на 24-ядерной машине; Windows/macOS/musl не затронуты (cfg-гейт) |
| `http_client.rs` | мост gpui `http_client` → reqwest: запросы в tokio-рантайме приложения, тела буферизуются чанками с лимитом 16 МБ | `img(url)` gpui качает тем же клиентом, что и адаптеры |
| `updater.rs` | скачивание архива/инсталлятора чанками (стриминг в файл — тело не буферизуется целиком); `fetch_checksums_text` — 404 → `None` (каналы без checksums.txt, не ошибка); `swap_binary` — `<bin>.old` → новый на место, провал копии возвращает старый (откат — после сбоя остаётся запускаемый файл); `open_releases_page` — фолбэк из настроек при неудаче обновления | обрыв посреди скачивания не оставляет битый бинарник; страницы релизов ведут из всех веток ошибки |
| `process.rs` | `no_window`/`no_window_tokio` + `CREATE_NO_WINDOW`: спавн дочерних процессов (curl Kick, certutil/tar обновления, explorer) без консольных окон на Windows, no-op на других ОС | вспышки консоли на пару секунд при подключении/обновлении раздражали стримера |
| `opener.rs` / `update_check.rs` | открытие ссылок в системном браузере; тихая проверка новой версии раз за запуск, уведомление — в главное окно | — |

## `src/ui/main.rs` — корневой view

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `BaseRender` (`state`, `tab`, `window_handle`, ленивый инпут сообщения) | корень; pump `cx.spawn`: recv → уведомления/шина оверлею (до apply — событие разбирается move'ом) → `apply(event)` → notify; Connected/Disconnected — toast в главное окно | render — чистая функция; клоны entity уходят в замыкания; сайдбар удалён, `chat_only`/`channel_inputs` убраны (план platform-connect-modal, 2026-12-23) |
| `tab_button` | динамические вкладки: «Все» всегда, канальная — пока связь не `Offline` (`channel_tabs`); точка статуса (yellow/green/danger, `status_dot`) — абсолютный бейдж в углу ячейки; tooltip — текст статуса; бейдж зрителей — в подписи | точка снаружи кнопки: дети Button рендерятся у её края (пач 2026-12-22) |
| TitleBar-кнопки | 🔌 → `connect::open_connect_window`, ⚙ / «⬆ обновление» → `settings::open_settings_window` | окна отдельные, перетаскиваемые, центрируются; Dialog в gpui-kit не перетаскивается (запрос 2026-12-23) |

## `src/ui/connect.rs` — окно подключения платформ

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `ConnectView` | окно подключения: карточка каждой платформы — иконка + цветной статус + поле канала + кнопка; инпуты ленивые (persist до открытия окна); предзаполняются сохранённым каналом (`connections.json`, репорт 2026-12-24 «ник пропадает» — и Disconnect без ника невозможен: ключ берётся из поля) | перенесено из сайдбара (план platform-connect-modal); состояние связей — глобальный `AppState.links` |
| `connect_button` | Offline/Connecting/Online/Disconnecting: «Подключить» (пустой канал → Warning; канал запоминается в `connections::save_channel`), во время Connecting — красная «Отключить» (запрос 2026-12-18), «Отключение…» | hub.disconnect работает и в offline-фазе хаба; состояние — напрямую в `StateGlobal`, kick-профиль — по `WeakEntity<BaseRender>` |
| `transport_factory` | HTTP-клиенты из `HttpGlobal` (собраны один раз в app::run): YouTube → `app`-клиент; Kick → `browser`-клиент (realtime) + один общий `KickApi` на все соединения (TTL-кеш channel_ids шарится); VkLive → `browser`-клиент; GoodGame → `browser`-клиент (один `GoodGameApi`, `with_api`); Twitch → irc | каждый reconnect не собирает новый TLS-клиент |
| `hub_disconnect_request` / `wait_disconnect` | Disconnect — короткий lock хаба (`disconnect_request` удаляет связь и возвращает канал подтверждения); ожидание ответа — gpui-задача с таймаутом 5 c | ожидание не держит mutex хаба; tokio::time в gpui-задаче недоступен — таймер у исполнителя gpui |
| `open_connect_window` | отдельное окно 420×500, центрируется по главному (`centered_window_options`); каждое открытие — свой `ConnectView` | «инициализация по центру, но перетаскивать могли» (2026-12-23); контент со скроллом `connect-scroll` |

## `src/ui/connections.rs` — сохранённые каналы платформ

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `SavedConnections` | последний подключённый канал каждой платформы (`connections.json`: `twitch`/`youtube`/`kick`/`vk_live`) | паттерн `preferences.rs`: отдельный файл конфиг-каталога, толерантная загрузка (нет файла — тихо пусто, битый JSON — warn + пусто) |
| `load()` | чтение при открытии окна подключения (один раз на `ConnectView`) | репорт 2026-12-24: ник пропадал при повторном открытии окна; автоподключения при старте нет — решено с пользователем |
| `save_channel(platform, channel)` | запоминание канала при Connect (read-modify-write: каналы остальных платформ не затираются); пустой канал не пишется | поле предзаполняется при следующем открытии окна и после перезапуска приложения |

## `src/ui/views/chat_panel.rs`, `src/ui/views/user_card.rs`

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `messages_list(state, tab, colors)` | фильтр + строки; `.id("messages")` до `overflow_y_scroll`; индексы строк — по `view_models::visible_indices` (единый фильтр с синхронизацией скроллера — рассинхрон = паника индексов, репорт 2026-12-24); снимок настроек чата и `visible_indices` — один на кадр (`Rc`), а не на каждую строку | скролл gpui привязан к id |
| `reply_quote` / клик по цитате | строка «↩ @автор: текст» над реплаем (VK + Twitch); клик (есть `parent_id`) — `scroll_to_item` к родителю + подсветка всей строки акцентом активной темы с полосой слева на 2 с (`BaseRender.reply_flash`, поколение снимает старый таймер; запрос 2026-12-24 «чтобы было заметнее, от темы»); родителя нет в истории — тихо | заметность как у хайлайтов |
| `message_row` | иконка платформы, бейджи: картинка платформы 18px с тултипом (Task 18), иначе иконка роли Lucide 16px (корона/щит/гем/звезда, тултип с названием роли — запрос 2026-12-21; месяцы саба из badge-info — фикс 2026-12-22; **VK-значки/роли — картинки из события**, запрос 2026-12-24), плашка суперчата с цветом уровня (Task 20), автор (кликабельный → карточка), время, сегменты смайлов; **цитата ответа** (запрос 2026-12-24): приглушённая строка «↩ @автор: текст» над текстом реплая VK, удалённый родитель — «Сообщение удалено»; нативные Unicode-эмодзи (YouTube) — глифом шрифта с тултипом «символ · эмодзи» (A 2026-12-22); акцентные System — цветом платформы (Task 19); ник — готовый `nick_color` из вьюхи; плашки суперчата/хайлайтов — общая подложка `tinted_row`; картинки бейджей — по `BadgeImage.cache_id`, гвард загрузки (`InFlightGuard`) живёт в задаче скачивания | чистый рендер; бейджи/суперчат-файлы — лениво через `ImageCache` |
| `message_body` | текст разбивается на слова-чанки (перенос строк, запрос 2026-12-21): gpui не переносит текст внутри флекс-элемента (min-content = вся строка), поэтому `flex_wrap` раскладывает слова по ширине блока, зазор — `space_width` (реальная ширина пробела шрифта) | без этого длинные сообщения выезжали за границы блока |
| `role_icon_element` / `role_icon_specs` | иконка роли без картинки платформы: Broadcaster→crown, Moderator→shield-check, Vip→gem, Subscriber→star-fill (версия = месяцы), знакомые наборы — sub-gifter→gift, premium→gem, founder→medal, hype-train→flame (локальные названия вместо сырых ключей), прочие→award; ховер — тултип `chat.role.*`; фолбэк неудачной картинки бейджа — той же иконкой | покрывает Kick/YouTube/VK и Twitch без резолва картинок Helix; настоящие картинки канала — только с Helix-токеном (badges.twitch.tv закрыт, GQL-каталога нет) |
| `chip_text_color` / `readable_nick_color` | читаемость цветов (запрос 2026-12-21): текст плашек — по относительной яркости фона WCAG (порог 0.20: на янтаре/жёлтом/синем — тёмный, на красном/фиолетовом — белый); ник зрителя с контрастом <3:1 к фону темы подмешивается к белому/чёрному (60%), сохраняя оттенок | белый на жёлтом суперчата был ~2:1; цвета ников зрители выбирают под тёмный Twitch — на светлой теме теряются |
| `highlight_color` / `highlight_chips` | хайлайты (запрос 2026-12-21): подсветка строки цветом события + плашки справа наверху — «Первое сообщение» (янтарь), «Возвращается» (фиолетовый), «Чир · N» (Twitch-фиолетовый); события — `chat::models::MessageHighlight` | только платформенный сигнал Twitch (`first-msg=1` — зритель за всё время ни разу не писал в канал, `returning-chatter`, `bits`); локальной детекции по сессии нет — постоянные зрители помечались после каждого перезапуска |
| `badges_catalog` | сезонные/ивентовые бейджи Twitch без токена: при старте pump качает живой каталог трекера (`fetch_runtime` клиентом с таймаутом 15 c — зависание не подвешивает фон; нормализация — только официальные CDN-URL, базовые наборы исключены), кладёт в `AppState::runtime_badges` (история излечивается); офлайн — встроенный срез; тултип — крупное превью 72px + имя | полное автоматизация: никаких ручных UUID; `badges.twitch.tv` закрыт, GQL-каталога нет (api-notes) |
| `user_card.rs` | карточка зрителя: профиль/история (Helix), suspicious-статусы; локальная история без токена; окно 460×640 по центру (`centered_window_options`); история — `dedupe_history` (×N) + метка 🤖 ботам (`icons/bot.svg`), скролл с видимой полосой; бейджи зрителя — `Arc`-клон из вьюхи истории (без клона Vec на кадр) | досье Task 19; открытие — из chat_panel; окна по центру и перетаскиваемые (2026-12-23) |

## `src/ui/platforms.rs`, `preferences.rs`, `view_models.rs`, `settings.rs`, `theme.rs`

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `platforms.rs` | `pub use Platform` + `ALL/index/color/placeholder/label` + `LinkState` | UI-методы доменного типа без дублей |
| `view_models.rs::Tab` | `All / Channel(Platform)` + `matches/label` (`tabs.all` — локализовано) + `is_mention_token` | фильтр при построении дерева; предикат упоминаний — чистая функция |
| `view_models.rs::message_belongs_to_viewer` | сообщение принадлежит зрителю: по user id, иначе по логину | чистая функция под тестами |
| `view_models.rs::chat_row_visible` | видимость строки в чате (запрос 2026-12-24 «не показывать бота»): при `hide_bots` (chat.json) строки авторов с «bot» в логине/имени прячутся; система/эхо остаются | чистая функция поверх `is_bot_author` |
| `view_models.rs::channel_tabs` / `status_dot` / `DotTone` | видимые вкладки («Все» + не-Offline платформы); точка статуса: Connecting→yellow, Online→green, Disconnecting→red, Offline→None | маппинг в цвета темы — в рендере; чистые функции под тестами (2026-12-23) |
| `view_models.rs::dedupe_history` / `HistoryEntry` / `is_bot_author` | история карточки зрителя: одинаковый текст одного автора (после trim) → запись ×N (свежий экземпляр); бот — регистронезависимый «bot» в логине/имени | боты постят одну строку десятки раз (запрос 2026-12-23); основной чат не трогается — дубли там реальные события |
| `preferences.rs::ChatPrefs` | настройки чата (`chat.json`): фильтр ботов («bot» в нике), бюджеты кешей — `imageCacheMb` (RAM декодированных кадров движка, дефолт 96 МБ) и `diskCacheMb` (лимит каталога картинок, дефолт 512 МБ); битый JSON → дефолты + WARN. Стилевое — в редакторе оверлея, размер текста окна чата зафиксирован (`CHAT_TEXT_PX` = 16) | файл может отсутствовать/битым быть — запуск не роняем |
| `preferences.rs::ChatPrefsGlobal` | GPUI-глобал настроек (Entity) | отдельный глобал, не поле AppState: ARCHITECTURE запрещает тиражировать state→ui |
| `preferences.rs::update_global/chat_render_prefs` | мутация + сохранение + refresh окон; снимок (ники упоминаний, размер) для render — один на кадр из Render | мутации только `entity.update`; render — чистая функция от снапшотов |
| `preferences.rs::apply_cache_budgets` / `set_image_cache_budget` / `set_disk_cache_budget` | применение бюджетов кешей: override бюджета декодированных кадров движка (публичный setter vendor-патча image_cache) + чистка дискового кеша картинок при старте и смене; пресет-кнопки в настройках применяют и сохраняют сразу | бюджет движка живёт в вендорном gpui — константа там осталась дефолтом настройки |
| `settings.rs::SettingsView` | темы, **фильтр ботов чата**, пресеты бюджетов кешей (клик применяет сразу), живая диагностика (RSS процесса, наборы смайлов в памяти кеша, сообщения в журнале — пересчитываются при рендере окна), экспорт логов + **переключатель логирования** (reload фильтра на лету, `logging.json`), **экспорт состояния (Ф9.2)** — pretty-JSON в `<data>/povly-stream/dumps/state-<unixstamp>.json` (клик, без авто-дампов), обновление (проверка/установка, неудачи и «нет новой версии» — `open_releases_page`), контакты и донаты (Issues/Telegram/Boosty/DonatePay/MemAlerts; секция «Twitch API» скрыта — решение 2026-12-19, ждёт OAuth на платформах) | токен читается только из `twitch.json` при старте; окно 500×680 по центру главного, скролл всей страницы |
| `locale.rs` | `current()` — кешированная `&'static str` (обновляется в set_locale); `apply`/`toggle` — set_locale + сохранение + `refresh_all_windows`; `locale_toggle_button` — общая кнопка EN⇄RU шапок (главное/настройки/подключение) | current зовётся из render на каждый кадр — `rust_i18n::locale()` аллоцировал String на каждый вызов; кнопка была в трёх копиях |
| `theme.rs` | `available_themes`/`apply_theme` из `ThemeRegistry`; запись `theme.json` — только при фактическом изменении выбора (событие watch_dir не трогает mtime файла) | каталог `themes/` — 21 набор, правки на лету |

## Куда расти (без ломки описанного)

- Фаза авторизации: `send()` адаптеров включится вместо `Unsupported`; бот povlyBot —
  отдельное планирование (Backlog плана).
- Kick: транспорт стартует при открытии WAF (статус — `docs/research/api-notes.md`).
- Twitch GQL (публичный Client-ID проверен) — статусы стримов/профили без OAuth.
