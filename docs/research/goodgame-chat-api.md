# GoodGame: чат без токена (ресёрч Task A1, план goodgame-chat-and-overlay-parity, 2026-12-25)

> Пробы живые: WS `wss://chat-1.goodgame.ru/chat2/` (node 24, глобальный WebSocket,
> без Origin-заголовка), REST curl, `global.json`, favicon/логотип. Источник доков:
> GitHub `GoodGame/API`, `Chat/protocol2.md` (v1 `Chat/protocol.md` — deprecated).

## 1. Вывод исследования

- **Чтение гостем — да**, без токена и auth: `join` по числовому `channel_id`
  отдаёт `success_join` с `user_id: 0`. Гость — readonly (отправка — фаза авторизации).
- **Официальный сервер сам держит соединение живым**: кадры `channel_counters`
  приходят регулярно без запросов — клиентский ping/pong протоколом не предусмотрен,
  наш watchdog тишины должен засчитывать их как активность.
- **`join` несуществующего `channel_id` НЕ возвращает `error`** — сервер принял
  `999999999` как обычный канал. Валидация канала — на этапе REST-резолва (у нас).
- `color` сообщения в v2 — **имя статуса** (`"premium"`, `"moderator"`), не hex.
  Палитру имён рисуем сами (см. §4).
- Резолв имя→id: `GET /api/getchannelstatus?id={key}` → XML `<stream_id>`; канал не
  найден → **пустой `<root/>` с HTTP 200** (не ошибка транспорта — проверять тело).
- `channel_history` отдаёт последние сообщения канала (бэкфилл — опционально, в MVP не используем).
- Смайлы: `global.json` — 313 общих + 569 канальных наборов; png + gif URL по полям.

## 2. Протокол чата (GG v2, чтение гостем)

### REST (резолв канала)

```
GET https://goodgame.ru/api/getchannelstatus?id=Miker
User-Agent: браузерный (эмпирика kick/vk)
→ 200 text/xml:
<?xml version="1.0"?><root><stream id="5"><stream_id>5</stream_id><key>Miker</key>
<premium>true</premium><title>...</title><status>Dead</status><viewers>203</viewers>
<usersinchat>37</usersinchat>...</stream></root>
```

- `stream_id` — тот самый числовой `channel_id` для `join` (Miker → 5).
- Канал не найден: `200` + `<root/>` — пустой корень.
- `GET /api/4/channel/{key}` → 404 (не использовать).
- Парсинг: без новых зависимостей — извлечение тега `<stream_id>` (или `quick-xml`,
  если ручной разбор окажется хрупким; решить при A3).

### WebSocket

```
wss://chat-1.goodgame.ru/chat2/
```

Кадр: `{"type": "...", "data": {...}}`. Подтверждённая последовательность:

1. сервер → `welcome` `{protocolVersion: 2}` (сразу после апгрейда)
2. клиент → `get_channels_list {start, count}` → сервер → `channels_list`
   (сортировка по числу клиентов; необязательный шаг — у нас id известен из REST)
3. клиент → `join {channel_id, hidden: 0, mobile: false, reload: false}`
   → сервер → `success_join` (`user_id: 0`, `name: ""` для гостя; содержит
   `channel_key`, `channel_streamer`, `motd`, `clients_in_channel`, `smile_only_mode`)
4. клиент → `get_channel_history {channel_id}` → `channel_history {messages: [...]}`
   (ранние первее; необязательный шаг)
5. клиент → `unjoin {channel_id}` → `unjoin {success: true}` при отключении

### Кадры (поле `type`)

| type | Направление | Смысл для нас |
|---|---|---|
| `welcome` | S→C | `protocolVersion: 2` — сверка версии |
| `channels_list` | S→C | топ каналов (не используем) |
| `success_join` | S→C | подключены (⇒ `ChatEvent::Connected` на уровне хаба) |
| `message` | S→C | сообщение чата (см. поля ниже) |
| `channel_history` | S→C | последние сообщения (опциональный бэкфилл) |
| `channel_counters` | S→C | счётчики зрителей, **регулярно — keepalive** (наблюдаемо каждые несколько секунд) |
| `motd`, `setting`, `slowmod` | S→C | настройки канала — DEBUG |
| `user_ban`, `user_warn` | S→C | модерация — системная строка (опционально) |
| `poll_*`, `update_channel_info*` | S→C | голосования/статус стрима — DEBUG |
| `error` | S→C | `{errorMsg}` — ошибки прав/синтаксиса; на неизвестный канал НЕ приходит |
| `teleport_*` | S→C | рейд-перенос — DEBUG |

### Поля `message` (проба из `channel_history`, живой канал KinoZALL #221231)

```json
{
  "channel_id": "221231", "user_id": 1733464, "user_name": "bems_",
  "user_rights": 0, "premium": 1, "premiums": ["0"], "resubs": {"0": 2},
  "staff": 0, "color": "premium", "icon": "ggplus", "role": "", "mobile": 0,
  "payments": 0, "gg_plus_tier": 4, "isStatus": 0,
  "message_id": 1798201897326, "timestamp": 1798201896,
  "text": "ну по факту"
}
```

- `text` содержит коды смайлов как текст (`sing` и т.п.) — токенизация общим
  словарём `emotes` (фаза B), как BTTV/7TV.
- `message_id` — число (строка при serde-десериализации допускает оба варианта).
- `timestamp` — unix-секунды (время сервера).

## 3. Смайлы (`https://goodgame.ru/js/minified/global.json`)

- `Smiles` — общие (313), `Channel_Smiles` — по числовому `channel_id` (569 ключей).
- Поля смайла: `name` (код в тексте), `img` / `img_big` (png, с cache-buster `?0`),
  `img_gif` (gif, есть у `animated: true`), `donat`, `premium`, `paid`, `channel_id`.
- Масштабы: 1x → `img`, 2x → `img_big`, анимация → `img_gif` (провайдер отдаёт
  URL по масштабам, существующий контракт `NativeEmote.url_at/best_url`).

## 4. Цвет и бейджи

- `color` v2 — имя статуса. Своя палитра имён (рекомендация):
  `premium → #F0B232` (золото), `moderator → #43B85B`, `streamer → #FE4B4B`,
  `staff → #0058DC`, `admin → #CB0505`, `casual/прочее → нейтральный темы`.
- Бейджи из полей кадра: `user_rights` 10/20/30/40/50 →
  помощник/стример/модератор/супермодератор/админ; `staff=1` → стафф GG.
- **Супер-статусы** (поле `icon` = класс веб-чата: top1/star/moderator/staff/
  helper/diamond/crown/undead/cup/coin/eagle/phone/ios/android/lawyer/
  mushroom/cherry/fire/retroghost/tank/win/invader) → SVG-маски
  `goodgame.ru/images/chat-svg-icons/<Pascal>24px.svg` (монохром белым,
  все 22 — живая проба 200; ggplus — шрифтовой глиф, SVG нет). Тултипы:
  top1 «Супер-статус», star «Премиум зритель» (из DOM пользователя).
- **Канальный премиум** — цветной PNG: `/files/icons/<channel_id>-<tier>-48.png`
  (класс `icon-star type-N` + inline-background в веб-чате; тултип
  «Премиум зритель»; проба 200 image/png). tier = `paymentsAll[channel_id]`,
  арта есть не у всех уровней (404 → негативный кеш картинок).
- **Фирменный цвет платформы**: сайт — сине-серый бренд: тема `#233056`/`#52709c`,
  акценты `#4f98ff`/`#43b85b`; favicon ≈ стальной синий `#3A5A8A`. Рекомендация
  для точки/иконки платформы: `0x3F5F8F` — отличим от VK `#0077FF` и Twitch
  `#9146FF`. Логотип — монолитный белый знак `!!` (`static.goodgame.ru/images/svg/new-logo.svg`)
  — берём как основу монохромного глифа `goodgame.svg`.
- Официальный бот GG в пробах не встретился; эвристика `hide_bots` («bot» в нике)
  накрывает `Bot` — отдельный список не нужен.

## 5. Рекомендации адаптеру (Task A3)

- `connect(имя канала)` → `api::resolve` (пустой `<root/>` → `ChannelNotFound`) →
  WS → `join` → `success_join` считается подключением.
- REST-таймаут 10 c, браузерный UA (паттерн kick/vk), thiserror `GoodGameError`.
- Watchdog тишины 90 c (как VK): `channel_counters` засчитывать как активность.
- Неизвестные типы кадров — DEBUG без разрыва потока (смена контракта → WARN).
- `message` → `ChatMessage`: автор = `user_name`, id = `message_id`, время из
  `timestamp` (UTC HH:MM), цвет/бейджи из §4, текст как есть.
- Отправка → `TransportError::Unsupported` (фаза MVP, как у всех адаптеров).