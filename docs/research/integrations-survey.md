# Обзор интеграций: донаты, OBS, боты, баллы (ресёрч 2026-12-24)

> Собрано по официальным докам и открытым реализациям. Ссылки — в тексте.
> API донат-провайдеров и платформ меняются — сверять перед реализацией.
> Токены/пароли нигде не записываем — только плейсхолдеры.

## 1. DonationAlerts — официальный API ✅

Портал: <https://www.donationalerts.com/apidoc> (RU/EN).

- **OAuth**: Grant Type Authorization Code (+ refresh токены) и Implicit.
  Регистрация приложения в кабинете DA.
- **Скоупы (6)**: `oauth-user-show`, `oauth-donation-subscribe`,
  `oauth-donation-index`, `oauth-custom_alert-store`, `oauth-goal-subscribe`,
  `oauth-poll-subscribe`.
- **Realtime**: Centrifugo WS — (1) коннект к серверу → UUIDv4 client id,
  (2) подписка на приватные каналы, токены соединения берём их REST API,
  (3) подключение к приватным каналам (`$alerts:{id}`, `$goals:{id}`, `$polls:{id}`).
- **REST v1** (`https://www.donationalerts.com/api/v1`): `GET /alerts/donations`
  → `{ id, name, username, message, amount, currency, is_shown, created_at }`.
- **Бонус — Custom Alerts API** (`oauth-custom_alert-store`): можно ТРИГГЕРИТЬ
  виджеты DA из своего приложения (наш алерт-движок может рулить их оверлеем).
- Также: donation goals, polls, merchandise, promocode, sale alerts.
- Референс-библиотека (TS): `@donation-alerts/*` — github.com/StimulCross/donation-alerts.

## 2. Twitch

- **IRC отправка**: `PASS oauth:<token>` + `NICK <login>` (dev.twitch.tv/docs/chat/irc).
- **Лимиты чата** (dev.twitch.tv/docs/chat#rate-limits): 4 группы лимитов (API,
  чат, concurrent joins, joins). Превышение лимита сообщений → **молчаливое
  игнорирование на 1 час, КРОМЕ чатов, где бот broadcaster/мод/VIP**. Канонично:
  юзер ~20/30 с, мод ~100/30 с, verified ~50/30 с — таблица в HTML, числа сверить
  при реализации.
- **Модерация**: Helix moderator endpoints (timeout/ban/delete) — нужны
  `moderator:manage:*` скоупы и аккаунт с ролью мода в канале.
- **Send Chat Message API** (Helix) — отдельный rate-limit bucket, не тратит общий.
- EventSub WS уже используется в проекте (фолловеры, статусы стрима).

## 3. Kick — официальный публичный API ✅ (новое)

- **API**: `https://api.kick.com` (Swagger: api.kick.com/swagger/index.html,
  OpenAPI doc.yaml). **OAuth 2.1** на `https://id.kick.com`
  (/oauth/authorize, /oauth/token, /oauth/revoke, /oauth/token/introspect).
- **13 скоупов**; зоны: users, channels, livestreams, categories,
  **отправка chat-сообщений**, bans, channel rewards, KICKs, ads.
- **События** — подписанные **webhook'и** (POST на наш URL, задаётся в Developer
  tab), 10 типов: `chat.message.sent`, `channel.followed`,
  `channel.subscription.new|renewal|gifts`, `channel.reward.redemption.updated`,
  `livestream.status.updated`, `livestream.metadata.updated`,
  `moderation.banned`, `kicks.gifted`.
- ⚠️ **Для десктопа webhook'и не принять** (нужен публичный URL) → архитектура:
  чтение Kick остаётся на существующем Centrifugo guest-транспорте,
  официальный API — только отправка/наказания/награды.
- **Регистрация приложения**: настройки аккаунта → Developer tab, включённая 2FA;
  client ID/secret; app access token — client credentials; юзер-токены — OAuth 2.1.
- Обзор сторонний: kickbot.com/docs/api/start/kick-api. Официально: docs.kick.com.

## 4. YouTube

- **Квота подтверждена**: 10 000 юнитов/день на GCP-проект; чтение ~1 юнит,
  `liveChatMessages.insert` = **50 юнитов** → бюджет **~200 сообщений/день**.
  Отдельные бакеты: search.list 100 вызовов, videos.insert 100
  (developers.google.com/youtube/data/determine_quota_cost).
- Расширение квоты — запрос через Google Cloud Console (не гарантирован).
- `youtube.force-ssl` — sensitive scope: свой OAuth-клиент требует верификации
  Google (для личного проекта — режим Testing, токены на 7 дней!).
- Вывод прежний: **отправку на YT в первый релиз бота не включаем**.

## 5. VK Видео Live

- Появилось **официальное публичное API**: портал dev.live.vkvideo.ru,
  авторизация через **VK ID** (dev.live.vkvideo.ru/app/oauth-vk-id).
  Доки — SPA, вытащить текст без браузера нельзя: осмотреть вручную.
- В платформе есть **встроенный «чат-бот»** (Управление каналом → Чат-бот) —
  платформа официально разрешает ботам писать в чат трансляции.
- Политика VK API (dev.vk.ru/api/overview): только официально документированные
  методы — неофиц. Centrifugo guest-чтение могут закрыть в любой момент,
  официальный API приоритетен для будущего.

## 6. Донат-провайдеры (сводка)

| Провайдер | REST | Realtime | Примечание |
|---|---|---|---|
| DonationAlerts | ✅ v1 + OAuth | ✅ Centrifugo | самый полный; custom alerts; goals/polls |
| DonateX (donatex.gg) | ✅ `/api/v1` + Bearer | ✅ SignalR hub `/api/public-donations-hub` + webhooks | донаты, **кружочки (видео+голос)**, алерты, цели, Донатофон, рулетки; external-токен из кабинета |
| StreamElements | ✅ | ✅ Astro `wss://astro.streamelements.com` | pub/sub-топики, auth: data.token + token_type, PING 30s/PONG 70s, reconnect_token |
| Streamlabs | ✅ | ✅ socket.io `sockets.streamlabs.com?token=` | токен с `/socket/token`; donation: {name, amount, formatted_amount, currency, message} |
| Ko-fi | ❌ webhook only | webhook | ⚠️ нужен публичный endpoint; read-API нет |
| DonatePay | ❌ офиц. доков нет | неофиц. WS-коннекторы (github khoben/donatepay, antim0118/DonatePayAPI) | API-токен из кабинета; осторожно |
| CloudTips / Boosty | ресёрч | ресёрч | публичность API не подтверждена |

## 7. OBS — obs-websocket v5

- Протокол: `ws://127.0.0.1:4455`; OpCodes 0–9: Hello, Identify, Identified,
  Reidentify, Event, Request, RequestResponse, RequestBatch, RequestBatchResponse.
- Авторизация: SHA256(base64(salt + password)) + challenge из Hello.
- Запросы: сцены (SetCurrentProgramScene), источники (SceneItemEnable),
  стрим/запись, маркеры; батчи; подписка на фильтрованные события
  (github.com/obsproject/obs-websocket → docs/generated/protocol.md).
- **Rust-крейты (свой клиент не писать)**: `obws` (зрелый, docs.rs),
  `obs-websocket-rs` (Sans I/O ядро + tokio-клиент, vendored protocol 5.7.4,
  обновляется), `obsr`.

## 8. Как это сделано у других (референсы)

- **sogeBot** (Node.js, github.com/sogebot/sogeBot): points, timers, custom
  commands, overlays, OBS-интеграция — ближайший по фичам референс нашей фазы.
- **pajbot** (Python, github.com/pajbot/pajbot): модульная модерация (капс/ссылки/
  слова → timeout/delete/удаление), дуэли за поинты; архитектура «бот + web-админка
  + публичный API» (deepwiki.com/pajbot/pajbot).
- **StreamElements chatbot**: дефолтные команды жанра — !duel, !points, счётчики
  (docs.streamelements.com/chatbot/commands).
- **Chatterino** (C++/Qt): отправка от собственного аккаунта — подтверждение нашей
  схемы «по умолчанию от себя», отдельный бот-аккаунт опционален.

## 9. Выводы для povly-stream

1. **DonationAlerts — первый провайдер**: полный официальный API + СНГ-аудитория.
2. **DonateX — кандидат №2** (REST простой; SignalR нестандартен, но документирован).
3. **Kick**: бот через официальный API (chat send, bans, rewards); чтение — как
   сейчас (Centrifugo guest); webhook'и десктопу недоступны.
4. **OBS** — брать готовый крейт `obws`/`obs-websocket-rs`.
5. **YouTube** — за пределами первого релиза отправки (квота + верификация Google).
6. **VK** — осмотреть официальный API вручную; текущий guest-транспорт может
   закрыться в любой момент.
