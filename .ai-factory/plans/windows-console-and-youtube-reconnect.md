# План реализации: фикс постоянного переподключения YouTube и консольных окон на Windows

Branch: none (git.create_branches=false — работа в текущей ветке `main`)
Created: 2026-12-22

## Original Request

я сейчас нахожусь на винде, и вот баги заметил Ютуб постоянно переподключается
консольки вылезают на винде, когда происходит подключение

Уточнение пользователя:

надо сделать так чтобы консолька не вылезала, а то я играл в игру и вылезает на винду, и консольку на пару сек вижу

## Settings
- Testing: yes
- Logging: verbose
- Docs: yes  # yes => обязательный чекпоинт документации в /aif-implement
- Commit strategy: incremental
- Development methodology: implementation-first

## Requirements Reconciliation

Authority: пользовательский запрос (Original Request + уточнение в этой сессии);
архитектурные правила — `.ai-factory/ARCHITECTURE.md`; протоколы — `docs/integrations.md`;
контракт порта — док-комментарий `src/chat/transport.rs`.

| Решение / поддерживаемая комбинация | Источник | Проверка |
|--------------------------------------|----------|----------|
| Конец стрима YouTube → **не переподключаться** (статус «Отключено» в UI) | Ответ пользователя в этой сессии (вопрос «что делать при завершении стрима») | Hub-тест «Ended → Disconnected, фабрика не вызывается» + ручная проверка |
| Kick остаётся на curl-подпроцессе (WAF Kick режет reqwest по TLS-отпечатку — док-комментарий `src/kick/api.rs:3-7`); меняется только флаг процесса | `src/kick/api.rs` — модульная докa | Ручная проверка: подключение Kick на Windows без консольной вспышки |
| CREATE_NO_WINDOW применяется только на Windows (`cfg(windows)`), на Linux/macOS — no-op | `src/infrastructure/opener.rs` — кроссплатформенный спавн | Юнит-тест флага (Windows, `get_creation_flags`); сборка на 3 ОС в CI |
| Политика poll-цикла YouTube: см. таблицу комбинаций ниже | `src/youtube/transport.rs` — док-комментарий и `PollOutcome` | Юнит-тесты `RetryPolicy` и счётчиков + hub-тест Ended |

Поддерживаемые комбинации poll-цикла YouTube (исход × политика):

| Исход poll | Поведение после фикса | Проверка |
|------------|----------------------|----------|
| `Events` | Сброс retry-счётчиков, пауза ровно `timeoutMs` сервера (без изменений) | существующий тест `end_page_has_no_next_token` и соседние |
| `Err(Network/Parse)` — временная ошибка | In-place retry с паузой 1с → 2с → 4с (бюджет 3 попытки); исчерпан → teardown (`None`) → хаб со своим backoff | Юнит-тест `RetryPolicy::next_delay` + сброс счётчика при успехе |
| `InvalidContinuation` | Re-bootstrap, но пауза перед следующим poll = последний `timeoutMs` (дефолт 5000 мс), не 0; 3 подряд без успешного poll → teardown | Юнит-тест счётчика re-bootstrap |
| `Ended` (пустой `continuations`) | Транспорт шлёт `ChatEvent::Ended` затем `None`; хаб завершает связь **без** переподключения | Hub-тест со скриптом `[Ended]`, фабрика вызвана 1 раз |

Meaning preservation: PASS — формулировки задач сверены с исходным запросом и
ответами пользователя; модальность («чтобы консолька не вылезала», «постоянно
переподключается») сохранена как устранение видимых симптомов, поведенческое
решение по концу стрима зафиксировано явным ответом пользователя.

## Tasks

### Phase 1: Windows — подавление консольных окон

- [x] Task 1: Хелпер `CREATE_NO_WINDOW` в infrastructure
  - Создать `src/infrastructure/process.rs`:
    - `pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;`
    - `pub fn no_window(cmd: &mut std::process::Command)` — под `#[cfg(windows)]` ставит флаг через `std::os::windows::process::CommandExt::creation_flags`; под `#[cfg(not(windows))]` — no-op.
    - `pub fn no_window_tokio(cmd: &mut tokio::process::Command)` — аналогично для tokio (`tokio::process::Command::creation_flags` доступен на Windows); на остальных ОС — no-op.
    - Док-комментарий `//!` первой строкой: назначение (вспышки консольных окон дочерних процессов на Windows).
  - Экспортировать через `pub use` в `src/infrastructure/mod.rs` (публичный API модуля).
  - Тест под `#[cfg(windows)]`: `std::process::Command` после `no_window` возвращает `get_creation_flags() == CREATE_NO_WINDOW` (стабильно с Rust 1.74; edition 2024 — ОК).
  - Логирование: не требуется (чистый хелпер без логов; вызовы логируют на местах).
  - Files: `src/infrastructure/process.rs` (новый), `src/infrastructure/mod.rs`
  - Verification: `cargo build`, `cargo test`

- [x] Task 2: Флаг на curl-спавнах Kick (главный источник вспышек)
  - `src/kick/api.rs:170` (`channel_ids`) и `src/kick/api.rs:317` (`get_status_body`), `src/kick/realtime.rs:377` (`post_json_curl`): перед `.output()` вызвать `no_window_tokio(&mut cmd)` — переписать цепочку в `let mut cmd = tokio::process::Command::new("curl"); …; no_window_tokio(&mut cmd); let output = cmd.arg(…).output().await…`.
  - Логирование: существующие ERROR-логи спавна не трогать; добавить DEBUG `[kick.api]`/`[kick.realtime]` не нужно — место Hot при каждом connect.
  - Не менять протокол: curl остаётся (WAF), только флаг окна.
  - Files: `src/kick/api.rs`, `src/kick/realtime.rs` (depends on 1)
  - Verification: `cargo clippy`; вручную на Windows: подключить канал Kick — консоль не появляется

- [x] Task 3: Флаг на updater и opener
  - `src/infrastructure/updater.rs:282` (`certutil -hashfile`) и `:310` (`tar -xzf`): `no_window(&mut cmd)` перед `.output()`/`.status()` (std-Command).
  - `src/infrastructure/opener.rs:22` (`explorer`, Windows-ветка): `no_window(&mut cmd)` перед `.spawn()` — explorer GUI-подсистема, флаг «для порядка», вспышек не даёт, но защищает от краевых конфигураций.
  - Linux/macOS ветки не менять (no-op хелпера это гарантирует).
  - Логирование: без изменений (существующие INFO/ERROR opener/updater).
  - Files: `src/infrastructure/updater.rs`, `src/infrastructure/opener.rs` (depends on 1)
  - Verification: `cargo test`; вручную: обновление приложения — вспышки certutil нет

### Phase 2: YouTube — устойчивый poll-цикл

- [x] Task 4: In-place retry временных ошибок poll
  - `src/youtube/transport.rs`: добавить `RetryPolicy { initial_ms, max_ms, max_attempts }` с дефолтом `1000 / 4000 / 3` и чистой функцией `next_delay(attempt: u32) -> Option<Duration>` (удвоение, `None` — бюджет исчерпан). Инъекция для тестов — поле транспорта, конструктор `with_poll_policy` (как `with_client`).
  - В `Connected` добавить `consecutive_poll_errors: u32` (старт 0).
  - В `next_event` ветку `Err` (сейчас 462–468: мгновенный teardown): увеличить счётчик; `RetryPolicy::next_delay` вернул `Some(delay)` → WARN-лог `[youtube.transport]` с `attempt` и `delay_ms`, `tokio::time::sleep(delay)`, продолжить цикл (связь жива). Вернул `None` → ERROR-лог и teardown (`connected = None`, `None`) — дальше хаб со своим backoff.
  - При `PollOutcome::Events` — сброс `consecutive_poll_errors = 0`.
  - Тесты: `next_delay` — ряд 1с/2с/4с/None; сброс счётчика при успехе; исчерпание бюджета приводит к teardown-состоянию (транспорт с `connected`-стейтом и подсунутой политикой max_attempts=0 — состояние проверяется без сети).
  - Логирование: WARN на каждую повторную попытку (`attempt`, `delay_ms`), ERROR при сдаче; DEBUG не добавлять (каждый poll и так DEBUG-логируется).
  - Files: `src/youtube/transport.rs` (depends on none)
  - Verification: `cargo test`; вручную: включить/выключить сеть на живом YouTube-стриме — связь переживает короткий обрыв без «переподключено» в UI

- [x] Task 5: Троттлинг re-bootstrap при InvalidContinuation
  - В `Connected` добавить `rebootstrap_streak: u32` и `last_timeout_ms: u64` (дефолт 5000); при `PollOutcome::Events` — обновить `last_timeout_ms` из ответа (сейчас `timeout_ms` в 168–177) и сбросить streak.
  - В ветке `InvalidContinuation` (сейчас 478–497): при `rebootstrap_streak >= 3` (инъецируемая константа) — WARN-лог «continuation невалиден N раз подряд — поток завершён» и teardown (иначе горячая петля при блокировке/капче: re-bootstrap + мгновенный poll без паузы).
  - После успешного re-bootstrap: `next_poll_at = Some(Instant::now() + Duration::from_millis(last_timeout_ms))` вместо `None` (сейчас 487) — пауза перед следующим poll.
  - Отдельно подсветить HTTP 429/5xx в существующем ERROR-логе статуса (135–143) не менять; классификация остаётся InvalidContinuation.
  - Тесты: streak инкремент/сброс; пауза после re-bootstrap = `last_timeout_ms` (чистые проверки состояния `Connected`).
  - Логирование: WARN при превышении лимита re-bootstrap с числом попыток; DEBUG существующий «следующий poll не раньше дедлайна» покрывает паузу.
  - Files: `src/youtube/transport.rs` (depends on 4 — общий `Connected`/next_event)
  - Verification: `cargo test`

- [x] Task 6: Общий HTTP-клиент YouTube между попытками reconnect
  - `src/youtube/transport.rs`: вынести сборку клиента (UA `povly-stream/<ver>` + таймаут 15 с, сейчас 66–70) в инфаллибельный `fn build_http_client() -> Result<reqwest::Client, reqwest::Error>`; `new()` использует его (поведение не меняется); снять `#[allow(dead_code)]` с `with_client` (95–102).
  - `src/ui/main.rs` `transport_factory` (1119–1124): построить клиент **один раз при создании фабрики** ( closure переиспользует `http.clone()` — reqwest::Client клонируется дёшево, внутренний Arc); при ошибке сборки — fallback на старый `new()` (транспорт в состоянии ошибки, Task 12).
  - Эффект: каждый reconnect внутри одной связи больше не собирает новый TLS-клиент.
  - Логирование: существующий DEBUG «транспорт создан (общий HTTP-клиент)»; при fallback — WARN «клиент фабрики не собран — per-attempt сборка».
  - Files: `src/youtube/transport.rs`, `src/ui/main.rs` (depends on none)
  - Verification: `cargo build`; в логе при переподключении — «общий HTTP-клиент» без повторной сборки

### Phase 3: Терминальное событие «стрим завершён»

- [x] Task 7: `ChatEvent::Ended` в ядре
  - `src/chat/models.rs`: добавить вариант `Ended { platform: Platform, channel: String }` — терминальный сигнал транспорта (стрим платформы завершён; переподключение не требуется).
  - `src/chat/transport.rs`: обновить док-комментарий контракта порта (7–12): `next_event` может отдать `Ended` перед `None` — содержательное терминальное событие; `Connected`/`Disconnected` по-прежнему синтезирует хаб.
  - `src/state/mod.rs` `AppState::apply` (исчерпывающий match, 499–630): новая ветка `Ended` → системное сообщение «Стрим завершён» (`accent: false`, как ветка `System` на 572) — пользователь видит причину отключения.
  - Тесты: state-тест `apply(Ended)` добавляет system-сообщение и не меняет статусы связи (как соседние тесты apply, 867).
  - Логирование: WARN `[chat.models]` не нужен (вариант данных); state-ветка — DEBUG.
  - Files: `src/chat/models.rs`, `src/chat/transport.rs`, `src/state/mod.rs` (depends on none)
  - Verification: `cargo test`

- [x] Task 8: YouTube шлёт Ended, хаб завершает связь без переподключения
  - `src/youtube/transport.rs` ветка `Ended` (473–477): вместо мгновенного teardown — выставить `self.connected = None` и вернуть `Some(ChatEvent::Ended { platform: Platform::YouTube, channel: video_id })`; следующий вызов `next_event` вернёт `None` (поток закрыт). Обновить док-комментарий транспорта (10–12: «хаб перезапустит транспорт с backoff» → «хаб завершает связь без переподключения»).
  - `src/chat/hub.rs` онлайн-фаза (453–484): ветка `Ok(Some(ChatEvent::Ended { .. }))` → форвард события в `event_tx`, затем `ChatEvent::Disconnected` (paired), INFO-лог `[chat.hub] {label}: стрим завершён — связь закрыта (без переподключения)`, `return` (не `break`!). Обновить док-комментарий модуля (10–12).
  - Прочие адаптеры (Twitch/Kick/VK) не трогать — `Ended` опционален в контракте.
  - Тесты (hub): скрипт мока `[ChatEvent::Ended{…}]`, `Backoff::test()` → последовательность Connected → Ended → Disconnected; пауза ~200 мс — `attempts == 1` (фабрика не вызывалась повторно), канал событий пуст. Второй тест: `Ended` в offline-фазе не возникает (мок-скрипт исчерпан до connect — стандартный reconnect сохраняется, регресс-проверка `stream_end_triggers_reconnect_with_backoff` остаётся зелёной).
  - Логирование: INFO хаба при завершении по Ended; WARN убрать из ветки «поток транспорта закрыт» для Ended-пути (он теперь не попадает в `Ok(None)`).
  - Files: `src/youtube/transport.rs`, `src/chat/hub.rs` (depends on 7)
  - Verification: `cargo test`; вручную: YouTube-стрим завершился → в чате «Стрим завершён», статус «Отключено», переподключений нет

### Phase 4: Документация (обязательный чекпоинт)

- [x] Task 9: Чекпоинт `/aif-docs` — синхронизация документации
  - `docs/integrations.md`: § Kick — curl-подпроцесс теперь с `CREATE_NO_WINDOW` (список спавнов); § 3.1 YouTube — политика poll (retry временных ошибок 1с/2с/4с, лимит re-bootstrap 3, пауза перед poll после re-bootstrap, `Ended` → терминальное событие).
  - `docs/src-reference.md`: новые `infrastructure/process.rs`, `RetryPolicy`, `ChatEvent::Ended`, изменения хаба/транспорта.
  - `docs/how-it-works.md`: если раздел про переподключение — отметить «конец стрима YouTube не переподключается».
  - `AGENTS.md`: строку `infrastructure/` дополнить «спавн процессов (CREATE_NO_WINDOW)» (карта проекта).
  - Логирование: N/A (документация).
  - Files: `docs/integrations.md`, `docs/src-reference.md`, `docs/how-it-works.md`, `AGENTS.md` (depends on 1, 2, 3, 4, 5, 6, 7, 8)
  - Verification: ревью diff; ссылки/термины соответствуют коду

## Commit Plan
- **Commit 1** (after tasks 1–3): `fix(windows): suppress child process console windows (CREATE_NO_WINDOW)`
- **Commit 2** (after tasks 4–6): `fix(youtube): resilient poll loop with transient retry and shared HTTP client`
- **Commit 3** (after tasks 7–8): `feat(youtube): stop reconnecting on stream end (ChatEvent::Ended)`
- **Commit 4** (after task 9): `docs: sync integrations and src reference with transport fixes`

Перед каждым коммитом: `cargo fmt` (табы, `hard_tabs = true`), `cargo clippy`, `cargo test`.
