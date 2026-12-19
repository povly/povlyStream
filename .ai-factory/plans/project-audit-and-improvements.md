# Implementation Plan: Комплексный аудит povly-stream — надёжность, платформенные API, оптимизации, качество

Branch: none (`git.create_branches: false` — работа в текущей ветке `main`)
Created: 2026-12-19

## Original Request
как специалист инжинер, тестировщик, сеньор. ПОсмотри всме дыри, фичи, возможности, апишки поизучай по платформам! улучшения, оптимизации, кароче все что можно!

## Settings
- Testing: yes
- Logging: verbose
- Docs: yes
- Commit strategy: incremental
- Development methodology: implementation-first

## Источники планирования

Аудит проведён двумя Explore-агентами 2026-12-19 (полные отчёты в истории сессии):

1. **Аудит надёжности** — 12k строк `src/`: топ-5 критичных находок (block_on-дедлок UI, немониторимый JoinHandle хаба, WS без watchdog, retry-шторм картинок, блокировка pump загрузкой смайлов).
2. **Платформенные API** — по каждой платформе: готово / частично / не используется + топ-10 фич-кандидатов с оценкой S/M/L.

Команды верификации: `cargo fmt` → `cargo clippy -- -D warnings` → `cargo build` → `cargo test` (source: `.ai-factory/rules/base.md`, sha256 `faba552a6aeba066763a4eded700f51dac365c1ed8c101a74b2a292ffab8848c`; каталог `ai-factory commands --json` revision_sha256 `9e16bdafe47f072a91a9df9f30bca250419cdc07893a2a8a5451de6bc45824f5` — пуст для Cargo, команд не добавил).

## Tasks

### Phase 1: Критические фиксы надёжности (P0)

- [x] Task 1: Мониторинг задач связей в хабе. В `src/chat/hub.rs` (spawn в ~строках 99, 141): обернуть тело задачи связи так, чтобы паника транспорта (например `expect` в `Default` у youtube/vk-фабрик) не оставляла связь «навсегда онлайн»: при завершении JoinHandle с `JoinError::is_panic()` синтезировать `ChatEvent::Disconnected` в `event_tx` и запустить цикл переподключения с существующим backoff. Приёмка: unit-тест с MockTransport-паникой → событие Disconnected пришло, повторная попытка запланирована. Файлы: `src/chat/hub.rs`. Логирование: `tracing::error!("[hub] задача связи {key} паниковала: {err}")`, INFO при перезапуске.
- [x] Task 2: Watchdog неактивности EventSub WS. `src/twitch/eventsub.rs` (~355, 399): `stream.next().await` обернуть в `tokio::time::timeout` (порог 90 c: сервер обещает keepalive каждые 30 c); по таймауту — трактовать как обрыв: закрыть сокет, пройти штатный цикл переподключения подписки. Приёмка: unit-тест с tokio time pause — мёртвый поток триггерит реконнект. Файлы: `src/twitch/eventsub.rs`. Логирование: `[twitch.eventsub]` WARN «нет сообщений {secs} c — реконнект».
- [x] Task 3: Watchdog неактивности VK WS. `src/vk/transport.rs` (~571-575): тот же паттерн `timeout` на `stream.next()`; порог по интервалу ping Centrifugo (90 c с запасом); по таймауту — реконнект через существующий механизм хаба. Приёмка: unit-тест аналогично Task 2. Файлы: `src/vk/transport.rs`. Логирование: `[vk]` WARN + INFO реконнект.
- [x] Task 4: Убрать `block_on` из UI-потока. `src/ui/main.rs` (361 send, 485/522/571 connect/disconnect): клик-хендлеры не держат `hub.lock()` через await и не блокируют главный поток: команда уходит в задачу хаба, ответ — через существующий pump/канал; команду disconnect/connect ограничить таймаутом 5 c (сверх — статус ошибки в UI, связь помечается «переподключение»). Приёмка: unit-тест `hub.disconnect` с полным bounded-каналом возвращает ошибку по таймауту, а не блокирует; ручная проверка — disconnect при флуде не фризит окно. Файлы: `src/ui/main.rs`, `src/chat/hub.rs` (при необходимости async-командный API). Логирование: `[ui]` DEBUG команда → отправлена/таймаут.
- [x] Task 5: Pump без блокировки на загрузке смайлов. `src/ui/main.rs` (91-106): загрузку канальных наборов спавнить без `.await` в pump-цикле (гонки закрывает существующий `in_flight`); ошибка джойна логируется, не глотается (`unwrap_or_default` убрать). Приёмка: pump-цикл дренирует события во время загрузки наборов (юнит с отложенным провайдером). Файлы: `src/ui/main.rs`. Логирование: `[ui.emotes]` WARN при ошибке загрузки набора.
- [x] Task 6: Негативный кеш загрузок картинок. `src/emotes/images.rs` + `src/ui/views/chat_panel.rs` (213-217): при неудаче загрузки записывать в кеш негативную запись с TTL (60 c) и экспоненциальным backoff (до 10 мин), чтобы упавший URL не запрашивался на каждый кадр рендера. Приёмка: unit-тест — после mark_failed повторный `request` в течение TTL не даёт новой загрузки. Файлы: `src/emotes/images.rs`, `src/ui/views/chat_panel.rs`. Логирование: `[emotes.images]` WARN «ошибка загрузки {url}: {err}, retry через {backoff}s».
- [x] Task 7: Ограничение тела ответа до буферизации. `src/emotes/images.rs` (79-80) и `src/infrastructure/http_client.rs` (92-99): не читать всё тело целиком — читать чанками с проверкой content-length и жёстким лимитом 16 МБ (`take`), при превышении — обрывать с ошибкой. Приёмка: unit-тест с превышающим лимит ответом → ошибка лимита, память не растёт сверх лимита. Файлы: `src/emotes/images.rs`, `src/infrastructure/http_client.rs`. Логирование: `[emotes.images]` WARN при обрыве по лимиту.
- [x] Task 8: Тесты фазы 1 (depends on 1-7). Прогнать `cargo test`; убедиться, что новые юнит-тесты покрывают: паника задачи → Disconnected; watchdog-таймауты EventSub/VK; таймаут команд UI; негативный кеш; лимит тела. Файлы: `src/chat/hub.rs`, `src/twitch/eventsub.rs`, `src/vk/transport.rs`, `src/emotes/images.rs` (тесты рядом с кодом, стиль существующих `#[cfg(test)]`). Логирование: не добавлять нового; тесты используют уровень трассировки по умолчанию.

### Phase 2: Ресурсы и устойчивость (P1)

- [x] Task 9: Eviction дискового кеша картинок. `src/emotes/images.rs` + `src/emotes/cache.rs`: лимит каталога кеша (512 МБ) — чистка при старте приложения (spawn-задача) по mtime LRU; `EmoteCache` — верхняя граница записей (например 1024, вытеснение редчайше используемых). Приёмка: unit-тест с tempdir — при превышении лимита старейшие файлы удаляются. Файлы: `src/emotes/images.rs`, `src/emotes/cache.rs`, `src/ui/main.rs` (запуск чистки). Логирование: `[emotes.cache]` INFO «очищено {n} файлов, {size}».
- [x] Task 10: Jitter backoff. `src/chat/hub.rs`: добавить ±20% случайный jitter к экспоненциальному backoff, чтобы связи не реконнектились синхронно; сброс на успех не менять. Приёмка: unit-тест — серия задержек в пределах [0.8x, 1.2x] номинала. Файлы: `src/chat/hub.rs`. Логирование: `[hub]` DEBUG «retry через {delay:?}».
- [x] Task 11: Graceful shutdown. `src/app/mod.rs` + `src/chat/hub.rs` + транспорты: обработчик закрытия окна → best-effort disconnect всех связей с коротким таймаутом (2 c): WS close-фреймы (kick/vk/eventsub), IRC part/QUIT где доступно в twitch-irc, затем штатный abort задач (существующий `ConnectionCtl::drop` остаётся страховкой). Приёмка: unit-тест — disconnect-путь мока отправляет close; ручная проверка — закрытие окна не оставляет «аномальных обрывов» в логах тестового сервера (опционально). Файлы: `src/app/mod.rs`, `src/chat/hub.rs`, `src/kick/transport.rs`, `src/vk/transport.rs`, `src/twitch/eventsub.rs`. Логирование: `[app.shutdown]` INFO порядок закрытия, WARN при таймауте.
- [x] Task 12: Гигиена ошибок (точечные фиксы аудита). (а) `src/twitch/helix.rs:186` — результат `fs::set_permissions(0700)` логировать при ошибке; (б) `src/twitch/eventsub.rs:525` — `unwrap_or_default` на `text()` заменить на лог тела ошибки (WARN); (в) `src/ui/main.rs:106` — логировать ошибку джойна; (г) `src/emotes/images.rs` — `download` перевести с `anyhow` на `EmoteError` (`src/emotes/models.rs`); (д) `src/youtube/transport.rs` и `src/vk/transport.rs` — убрать паникующие `Default`/`expect`: fallible-конструктор, при неудаче транспорт переходит в состояние ошибки (`next_event` отдаёт `TransportError` и завершает поток), а не паникует в tokio-задаче. Приёмка: `cargo clippy` не добавил warning'ов; юнит-тест: неудачный конструктор не паникует, поток завершается ошибкой. Файлы: `src/twitch/helix.rs`, `src/twitch/eventsub.rs`, `src/ui/main.rs`, `src/emotes/images.rs`, `src/emotes/models.rs`, `src/youtube/transport.rs`, `src/vk/transport.rs`. Логирование: теги модулей (`[twitch.helix]`, `[twitch.eventsub]`, `[ui]`, `[emotes.images]`, `[youtube]`, `[vk]`).
- [x] Task 13: Тесты фазы 2 (depends on 9-12). Прогнать `cargo test`; убедиться в покрытии eviction, jitter-границ, close-путей shutdown, fallible-конструкторов. Файлы: рядом с изменёнными модулями. Логирование: без нового.

### Phase 3: Быстрые платформенные фичи (S)

- [x] Task 14: Статусы линков Kick и VK. Добавить `ChatEvent::PlatformStatus { platform, channel, live: bool, viewers: Option<u64> }` в `src/chat/models.rs`; Kick: подписаться на фид `channel.<id>` (`StreamerIsLive`/`StopStreamBroadcast`) в `src/kick/transport.rs`; VK: фид `channel-info:<id>` (`stream_online_status`: isOnline, viewers) в `src/vk/transport.rs`; `src/state/mod.rs` — `AppState::apply` обновляет LinkState вкладки; рендер статуса в `src/ui/` (существующие цвета/подсказки `platforms.rs`). Приёмка: фикстуры обоих платформ → события статуса → состояние вкладки. Файлы: `src/chat/models.rs`, `src/chat/transport.rs` (док-контракт порта), `src/kick/transport.rs`, `src/vk/transport.rs`, `src/state/mod.rs`, `src/ui/main.rs`. Логирование: `[kick]`/`[vk]` INFO смена live-статуса, `[state]` DEBUG apply.
- [x] Task 15: Kick channel_profile в UI. Снять `#[allow(dead_code)]` с `KickApi::channel_profile` (`src/kick/api.rs`) и подключить к карточке зрителя/шапке вкладки (аватар, титул, фолловеры) через существующий паттерн фоновых задач. Приёмка: тест-фикстура REST-ответа → данные в карточке; ручная проверка на реальном канале. Файлы: `src/kick/api.rs`, `src/ui/views/user_card.rs`, `src/ui/main.rs`. Логирование: `[kick.api]` DEBUG запрос/ответ, `[ui.user_card]` DEBUG применение.
- [x] Task 16: Тесты фазы 3 (depends on 14-15). Юнит-тесты парсинга новых фидов (Kick `channel.<id>`, VK `channel-info`) на фикстурах; прогон `cargo test`. Файлы: `src/kick/transport.rs`, `src/vk/transport.rs`, фикстуры рядом с существующими. Логирование: без нового.

### Phase 4: Доменные улучшения чата (M)

- [x] Task 17: Реальные удаления сообщений. Добавить `id: Option<String>` в `ChatMessage` (`src/chat/models.rs`) и `ChatEvent::MessageDeleted { platform, message_id }`; Twitch: разбирать IRC `CLEARMSG` (тег `target-msg-id`) в `src/twitch/transport.rs` — ⚠️ ограничение twitch-irc 6.2: `ServerMessage::try_from` отбрасывает CLEARMSG (недостижим в read-only IRC; обработчик-арм на месте, заработает после перехода на сырой IRC/EventSub в фазе авторизации); Kick работает полностью; Kick: `MessageDeletedEvent` вместо серой системной строки — реальное удаление по id (`src/kick/transport.rs`); `src/state/mod.rs`: `apply` удаляет сообщение из истории по (platform, id). Приёмка: фикстуры CLEARMSG/MessageDeleted → сообщение исчезает из снапшота; юнит-тест `AppState::apply`. Файлы: `src/chat/models.rs`, `src/chat/transport.rs`, `src/twitch/transport.rs`, `src/kick/transport.rs`, `src/state/mod.rs`. Логирование: `[twitch]`/`[kick]` DEBUG событие удаления, `[state]` DEBUG «удалено {id}».
- [ ] Task 18: Twitch бейджи-картинки. `src/twitch/helix.rs`: `chat/badges/global` + `chat/badges/broadcaster` (учёт 429/Retry-After существующий); маппинг тега бейджа из IRC → URL картинки + тултип (тиры сабов 1-24); `Author.badges` (`src/chat/models.rs`) дополнить необязательным image/tooltip; рендер картинок в `src/ui/views/chat_panel.rs` и `user_card.rs` через существующий `ImageCache`. Приёмка: фикстура Helix-ответа → маппинг; ручная проверка в чате с сабами. Файлы: `src/twitch/helix.rs`, `src/chat/models.rs`, `src/state/mod.rs` (кеш бейджей канала), `src/ui/views/chat_panel.rs`, `src/ui/views/user_card.rs`. Логирование: `[twitch.helix]` DEBUG загрузка бейджей, WARN при 429.
- [ ] Task 19: Kick фид chatroom_<id>. `src/kick/transport.rs`: подписка на второй фид; `GiftedSubscriptionsEvent`, `KicksGifted`, `RewardRedeemedEvent` → системные сообщения с акцентом; пины `PinnedMessageCreated/Deleted` → акцент/снятие (без доп. модели — System с признаком accent). Приёмка: фикстуры JSON → события System с текстом/акцентом. Файлы: `src/kick/transport.rs`, `src/chat/models.rs` (при добавлении accent в System). Логирование: `[kick]` DEBUG каждое событие фида.
- [ ] Task 20: Обогащение YouTube. `src/youtube/models.rs` + `transport.rs`: сохранять message id (renderer id); разбирать `headerBadges` (модератор/спонсор) → бейджи автора; суперчат/стикер — структурированная сумма с акцентом (цвет по уровням YouTube) вместо плоского System. Приёмка: фикстуры renderer'ов → модели; рендер акцента в `chat_panel.rs`. Файлы: `src/youtube/models.rs`, `src/youtube/transport.rs`, `src/chat/models.rs`, `src/ui/views/chat_panel.rs`. Логирование: `[youtube]` DEBUG новый renderer-тип.
- [ ] Task 21: Тесты фазы 4 (depends on 17-20). Прогон `cargo test`; фикстуры на каждый новый парсер (CLEARMSG, MessageDeleted, badges, подарки, headerBadges, superchat-уровни). Файлы: рядом с модулями. Логирование: без нового.

### Phase 5: Качество

- [ ] Task 22: `cargo clippy -- -D warnings` — ноль предупреждений по всему `src/`; фиксы в стиле существующего кода (без рефакторинга вне находок). Файлы: по выводу clippy. Логирование: без нового.
- [ ] Task 23: Финальный прогон качества (depends on 22): `cargo fmt` (табы, `rustfmt.toml`), `cargo build` (release-профиль без warning'ов), `cargo test` — все зелёные; добор unit-тестов на замеченные пробелы парсеров (VK v8 `nickColor`/`badges`/`roles`, Kick `badges_v2`, Twitch UserNotice `msg-param-*`) — минимум по одному позитивному и негативному случаю на пробел. Файлы: `src/vk/transport.rs`, `src/kick/transport.rs`, `src/twitch/transport.rs` (тесты). Логирование: без нового.

### Phase 6: Документация (обязательный чекпоинт /aif-docs)

- [ ] Task 24: Обновить документацию через `/aif-docs`: `docs/integrations.md` — новые фиды Kick (`channel.<id>`, `chatroom_<id>`), VK `channel-info`, Twitch badges/CLEARMSG; `docs/src-reference.md` — новые типы (`PlatformStatus`, `MessageDeleted`, id сообщений, негативный кеш, eviction); `docs/how-it-works.md` — graceful shutdown и watchdog-механика; `README.md` — только если меняется пользовательское поведение (настройки/команды). Файлы: `docs/integrations.md`, `docs/src-reference.md`, `docs/how-it-works.md`, `README.md`. Логирование: н/д.

### Phase 7: Диагностика и контакты (запрос пользователя 2026-12-19)

- [ ] Task 25: Экспорт логов для разработчика. Кольцевой буфер последних ~500 строк логов (кастомный `MakeWriter` рядом с `tracing-subscriber` в `infrastructure/logging.rs` — пишет и в stdout, и в `Mutex<VecDeque<String>>`); в окне настроек — кнопка «Скопировать логи для разработчика»: версия приложения, ОС, уровень `RUST_LOG`, буфер → буфер обмена (`cx.write_to_clipboard`); второй кнопкой — «Сохранить в файл» (`<cache>/povly-stream/logs/`). Файлы: `src/infrastructure/logging.rs`, `src/ui/settings.rs`. Логирование: `[diagnostics]` INFO копирование/сохранение. Приёмка: буфер наполняется (юнит-тест writer), кнопки появляются в настройках.
- [ ] Task 26: Контакты разработчика. Секция «Контакты / Сообщить о проблеме» в настройках (или «О программе»): ссылка на GitHub issues репозитория релизов (`docs/releases.md`, плейсхолдер `<owner>` уточняет владелец), Telegram/email — плейсхолдеры, кликабельно через `infrastructure::opener`. Файлы: `src/ui/settings.rs`. Логирование: `[ui.settings]` DEBUG открытие ссылок. Приёмка: секция видна, клик открывает браузер.

## Commit Plan
- **Commit 1** ✅ (после Task 1-8): "fix(chat): monitor connection tasks, add WS inactivity watchdogs, unblock UI and emote image loading"
- **Commit 2** (после Task 9-13): "fix(app): cache eviction limits, backoff jitter, graceful shutdown, error hygiene"
- **Commit 3** ✅ (после Task 14-16): "feat(platforms): Kick/VK live statuses and Kick channel profile in UI"
- **Commit 4** (после Task 17-21): "feat(chat): message deletions, Twitch badge images, Kick gift feed, YouTube enrichments"
- **Commit 5** (после Task 22-23): "chore(quality): clippy clean, fmt, parser edge-case tests"
- **Commit 6** (после Task 24): "docs: integrations, src-reference, how-it-works for audit changes"
- **Commit 7** (после Task 25-26): "feat(app): diagnostics log export and developer contacts"

## Вне рамок плана (кандидаты следующих планов)

L-сложность и фаза авторизации — сознательно не включены, чтобы план остался исполнимым одним циклом: OAuth PKCE Twitch + send() (все платформы), анимированные смайлы GIF/WebP-кадры + 7TV-варианты/zero-width, replies/threads (кросс-платформенная модель), пикер смайлов с автокомплитом, расширенные EventSub-подписки (online/фолловеры/сабы/channel points), модерация из карточки, Twitch GQL для статусов, история сообщений Kick. Вернуть в `/aif-roadmap`/`/aif-plan` отдельными планами.

## Проверка
```bash
cargo fmt
cargo clippy -- -D warnings
cargo build
cargo test
```
Источник: `.ai-factory/rules/base.md` (sha256 faba552a6aeba066763a4eded700f51dac365c1ed8c101a74b2a292ffab8848c); `ai-factory commands --json` revision 9e16bdafe47f072a91a9df9f30bca250419cdc07893a2a8a5451de6bc45824f5.
