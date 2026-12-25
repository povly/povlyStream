# Интеграции povly-stream — справочник по API и пакетам

> Справочник для самостоятельной реализации. Версии пакетов — ориентиры на 2026-12; перед использованием сверяйтесь с crates.io и официальными доками. Нигде не вставляйте реальные токены в код/доки — только плейсхолдеры (`${TWITCH_TOKEN}` и т.п.) и файлы с правами 0600.

## 1. Сводка

| Платформа | Протокол чата | Авторизация для чтения | Официальность | Основной крейт |
|-----------|--------------|--------------------------|---------------|----------------|
| Twitch | IRC over WSS | Не нужна (аноним) / OAuth | ✅ официально | `twitch-irc` 6.2 |
| YouTube | HTTP polling (innertube) | Не нужна (неофиц.) или OAuth (офиц.) | ⚠️ два пути | `reqwest` |
| Kick | WebSocket (Centrifugo, guest-JWT) | Не нужна (гостевой токен) | ❌ неофиц. realtime | `tokio-tungstenite` (native-tls) + `reqwest` |
| VK Видео Live | WebSocket | Не нужна | ❌ неофиц. API | `tokio-tungstenite` |
| Смайлы BTTV / 7TV | REST + CDN | Не нужна | полуофиц. | `reqwest` |
| Досье зрителя (Twitch) | REST Helix + EventSub WS | OAuth user token | ✅ официально | `reqwest` / `twitch_api` |

Общий каркас: `tokio` (rt-multi-thread, macros, sync), `futures`, `serde` + `serde_json`, `async-trait`, `thiserror`, `anyhow`, `tracing` + `tracing-subscriber` (env-filter) — уже в `Cargo.toml`. UI — `gpui-kit` 0.13 (пример окна: см. README крейта, `gpui_kit::application().run(...)` → `gpui_kit::init(cx)` → `open_window`).

Параллелизм сборки уже ограничен через `.cargo/config.toml` (`[build] jobs = 12`).

## 2. Twitch

### 2.1 Чат — IRC (крейт `twitch-irc`)

- WSS: `wss://irc-ws.chat.twitch.tv:443`. Крейт `twitch-irc` делает это сам.
- Анонимный вход: `ANONYMOUS_LOGIN` (ник `justinfan<random>`) — чтение без токена. Официально доки требуют токен со scope `chat:read` (чтение) / `chat:edit` (отправка), но аноним justinfan работает и является де-факто стандартом для read-only клиентов.
- Capabilities IRCv3 (запрашивает крейт): `twitch.tv/commands` (+ `/me` и спец-сообщения), `twitch.tv/membership` (JOIN/PART), `twitch.tv/tags` (метаданные; требует commands).
- Отправка сообщений и полный функционал — логин через OAuth: `RefreshingLoginCredentials` (refresh-токен в файле 0600; **токен никогда не логировать**).
- Типы сообщений крейта: `ServerMessage::Privmsg` (обычное + highlight-теги `first-msg`/`returning-chatter`/`bits`), `::Notice`, `::RoomState`, `::UserNotice` (структурированный маппинг событий: sub/resub/raid/subgift/mystery-gift/upgrade/ritual/bits-tier/announcement — локализованные акцентные строки; незнакомые — серый `system_message`) и др. — маппить в доменные `ChatEvent`.
- Требования парсера крейта 6.2 к тегам (проверено тестами 2026-12-11): PRIVMSG требует `badge-info`; ROOMSTATE — `room-id`; USERNOTICE — `msg-param-should-share-streak`, `msg-param-sub-plan`, `tmi-sent-ts`; JOIN — полный префикс с ником. У реального Twitch эти теги всегда есть.
- Удаления сообщений (Task 17/21): `CLEARMSG` (тег `target-msg-id` = id исходного Privmsg) крейт 6.2 парсит в **отдельный вариант `ServerMessage::ClearMsg`** (поле `message_id`) — не в `Generic`; маппится в `ChatEvent::MessageDeleted`, состояние убирает сообщение из истории.
- Rate limit отправки: ~20 сообщений/30 c (для обычного пользователя), у модераторов выше — крейт учитывает.

### 2.2 Helix REST (`api.twitch.tv/helix`)

Заголовки: `Client-Id: ${TWITCH_CLIENT_ID}`, `Authorization: Bearer ${TWITCH_TOKEN}`.

| Что | Endpoint | Scope |
|-----|----------|-------|
| Профиль/ID пользователя | `GET /helix/users?login=<name>` | не нужен (app-токен) |
| Эмодзи Twitch глобальные | `GET /helix/chat/emotes/global` | не нужен |
| Эмодзи канала | `GET /helix/chat/emotes?broadcaster_id=` | не нужен |
| Бейджи | `GET /helix/chat/badges/global` и `?broadcaster_id=` | не нужен |
| Список банов канала | `GET /helix/moderation/banned?broadcaster_id=&user_id=` (до 100 user_id за раз) | `moderator:read:banned_users` |

- App access token (client credentials) — для «публичных» данных; user access token — для модерации.
- Бейджи-картинки (Task 18): `chat/badges/global` + `chat/badges/broadcaster` грузятся pump'ом при первом сообщении канала; канальные наборы **перекрывают глобальные**; резолв `resolve_badge_image` — точная версия из тега (`subscriber/12` = тиры сабов 1–24), иначе первая версия набора; картинка 2x кешируется через `ImageCache` (диск, дедупликация по uuid бейджа).
- Rate limit: ~800 очков/мин на токен; веса запросов считать по докам Helix.
- OAuth flow для десктопа: **Authorization Code + PKCE** с redirect на `http://localhost:<порт>`. Device code flow Twitch отменил — не использовать.
- Готовые крейты вместо ручного HTTP: `twitch_api` (Helix-клиент), `twitch_oauth2` (флоу+refresh), `twitch_types` (типы ID). Либо `reqwest` руками — меньше зависимостей.

### 2.3 EventSub WebSocket (статусы suspicious / ban evasion)

- **URL обновлён (проверено 2026-12-11): `wss://eventsub.wss.twitch.tv/ws`** (старый `eventsub-websockets.twitch.tv` устарел). Опционально `?keepalive_timeout_seconds=<10..600>`.
- Первое сообщение — `session_welcome` c `session_id`; **по умолчанию 10 секунд на подписку**, иначе сервер закроет соединение.
- Дальше приходят: `notification` (событие), `keepalive`, `reconnect` (сервер требует переподключения), `revocation`, close. Наружу слать можно только `Pong` — любое другое сообщение закрывает соединение.
- При обрыве связи — переподключение и **повторная подписка** (replay потерянных событий нет).
- Подписка: `POST /helix/eventsub/subscriptions` (`transport.method: websocket`, `transport.session_id`), типы `channel.suspicious_user.update` и `channel.suspicious_user.message`, version `1`, scope `moderator:read:suspicious_users` (user-токен должен принадлежать `moderator_user_id` из condition; либо app-токен с этим scope). Condition: `broadcaster_user_id` + `moderator_user_id`.
- Даёт: monitored/restricted, ban evasion — официальную замену «общих банов» на ваших каналах. Нюанс (проверено 2026-12-11): `update` приходит **только при ручной** смене статуса модератором; автоматические статусы Twitch (ban evader detection) им не передаются — при реализации Task 18 проверить наличие GET-эндпоинта suspicious users в Helix `moderation` для текущих статусов.
- Сопутствующие Helix-эндпоинты модерации: `Add/Remove Suspicious Status to Chat User` (для будущих мод-действий).

## 3. YouTube

### 3.1 Без токена (рекомендуемый путь для чтения) — innertube

> **Статус: реализовано** — модуль `src/youtube/` (bootstrap → транспорт, пейсинг `timeoutMs`; retry временных ошибок poll 1с → 2с → 4с, лимит re-bootstrap 3 подряд с паузой `timeoutMs` после re-bootstrap, конец стрима — терминальное событие `Ended` без переподключения; разбор ленивый: незнакомая форма действия/бейджа — WARN и пропуск, страница не роняется). Ниже — справочник протокола, без изменений.

Работает для любого публичного стрима, без OAuth, без квот. Ограниченно = неофициально: YouTube может менять контракт в любой момент.

1. `GET https://www.youtube.com/watch?v=<videoId>` (плюс `/live` по хэндлу: `https://www.youtube.com/@<handle>/live` редиректит на активный стрим). UA как у браузера; для EU может понадобиться cookie `CONSENT=YES+`; cookie `PREF=tz=...`.
2. Из HTML вытащить `ytInitialData = {...};` (JSON) и `ytcfg.set({...})` → `INNERTUBE_API_KEY`, `INNERTUBE_CONTEXT` (clientName/clientVersion).
3. Начальный continuation: `ytInitialData.contents.twoColumnWatchNextResults.conversationBar.liveChatRenderer.continuations[0].reloadContinuationData.continuation`.
4. Polling: `POST https://www.youtube.com/youtubei/v1/live_chat/get_live_chat?prettyPrint=false`, тело = `{context: INNERTUBE_CONTEXT, continuation}`. В ответе: `continuationContents.liveChatContinuation.actions[]` → `addChatItemAction.item.liveChatTextMessageRenderer` (автор, `message.runs[]` — текст/эмодзи), новый `continuation` и `timeoutMs` — **спать ровно timeoutMs** (обычно ~5-10 c), не быстрее.
5. Конец стрима: пустой `continuations` → терминальное событие `Ended` (в чате «Стрим завершён», связь закрывается **без** переподключения). Невалидный токен/continuation → re-bootstrap (перечитать watch-страницу), пауза перед следующим poll = последний `timeoutMs` (не 0); 3 re-bootstrap подряд без успешного poll → связь закрыта (иначе горячая петля при блокировке/капче). Временные ошибки poll (сеть/разбор) — in-place retry с паузой 1с → 2с → 4с (`RetryPolicy`, бюджет 3 попытки); исчерпание бюджета → закрытие связи (дальше хаб со своим backoff).

Референсы-реализации: Go — `abhinavxd/youtube-live-chat-downloader`, `pedrosatin/ttv-tui` (internal/youtube); JS — `LinaTsukusu/youtube-chat` (и его живой форк `youtube-chat-next`). В Rust крейта-обёртки нет — писать на `reqwest` + `serde_json` (JSON из HTML доставать аккуратным сканом `{...}`/serde, не жадным regex).

Суперчат/стикеры: `liveChatPaidMessageRenderer`, `liveChatPaidStickerRenderer`, `liveChatMembershipItemRenderer` — на первом этапе можно маппить в системное сообщение.

### 3.2 Официальный путь (только если нужен полный функционал)

- Data API v3: `GET /youtube/v3/liveChatMessages?liveChatId=&part=snippet` — **требует OAuth** (scopes `youtube.readonly` / `youtube.force-ssl`), расходует квоту проекта (лимит по умолчанию 10 000 ед./день; polling каждые 5 c квоту сжигает быстро). `pollingIntervalMillis` из ответа соблюдать.
- OAuth2: Authorization Code (installed app), refresh-токен в файле 0600.
- Вывод: для чтения чужих чатов официальный API не подходит — только innertube (п. 3.1).

## 4. Kick

> **Статус (2026-12-19): реализовано** — `src/kick/realtime.rs` + `src/kick/transport.rs`, живая проверка на канале `zuihvh` (см. `docs/research/api-notes.md`). Блокер снят: старый вывод «WS заблокирован WAF» был основан на протухших эндпоинтах (`websockets.kick.com/viewer/v1/connect`, `POST kick.com/v1/realtime/auth/connection`). Официальный Public API (`api.kick.com`, OAuth 2.1) анонимного чтения чата не даёт — только send/delete (`POST /public/v1/chat`) → для чтения отклонён.

### 4.1 REST

- Канал: `GET https://kick.com/api/v2/channels/<slug>` → `chatroom.id`, `user.profile_pic`, `followers_count` (строка!), `livestream`, `follower_badges`/`subscriber_badges`. Через системный **curl** (kick.com режет reqwest по TLS-отпечатку; эмпирика 2026-12-18/19). Все curl-спавны (`api.rs` ×2, `realtime.rs` fallback) на Windows идут с флагом `CREATE_NO_WINDOW` (`infrastructure::process`) — консольное окно не вспыхивает при подключении.
- Realtime-конфиг: `POST https://web.kick.com/api/v1/realtime/connection`, тело `{"client":{"id":"<uuid>","type":"web"},"capabilities":{"accepted_providers":[{"provider":"pusher"},{"provider":"centrifugo"}]}}` → URL `wss://realtime.<region>.platform.kick.com/connection/websocket`. **web.kick.com reqwest пропускает** (проба 2026-12-19: HTTP 200) — reqwest основной, curl — fallback.
- Токен: `POST https://web.kick.com/api/v1/realtime/auth/connection`, `{"client_id":"<тот же uuid>"}` → guest-JWT (`sub:"guest:<uuid>"`, ttl 2700 с, аккаунт не нужен).

### 4.2 WebSocket (Centrifugo, сервер `6.9.7 PRO`)

- Handshake c `Origin: https://kick.com` (+ браузерный UA); TLS-коннектор — **native-tls/OpenSSL** (kickterino тоже; rustls-сокет жил ~9 с при сломанном пробнике — причина была в тесте, но native-tls совпадает с fingerprint работающих клиентов и оставлен).
- Кадры: `{"id":1,"connect":{"token":"<JWT>","name":"js"}}` → reply `{version, ttl:2700, ping:25, pong:true}`; подписка `{"id":N,"subscribe":{"channel":"chatrooms.<chatroom_id>.v2"}}`; ping `{}` от сервера каждые 25 с → pong `{}`; refresh `{"id":N,"refresh":{"token":"<новый JWT>"}}` за 60 с до exp.
- Публикации: `push.pub.data = {"event":"App\Events\...","data":"<JSON-строка>"}` — вложенный `data` декодировать дважды. События: `ChatMessageEvent` (content с inline-токенами `[emote:<id>:<name>]`, картинка `files.kick.com/emotes/<id>/fullsize`; `badges`/`badges_v2`, `selected:false` = скрыт), `MessageDeletedEvent` (бывш. `DeleteMessageEvent`), `SubscriptionEvent`, `UserBannedEvent` и пр. Фиды: `chatrooms.<id>.v2` (основной), `chatroom_<id>` (подарки/награды), `channel.<id>` (live/offline), `channel_<id>` (Kicks).
- Коды закрытия: 3000–3499/4000–4499 — реконнект (хаб), 3500–3999/4500–4999 — терминальные (новый client_id при пересоздании). Лимит Centrifugo: ≤128 подписок на соединение (all-chat). Непонятные события — WARN.
- Фид `chatroom_<id>` (Task 19): подарки/награды/пины — `GiftedSubscriptionsEvent` (брать `gifted_total`, чанки `chunk_details` игнорировать), `KicksGifted`, `RewardRedeemedEvent`, `PinnedMessageCreated/DeletedEvent` → **System с акцентом** (рендер цветом платформы). События зеркалятся между алиасами фидов — читаются с одного фида; парсинг lenient (форма payload не зафиксирована).

Канонический протокольный справочник: `docs/KICK.md` в `AnisAbdellatif/kicksdk` (MIT OR Apache-2.0) + `docs/research/api-notes.md`.

## 5. VK Видео Live — реализовано

> **Статус (2026-12-19): реализовано + сверено живыми пробами** — `src/vk/transport.rs`. Официальный DevAPI (`dev.live.vkvideo.ru`) анонимное чтение чужого чата не покрывает: hook-события без сообщений чата, обязательная регистрация VK ID. Схема `hello`/`message`/`subscribe` + `chatToken` из страницы устарела давно; полный справочник — `docs/research/vk-live-chat-api.md`, дрейф-заметки — `docs/research/api-notes.md`.

1. `GET https://api.live.vkvideo.ru/v1/blog/<channel>` → `publicWebSocketChannel` (формат `"...:<id>"`, брать числовой хвост после `:`).
2. `GET https://api.live.vkvideo.ru/v1/ws/connect` → `{token}` — анонимно (`sub:"UNREG:"`), без Authorization.
3. WebSocket `wss://pubsub.live.vkvideo.ru/connection/websocket?cf_protocol_version=v2`, заголовок `Origin: https://live.vkvideo.ru`; `connect{token, name:"js"}` → `subscribe{channel:"public-chat:<id>"}` (без токена); ping/pong — пустые кадры `{}`.
4. **Фиды (контрольный эксперимент 2026-12-19):** доставку дают и `public-chat:<числовой id>`, и `channel-chat:<id>` (транспорт на первом — корректен); `public-chat:blogger:<id>` (полное значение `publicWebSocketChannel`) — ack без данных. Статусы линка: `channel-info:<id>` → `stream_online_status`.
5. Сообщения: `push.pub.data.type == "message"` — блоки `text`/`smile`/`mention`/`link`; **`message_v8`** — новый формат (`chatMessageSend.message.textData`), маппится параллельно; текст блока — JSON-массив-строка `[текст, unstyled, []]` (lenient-декод). Чат живёт и без активного стрима.
6. **Дрейф контракта 2026-12-24** (проба живым WS, 24 кадра): одна реплика приходит **дважды** — `message` (v1) и `message_v8` с тем же id; роли автора больше не строки — **объекты** (v1 `{id, name, priority, smallUrl/mediumUrl/largeUrl}`, v8 `{id, title, priority, image, channelId}`), owner/moderator — булевы поля автора (`isOwner`/`isChatModerator`/`isChannelModerator`); бейджи/роли несут **иконки** (`images.live.vkvideo.ru/badge|role/<uuid>/icon/size/{small|medium|large}` — значки-инси́гнии перед ником в веб-чате). Смайл несёт **small/medium/large** URL = 28/56/112 px (официальные требования VK Play Live, 1x/2x/3x; анимированные — webp), v8-код смайла — `fullName`/`baseName` (поля `name` нет). **Ответы**: `parent` — полный payload родителя (v1 — форма `message` с `isDeleted`, v8 — форма `chatMessageSend.message`); ~⅔ сообщений активного чата — реплаи. Дедуп помечает id **до** разбора — при падении парсинга id откатывается, иначе v8-реплика уходила как «дубликат» и сообщение терялось (репорт «не все сообщения приходят»). Служебные события `chat_ban` (бан/таймаут) и `clean_chat_messages` (очистка модератором) — известные, вне MVP читения.

Референс-реализация: `vklive-message-client@5.3.2` (github.com/thearturca; схема фида `public-chat:blogger:` у него протухла). Отправка сообщений — только с пользовательским токеном (вне MVP). Контракт неофициальный, сломаться может в любой момент — модуль деградирует тихо (WARN, кадр в логе).

## 6. GoodGame — реализовано

> **Статус (2026-12-25): реализовано + сверено живыми пробами** — `src/goodgame/`.
> Протокол открытый: GitHub `GoodGame/API`, `Chat/protocol2.md` (v1 deprecated;
> черновик — неизвестные кадры деградируют в DEBUG/WARN). Гость — readonly,
> токены не нужны; отправка — будущая фаза авторизации (рекомендован OAuth2).
> Справочник живых проб — `docs/research/goodgame-chat-api.md`.

1. `GET https://goodgame.ru/api/getchannelstatus?id=<key>` → XML `<stream_id>`
   (числовой id для `join`; канал не найден — **пустой `<root/>` с HTTP 200**;
   `/api/4/channel/<key>` → 404, не использовать). Парсинг тега — без новых зависимостей.
2. WebSocket `wss://chat-1.goodgame.ru/chat2/` → `welcome {protocolVersion: 2}` →
   `join {channel_id, hidden: 0}` (гость, без auth) → `success_join`
   (`channel_key` — каноническое имя канала). Origin не проверяется; UA браузерный.
3. Кадры: `message` (автор, `user_rights`, `premium`, `color` — **имя статуса**,
   `message_id`, `text`), `channel_counters` — регулярный **keepalive** (watchdog
   тишины 90 с, как VK), `channel_history` (опциональный бэкфилл — не используем),
   `error` — только на ошибки прав/синтаксиса; `join` несуществующего id платформа
   НЕ отклоняет — валидация на резолве.
4. Цвет/бейджи: `color` v2 — имя (`premium`/`moderator`/`streamer`/`staff`/`admin`
   → своя палитра, ресёрч §4); бейджи из `user_rights`, `staff`, супер-статусы
   поля `icon` (SVG-маски `chat-svg-icons/`) и канальный премиум — цветной PNG
   `/files/icons/<channel_id>-<tier>-48.png` из `premiums`+`paymentsAll`
   (детали и пробы — `docs/research/goodgame-chat-api.md`).
5. Смайлы GG: `global.json` — `Smiles` (общие) + `Channel_Smiles[stream_id]`;
   коды в сообщениях — **в двоеточиях** `:имя:` (проба 2026-12-25: 11/11);
   провайдер `emotes::goodgame` — масштабы `img`/`img_big`/`img_gif` (gif —
   анимированные), регистрация рядом с BTTV/7TV/FFZ.
6. Отключение — `unjoin` + WS Close; `send` — `Unsupported` (фаза MVP).
## 7. Кастомные смайлы

Все провайдеры бесплатные, без авторизации, отдача — JSON; картинки — CDN.

### BetterTTV (BTTV)

- Глобальные: `GET https://api.betterttv.net/3/cached/emotes/global`
- Канал (по Twitch user id): `GET https://api.betterttv.net/3/cached/users/twitch/<userId>` → `channelEmotes[]` + `sharedEmotes[]`
- Картинка: `https://cdn.betterttv.net/emote/<emoteId>/<1|2|3>x.<png|gif|webp>`
- Активные коды: поле `code`; анимированные — `animated: true`.

### 7TV

- Канал (по Twitch user id): `GET https://7tv.io/v3/users/twitch/<userId>` → `emote_set.emotes[]` (имя в `name`, id в `id`)
- Глобальный набор: `GET https://7tv.io/v3/emote-sets/global`
- Картинка: `https://cdn.7tv.app/emote/<emoteId>/<1x|2x|3x|4x>.webp`
- Живые обновления (опционально): EventAPI `wss://events.7tv.app/v1/channel-events/<channelId>` (subscribe/unsubscribe, события `emote_create/update/delete`).

### FrankerFaceZ (опционально, «для полноты»)

- Глобальные: `GET https://api.frankerfacez.com/v1/set/global`; канал: `GET https://api.frankerfacez.com/v1/room/id/<userId>`
- Картинка: `https://cdn.frankerfacez.com/emote/<emoteId>/<1|2|4>`

### Рендер

- Токенизация: текст сообщения → сегменты `Text`/`Emote` по словарю кодов (HashMap) с приоритетом «длиннейший код» и учётом границ (кириллица/эмодзи).
- Кеш картинок на диске (`dirs::cache_dir()`) + в памяти; TTL и инвалидация при событиях провайдера.
- Декод: крейт `image` (webp — feature `image-webp`, gif — анимация разбирать кадрами). В gpui-kit — `img()`/`ImageSource` из декодированных кадров; анимации — таймер смены кадров.

## 8. Досье зрителя (Twitch)

- **eblo.id (Chatterino+) использовать нельзя** — их ToS прямо запрещает доступ к их сервисам сторонними клиентами.
- Официально: Helix `moderation/banned` (п. 2.2) по каналам, где ваш аккаунт модератор, + EventSub suspicious users (п. 2.3: monitored / restricted / ban evasion / «забанен в N общих каналах»).
- Публичные проверяльщики (twitchinsights.net/checkuser и т.п.) — без API и гарантий; только как ручной fallback.
- Карточка: `helix/users` (профиль, дата создания) + статусы банов + история сообщений текущей сессии (локально).

## 9. Пакеты (Cargo) — сводка

| Крейт | Зачем | Статус |
|-------|-------|--------|
| `gpui-kit` 0.13 | UI (окно, рендер, `img()`) | ✅ в Cargo.toml |
| `twitch-irc` 6.2 | IRC-чат Twitch (аноним/логин) | ✅ в Cargo.toml |
| `tokio`, `futures` | async-руntime, потоки событий | ✅ |
| `reqwest` (json, rustls-tls) | Helix, BTTV/7TV, YouTube innertube | ✅ |
| `serde`, `serde_json` | все JSON-контракты | ✅ |
| `async-trait`, `thiserror`, `anyhow` | порт `ChatTransport`, ошибки | ✅ |
| `tracing` + `tracing-subscriber` (env-filter) | verbose-логи через `RUST_LOG` | ✅ |
| `tokio-tungstenite` (native-tls для Kick) | Kick и VK Видео Live (чат-WS), Twitch EventSub | ✅ |
| `image` (+webp) | декод картинок смайлов | ✅ |
| `dirs` | пути кеша/конфига | ✅ |
| `twitch_api` + `twitch_oauth2` | опционально: готовый Helix/OAuth | ⬜ по желанию |
| `keyring` | опционально: токены в системном хранилище | ⬜ по желанию |

## 10. Безопасность токенов

- Хранение: файл конфига с правами 0600 (или `keyring`); в git не коммитить никогда.
- Логи: печатать только маски (`<redacted>`); заголовки Authorization не логировать.
- В коде — только переменные окружения/плейсхолдеры: `${TWITCH_CLIENT_ID}`, `${TWITCH_TOKEN}`, `${YT_*}` и т.п.

## 11. OBS-оверлей (локальный сервер)

Модуль `src/overlay/` — локальный сервер (axum, только `127.0.0.1`, дефолт
порт **8791**) для показа чата на сцене через OBS Browser Source.

**HTTP:**

| Маршрут | Что |
|---------|-----|
| `GET /overlay` | страница чата (прозрачный фон, WS-фид) |
| `GET /editor` | редактор стилей с живым превью |
| `GET /assets/overlay/*`, `/assets/icons/*` | встроенные ассеты (Cache-Control: no-cache) |
| `GET /cache-images/*` | картинки из кеша смайлов (превью) |
| `GET/POST /api/prefs` | конфиг оверлея (POST = сохранить + Style-push) |
| `GET/POST /api/presets` | пресеты (встроенные + пользовательские) |
| `GET /api/themes`, `/api/theme-palette?name=` | темы приложения (палитры) |
| `GET /badge/{role}` | прокси глобальных бейджей Twitch (allowlist: broadcaster/moderator/vip/prime) |
| `GET /api/preview-emotes`, `/api/health` | смайлы кеша для превью; health |

**WebSocket `GET /ws`:** первый кадр — `init` (style + палитра + история до
100 сообщений + статусы связей), затем live-кадры `message` / `status` /
`style` (без перезагрузки страницы) / `delete` (удалённое модератором
сообщение исчезает — паритет с чат-панелью). Отставший клиент отключается:
страница переподключается (backoff 1с→30с) и получает свежий init.

**Приватность/безопасность:** наружу торчит только 127.0.0.1; токенов в
оверлее нет; бейджи — прокси с фиксированным allowlist URL.
