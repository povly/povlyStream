# VK Видео Live: чат без токена (справочник Task 25)

> Дата сверки: **2026-12-19**. Статус модуля: **экспериментальный**, контракт неофициальный.

## 1. Вывод исследования

- **Официальный DevAPI** (`api.live.vkvideo.ru/v1` + кабинет `dev.live.vkvideo.ru`,
  анонс — habr.com/ru/news/894268): hook-события сторонних приложений — follow,
  подписки, стрим-старт/стоп/пауза, rewards, raid, ping — **сообщений чата не
  содержат**; регистрация приложения обязательна (VK ID, `forceAuth: true`),
  API-ключ привязан к пользователю/каналу. → **для анонимного чтения чужого чата
  непригоден**. Повторная проверка при будущей фазе авторизации.
- **Чтение чата** — неофициальная схема, подтверждена исходниками
  `vklive-message-client@5.3.2` (github.com/thearturca/vkplay-live-message-client,
  `src/client.ts`, `services/CentrifugeClient.ts`, `services/VkplApi.ts`) и
  публичным API стрима из `streamlink/plugins/vkvideolive.py`. Реализована ниже (§2).
  Сводка — `docs/research/api-notes.md` (Task 24.1).

## 2. Протокол чата (Centrifugo v2, чтение анонимно)

### REST (base `https://api.live.vkvideo.ru/v1`)

| Вызов | Ответ (поля) | Заметки |
|---|---|---|
| `GET /blog/<channel>` | `publicWebSocketChannel` (`"...:<id>"` — брать часть после `:`), `blogUrl`, `owner{id,name}` | `channel` — slug канала |
| `GET /ws/connect` | `{token?: string}` | анонимно; токен для `connect`-кадра |

### WebSocket

- URL: `wss://pubsub.live.vkvideo.ru/connection/websocket?cf_protocol_version=v2`
- Заголовки: `Origin: https://live.vkvideo.ru` (+ браузерный UA).
- Ping/pong: пустые кадры `{}` в обе стороны (Centrifugo v2).
- `{"connect":{"token":"<из /ws/connect>","name":"js"},"id":1}` → ответ с `id:1`.
- Подписка на чат — **без токена**:
  `{"subscribe":{"channel":"public-chat:<publicWebSocketChannel>"},"id":2}` → ответ `id:2`
  (при ошибке — `{"id":2,"error":{...}}`).
- Публичны также `channel-info:<id>` (статус стрима); `channel-info-manage:<id>`
  требует `GET /v1/ws/subscribe?channels=...` с авторизацией (вне MVP).

### События (кадры `push.pub.data`, поле `type`)

| type | Значение | Наша обработка |
|---|---|---|
| `message` | сообщение чата: `data{author{displayName,nick,name,id}, data: blocks[], id, isPrivate, parent?, threadId?}` | → `ChatEvent::Message` |
| `stream_start` / `stream_end` | статус стрима | DEBUG (вне MVP VK) |
| `stream_online_status`, `cp_reward_demand`, `stream_like_counter`, `actions_journal_new_event` | инфо/награды/лайки/фолловеры | DEBUG (вне MVP VK) |
| прочее | смена контракта | WARN |

Блоки `blocks[]` (`type`): `text{content}`, `smile{name, smallUrl…}`,
`mention{nick|displayName|name}`, `link{content,url}`. MVP-рендер: текст
конкатенацией, smile → `:name:`, mention → `@ник`, link → content/url.
Отправка сообщений — только с пользовательским токеном (localStorage `auth`) — вне MVP.
Чат живёт и без активного стрима.
