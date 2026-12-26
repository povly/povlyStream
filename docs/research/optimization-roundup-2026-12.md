# Ресёрч: оптимизации размера и памяти (2026-12-26)

> Дополнение к `docs/optimizations.md` (там — PGO/LTO/x86-64/BOLT и CPU-пути).
> Здесь собрано то, чего в том документе нет: размер бинаря, память (RSS),
> чистка зависимостей, аллокатор, токио-рантайм. Источники: разбор
> `Cargo.lock` + секций релизного бинаря (47 МБ, x86-64 v1), веб-ресёрч
> (aws-lc-rs #745, Zed PR #42049, slint #190, min-sized-rust, UPX-дискуссии).

## 0. Инвентарь «уже сделано» (не предлагать повторно)

- Виртуализация чата: `MessageScroller` (только видимые + overdraw), Rc-снапшот без клонов — ✅
- История capped: `MAX_HISTORY = 3000` с drain-подрезкой — ✅
- LRU декодированных картинок gpui: 96 МБ с выгрузкой GPU-текстур (vendor-патч) — ✅
- GIF по wall-clock, один wake-таймер на картинку — ✅
- Один общий `reqwest::Client` (пул соединений один) — ✅
- `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`, `windows_subsystem` — ✅
- Дисковый кеш смайлов 512 МБ с evict — ✅
- spawn_blocking для дисковых операций — ✅
- Tokio worker_threads: clamp(ядра, 2..=4) / POVLY_TOKIO_WORKERS (Ф5.2, 2026-12-26) — ✅

## 1. Размер бинаря (сейчас 47 МБ)

Замер секций: `.text` 34.5 МБ, `.rodata` 6 МБ, unwind-таблицы
(`.eh_frame` + `.gcc_except_table` + hdr) ≈ 4.3 МБ, `.rela.dyn` 1.9 МБ.

### S1. TLS-провайдер: aws-lc-rs → ring (−3–4 МБ) — P0

ПОПРАВЛЕНО по cargo tree --target x86_64-unknown-linux-gnu -e normal:
в десктопном бинаре **один** криптопровайдер — aws-lc-rs v1.20 (rustls 0.23
дефолт) ← reqwest 0.13.5 + tokio-tungstenite + tungstenite. ring НЕ в бинаре.
(Ранний вывод «оба провайдера» — артефакт target-agnostic Cargo.lock.)

aws-lc-rs добавляет ~4 МБ против ring (issue aws/aws-lc-rs#745; эксперимент
faern/showcase-aws-lc-binary-size: «aws-lc-rs more than doubles the binary
vs ring»), плюс aws-lc-sys — самый медленный C-крейт в сборке.

Рецепт (pin provider):
reqwest = { ..., features = ["json", "rustls-no-provider"] }
rustls = { version = "0.23", default-features = false, features = ["ring", "std", "tls12", "logging"] }
// ранняя инициализация в app::run():
rustls::crypto::ring::default_provider().install_default().expect("ring provider");
twitch-irc мешать не будет: его __rustls-aws-lc-rs живёт в фичах
refreshing-token-rustls-*/transport-tcp-rustls-*, мы их не включаем
(наш набор — дефолтные transport-tcp + transport-tcp-native-tls).

### S2. (СНЯТО) Дубликат reqwest — wasm-only, в бинаре его нет

cargo tree --target linux: reqwest@0.12.28 «nothing to print». В Cargo.lock
он сидит как wasm-зависимость gpui-kit-assets (union по всем целям сборки).
На десктоп не компилируется и на размер не влияет. Действий не требуется.

### S3. (СНЯТО) quinn/QUIC — не в Linux-бинаре

cargo tree --target linux: quinn «nothing to print». Записи в lock —
union-артефакт. Действий не требуется.

### S4. Дубликат tokio-tungstenite 0.29 + 0.30 (−0.5–1 МБ) — P2

twitch-irc 6.2 тянет tungstenite 0.29 (без TLS), у нас 0.30 (rustls+native-tls).
Лечится только vendor-патчем twitch-irc — низкий приоритет.

### S5. axum: обрезать default-features — P2 (−0.1–0.3 МБ)

default тянет form/matched-path/original-uri/tower-log/tracing. Нужно только:
```toml
axum = { version = "0.8", default-features = false, features = ["http1", "json", "query", "tokio", "ws"] }
```

### S6. Эксперименты кодогена — P2 (по методике из optimizations.md §P2.3)

- `lto = true` (fat) vs thin: типично +1–2% меньше и чуть быстрее, сборка дольше;
- `opt-level = 2` vs 3: иногда −5–10% размера при ~равной скорости — мерить на бенчах P1.1;
- `opt-level = "s"/"z"` для GUI-приложения — обычно регрессия скорости, не делать без бенчей.

### Чего НЕ делать

- **UPX/packers** — Microsoft прямо не рекомендует; высокая доля false-positive у Defender/AV
  (upx#884, MS Q&A 2026), а у нас аудитория — стримеры на Windows. Если очень хочется — только
  с код-подписью, но лучше вообще нет.
- **panic = "abort"** — экономит ~4.3 МБ unwind-таблиц, но у нас `catch_unwind` в
  `chat/hub.rs` (изоляция паник транспортов) и в тестах gpui — сломает восстановление.
- **musl-статик** — несовместим с fontconfig/X11 gpui (уже зафиксировано в optimizations.md).
- **`-Zbuild-std` / no_std трюки** — ночные тулчейны в релизном CI ради ~МБ не оправданы.

## 2. Память (RSS)

### M1. Аллокатор: mimalloc за feature-флагом — P0-эксперимент

Сейчас — системный аллокатор (glibc malloc / HeapAlloc на Windows).
gpui глобальный аллокатор не ставит (только в bench-хелпере) — конфликтов нет.
Zed: годами использовал mimalloc (низкий RSS, «not retain memory»), в 2025-11
вернули jemalloc как opt-in (PR #42049: «on linux use jemalloc saves a lot of memory»).
История Zed показывает: это вкусовщина с trade-off'ами → у нас только как
эксперимент с замерами на обеих ОС (реализовано за флагом, `src/main.rs`,
Ф5.5 плана; дефолт — после A/B):
```toml
[features]
mimalloc = ["dep:mimalloc"]
[dependencies]
mimalloc = { version = "0.1", optional = true }
```
```rust
#[cfg(feature = "mimalloc")]
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;
```
Ожидание: Windows — заметный минус RSS на аллокационно-живых приложениях
(много мелких строк чата); Linux — меньше фрагментации на длинных сессиях.
Вердикт (2026-12-26): **отклонён** — на живой сессии 5 чатов mimalloc дал
857 МБ RSS на 40-й секунде против 335 у glibc (см. §Полевые замеры;
замер по сырому RSS — с MADV_FREE-оговоркой шага 6 чек-листа).

### M2. (СДЕЛАНО — Ф5.2, 2026-12-26, `src/app/mod.rs:158-170`) Токио-рантайм: ограничить воркеров

До Ф5.2: `new_multi_thread()` без `worker_threads` → по числу ядер
(на 12–16-ядерных стримерских машинах — 12–16 потоков на I/O-light нагрузку).
Чат-пайплайн — это WS/REST, CPU там почти нет. Теперь: `POVLY_TOKIO_WORKERS`
(валидация 1..=64) или `clamp(available_parallelism, 2..=4)`:
```rust
let workers = std::env::var("POVLY_TOKIO_WORKERS").ok()
    .and_then(|v| v.parse().ok())
    .unwrap_or_else(|| num_cpus::get().clamp(2, 4));
let runtime = tokio::runtime::Builder::new_multi_thread()
    .worker_threads(workers)
    .enable_all()
    .build()...
```
Эффект: меньше стеков/арен и планировочных шумов при работающем OBS.

### M3. Бюджеты кешей — сделать видимыми и настраиваемыми — P1

- 96 МБ декодированных картинок (gpui LRU), 512 МБ диск, 1024 записи метаданных — в коде константами.
- Вынести в chat.json/settings: `imageCacheMb`, `diskCacheMb` (дефолты прежние).
- В панель диагностики (settings.rs) добавить живые цифры: RSS процесса,
  занято под декодированные смайлы, сообщений в журнале, размер дискового кеша.

### M4. Linux: возврат памяти ОС — P2

glibc удерживает RSS после пиков (кейсы wordcraft#7904: RSS в ~2 раза выше
live-аллокаций). Варианты: периодический `malloc_trim(0)` (libc-вызов по таймеру
раз в 60 с, только Linux/cfg) или задокументировать `MALLOC_TRIM_THRESHOLD_`.
Если примем mimalloc — пункт закрывается сам.

### Полевые замеры (2026-12-26): Windows — норм, Linux — 300–600 МБ

Первая пара полевых точек от пользователя (стрим-сессия, живые каналы
5 платформ, гифки едут):

- **Windows: RSS в норме** — 50 МБ стабильно, пики до ~100 МБ
  (уточнение пользователя 2026-12-26); приложение не раздувается.
  Дефолтный аллокатор (std/HeapAlloc) на Windows-профиле
  аллокаций (мелкие строки чата) проблем не создаёт.
- **Linux: RSS набирает 300–600 МБ** — то, чего ожидает M4: собственные
  данные приложения ограничены потолками (журнал 3000 строк, LRU
  декодированных кадров 96 МБ, диск 512 МБ, негативный кеш 1024,
  suspicious 1000), т.е. больше ~150–200 МБ своих данных быть не может —
  остальное кандидаты: удержание арен glibc (M4) и драйверные пулы
  wgpu/Vulkan (реальный Linux-бэкенд gpui 0.3.0 — gpui_renderer_wgpu,
  не blade), которые заметнее в RSS, чем DX12 на Windows.
- **A/B mimalloc (вердикт в Cargo.toml, 2026-12-26)**: mimalloc 3.7.3 —
  857 МБ RSS на 40-й секунде живой сессии против 335 у дефолта (glibc)
  на том же этапе — отклонён, фича выключена. Две пометки: (1) даже
  дефолтные 335 МБ на 40-й секунде — Linux-инфляция набирается быстро;
  (2) замер по сырому RSS, а mimalloc на Linux отдаёт страницы через
  MADV_FREE (шаг 6 чек-листа) — при сомнениях перемерить с
  LazyFree-поправкой.
- **Состояние приложения проверено дампом** (Ф9.2, два дампа
  `dumps/state-*.json` через 15 с, Windows): журнал 103/111 строк,
  id без дыр и дублей, `pruned_total=0` (prune ещё не стрелял),
  `suspicious_count=0`, все 5 платформ онлайн, пустых текстов нет,
  дубликатов `message_id` нет. Стейт — не источник раздувания: память
  Windows-процесса и журнала соответствуют бюджетам.

**Сессия #2 (2026-12-26, Linux, THP-эксперимент):**

- Главный источник «сырого» RSS найден: THP системы в режиме
  `[always]` — 112 МБ из 442 МБ RSS сидели в 2-МБ huge-страницах
  (anon-регион 108 МБ был huge-страничным на 96 МБ). Переключение
  `madvise` + рестарт: старт 212 МБ против 365 на той же фазе
  (−150 МБ), плато 393 против 487+ у старой сессии.
- Атрибуция 393 МБ (smaps, THP=0): NVIDIA+LLVM файлово ~110 МБ,
  бинарь ~35, main-heap 76 (декод кадров — в бюджете 96), арена №2
  23 (MALLOC_ARENA_MAX=2 ограничивает число арен, не размер; glibc
  при росте сессии сама вернула 97→23 МБ), нерасфасованные anon
  74+38 МБ — кандидат wgpu/NVIDIA host-pools (Ф10.1).
- Пометка к вердикту mimalloc: 857 МБ мерились при THP=[always] и
  без mimalloc-тюнинга — честный A/B (2026-12-27, v3.7.3):
  `MIMALLOC_ALLOW_THP=0` (дефолт Linux в 3.7 — 2 МиБ минимальный
  purge ради THP, чистая RSS-инфляция при нашем prctl-off) +
  `MIMALLOC_ARENA_MAX_OBJECT_SIZE=1M` (буферы 1–8 МиБ мимо арен:
  −17…−37% RSS по ccusage#2406) + `PURGE_DELAY` в 3.7 дефолт 10 мс
  (дренаж почти мгновенный), `RESET_DECOMMITS=1` дефолт (DONTNEED).
  Проверка эффективности: `MIMALLOC_VERBOSE=1`.
- Аллокаторная матрица (ресёрч-агент, 2026-12-27): наш glibc-набор
  (арены=2 + фикс. mmap-порог + trim) = продакшн-фронтир (Bazel
  #34010: 1279→741 МБ серверу на 4 аренах; trim у них event-driven
  после GC-фазы, не периодический — идея на будущее). jemalloc arm:
  tikv-jemallocator 0.8.0 (12/2026, активен), паттерн uv/ruff:
  `_RJEM_MALLOC_CONF=narenas:2,dirty_decay_ms:5000,muzzy_decay_ms:5000,
  background_thread:true,abort_conf:true` — плавный дрейн штормов
  вместо пилы; bwa-mem3: multi-МиБ буферы вообще мимо аллокатора
  (пул + MADV_NOHUGEPAGE). История Zed: mimalloc дефолт (01/2024)
  → откат (04/2024) после репортов; jemalloc-PR не влит; дефолт
  Zed = system allocator — мы шли их следом и ушли дальше тюнингом.
- Рост живой сессии идёт ступенями ~+20 МБ с плато (кадры гифок,
  атлас, драйверные пулы), не линейная утечка.

**Сессия #3 (2026-12-26, контроль без лимита арен, THP=madvise):**

- Без `MALLOC_ARENA_MAX`: старт 214 МБ (как с лимитом — на старте
  арены не при чём), но после бурста гифок скачок +94 МБ (436→530)
  с продолжающимся ростом до 544+ — uncapped-арены «до 8×ядер»
  удерживают freed-страницы пиков. С лимитом — каменное плато 393.
- Вердикт: лимит арен значим под нагрузкой → оба фикса ушли в
  приложение (Ф5.4, `src/infrastructure/malloc_tune.rs`): THP
  глушится prctl'ом для процесса, арены лимитятся mallopt'ом,
  `malloc_trim(0)` раз в 60 с — на любом дистре/машине, без рута.
- Ф5.7 (2026-12-27): реализован **кап декода анимаций** —
  вендор-патч `decode_animated_frames` (vendor/gpui, патч
  gpui-decode-cap.diff): суммарные байты кадров одной гифки ≤ 20 МиБ
  (канон Chatterino maxBytesRam, 2022–2026), дальше — graceful
  truncation (анимация играет префикс кадров).Override
  `POVLY_IMAGE_DECODE_CAP_MB=0`. Ресёрч-база: Chatterino gate+expiry
  (PR #3915: 154→88 МБ), Flutter ImageCache (1000/100 МиБ LRU),
  upstream gpui#291 (512 МиБ кадр / 128 МиБ still — header-капы без
  total-капа, lazy decode отложен). Наш шторм +350 МБ за 40 с — это
  eager-декод всех кадров всеми воркерами; кап режет источник.
- gpui/Zed upstream (ресёрч агент, 2026-12-27): zed#67563 + PR
  #67659 — точный наш механизм «атлас не отдаёт 64-МиБ Vulkan-блоки
  на Linux»; фикс = per-tile LRU (64 МиБ inactive), scan-resistant
  eviction анимаций, Weak<RenderImage> авто-реп, и **non-blocking
  reclaim polling** (on_submitted_work_done + device.poll до
  QueueEmpty) — БЕЗ него драйвер держит блоки. В нашем vendored
  0.3.0 атлас-эвикции и reclaim-polling НЕТ (выпущено до фикса);
  наш image_cache-patch evict вызывает cx.drop_image, но блоки
  может удерживать драйвер — кандидат на вендор-патч №6 (порт
  reclaim polling, ~40 строк). Также upstream: mimalloc был дефолтом
  Zed (янв 2024) → откат (апр 2024) после репортов; jemalloc opt-in
  PR #42049 не влит; дефолт Zed = system allocator, как у нас.
- Ф5.4.2 (2026-12-27): найден механизм №3 — **динамический
  mmap-порог glibc**: после освобождения крупного блока порог
  поднимается (128 КБ → до 32 МБ), и последующие крупные буферы
  (кадры гифок 1–8 МБ) оседают в куче вместо mmap, раздувая и
  фрагментируя её (main-heap 76 → 148 МБ за вечер). Явный
  `mallopt(M_MMAP_THRESHOLD=512 КБ)` замораживает порог — установка
  любого из M_TRIM_THRESHOLD/M_TOP_PAD/M_MMAP_THRESHOLD/M_MMAP_MAX
  отключает dynamic adjustment (man mallopt); крупные буферы снова
  через mmap, free возвращает их ОС мгновенно. Заодно
  `M_TOP_PAD=64 КБ` (дефолт 128). Override:
  `POVLY_MMAP_THRESHOLD_KB=0` — вернуть динамику glibc. Замечание:
  живой кеш кадров (в рамках imageCacheMb) останется resident на
  любой ОС — порог бьёт по транзиентам декода и фрагментации, не
  по живым данным. Источники: man mallopt, proofline
  (glibc-malloc-arena-max-rss), zenn/matcha1024.

**Чек-лист при заходе на Linux** (одна переменная за раз, методика
§7 optimizations.md):

1. Уточнить характер: плато ~300–600 МБ (= бюджет LRU + удержание
   glibc, лечится аллокатором) или линейный рост без предела (= утечка,
   разбирать heaptrack'ом).
2. `heaptrack` — топ retainer'ов и удержание после пиков.
3. Быстрый тест без пересборки: `MALLOC_ARENA_MAX=2` — если RSS упал,
   диагноз «арены glibc» подтверждён.
4. A/B mimalloc — проведён, отклонён (вердикт в `Cargo.toml`): 857 МБ
   против 335 у glibc на 40-й секунде. Основной быстрый тест теперь —
   `MALLOC_ARENA_MAX=2` на дефолтной сборке (шаг 3).
5. Release-сборку проверить отдельно: debug-бинарь раздувает RSS сам
   по себе.
6. Мерить честно: mimalloc/jemalloc отдают память через MADV_FREE —
   она физически свободна, но продолжает числиться в RSS (фантомная
   память). Реальный размер = `Rss − LazyFree` из
   `/proc/<pid>/smaps_rollup`; OOM-killer при этом судит по полному RSS.
7. THP-режим системы (`cat /sys/kernel/mm/transparent_hugepage/enabled`):
   `[always]` надувает RSS 2-МБ страницами (сессия #2: −150 МБ на
   старте после `madvise`). Начиная с Ф5.4 приложение глушит THP
   само — `prctl(PR_SET_THP_DISABLE)` в `infrastructure::malloc_tune`:
   рут не нужен, системный режим не важен (дистры с `[always]` —
   Arch/CachyOS/Fedora/RHEL; Ubuntu/Debian — обычно `madvise`).
   Выход: `POVLY_THP_DISABLE=0`.

**Диагностика по коду (2026-12-26, Linux-сессия):**

- Структурная асимметрия диспетчеров gpui: Linux держит постоянные
  воркер-потоки **по числу ядер без верхнего клампа**
  (`vendor/gpui_platform_linux/src/linux/dispatcher.rs:29-47`),
  Windows — Win32 threadpool без постоянных воркеров
  (`vendor/gpui_platform_windows/src/dispatcher.rs:63`). Весь GIF-декод
  (все кадры RGBA разом, `vendor/gpui/src/platform.rs:3615-3658`) идёт
  по этим воркерам — пиковые аллокации оседают в аренах glibc.
- Активные гифки вне бюджета 96 МБ: `IMAGE_CACHE_MIN_AGE = 30 с` +
  keep-current (`image_cache.rs:222,336-345`); vendor-патчи
  (x11_client.diff, wayland_window.diff) держат перерисовку скрытых/
  окклюдированных окон — активный набор не выселяется.
- Ховер-тултип декодит второй CDN URL (scale-4) — вторая запись кеша
  (`chat_panel.rs:1016-1019`).
- Настоящих утечек не найдено: контейнеры `src/` дренируются/
  ограничены — сходится с чистым дампом Ф9.2. Чинить: аллокатор/арены
  (шаги 3–4 чек-листа), затем бюджет/анимация скрытых окон.

## 3. CPU/прочее

### C1. Kick: убрать спавн curl на каждый API-запрос — P1

`src/kick/api.rs` (181, 327) и `realtime.rs` (402) дергают `curl` процессом
(эмпирика против Cloudflare-отпечатка rustls). Каждый спавн — fork/exec,
всплеск RSS, парсинг stdout, зависимость от curl в PATH (на Windows — системный).
Предложение: in-process `reqwest` на **native-tls** (тот же стек, что у WS Kick)
с curl-подобным минимальным набором заголовков; env-флаг `POVLY_KICK_FORCE_CURL=1`
как запасной путь. Мерить: 200-рейт на каналах за Cloudflare.

### C2. PGO-тренировка — уже P0 в optimizations.md §3–5

Не дублирую: там главное (рабочий сценарий `POVLY_TRAIN_SECS`, гейт качества
профиля, один тренинг на все vN). Ресёрч подтверждает: у Zed perf-инфраструктура
(compare_perf.yml) — тот же принцип «измеряй до оптимизации».

## 4. Артефакты дистрибуции

- tar.gz → tar.zst — уже P2.2 в optimizations.md; AUR/apt/rpm обновлять по одному.
- Каналы (AUR и пр.) ведёт CI — руками не трогать.

## 5. План внедрения (сводно)

| # | Действие | Ожидаемый эффект | Риск |
|---|----------|------------------|------|
| S1 | Единый TLS-провайдер (ring) | −3–5 МБ, быстрее CI | низкий (одна строка init) |
| M2 | worker_threads clamp 2–4 — **сделано** (Ф5.2) | −дес. МБ RSS, плавность под OBS | низкий |
| C1 | Kick без curl-спавнов | отзывчивее API, без fork/exec | средний (Cloudflare!) |
| M1 | mimalloc за флагом — A/B проведён, **отклонён** (857 vs 335 МБ; см. §2) | RSS | средний |
| M3 | Настройки бюджетов кешей | UX + контроль RSS | низкий |
| M4 | malloc_trim (Linux) | RSS после пиков | низкий |
| S5 | axum trim | −0.1–0.3 МБ | низкий |
| S6 | fat-LTO / opt-level 2 | ±1–2 МБ | низкий, мерить |
| S4 | tungstenite dedupe | −0.5–1 МБ | средний (vendor-патч) |

Замеры: size/ldd до-после, heaptrack (Linux)/VMMap (Windows) для RSS,
гиперфайн для старта. Одна переменная за раз (методика §7 optimizations.md).

## 6. Источники

- aws/aws-lc-rs#745 — «~4MB binary size increase»; faern/showcase-aws-lc-binary-size
- MaximeGaudin/slint#190 — паттерн «один crypto provider»
- zed PR #42049 (jemalloc opt-in, 2025-11) и #7140 (история mimalloc)
- johnthagen/min-sized-rust; internals.rust-lang.org (opt-level z vs s)
- upx#884, MS Q&A «Is there risk to using binary compression?»
- wordcraft#7904 — glibc malloc trim кейс; stackoverflow «glibc malloc trimming»
- lock-файл и `size -A` релизного бинаря 0.3.0 (замеры 2026-12-26)
- iii-hq/iii#2257 — glibc arena retention: MALLOC_ARENA_MAX=2 держит RSS
  плоско без потери латентности
- zed#58182 — базовая разница RSS Linux vs Windows у gpui-приложений (~300 MiB)
- madvise(2) / smaps_rollup `LazyFree` — MADV_FREE-память (mimalloc/jemalloc)
  физически свободна, но остаётся в RSS
