# Заметки: API и чат в чужих приложениях (без токена)

> Первичная редакция: Task 24.1 плана `multi-platform-chat-mvp.md` (2026-12-19).
> **Обновление: план `kick-unblock-and-platform-apis.md` (2026-12-19, вторая половина)** — живые пробы протоколов Kick/VK + обзор готовых реализаций на GitHub. Новые секции помечены датой; противоречия со старым текстом разрешены в пользу живых проб.
> Формат: платформа → что доступно без токена → что внедряем.

## Kick — РАЗБЛОКИРОВАН (обновление 2026-12-19)

- **Уточнение вывода Task 24.1:** «TLS-отпечаток, без браузера невоспроизводимо» было основано на протухших путях (`websockets.kick.com/viewer/v1/connect` → 403, `POST kick.com/v1/realtime/auth/connection` → 404). Реальные эндпоинты отвечают curl'у. Наш транспорт-заготовка на Pusher был прав в контракте, но ключ умер.
- Pusher-ключ `32cbd69e4b950bf97679` отозван **2026-10-17** (all-chat ADR-0077; наши пробы 2026-12-19: `pusher:error 4001` на us1/us2/us3/ap1/ap2, eu1/eu2 не ответили).
- **Гостевой флоу без аккаунта — подтверждён живой пробой** (канал `zuihvh`, chatroom 144656684):
  1. `POST https://web.kick.com/api/v1/realtime/connection`, тело `{"client":{"id":"<uuid>","type":"web"},"capabilities":{"accepted_providers":[{"provider":"pusher"},{"provider":"centrifugo"}]}}` → 200 `{"data":{"connections":[{"provider":"centrifugo","credentials":{"url":"wss://realtime.<region>.platform.kick.com/connection/websocket"}}],"mode":"websocket"}}`. Region — балансировка, любой принимает любую подписку.
  2. `POST https://web.kick.com/api/v1/realtime/auth/connection`, `{"client_id":"<тот же uuid>"}` → 200 `{"data":{"token":"<JWT>"}}`; `sub:"guest:<uuid>"`, ttl 2700 с. client_id — любая уникальная строка (kickterino использует `kickterino-<pid>-<nanos>`).
  3. WS-подключение с `Origin: https://kick.com` → 101. Connect-кадр `{"id":1,"connect":{"token":"<JWT>"}}` (с `"name":"js"` или без — оба ок) → reply `{"id":1,"connect":{"client":"<uuid>","version":"6.9.7 PRO","expires":true,"ttl":2699,"ping":25,"pong":true}}` — подтверждено.
  4. `{"id":N,"subscribe":{"channel":"chatrooms.<chatroom_id>.v2"}}` → ack `{"id":N,"subscribe":{}}`. Ping `{}` от сервера каждые 25 с → отвечать `{}` (проба: 2 пинга за 60 с). Refresh: `{"id":N,"refresh":{"token":"<новый JWT>"}}` до exp.
  5. Публикации `{"push":{"channel":..., "pub":{"data":{"event":"App\\Events\\ChatMessageEvent","data":"<JSON-строка>"}}}}` — вложенный `data` декодировать дважды. Реальное сообщение: `id, chatroom_id, content, type, created_at, sender{id, username, slug, identity{color:"#FF4117", badges[], badges_v2[]}}, metadata`.
- **Коды закрытия Centrifugo** (kicksdk §6.1): 3000–3499 / 4000–4499 — реконнект; 3500–3999 / 4500–4999 — терминальные (новый client_id, пауза 5 мин, серией 5/10/20/30 мин с рандомом ±¼); ошибка refresh 109 — ретрай сразу; unsub 2500–2999 — повторная подписка. Centrifugo молча принимает подписки на несуществующие фиды — ack ≠ гарантия доставки.
- **Фиды одного чата**: `chatrooms.<id>.v2` — основной (чат, удаления, баны, сабы, пины, опросы, hosts); `chatroom_<id>` — подаренные сабы (`GiftedSubscriptionsEvent`: `correlation_id`, `gifted_total`, `gifter_total`, `chunk_details` — чанки игнорировать, брать `gifted_total`) и награды; `channel.<id>` — live/offline (`StreamerIsLive`, `StopStreamBroadcast`); `channel_<id>` — Kicks. События зеркалятся между алиасами — читать каждый тип с одного фида (тесты all-chat, съёмка 2026-11-20).
- **События**: `App\Events\ChatMessageEvent` (подтверждено нашей пробой; all-chat также упоминает `ChatMessageSentEvent` с `message_parts[]` — сегментированный контент с готовыми URL — поддержать оба, неизвестные события только WARN). `MessageDeletedEvent` (не `DeleteMessageEvent`!), `UserBannedEvent`/`UserUnbannedEvent`, `PinnedMessageCreated/DeletedEvent`, `ChatroomClearEvent`, `SubscriptionEvent` (`{username, months}`), `StreamHostEvent` (`{host_username, number_viewers, optional_message}`).
- **Лимиты/надёжность** (all-chat, Go, прод): ≤128 подписок на соединение (129-я — отказ); ошибка 105 «уже подписан» — безвредна при гонке ресубскрайба; ping-slack +15 c сверх серверного интервала до объявления «мёртв»; backoff 1 с → 60 с max.
- **REST**: `GET kick.com/api/v2/channels/<slug>` — 200 через curl+браузерный UA (`user.profile_pic`, `chatroom.id`, `livestream`, `follower_badges`, `subscriber_badges`, `followers_count`). История чата: `GET api/v2/channels/<chatroom_id>/messages` — эндпоинт существует (kickterino читает `data.messages[]`); у zuihvh вернул 0 — форму подтвердить при реализации. Эндпоинты `.../emotes`, `.../badges` — 404: смайлы приходят в сообщениях.
- **Картинки саб-бейджей Kick (запрос 2026-12-21, автоматизация)**: `subscriber_badges[].months` + `badge_image.src` из `channel-v2` (без токена); чат-тег `subscriber` несёт месяцы в `count` — `map_badges` сшивает с картинкой из ответа канала. Картинок модератора/VIP в API Kick нет — иконки ролей.
- **Смайлы**: inline-токены `[emote:<id>:<name>]` в content; картинка `https://files.kick.com/emotes/<id>/fullsize` (KICK.md + kickterino; в нашем коде сейчас `/fullimage` — поправить в задаче 5 и сверить живьём).
- **Заголовки для curl-обхода** (kickterino/KickTalk): `x-app-platform: web`, `Origin: https://kick.com`, `Referer: https://kick.com/`, `Accept: application/json`, браузерный UA. Минимальный набор тоже работал (Task 23), полный — надёжнее.
- **WAF**: reqwest режется на kick.com по TLS-отпечатку; системный curl — работает (подтверждено независимо kickterino и всеми крупными клиентами). `web.kick.com` — через тот же curl-слой.
- **Официальный Public API** (`api.kick.com`, OAuth 2.1, KickDevDocs): чат — только send/delete (`POST /public/v1/chat`), анонимного чтения НЕ даёт → отклонено для чтения (зафиксировано).

## VK Видео Live — фид сменился (обновление 2026-12-19)

- Подтверждено живой пробой на онлайн-канале `c1ymba` (id 12275881, МИР ТАНКОВ, ~1.9k зрителей):
  - Подписка принимается анонимно и на старый фид `public-chat:blogger:12275881`, но **данные идут на фидах `channel-chat:<id>` (110 с: 34 × `message` + 19 × `message_v8`). В HTML страницы встречаются и суффиксные формы `channel-chat:<id>@<rev>` — подписка на plain работает. **Контрольный эксперимент (парная подписка):** доставку дают ОБА варианта — `public-chat:<числовой id>` (13 пабов/70 с) и `channel-chat:<id>` (12); не доставляет только `public-chat:blogger:<id>` с полным значением `publicWebSocketChannel`. Транспорт `src/vk` (`public-chat:<числовой хвост>`) — корректен.
  - `channel-info:<channelId>` — статусные события: `stream_online_status` (`isOnline`, `title`, `category.title`, `blogUrl`, `sources[]` с viewers, `streamId`, `viewers`), `stream_slot_online_status`, `stream_like_counter` (`counter`), `stream_slot_like_counter` — годится для Online/Offline линка и счётчика зрителей.
  - **Типы сообщений**: `message` — классический (`data.data[]` блоки text/smile/mention/link, `user`+`author` дублируются, `flags`, `parent`, `threadId`, `isPrivate`, `createdAt` unix) и **`message_v8` — новый формат** (`data.chatMessageSend.message`: `id` строкой, `author{id, nick, nickColor, avatarURL, badges[], roles[]}`, `textData[{text{content}}]`, `channel{...}`, `parent{...}`). Текст блока — **JSON-строка `["текст","unstyled",[]]`** (тройное кодирование: кадр → data → content).
- **Роли/цвет VK (запрос 2026-12-21)**: `badges[].type` + `roles[]` → доменные роли (owner/moderator/subscriber/vip, прочие — Other), `nickColor` (RGB-число) → цвет ника. **Картинок бейджей в событиях VK нет** и каталога в API не найдено — автоматикой являются иконки ролей.
  - Протокол: `connect` reply `{version:"0.0.0", expires:true, ttl:2592000, ping:25, pong:true}`; ping `{}` ↔ `{}`; `Origin: https://live.vkvideo.ru`; WS `wss://pubsub.live.vkvideo.ru/connection/websocket?cf_protocol_version=v2` (URL также вшит в конфиг страницы).
  - Токен: `GET https://api.live.vkvideo.ru/v1/ws/connect` анонимно, `sub:"UNREG:"`; старый домен `api.live.vkplay.ru` тоже отвечает 200.
  - `GET /v1/blog/<channel>/smile/user_set/` — **теперь 401 без авторизации**; смайлы брать из блоков сообщений (URL `images.live.vkvideo.ru`). `GET /v1/blog/<channel>` — 200 анонимно (`publicWebSocketChannel:"blogger:<id>"`, hasChat, owner); `GET /v1/channel/<slug>` — 200, богаче (`state:"online"`, counters.subscribers).
  - Стрим: `GET /v1/blog/<channel>/public_video_stream` (Referer: `https://live.vkvideo.ru`) — 200 (`isOnline`, category, playerUrls — подтверждено streamlink-плагином).
  - Старая схема `vklive-message-client@5.3.2` (public-chat:blogger:…) — подписка ок, данных нет; клиент протух (npm 2025-02).
  - **Следствие для `src/vk`**: переехать на `channel-chat:<channelId>` и поддержать `message_v8`; `stream_online_status` → статус линка.
- Официальный DevAPI — отклонён (hook-события без чата, forceAuth) — без изменений.

### Дрифт контента VK (найден при сверке 2026-12-19)

- Текст блока — JSON-массив-строка вида [текст, unstyled, []] (тройное кодирование: кадр → data → content); старая фикстура с плоским текстом не соответствовала живым кадрам — добавлен lenient-декод.
- **message_v8** — отдельные сообщения (не дубль message: другие id/авторы), формат chatMessageSend.message.textData[{text.content}] (блоки тегированы именем обёртки, а не полем type); транспорт дополнен маппингом v8 (commit fix(vk)).

## Twitch (дополнение 2026-12-19)

- Анонимный IRC-чат — **реализовано**, работает. `twitch-irc` 6.2.0 — последняя (push 2026-12-05).
- `badges.twitch.tv` — DNS не резолвится, мёртв; и не нужен: бейджи в тегах PRIVMSG.
- Сезонные/ивентовые бейджи без токена (запрос 2026-12-21, автоматизация): при
  старте сессии pump скачивает живой каталог из трекера GGSChatOverlay
  (`src/twitch/badges_catalog.rs::TRACKER_URL`), нормализует — только официальные
  `static-cdn.jtvnw.net` URL, `subscriber` исключён — и кладёт в
  `AppState::runtime_badges` (история «излечивается»). Офлайн-фолбэк — встроенный
  срез в бинарнике (`twitch-global-badges-catalog.json`): срез трекера + каталог
  Stream Database (`streamdatabase.com/twitch/global-badges`, 509 наборов —
  partner/turbo/vip/recap, которых нет в трекере) + ручные UUID-проверки
  (glhf-pledge, raging-wolf-helm); глобальные роли (moderator/broadcaster/
  premium/founder) — официальные UUID из шпаргалки Schkullie, тултипы —
  `chat.role.*`. Канальные сабы и базовые роли — иконки ролей/Helix.
- **GraphQL** `https://gql.twitch.tv/gql`, публичный Client-ID веб-клиента `kimne78kx3ncx6brgo4mv6wki5h1ko` — анонимные запросы работают (проверено Task 24.1); часть операций требует OAuth, появился `https://gql.twitch.tv/integrity` (см. streamlink `plugins/twitch.py`). Кандидат на будущий профиль/статус стрима в карточке — вне текущего плана.

## YouTube (без изменений)

- Реализованный innertube-путь валиден; пейсинг `timeoutMs` и re-bootstrap работают.
- Референсы на случай дрейфа: `youtube-chat-next` 3.1.0 (npm, 2026-07-16 — живой форк), `brainrot` 0.3.0 (crates.io, 2026-02), `youtube_chat` 0.2.2 (протух, 2024-12).

## Готовые реализации на GitHub (обзор, 2026-12-19)

| Репозиторий | Стек / свежесть | Что взять |
|---|---|---|
| `akamusti/kickterino` | Rust+egui, push 2026-11-09 | **Рабочий Kick-клиент на нашем стеке**: web.kick.com realtime → Centrifugo, curl-подпроцесс с полными заголовками, история `api/v2/channels/<chatroom_id>/messages`, `/fullsize`, client_id без uuid |
| `caesarakalaeii/all-chat` | Go listener, push 2026-12-19 | Лимит 128 подписок/соединение, алиасы фидов + зеркалирование, `chunk_details` подарков, backoff 1с→60с, ping-slack 15с, тесты с реальными кадрами 2026-11-20 |
| `BP602/KickTalk` | Electron, push 2026-12-18 | `kickRealtime*.cjs`: таксономия ошибок realtime (`realtime_*`), retry-контракт, сессионная аутентификация как опция |
| `AnisAbdellatif/kicksdk` | Rust core, MIT OR Apache-2.0, push 2026-12-08 | `docs/KICK.md` — канонический протокольный справочник; I/O-less парсеры (наш I/O → их парсинг); guest-сессия с refresh |
| `nglmercer/kick-rust` | Rust, 2025-10 | Устарел (Pusher-эпоха) |
| `ukionik/UkiChat` | C#/.NET, push 2026-09-08 | Мультиплатформенный чат с VK Video Live (сверить их фид с `channel-chat:`) |
| `thearturca/vkplay-live-message-client` | TS 5.3.2, 2025-02 | Протух: `public-chat:blogger:` — подписка без доставки |
| `streamlink` | Python, активно | `kick.py` (API под JS-challenge в браузере), `vkvideolive.py` (`/blog/<channel>/public_video_stream` + Referer) |
| `Kostyaaks/MultiChat`, `Fi4Ka/StreamHubTV`, `Hxrmfull/StreamVault`, `degrasoft/DegraChat` | разный, 2026 | Мультиплатформенные приложения с VK Video Live — референсы UX/эмодуля; `MultiChat` — пустой репо |

## Источники (обновление 2026-12-19)

- Живые пробы с этой машины (curl/python-stdlib, без токенов): `POST web.kick.com/api/v1/realtime/connection` → 200; `.../auth/connection` → 200 (guest JWT ttl 2700); WS `realtime.us-west-2.platform.kick.com` → 101 + connect-reply `6.9.7 PRO` + ack + `ChatMessageEvent` (канал `zuihvh`); `api.live.vkvideo.ru/v1/ws/connect` → 200 (UNREG); WS `pubsub.live.vkvideo.ru` → 101 + ack × 3 + 110 с потока `message`/`message_v8`/`stream_online_status` (канал `c1ymba`); Pusher-кластеры → `4001`.
- GitHub: `akamusti/kickterino` (src/main.rs), `caesarakalaeii/all-chat` (services/kick-listener/websocket/{credentials,centrifugo,events,types}.go + events_test.go), `BP602/KickTalk` (src/main/services/kickRealtime*.cjs), `AnisAbdellatif/kicksdk` (docs/KICK.md §6.1, README), `thearturca/vkplay-live-message-client`, `ukionik/UkiChat`, streamlink `plugins/{kick,vkvideolive,twitch}.py`, KickEngineering/KickDevDocs (apis/chat.md).
- Канонические кадры: `src/kick/tests/fixtures/centrifugo-smoke.json` (санитизировано), `/tmp/opencode/vk-smoke-4.json` (VK-сэмплы типов).