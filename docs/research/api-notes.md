# Заметки: API и чат в чужих приложениях (без токена)

> Task 24.1 плана `multi-platform-chat-mvp.md`. Дата сверки: **2026-12-19**.
> Формат: платформа → что доступно без токена → что внедряем.

## Twitch

- Анонимный IRC-чат — **реализовано** (`src/twitch/`, крейт `twitch-irc`).
- **GraphQL** `https://gql.twitch.tv/gql` — публичный Client-ID веб-клиента:
  `kimne78kx3ncx6brgo4mv6wki5h1ko` (подтверждён по `streamlink/plugins/twitch.py`;
  старый `…mv6w050j9` отклоняется сервером — «Client-ID header is invalid», ротация).
  Эмпирически проверено 2026-12-19: анонимный запрос `{ user(login) { login displayName
  followers { totalCount } } }` отвечает данными без OAuth.
  - Без OAuth работают публичные persisted-query операции: профили, статусы стримов,
    badges, счётчики. Часть операций требует `Authorization: OAuth <токен>`; для
    усиления проверок появился `https://gql.twitch.tv/integrity` (см. twitch.py streamlink).
- **Внедряем:** кандидатом на будущее — статус стрима/профиль в карточке зрителя.
  Для MVP-чата GQL не нужен.

## YouTube (innertube)

- Чат — **реализовано** (`src/youtube/`), эмодзи-runs с URL — реализовано
  (`NativeEmote::with_url`), `authorExternalChannelId` (id автора) — в моделях
  `TextMessageRenderer` (пригодится досье), суммы суперчатов, мембершип —
  маппятся в системные.
- Ничего блокирующего для MVP; отдельные будущие задачи не требуются.

## Kick (после миграции на Centrifugo)

- **Статус:** WS-чат заблокирован WAF по TLS-отпечатку для не-браузерных клиентов
  (фикс в плане, Task 23, 2026-12-18); старый Pusher-ключ отозван на всех кластерах.
- **Чужие реализации** (Social Stream Ninja, сверка 2026-12-19): чтение чата —
  DOM popout-страницы `kick.com/popout/<channel>/chat` в реальном браузере;
  структурированные события — «bridge»-страница с WS внутри Electron (браузерный
  стек TLS). То есть сторонние клиенты обходят WAF именно браузерным контекстом.
- **Вывод для povly-stream (Rust, reqwest/tokio-tungstenite):** без браузерного
  контекста невоспроизводимо. `src/kick/transport.rs` готов и стартует при смене
  WAF/обходе сообществом; альтернативы — фаза авторизации или официальный API
  (`dev.kick.com` анонимного чтения чата не даёт).

## VK Видео Live

- **Официальный DevAPI** (`api.live.vkvideo.ru/v1`, кабинет `dev.live.vkvideo.ru`):
  hook-события сторонних приложений — `channel_follow_*`, `channel_stream_*`,
  `channel_subscription_*`, `chat_winner_selected`, `raid_start`, `ping_*`
  (из app-config портала, 2026-12-19) — **сообщений чата нет**; регистрация
  приложения с авторизацией VK ID (`forceAuth: true`), API-ключ привязан к
  пользователю. → **для анонимного чтения чужого чата непригоден**.
- **Неофициальная схема — подтверждена исходниками** `vklive-message-client@5.3.2`
  (thearturca, сверка 2026-12-19). Centrifugo v2:
  1. `GET https://api.live.vkvideo.ru/v1/ws/connect` → токен подключения WS
     (анонимно; `Authorization` не нужен — клиент добавляет его только при наличии).
  2. `GET /v1/blog/<channel>` → инфо канала, поле `publicWebSocketChannel`.
     Стрим: `GET /v1/blog/<channel>/public_video_stream` (без токена, `Referer:
     https://live.vkvideo.ru` — подтверждено `streamlink/plugins/vkvideolive.py`).
  3. WS `wss://pubsub.live.vkvideo.ru/connection/websocket?cf_protocol_version=v2`,
     заголовок `Origin: https://live.vkvideo.ru`.
  4. `{"connect":{"token":"<токен из /ws/connect>","name":"js"},"id":1}`;
     ping/pong — пустые кадры `{}` в обе стороны.
  5. Подписка на чат — **без токена**: `{"subscribe":{"channel":"public-chat:<publicWebSocketChannel>"},"id":2}`.
     Публичные также `channel-info:<id>`; `channel-info-manage:<id>` требует
     `GET /v1/ws/subscribe?channels=channel-info-manage:<id>` (с авторизацией).
  6. Сообщения: `push.pub.data.type == "message"` (текст, автор, смайлы);
     события: reward (баллы), stream-status, follower, лайки.
  7. Смайлы канала: `GET /v1/blog/<channel>/smile/user_set/`.
  8. Чат работает и без активного стрима (README библиотеки).
- Отправка сообщений — только с токеном пользователя (localStorage `auth`) — вне MVP.
- **Внедряем (Task 25):** транспорт Centrifugo v2 по схеме выше; чтение анонимно →
  режим «экспериментальный» за feature-флагом. §5 `docs/integrations.md` устарела
  (`hello/message/subscribe` + `chatToken` из страницы) — актуализировать при
  реализации Task 25.

## Источники (все — 2026-12-19)

- github.com/thearturca/vkplay-live-message-client — `src/client.ts`,
  `src/services/CentrifugeClient.ts`, `src/services/VkplApi.ts`
- github.com/streamlink/streamlink — `plugins/twitch.py` (CLIENT_ID, integrity),
  `plugins/vkvideolive.py` (публичный API стрима)
- github.com/steveseguin/social_stream — `docs/agents/08-platform-sources/kick.md`,
  `providers/kick/core.js` (Kick: DOM + Electron bridge)
- dev.live.vkvideo.ru — app-config (hook-события, forceAuth); habr.com/ru/news/894268
- registry.npmjs.org — `vklive-message-client@5.3.2`
- Эмпирика: `curl https://gql.twitch.tv/gql` с публичным Client-ID — OK
