# Implementation Plan: Разблокировка Kick (Centrifugo guest-протокол) и обновление интеграций платформ

Branch: none (git.create_branches = false; план в текущей ветке `main`)
Created: 2026-12-19

## Original Request
поизучай все по платформам - Ютуб, Твич, Кик! У нас Кик пока не работает, поизучай все в интернете, в долгий поиск собирай! поизучай апишки, ну пока без токенов, у нас просто чтение чата, профиля, смайлика и всякое! И другие варианты!

## Settings
- Testing: yes
- Logging: verbose
- Docs: yes
- Commit strategy: incremental
- Development methodology: implementation-first

## Requirements Reconciliation
Authority: мастер-план `.ai-factory/plans/multi-platform-chat-mvp.md` (приоритет по скоупу MVP), `docs/research/api-notes.md` (Task 24.1, сверка 2026-12-19), `docs/integrations.md` §4–§5, живые пробы 2026-12-19 (ниже), `docs/KICK.md` из kicksdk (канонический протокольный референс).

| Решение / поддерживаемая комбинация | Источник | Подтверждение |
|---|---|---|
| Kick: чтение чата только в guest-режиме (guest JWT без аккаунта); user-режим и отправка сообщений — вне скоупа этого плана | `docs/KICK.md` kicksdk §6.1; мастер-план Task 23 | Живые пробы 2026-12-19: `POST web.kick.com/api/v1/realtime/connection` → 200; `POST .../auth/connection` → 200 (JWT `sub:"guest:<uuid>"`, exp−iat = 2700 с); WS `wss://realtime.us-west-2.platform.kick.com/connection/websocket` → **101 Switching Protocols** |
| Конфликт разрешён: вывод api-notes.md «Kick realtime заблокирован по TLS-отпечатку, без браузера невоспроизводимо» опровергнут — он был основан на протухших путях (`websockets.kick.com/viewer/v1/connect`, `POST kick.com/v1/realtime/auth/connection` → 404) | `docs/research/api-notes.md` §Kick против `docs/KICK.md` §6.1 | Пробы выше; отзыв Pusher-ключа подтверждён независимо (`pusher:error 4001 "not in this cluster"` на us1/us2/us3/ap1/ap2) |
| Task 25–26 мастер-плана ВЫПОЛНЕНЫ параллельной сессией (commit 80026d8 от 2026-12-19: `src/vk/` + фикстуры, 106 тестов); Фаза 4 этого плана — только сверка реализации со свежими живыми пробами. Task 27 мастер-плана тоже выполнен (commit 613f62a) | `multi-platform-chat-mvp.md` (40/40), `git log cba7a1d` | commits 80026d8, 613f62a |
| VK: анонимное чтение за флагом «экспериментальный»; отправка — вне скоупа | `docs/research/api-notes.md` §VK | Сверка с исходниками `vklive-message-client@5.3.2` (2026-12-19) |
| Twitch/YouTube: код не меняется — чтение без токенов работает; только сверка контрактов в research-заметках | `docs/research/api-notes.md` §Twitch, §YouTube | twitch-irc 6.2.0 (push 2026-12-05); youtube-chat-next 3.1.0 (npm, 2026-07-16) |

Канонический репрезентативный артефакт: реальный живой канал Kick — фактические кадры протокола сохраняются как фикстуры в задаче 1; обязательный end-to-end путь — реальный чат через новый транспорт (задача 7, ручной чеклист).

Meaning preservation: PASS — исходный запрос сохранён дословно в `## Original Request`; выводы исследования перенесены без усиления/ослабления модальности («проверено живой пробой 2026-12-19» не означает «гарантировано контрактом»).

## Исследование платформ (2026-12-19: живые пробы + внешние источники)

### Kick — блокер снят, протокол известен
- Старый Pusher-ключ `32cbd69e4b950bf97679` отозван: us1/us2/us3/ap1/ap2 отвечают `pusher:error 4001 "App key not in this cluster"`; eu1/eu2 не ответили вовсе (KICK.md фиксирует отзыв 2026-10-13).
- Новый realtime — Centrifugo (с октября 2026). Гостевой флоу без аккаунта:
  1. `POST https://web.kick.com/api/v1/realtime/connection` (или `.../realtime/channels/<channel id>/chat/connection`), тело `{"client":{"id":"<uuid>","type":"web"},"capabilities":{"accepted_providers":[{"provider":"pusher"},{"provider":"centrifugo"}]}}` → `{"data":{"connections":[{"provider":"centrifugo","credentials":{"url":"wss://realtime.<region>.platform.kick.com/connection/websocket"}}],"mode":"websocket"},"message":"success"}`. Region — балансировка: любой регион принимает подписку на любой чат.
  2. `POST https://web.kick.com/api/v1/realtime/auth/connection`, тело `{"client_id":"<тот же uuid>"}` → `{"data":{"token":"<JWT>"}}`; `sub:"guest:<uuid>"`, живёт 2700 с (45 мин), сессия не нужна.
  3. WS-подключение с заголовком `Origin: https://kick.com` (по KICK.md обязателен, 403 без него; живая проба 2026-12-19 дала 101 и без Origin — проверку всё равно всегда слать).
  4. Протокол Centrifugo JSON: connect `{"id":1,"connect":{"token":"<JWT>","name":"js"}}` → reply `{"id":1,"connect":{"client":"<uuid>","version":"6.9.7 PRO","expires":true,"ttl":2700,"ping":25,"pong":true}}`; сервер пингует пустым кадром `{}` каждые 25 с — отвечать `{}`; refresh `{"id":N,"refresh":{"token":"<новый JWT>"}}` → `{"id":N,"refresh":{"expires":true,"ttl":2700}}`; несколько команд в одном кадре — по строке.
  5. Публикации: `{"push":{"channel":"<feed>","pub":{"data":{"event":"<имя события Kick>","data":"<JSON-строка>"}}}}` — вложенный `data` декодировать дважды (как было в Pusher-эпоху).
  6. Фиды одного чата: `chatrooms.<chatroom_id>.v2` — основной (чат, удаления, баны, сабы, пины, опросы, hosts); `chatrooms.<chatroom_id>` — дубль hosts (не подписывать, чтобы не задваивать); `chatroom_<chatroom_id>` — подаренные сабы и награды (без префикса `App\Events\`); `channel.<channel_id>` — live/offline и уход hosts; `channel_<channel_id>` — Kicks. MVP: `.v2`; опционально `channel.<id>` для статуса линка.
  7. Коды закрытия Centrifugo: 3000–3499 и 4000–4499 — реконнект; 3500–3999 и 4500–4999 — терминальные (новый client_id, пауза 5 мин, серией 5/10/20/30 мин с рандомом ±¼, как у kicksdk); ошибка refresh с кодом 109 — ретрай сразу; unsub с кодом 2500–2999 — повторная подписка.
  8. События (актуальные имена): `App\Events\ChatMessageEvent` — content содержит inline-токены `[emote:<id>:<name>]`, картинка `https://files.kick.com/emotes/<id>/fullsize` (сверить с используемым сейчас `/fullimage`), `badges` + `badges_v2` (`selected:false` = бейдж скрыт), время `+00:00` (не `Z`), replies через `metadata.original_message`; `MessageDeletedEvent` (НЕ `DeleteMessageEvent`!), `UserBannedEvent`/`UserUnbannedEvent`, `PinnedMessageCreatedEvent`/`PinnedMessageDeletedEvent`, `ChatroomClearEvent`, `SubscriptionEvent`, `GiftedSubscriptionsEvent`, `KicksGifted`, `RewardRedeemedEvent`, `App\Events\StreamerIsLive`, `StopStreamBroadcast`, `PollUpdateEvent`/`PollDeleteEvent`. Непонятные события — WARN, никогда не ошибка (подход kicksdk).
- REST профиля: `GET https://kick.com/api/v2/channels/<slug>` — работает (curl + браузерный UA → 200, живая проба): `chatroom.id`, `user.profile_pic`, `follower_badges`, `subscriber_badges`, `followers_count`, `livestream` (пустой объект/null оффлайн). Эндпоинты `.../emotes`, `.../badges` — 404: смайлы приходят прямо в сообщениях.
- WAF: kick.com REST — только curl-подпроцесс (текущий подход `src/kick/api.rs`); `web.kick.com` отвечает curl'у 200 — при реализации проверить reqwest, при 403 использовать общий curl-слой.
- Референсы: `AnisAbdellatif/kicksdk` — MIT OR Apache-2.0, обновлён 2026-12-08, I/O-less ядро (наш код делает I/O, kicksdk парсит) — референс и кандидат в зависимость; `docs/KICK.md` — «каждый факт о Kick с указанием источника»; `nglmercer/kick-rust` (окт 2025) — Pusher-эпоха, устарел; Streamlink — API под JS-challenge в браузере; Social Stream Ninja — DOM/Electron bridge (исключён решением пользователя ранее).

### Twitch — работает, менять нечего
- `twitch-irc` 6.2.0 — последняя версия, репо живое (push 2026-12-05); анонимный `justinfan` — чтение работает.
- `badges.twitch.tv` (неофиц. бейджи) — DNS не резолвится, мёртв; и не нужен: бейджи приходят в тегах PRIVMSG.
- Helix (`users`, `chat/emotes`, `chat/badges`) требует хотя бы app-токен — вне скоупа «без токенов»; досье уже работает с ручным user-токеном.
- GraphQL `https://gql.twitch.tv/gql` с публичным Client-ID веб-клиента `kimne78kx3ncx6brgo4mv6wki5h1ko` отвечает анонимно (проверено 2026-12-19, см. api-notes.md) — кандидат на будущее (профиль/статус стрима в карточке); реализация вне этого плана.

### YouTube — работает, контракт стабилен
- Реализованный innertube-путь валиден; пейсинг `timeoutMs` и re-bootstrap уже сделаны.
- Референсы на случай дрейфа: `youtube-chat-next` 3.1.0 (npm, обновлён 2026-07-16 — живой форк), `brainrot` 0.3.0 (crates.io, 2026-02), `youtube_chat` 0.2.2 (протух, 2024-12).

### Альтернативы («другие варианты»)
- **VK Видео Live** — реализуется Фазой 4: `GET https://api.live.vkvideo.ru/v1/ws/connect` → токен; `GET /v1/blog/<channel>` → `publicWebSocketChannel`; WS `wss://pubsub.live.vkvideo.ru/connection/websocket?cf_protocol_version=v2` + `Origin: https://live.vkvideo.ru`; connect `{"connect":{"token":"<token>","name":"js"},"id":1}`; ping/pong — пустые кадры `{}`; подписка `{"subscribe":{"channel":"public-chat:<id>"},"id":2}`; сообщения `push.pub.data.type == "message"`; смайлы канала `GET /v1/blog/<channel>/smile/user_set/`.
- **Официальный Kick Public API** (`api.kick.com`, OAuth 2.1) — чат только send/delete (`POST /public/v1/chat`), анонимного чтения нет → отклонено как альтернатива чтения (зафиксировать в доках).
- **Прочие платформы** (Rumble, Trovo и пр.) — вне скоупа; при желании отдельный `/aif-explore`.

## Tasks

### Фаза 1: Доказательства и консолидация research
- [x] Задача 1: Смоук guest-флоу Kick end-to-end и сбор живых фикстур. Скриптом (python3 + ssl-socket/manual WS-кадры, либо `websocat`/`curl --ws` при наличии; без установки пакетов): uuid client_id → `POST web.kick.com/api/v1/realtime/connection` → `POST .../auth/connection` (JWT) → WS connect → команда `{"id":1,"connect":{"token":"<JWT>","name":"js"}}` → подписка `{"id":2,"subscribe":{"channel":"chatrooms.<chatroom_id>.v2"}}` на живом канале (напр. `xqc`, chatroom.id из `api/v2/channels/xqc`) → приём ≥1 публикации `push.pub` с `App\Events\ChatMessageEvent`. Зафиксировать фактические кадры (connect-reply, subscribe-ack, 1–2 message-pub, ping) в `src/kick/tests/fixtures/` (sanitize) и контроль проверки Origin (проба без Origin). Заодно HEAD-проверка `files.kick.com/emotes/<id>/fullsize` против `/fullimage`.
  - Файлы: `docs/research/api-notes.md` (дополнение), `src/kick/tests/fixtures/centrifugo-*.json` (новые).
  - Логирование: n/a (исследовательский скрипт); вывод — в api-notes.md с датой.
  - Проверка: скрипт получает реальное сообщение; кадры сохранены как фикстуры.
- [x] Задача 2: Актуализировать `docs/research/api-notes.md` по результатам: исправить вывод по Kick (TLS-блокер снят; верные эндпоинты web.kick.com/realtime.platform.kick.com; полный протокол; фактические пробы с кодами), отметить отзыв Pusher-ключа (наши пробы us1/us2/us3/ap1/ap2), Twitch (badges.twitch.tv мёртв; GQL client-id подтверждён), YouTube (youtube-chat-next 3.1.0 — живой референс), официальный Kick API отклонён (нет анонимного чтения), краткая констатация по прочим платформам (Rumble/Trovo — вне скоупа).
  - Файлы: `docs/research/api-notes.md`.
  - Логирование: n/a.
  - Проверка: заметки согласованы с живыми пробами и KICK.md, противоречий с мастер-планом нет.
### Фаза 2: Kick realtime REST-слой
- [ ] Задача 3: REST-слой realtime Kick: `src/kick/realtime.rs` — модели (`RealtimeConnections`, `RealtimeCredentials`, `GuestToken`) и клиент: `connection_url()` и `guest_token(client_id)` через существующий curl-обход WAF (сначала проба reqwest на web.kick.com; при 403 — общий curl-хелпер как в `api.rs`); генерация/хранение uuid client_id; парсинг `exp`/`iat` JWT. Типизированные ошибки в стиле `KickError`.
  - Файлы: `src/kick/realtime.rs`, `src/kick/mod.rs`, `src/kick/api.rs` (общий curl-хелпер при необходимости).
  - Логирование: DEBUG — коды ответов, region/url (без JWT), ttl; WARN — не-200/parse-ошибки; **JWT и headers никогда не логировать** (маска `<redacted>`).
  - Проверка: юнит-тесты парсинга по фикстурам из задачи 1; `#[ignore]`-проба живого получения токена.
### Фаза 3: Kick транспорт Centrifugo
- [ ] Задача 4: Переписать `KickChatTransport` на Centrifugo (замена Pusher): WS с `Origin: https://kick.com` на url из connections; handshake-кадры connect/subscribe по протоколу из «Исследования»; пинг `{}`↔`{}` (таймер 25 c из reply `ping`); refresh JWT за ~60 c до exp; подписка `chatrooms.<id>.v2` (+ опц. `channel.<channel_id>` → системное Online/Offline); маппинг событий: `ChatMessageEvent` → `Message` (author, identity.color, badges/badges_v2), `MessageDeletedEvent` → System, `SubscriptionEvent` → System, `UserBannedEvent` → System, остальное → WARN; disconnect-коды по таблице (реконнект/терминальные/новый client_id); `data` внутри pub декодировать дважды.
  - Файлы: `src/kick/transport.rs`, `src/kick/models.rs`.
  - Логирование: verbose — DEBUG: connect-reply (client, ttl, ping), subscribe-ack, refresh (время/результат), каждое событие (event name + счётчик), WARN: неизвестные события/коды закрытия; INFO: подключение/отключение; токен не логировать.
  - Проверка: юнит-тесты кадровой машины по фикстурам задачи 1.
- [ ] Задача 5: Парсинг контента Kick: inline-токены `[emote:<id>:<name>]` в content → сегменты `NativeEmote` (URL `https://files.kick.com/emotes/<id>/fullsize` — подтверждённый задачей 1), позиции из `emotes[]` (s,e); текст вне токенов; кириллица/эмодзи-границы. Убрать/поправить старый разбор `emotes` с `/fullimage`, если URL различается.
  - Файлы: `src/kick/transport.rs` (или новый `src/kick/content.rs`), при необходимости `src/chat/models.rs`.
  - Логирование: DEBUG — количество смайлов в сообщении; WARN — некорректные позиции.
  - Проверка: юнит-тесты на сообщениях с 0/1/несколько токенов + кириллицей.
- [ ] Задача 6: Тесты и фикстуры Kick: connect-reply, subscribe-ack, pub (message/delete/subscription), ping-pong, refresh-кадры, message с `[emote:id:name]` и `badges_v2`; обновить `#[ignore]`-пробы (`kick_live_probe` под новый флоу REST→JWT→WS→subscribe); **удалить старые Pusher-пробы и захардкоженный статический токен из теста** (санитизация), удалить `PUSHER_URL`/константы Pusher.
  - Файлы: `src/kick/tests/*`, `src/kick/transport.rs`, `src/kick/realtime.rs`.
  - Логирование: INFO — создание/прогон тестов в выводе cargo test; никаких секретов в фикстурах (JWT из живых кадров — заменить/обрезать).
  - Проверка: `cargo test` зелёный; grep по src/kick не находит pusher-констант и хардкода токена.
- [ ] Задача 7: Интеграция и профиль: `transport_factory` → новый транспорт; профиль канала — расширить `KickApi` методом `channel_profile(slug)` (user.profile_pic, livestream, follower/subscriber_badges, followers_count; парсер по фикстуре `channel-v2.json`); ручной чеклист живой проверки (подключение к реальному каналу, приём сообщений, отключение/реконнект при обрыве сети).
  - Файлы: `src/kick/api.rs`, `src/kick/tests/fixtures/channel-v2.json`, `src/ui/main.rs`.
  - Логирование: DEBUG — профиль (без URL с токенами), INFO — factory создал транспорт, WARN — оффлайн-канал.
  - Проверка: чеклист из задачи выполнен вручную; `cargo build` + `cargo clippy` чистые.

### Фаза 4: VK Видео Live — сверка уже реализованного транспорта (Task 25–26 закрыты мастер-планом, commit 80026d8; дубль не делаем)
- [ ] Задача 8 (сверка, не реализация): сверить готовый `src/vk/transport.rs` (commit 80026d8) со свежими живыми пробами 2026-12-19: подписка `public-chat:<publicWebSocketChannel>` (фид `blogger:12275881` принят сервером — но проверить доставку, имя фида могло смениться), Origin `https://live.vkvideo.ru`, ping `{}`↔`{}`, connect-reply ttl 2592000/ping 25; сверить типы событий (`message`, `cp_reward_demand`, `stream_start`/`stream_end`, `stream_online_status`, `stream_like_counter`, `actions_journal_new_event`) и блоки text/smile/mention/link с фактическими кадрами; при расхождении — точечные правки транспорта и `docs/research/vk-live-chat-api.md`/`api-notes.md` (например: `smile/user_set/` теперь требует авторизацию — 401 анонимом).
  - Файлы: `src/vk/mod.rs`, `src/vk/models.rs`, `src/vk/transport.rs`, `src/ui/main.rs`.
  - Логирование: verbose — DEBUG: token получен (не печатать), подписка/ack, каждое сообщение; WARN: неизвестные типы; INFO: подключение.
  - Проверка: юнит-тесты задачи 9; ручная проба живого канала VK.
- [ ] Задача 9 (проверка готового): `cargo test` (было 106 passed на commit 80026d8); при получении живого message-кадра из смоука — сопоставить с фикстурой `vk-chat-message.json` и дополнить её при несовпадении схемы.
  - Файлы: `src/vk/tests/*`.
  - Логирование: INFO — прогон тестов.
  - Проверка: `cargo test` зелёный.

### Фаза 5: Документация
- [ ] Задача 10: Документация (обязательный чекпоинт, маршрут `/aif-docs`): `docs/integrations.md` — §4 Kick переписать под Centrifugo guest-протокол (схема, лимиты/коды, источники с датами), §5 VK актуализировать (Centrifugo v2 вместо hello/message/subscribe + chatToken), §1 сводка-статусы; `docs/src-reference.md` — новые файлы (`kick/realtime.rs`, `vk/*`); финальные правки `docs/research/api-notes.md`.
  - Файлы: `docs/integrations.md`, `docs/src-reference.md`, `docs/research/api-notes.md`.
  - Логирование: n/a.
  - Проверка: `/aif-verify` — доки согласованы с кодом; противоречий §4/§5 с реализацией нет.

## Commit Plan
- **Commit 1** (после задач 1–2): "docs: kick realtime research — guest JWT, centrifugo protocol, live probes"
- **Commit 2** (после задачи 3): "feat(kick): realtime REST client (connection + guest token)"
- **Commit 3** (после задач 4–6): "feat(kick): centrifugo chat transport with emote tokens and tests"
- **Commit 4** (после задачи 7): "feat(kick): wire new transport, channel profile, drop pusher leftovers"
- **Commit 5** (после задач 8–9): "feat(vk): experimental vkvideo live chat transport"
- **Commit 6** (после задачи 10): "docs: refresh integrations (kick centrifugo, vk live)"

## Next Steps
Запуск реализации: `/aif-implement` (контекст: план `.ai-factory/plans/kick-unblock-and-platform-apis.md`, Testing: yes, Logging: verbose, Docs: yes → обязательный чекпоинт `/aif-docs` в задаче 10).