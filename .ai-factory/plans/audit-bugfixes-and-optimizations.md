# Аудит povly-stream: багфиксы и оптимизации

> План по итогам пяти ревизий всего кода (64 файла, ~29k строк) и веб-ресёрча.
> Источники: `docs/research/code-audit-2026-12.md` (аудит, приложения А–В),
> `docs/research/optimization-roundup-2026-12.md` (размер/память, исправлен).

- **Дата создания:** 2026-12-26
- **Ветка:** нет (git.create_branches: false; работа на `main`, без коммитов из плана)
- **Артефакт:** `.ai-factory/plans/audit-bugfixes-and-optimizations.md`

## Original Request

"окей в @aif-plan впихни"

(контекст: весь материал сессии — ресёрч и аудит в `docs/research/`;
уточнение пользователя: "да все по рекомендации и без коммита, пока не потестим, не почитаю!")

## Settings

- Testing: yes
- Logging: verbose (трейс-теги модулей, `[module.name]`, структурные поля)
- Docs: yes (обязательный чекпоинт доков в конце, Ф6)
- `Commit strategy:` manual — коммитов в плане НЕТ по явному решению
  пользователя: имплементация завершается проверкой (cargo fmt + clippy +
  тесты), коммитит пользователь сам после ручного теста
- `Development methodology:` implementation-first
- `TDD granularity:` N/A (implementation-first; тесты пишутся вместе с фиксом)

## Requirements Reconciliation

| Источник | Статус | Как использован |
|---|---|---|
| `docs/research/code-audit-2026-12.md` | актуален (2026-12-26) | P0–P3 находки B1–B10, H1–H7, надёжность, дедуп |
| `docs/research/optimization-roundup-2026-12.md` | актуален, исправлен cargo tree | S1 (ring), M1–M4; S2/S3 сняты (wasm-only фантомы) |
| Несохранённые правки в рабочем дереве | есть (paths/http централизация, 17 файлов) | Фаза 0: верифицировать и взять как базу |
| AGENTS.md sync-правила | обязательны | Ф6 — обновить src-reference/AGENTS после изменений src |

Конфликты источников: нет (S1 переписан после верификации, план использует
исправленную формулировку). Особые комбинации поведения: B5 (404 = штатный
пропуск checksums, прочие ошибки = bail), M2 (mimalloc — только A/B-эксперимент,
не сливать без замеров).

Meaning preservation: PASS — находки аудита перенесены в задачи без изменения
условий, отрицаний и приоритетов; «эксперимент» остался экспериментом,
«решить поведение» не превращено в «сделать».

---

## Tasks

### Ф0. База: верифицировать несохранённую централизацию

- [x] **Ф0.1.** Проверить рабочее дерево: `cargo fmt`, `cargo check`, точечные
  тесты затронутых модулей (`cargo test emotes:: logging:: helix`).
  Файлы: 17 изменённых (src/infrastructure/paths.rs, http.rs — новые;
  замены путей/app_id). Логирование: WARN при падении каждого шага.
  Результат: база, на которой строятся все фазы. Правки НЕ коммитить.

### Ф1. P0 — Баги корректности и безопасности (каждый с тестом)

- [x] **Ф1.1 (B1).** Паника truncate на кириллице: запомнить
  `let mark = content.len()` до `push_str`, в ветке ошибки
  `content.truncate(mark)`. Файл: `src/youtube/transport.rs:373`.
  Тест: фикстура с кириллицей + невалидной emoji-аннотацией → нет паники.
- [x] **Ф1.2 (B2).** Kick: остаток батч-кадра дозаписать в `state.pending`
  перед `Pump::Event`. Файл: `src/kick/transport.rs:1348`.
  Тест: кадр из 2+ Pub → оба события доставлены.
- [x] **Ф1.3 (B3).** VK: обернуть ожидание handshake в
  `timeout(15 c)` по образцу kick (HANDSHAKE_FRAME_TIMEOUT).
  Файл: `src/vk/transport.rs:482`. Тест: молчащий сокет → Err, не висим.
- [x] **Ф1.4 (B4).** VK: буфер публикаций до ack (VecDeque<Value>), раздать
  после подписки. Файл: `src/vk/transport.rs:476-515`.
  Тест: сообщение между subscribe и reply → доставлено.
- [x] **Ф1.5 (B5).** Апдейтер: различать 404 (штатный пропуск checksums) и
  прочие ошибки (bail); стримить артефакт чанками в файл вместо
  `bytes().await`; rollback `.old → exe` при провале fs::copy.
  Файл: `src/infrastructure/updater.rs:219-237, 315-330`.
  Тесты: 404-пропуск; 500 → ошибка; copy-fail → откат.
- [x] **Ф1.6 (B6).** ImageCache: RAII-guard на `in_flight` (снятие в Drop).
  Файл: `src/emotes/images.rs:139-141`. Тест: паника задачи → URL снят,
  повторная загрузка возможна.
- [x] **Ф1.7 (B7).** YouTube: кольцевой seen-set id (500–1000) в Connected;
  дедуп после re-bootstrap. Файл: `src/youtube/transport.rs:398, 641-649`.
  Тест: повтор строки после re-bootstrap → дубликат отброшен.
- [x] **Ф1.8 (B8).** EventSub: при `events.send(...).is_err()` завершать
  сессию (return). Файл: `src/twitch/eventsub.rs:535-537`. Тест unit.
- [x] **Ф1.9 (B9).** Таймауты: `timeout(15 c)` на connect_async в
  `src/twitch/eventsub.rs:396` и `src/goodgame/transport.rs:292`;
  `badges_catalog.rs:167` — передать общий клиент/таймаут вместо
  `reqwest::get`. Тесты: зависание → Err за 15 с.
- [x] **Ф1.10 (B10).** GG: ремап pending-сообщений хендшейка на канонический
  `channel_key` после success_join. Файл: `src/goodgame/transport.rs:257, 570`.
  Тест: ввод "miker" vs "Miker" → один channel у всех строк.

### Ф2. P1 — Горячие пути (рендер × 60 fps)

- [x] **Ф2.1 (H1).** `ChatRenderPrefs` снимать один раз на кадр в
  BaseRender::render, передавать ссылкой в messages_list/message_row.
  Файлы: `src/ui/main.rs:443+, 568`, `src/ui/views/chat_panel.rs:368`,
  `src/ui/preferences.rs:133`. Проверка: нет вызова twitch_channel_logins()
  в цикле строк (grep + код-ревью).
- [x] **Ф2.2 (H2).** ImageCache: кеш известных путей (HashSet<PathBuf>,
  инвалидация при evict) до `path.exists()`; contains-проверка перед
  insert. Файлы: `src/emotes/images.rs:160-177`, callers
  `src/ui/views/chat_panel.rs:894, 1320`.
- [x] **Ф2.3 (H3).** `visible_indices` один раз на кадр: посчитать в
  BaseRender::render, передать `Rc<Vec<usize>>`; счётчик — indices.len().
  Файлы: `src/ui/main.rs:568-574`, `src/ui/views/chat_panel.rs:92-94, 598`.
- [x] **Ф2.4 (H5).** Оверлей: гвард `push_tx.receiver_count() > 0` вокруг
  from_view/send; сериализовать push один раз, бродкастить Arc<str>.
  Файлы: `src/overlay/server.rs:193-206, 384`.
- [x] **Ф2.5 (H6).** Хаб: `try_send` + WARN-дроп при переполнении вместо
  блокирующего `send`. Файлы: `src/chat/hub.rs:474, 490`.
- [x] **Ф2.6 (H7-мелкие, пачка).** (а) view_models.rs:132 — allocation-free
  проверка ботов; (б) state.rs:581-614 — apply по значению с move;
  (в) chat_panel.rs:250 — цвет ника префиксать в ChatMessageView при apply;
  (г) chat_panel.rs:1190 — space_width один раз на кадр;
  (д) main.rs:818 — статические id вкладок; (е) locale.rs:31 — &'static str;
  (ж) twitch/transport.rs:335 — префильтр «giphy» без to_ascii_lowercase;
  (з) goodgame/transport.rs:559 — клонировать key лениво в ветках;
  (и) kick/transport.rs:1338 — гейт debug-превью tracing::enabled!;
  (к) chat_panel.rs:1392 — badge_cache_id при создании BadgeImage.
  Каждая правка — отдельный микро-коммит-юнит по смыслу (но НЕ коммитить),
  cargo check после пачки.

### Ф3. P2 — Надёжность

- [x] **Ф3.1.** `infrastructure::config`: генерик-хелперы
  read_json<T> / write_json_atomic (tmp + fs::rename). Файл: новый
  `src/infrastructure/config.rs`. Тест: запись → файл валиден, .tmp удалён.
- [x] **Ф3.2.** Перевести 9 мест неатомарной записи на write_json_atomic:
  locale.rs:89, connections.rs:106, preferences.rs:91, theme.rs:273,
  overlay/prefs.rs:76, logging.rs:245, presets.rs:199, server.rs:675,
  updater.rs:225.
- [x] **Ф3.3.** Перевести 10+ копий read-паттерна (tolerant JSON + warn +
  дефолт) на read_json; NotFound — тихо, прочие ошибки — WARN.
- [x] **Ф3.4.** state.rs:151,507 — cap `suspicious` HashMap (~1000,
  вытеснение при вставке). Тест: 1001 запись → размер ≤ cap.
- [x] **Ф3.5.** logging.rs:108 — AtomicBool-кеш is_enabled; ротация
  save_logs (удалять старше N дней, паттерн evict_disk).
- [x] **Ф3.6.** theme.rs:66-81 — watch_dir не перезаписывает theme.json
  без изменения выбранной темы; server.rs:86 — overlay.json не сохранять
  при старте без правок санитайзера.
- [x] **Ф3.7.** goodgame/transport.rs:604 — Err на send(Pong) →
  connected=None, return None (нет 90-с зомби).
- [x] **Ф3.8.** images.rs:367-385 — запись гифки в spawn_blocking/tokio::fs.
- [x] **Ф3.9.** emotes bttv/ffz/7tv: ретраи загрузки наборов (паттерн
  ImageCache::download, 3 попытки) — после Ф4.1 (общий http_util).
- [x] **Ф3.10.** user_card: подписка на state (cx.observe) либо явный
  снапшот с комментарием; badges.clone() → Arc.
- [x] **Ф3.11.** settings.rs:808,841 — установка после закрытия окна:
  уведомление через главное окно (поведение согласовать с пользователем
  при имплементации).

### Ф4. P3 — Централизация (продолжение начатого)

- [x] **Ф4.1.** emotes::http_util: get_json/get_json_optional (тег логов
  параметром), перевести bttv/ffz/seventv (~180 строк дублей).
- [x] **Ф4.2.** client_builder(): app/mod.rs:147, helix.rs:334,
  youtube/transport.rs:149, goodgame/api.rs:44, kick/realtime.rs:242,
  vk/transport.rs:117, new() провайдеров ×4.
- [x] **Ф4.3.** BROWSER_UA: kick/api.rs:20, youtube/bootstrap.rs:24,
  goodgame/api.rs:17 + transport.rs:41 → реэкспорт из infrastructure::http;
  vk X11-UA — задокументировать как осознанный (комментарий), НЕ менять.
- [x] **Ф4.4.** Kick: curl_status_body общий хелпер (3 копии хвоста);
  channel_ids → get_status_body; TTL-кеш channel_ids (~10 мин, 404-инвалидация).
- [x] **Ф4.5.** Kick: ack-циклы ×4 → subscribe_lenient(lenient/fatal);
  счётчик команд вместо ручных +1/+2.
- [x] **Ф4.6.** UI-дедуп: locale_toggle_button() (3 копии),
  refresh_all_windows() (4), updater::open_releases_page() (6 в settings.rs),
  wait_disconnect() (connect.rs:192-366), tinted_row() (chat_panel.rs:391-450).
- [x] **Ф4.7.** DI общего клиента: HttpGlobal в app/mod.rs; фабрики
  connect.rs передают клон; kick → KickRealtimeApi::with_client,
  goodgame → GoodGameApi::with_client, vk/youtube — with_client.
  TlsConnector кешируемый (kick/transport.rs:973).
- [x] **Ф4.8.** Мелочи: HELIX_BASE ×2 → один; watchdog-хелпер GG↔EventSub;
  vk render_v8_blocks (999 vs 1136); chat_panel.rs:576 — убрать дубль
  doc-комментария; задвоенный #[cfg(test)] kick/transport.rs:1601.

### Ф5. P4 — Размер и память (с замерами до/после)

- [x] **Ф5.1 (S1).** TLS-провайдер aws-lc-rs → ring: reqwest
  rustls-no-provider + rustls default-features=false, features =
  ["ring","std","tls12","logging"] + install_default() в app::run().
  Замер: size бинаря до/после. cargo check + полный ручной чат-тест
  (Twitch/Kick/VK/GG подключаются).
- [x] **Ф5.2 (M1).** tokio worker_threads = env POVLY_TOKIO_WORKERS,
  иначе clamp(ядра, 2..4). Файл: src/app/mod.rs:134.
- [x] **Ф5.3 (M3).** Бюджеты кешей в настройки (imageCacheMb, diskCacheMb);
  в диагностику — живые: RSS, декодированные смайлы, строк в журнале.
- [x] **Ф5.4 (M4).** Linux: malloc_trim(0) по таймеру 60 с (cfg-гейт) —
  только если Ф5.5 не принят.
  Решение (2026-12-26, пользователь «всё по рекомендации»): отложено
  до исхода A/B Ф5.5 — при принятом mimalloc не нужен.
  Реализовано (2026-12-26, `src/infrastructure/malloc_tune.rs`, гейт
  linux+gnu; mimalloc отклонён 857 vs 335 → trim актуален). Три
  авто-фикса для разных ПК/дистров, без рута: (1) THP глушится для
  процесса `prctl(PR_SET_THP_DISABLE)` — системный режим `[always]`
  больше не важен, override `POVLY_THP_DISABLE=0`; (2) лимит арен
  `mallopt(M_ARENA_MAX=2)` до спавна воркеров — полевые данные: без
  лимита +94 МБ скачок до 530+ после пиков гифок, с лимитом плато
  393 (override `POVLY_MALLOC_ARENA_MAX`); (3) `malloc_trim(0)` по таймеру — поток malloc-trim, дефолт
  60 с, override `POVLY_MALLOC_TRIM_SECS` (0 — выключить; для слабых
  ПК при заметных микрофризах от MADV_DONTNEED); (4) mmap-порог
  `M_MMAP_THRESHOLD=512 КБ` + `M_TOP_PAD=64 КБ` — гасит динамический
  порог glibc (кадры гифок 1–8 МБ оседали в куче: main-heap 76→148
  МБ за вечер; man mallopt: установка порога отключает dynamic
  adjustment; mallopt принимает БАЙТЫ). Override
  `POVLY_MMAP_THRESHOLD_KB=0`. Сбои — в лог, не паника.
- [x] **Ф5.7.** Кап декода анимаций: вендор-патч decode_animated_frames
  (vendor/gpui, gpui-decode-cap.diff) — суммарные байты кадров гифки
  ≤ 20 МиБ (канон Chatterino maxBytesRam), дальше graceful truncation
  (анимация играет префикс); override POVLY_IMAGE_DECODE_CAP_MB.
  Ресёрч: Chatterino PR #3915 (154→88 МБ), Flutter ImageCache,
  gpui#291 (header-капы без total-капа, lazy отложен upstream).
  Решение (2026-12-27): реализовано — источник штормов +350 МБ/40 с
  устранён структурно; slack для тяжёлых гифок — 0-й кадр всегда
  сохраняется, даже если один превышает кап.
- [x] **Ф5.5 (M2, ЭКСПЕРИМЕНТ).** mimalloc за feature-флагом
  #[global_allocator]; A/B замер RSS Windows/Linux (heaptrack/VMMap);
  сливать только при подтверждённом выигрыше.
  Решение (2026-12-26): реализовано за cargo-флагом --features
  mimalloc, дефолтная сборка не меняется; замер RSS — за пользователем.
  Итоговое решение о дефолте — после A/B.
  Полевые данные (2026-12-26, стрим-сессия): Windows на дефолтном
  аллокаторе — RSS в норме, 50 МБ стабильно / пики до ~100 МБ (см.
  полевые замеры в docs/research/optimization-roundup-2026-12.md §2;
  дамп состояния чистый — стейт не раздут). Linux — отчёт
  пользователя: RSS набирает 300–600 МБ; диагностика по коду
  (2026-12-26): кандидаты — per-core постоянные воркеры Linux-диспетчера
  gpui (Windows — threadpool без постоянных), кормящие арены glibc,
  активные гифки вне бюджета 96 МБ, wgpu/Vulkan-пулы. Решающий A/B
  (--features mimalloc) проведён (вердикт в Cargo.toml, 2026-12-26):
  на живой сессии 5 чатов mimalloc — 857 МБ RSS на 40-й секунде против
  335 у glibc; отклонён, фича выключена. Оговорка: замер по сырому RSS,
  а mimalloc на Linux отдаёт страницы через MADV_FREE — при сомнениях
  перемерить с LazyFree-поправкой (smaps_rollup). Пометка: вердикт
  мерился при THP=[always] — сегменты mimalloc тоже под THP-инфляцией;
  перемер при madvise. Дальше по чек-листу: THP-режим,
  MALLOC_ARENA_MAX=2 (проверено 2026-12-26: размножения арен нет,
  glibc сама вернула арену №2 97→23 МБ), heaptrack.
- [ ] **Ф5.6 (опционально).** axum default-features trim (http1/json/query/
  tokio/ws); fat-LTO vs thin — только с бенчами.
  Решение (2026-12-26): отложено — опциональный пункт, вынесен за
  границы текущей итерации.

### Ф6. Документация (обязательный чекпоинт)

- [x] **Ф6.1.** /aif-docs: docs/src-reference.md — новые infrastructure/
  paths.rs, http.rs, config.rs; изменённые конструкторы (with_client-пути);
  AGENTS.md — строка infrastructure в дереве; при новых фичах настроек —
  app-guide.md. Синхрон-правила AGENTS.md соблюдены.

### Финальная проверка (вместо коммита)

- [ ] **Ф7.1.** `cargo fmt` + `cargo clippy` + `cargo test` (весь набор —
  перед ручным тестом пользователя) + ручной чек-лист: 4 платформы
  подключаются, чат едет, гифки анимируются, оверлей отвечает, настройки
  сохраняются (перезапуск), обновление НЕ запускать вживую (только тест
  проверки версии). Итог — отчёт пользователю; коммитит пользователь.

### Ф8. Rust-идиоматика: стандартные трейты и возможности языка (ревизия)

> Отдельная ревизия после Ф1–Ф7: привести API и код к стандарту Rust
> (Rust API Guidelines) — «использовать всё, что есть в языке», не только
> From/Into. Сначала обзор (grep по ручным конверсиям + clippy pedantic),
> затем правки пачками; спорное — документировать осознанно.

- [x] **Ф8.1.** Конверсии (C-CONV-TRAITS / C-CONV-METHODS): аудит всех
  ручных `to_*`/`into_*`/`as_*` и парсеров → `From`/`Into`/`TryFrom`/
  `AsRef`/`AsMut` где уместно. Односторонние конверсии с инвариантами
  (`MessageParts`) — без обратных; образец — существующий `From<ChatMessage>`.
- [x] **Ф8.2.** `Display`/`FromStr`/`Debug` для доменных моделей:
  ручные строковые метки (`BadgeKind::Other("gg-…")`, метки платформ,
  `format!("{url}: {err}")` в ошибках) → `Display` на типе ошибки/модели;
  нормализация ввода канала из URL (`normalize_input` VK/GG) → `FromStr`;
  `Debug`-derive — проверить покрытие там, где поля не секретны.
- [x] **Ф8.3.** Стандартные derive и атрибуты: ручные `Default`-impl →
  `derive(Default)` (или наоборот — где дефолт неочевиден, задокументировать);
  `#[non_exhaustive]` для публичных enum'ов, расширение которых ожидается;
  `matches!`/`let-else`/`if-let chains` вместо многословных match'ей.
- [x] **Ф8.4.** Итераторы и аллокации: ручные циклы → adapter-цепочки,
  лишние `clone()`/`to_owned()` в горячих путях, `Cow<'_, str>` там, где
  функция возвращает и заимствованное, и владеемое.
- [x] **Ф8.5.** Полный `cargo clippy -- -W clippy::pedantic`: отобрать
  обоснованные замечания (не Style-шум), исправить пачками с `cargo check`
  после каждой; спорные — `#[allow]` с комментарием-обоснованием.
- [x] **Ф8.6.** Синхронизация: новые impl'ы — в `docs/src-reference.md`
  (разделы соответствующих модулей); стек не менялся — DESCRIPTION/
  ARCHITECTURE не трогать.

### Ф9. Экспорт состояния для отладки (запрос 2026-12-26)

> «Можем в режим дебага показывать всё, что хранится — массив сообщений,
> платформа, списки — чтобы дать для исправления, когда не те данные
> показываем». Кнопка в диагностике настроек пишет JSON-снимок состояния
> в файл data-каталога; пользователь отправляет его для разбора.

- [x] **Ф9.1.** `AppState::debug_dump()` → `serde_json::Value`: журнал
  (id, платформа, канал, автор [login/display/id], бейджи [kind, image_url,
  title, version, months], текст целиком, message_id, хайлайты, реплай,
  число нативных смайлов) + метаданные (всего строк, pruned_total, статусы
  связей, размер suspicious). Без derive-ripple — сборка через `json!`.
- [x] **Ф9.2.** Настройки → «Диагностика»: кнопка «Экспорт состояния» —
  файл `<data_dir>/dumps/state-<unixstamp>.json` (каталог создать),
  INFO-лог с путём, уведомление об успехе. Ключи локалей ×2 файла.
- [x] **Ф9.3.** Тест структуры дампа (2 сообщения → поля на месте) +
  строка в `docs/ui.md` §диагностика.

### Ф10. GPU-стек памяти: исследование и снижение (запрос 2026-12-26)

> «Можно ли без драйвера + wgpu + llvm, чтобы не ел 200 МБ?» Контекст:
> релиз-сессия 5 чатов — старт 60 МБ → окно ~255 → чаты 400+; атрибуция:
> NVIDIA-драйвер ~83, GPU/Mesa/LLVM ~29, анонимно (куча+кадры+драйверные
> регионы) ~290, бинарь 35. Полностью убрать нельзя — рендер требует
> GPU; исследовать, что сжимается.

- [ ] **Ф10.1.** Точная атрибуция GPU-стека: smaps-разбивка живой сессии
  по библиотекам и анонимным регионам (NVIDIA gpucomp/LLVM/анонимные
  36+36+43 МБ — чьи аллокации: драйвер, wgpu-буферы или naga-кэши).
  Прогресс (2026-12-26, THP=madvise, плато 393 МБ): файловый NVIDIA+LLVM
  ~110 МБ (gpucomp 30.6, LLVM 24.4, glcore 13.4, nvidiactl 12.8,
  rtcore 10.9, eglcore 9.7), бинарь 35, main-heap 76, арена №2 23,
  нерасфасованные anon 74+38 МБ — кандидат host-pools драйвера/wgpu.
  THP=[always] добавлял +112 МБ фантома (закрыто переключением madvise).
- [ ] **Ф10.2.** Альтернативные бэкенды рендера на замере: blade (если
  вендорный gpui умеет), software-fallback, wgpu-фичи — RSS/CPU на том
  же сценарии 5 чатов; совместимость с вендор-патчами и gpui-fast.
- [ ] **Ф10.3.** Окружение NVIDIA: __GL_* переменные, GSP-режим,
  Wayland↔X11 — влияние на per-process RSS (задокументировать, если
  вне контроля приложения — принять как константу).
- [ ] **Ф10.4.** Вердикт: реалистичный минимум total RSS; что
  достижимо — внедрить, что нет — задокументировать как платформенную
  константу (для честных ожиданий в сравнении с «раньше 150 МБ»).

**Результаты веб-исследования (2026-12-26, подготовка к сессии):**
- `gpui_renderer_wgpu` 0.3.0 УЖЕ использует `MemoryHints::MemoryUsage`
  (wgpu_atlas.rs:702, wgpu_context.rs:475) — рендер затюнен на минимум
  памяти; вендор-патч MemoryHints не нужен.
- NVIDIA per-process константа: проприетарный драйвер грузит в каждый
  GPU-клиент шейдерный компилятор (libnvidia-gpucomp 20 МБ + libLLVM 15+
  МБ) и держит шейдерные кэши в анонимных регионах — ~80–120 МБ на
  процесс, приложением не контролируется.
- Zed на macOS/integrated графике заявляет ~85 МБ; на NVIDIA Wayland
  пользователи жалуются на повышенное потребление (zed#18673 и др.) —
  разница в драйвере, не в gpui.
- Предварительный вывод Ф10.4: total 300–400 МБ с 5 чатами на
  NVIDIA/Wayland — платформенная константа; собственный heap приложения
  ~30 МБ, кадры ≤ imageCacheMb (Ф5.3-активация 2026-12-26). Цель
  «150 МБ total» на этой связке недостижима без смены GPU/драйвера —
  Ф10.1–10.3 проверят это замерами при желании.

## Зависимости

- Ф0 → все фазы (база).
- Ф1 независимо; Ф2 независимо; Ф3.1 → Ф3.2, Ф3.3; Ф3.9 после Ф4.1.
- Ф4.7 после Ф0 (HttpGlobal опирается на app/mod.rs).
- Ф5.1 независимо; Ф5.4 после решения по Ф5.5; Ф6 — последней.
- Порядок приоритета: Ф1 → Ф2 → Ф4 → Ф3 → Ф5 → Ф6 → Ф7 → Ф8 (ревизия
  идиоматики — после Ф7, не блокирует промежуточные коммиты).
- Следующая сессия: Ф10 (GPU-стек памяти) + `/aif-implement @gpui-fast-engine-trial.md` — пробный
  переход на движок gpui-fast (Longbridge fork, 6 задач в 3 фазах: разведка
  патчей → эксперимент на ветке `trial/gpui-fast` → вердикт по критерию
  «CPU −⅓ при паритете RAM и без регрессий smoke»). Запрос пользователя
  2026-12-26: «в план gpui-fast возьмём на следующую сессию».
  Обновление 2026-12-26 (позже): gpui-fast **приостановлен** («пока
  забудем», решение пользователя) — фокус: память Linux (арены glibc,
  чек-лист §2 optimization-roundup-2026-12.md). План эксперимента жив.
