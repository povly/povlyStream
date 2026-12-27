# Implementation Plan: Снижение потребления памяти (Linux, рантайм)

Branch: main (git.create_branches=false — работа без ветки)
Created: 2026-12-27
Mode: full

## Original Request
```
поизучай все по Линуксу, по оптимизации, улучшении памяти чтобы не жрало много. Можешь часами искать, тысячи сайтов, ссылок искать. ПО всему интернету, по гитхабу! Искать альтернативы, решения!

так как много жрет памяти, и поузнавать можно ли улучшить, сэкономить!

Давай еще поищем, посибераем. Посмотри у других приложений, у zed, gpui-kit. И что скажешь про него? https://nsh.dev/

не только чатерино, а все приложения. даже и на расте любые пиложения! и ищи все
```

## Settings
- Testing: yes
- Logging: verbose
- Docs: yes
- Commit strategy: incremental
- Development methodology: implementation-first

## Roadmap Linkage
Milestone: "none"
Rationale: Skipped by user

## Requirements Reconciliation
Authority: запрос пользователя (этот план); существующие решения проекта приоритетны там, где уже зафиксированы (вердикт mimalloc в комментарии Cargo.toml, методика замеров docs/optimizations.md §7, канон Chatterino maxBytesRam=20МиБ уже в vendor-патче).

Meaning preservation: PASS — запрос переформулирован в задачи без изменения смысла: (1) ресёрч выполнен и зафиксирован в «Ресёрч-обосновании», (2) «много жрёт памяти» → измеримый базлайн + набор задач с A/B-проверкой каждой. RFC-2119 ключевых слов в источнике нет; условия («на Linux») сохранены как гейты задач.

| Комбинация / решение | Источник | Проверка |
|---|---|---|
| Аллокатор: glibc (базлайн) vs jemalloc vs mimalloc-тюнинг — только linux-gnu, за feature-флагами; прежний вердикт mimalloc (857МБ/40с) не отменяет повтор с тюнингом (arena_reserve=1ГиБ дефолт — правдоподобная причина) | Cargo.toml комментарий Ф5.5; microsoft.github.io/mimalloc/group__options.html; github.com/jemalloc/jemalloc TUNING.md | Живой A/B: 30-мин сессия 5 чатов, RSS-кривая + heaptrack; вердикт в Cargo.toml |
| Дефолт imageCacheMb 96→64МБ: явное значение в chat.json пользователя сохраняется, меняется только дефолт отсутствующего ключа | src/ui/preferences.rs (толерантная загрузка), docs/emotes.md §11 | Тест дефолта + roundtrip явных значений |
| WS-капы: tungstenite read_buffer eager 128КБ/коннект, max_message 64МиБ дефолт — применяются ко всем 5 адаптерам + оверлею; Centrifugo-подписки с метаданными смайлов укладываются в 2МиБ | docs.rs tungstenite WebSocketConfig; карта src/ (карта ресёрча) | cargo test + ss -tn: память коннектов; smoke 5 платформ |
| Event-driven trim: колбэк из vendor-патча запрещён (vendor не знает про app) → счётчик евикций в vendored gpui + поллер в malloc_tune | vendor/patches/ контракт; bugzilla.mozilla.org 1815069 (событийный purge после GC) | Форс-евикция → RSS падает ≤20с |
| Платформенный гейт: задачи 2-4, 11-12 (malloc/jemalloc/mimalloc) — linux-gnu; Windows/macOS не затрагиваются | Cargo.toml [target.'cfg(all(target_os="linux", target_env="gnu"))'] | cargo check на всех 3 таргетах CI |

## Ресёрч-обоснование (интернет, 2026-12-27)
- **Zed** шипует mimalloc: `#[cfg(feature = "mimalloc")] #[global_allocator] MiMalloc` (crates/zed/src/main.rs); rust-analyzer выбрал mimalloc по бенчам RSS (issue #1441). Вывод: mimalloc-повтор с тюнингом обоснован.
- **mimalloc-опции**: `MIMALLOC_ARENA_RESERVE` (дефолт 1ГиБ!), `MIMALLOC_PURGE_DELAY`, `MIMALLOC_EAGER_COMMIT=0`, `MIMALLOC_THP=0` — microsoft.github.io/mimalloc/group__options.html.
- **jemalloc TUNING.md** (github.com/jemalloc/jemalloc): memory-priority пресет `background_thread:true, narenas:<cores>, dirty_decay_ms:5000, muzzy_decay_ms:5000, tcache_max:4096`; low-resource `narenas:1, tcache_max:1024, dirty_decay_ms:1000`.
- **Firefox/bug 1815069**: событийный purge dirty-страниц после GC-циклов; пурж дешёвый (~1 сэмпл). Перенос: trim после евикций LRU.
- **tungstenite WebSocketConfig** (docs.rs): read_buffer 128КБ eager/коннект (4-8КБ для многих коннектов), max_message 64МиБ, max_write_buffer unlimited → капить всё.
- **Heroku канон**: MALLOC_ARENA_MAX=2 — подтверждает наш malloc_tune.
- **zed#27414** (loading_assets), **zed#67995/#56667** (атлас без drop_image течёт) — уроки для аудита нашего вендора.
- **gpui upstream** (zed-industries/gpui, main): image_cache БЕЗ бюджета — наш LRU 96МБ строго лучше апстрима; backport'ить нечего.
- **gpui-starter блог** (gpui-starter.freeoxide.com): weak-handle в spawn-циклах, владение Subscription, VecDeque с байтовым лимитом, DHAT/LeakSanitizer.
- **Chatterino**: maxBytesRam=20МиБ (канон перенесён), issue #4145 — тултип 3x жрёт RAM → наш тултип-фикс.
- **NSH (nsh.dev)**: Rust UI-фреймворк, заявка 27-48МБ idle, GPUI как бэкенд. Вердикт: следить, не мигрировать (полный рерайт UI ради молодого фреймворка неоправдан).
- Отклонено в ходе ресёрча: rustls-замена (рустил уже rustls), snmalloc (незрелые Rust-биндинги), переход на NSH.

## Tasks

### Phase 1: Измеримость
- [x] Task 1: Базлайн-замер текущего билда. Собрать RSS-кривую живой сессии (5 чатов, 30 мин, тот же ПК, что и полевые данные malloc_tune) через существующий CSV-харнесс + heaptrack-профиль 10-мин отрезка. Записать числа в раздел «Baseline Results» внизу этого файла. Методика — docs/optimizations.md §7: одна переменная за раз, одно железо.
  LOGGING: без изменений кода; замеры фиксировать в артефакте плана.
  Files: .ai-factory/plans/memory-optimization.md (раздел Baseline Results)
  Acceptance: RSS-плато + top-10 heaptrack по total bytes записаны.

### Phase 2: Транспортные буферы и пулы
- [x] Task 2: WS-конфиг tungstenite со сниженными буферами. В src/infrastructure/ws.rs добавить pub fn ws_config() -> tungstenite::protocol::WebSocketConfig { read_buffer_size: 8КБ, max_message_size: 2МиБ, max_frame_size: 1МиБ, max_write_buffer_size: 1МиБ, write_buffer_size: 128КБ (дефолт) } с константами и doc-комментарием «почему такие». Применить в tokio_tungstenite::connect_async(config, url) всех адаптеров: src/vk/transport.rs, src/goodgame/transport.rs, src/kick/realtime.rs, src/twitch/eventsub.rs, и серверная сторона src/overlay/server.rs (axum ws — WebSocketUpgrade, капы message при чтении; write-буфер на axum не настраивается — только документация). Один INFO-лог конфига при старте [infrastructure.ws], DEBUG-лог при каждом коннекте. Env-override не добавлять (капы не тюнятся руками).
  LOGGING: [infrastructure.ws] INFO конфиг при старте, DEBUG коннект с размерами; WARN при отклонении фрейма по капу.
  Tests: юнит-тест ws_config() (значения полей); тест-фикстура WS-сервера не нужна (acceptance ниже).
  Files: src/infrastructure/ws.rs, src/vk/transport.rs, src/goodgame/transport.rs, src/kick/realtime.rs, src/twitch/eventsub.rs, src/overlay/server.rs, docs/src-reference.md (синк по правилам)
  Acceptance: cargo test зелёный; 5 платформ подключаются и читают сообщения (smoke, MockTransport для хаба не трогаем).
  (depends on 1)

- [x] Task 3: Капы пула reqwest. В src/infrastructure/http.rs::client_builder добавить pool_max_idle_per_host(4) и pool_idle_timeout(60с). Константы с комментарием; логирование DEBUG при сборке клиента.
  LOGGING: [infrastructure.http] DEBUG параметры пула при сборке клиентов.
  Tests: юнит-тест — client_builder() строится и таймаут/пул не ломают существующие вызовы; ручная проверка ss -tn state established (не растёт при простое >60с).
  Files: src/infrastructure/http.rs
  Acceptance: cargo test; число idle-сокетов к провайдерам смайлов не превышает ~4/хост после 2 мин простоя.
  (depends on 1)

### Phase 3: Аллокаторы (эксперимент за флагами)
- [x] Task 4: A/B аллокаторов. Добавить optional-фичу jemalloc = ["dep:tikv-jemallocator", "dep:tikv-jemalloc-ctl"] (гейт linux-gnu в [target…], как у libc): #[cfg(all(feature="jemalloc", target_os="linux", target_env="gnu"))] глобальный аллокатор + runtime-пресет через tikv_jemalloc_ctl при старте: background_thread=true, narenas=2, dirty_decay_ms=5000, muzzy_decay_ms=5000, tcache_max=4096 (значения из TUNING.md memory-priority; лог [malloc] применённых опций + ошибки ctl — WARN). Для mimalloc-тюнинга: в malloc_tune.rs (или main.rs до старта) при feature="mimalloc" выставить MIMALLOC_ARENA_RESERVE=64M, MIMALLOC_PURGE_DELAY=0, MIMALLOC_EAGER_COMMIT=0, MIMALLOC_THP=0 до первых крупных аллокаций; лог [malloc] факта. Прогнать Task-1-методикой оба варианта на живой сессии; вердикт (оставляем glibc / берём фичу в дефолт сборки) записать в комментарий Cargo.toml рядом с существующим Ф5.5 — по образцу прежнего вердикта. Фичи в дефолтную сборку НЕ включать без победы в A/B.
  LOGGING: [malloc] INFO применённые пресеты (какой аллокатор активен), WARN ошибки ctl/env.
  Tests: юнит-тесты валидации пресетов; компиляция с --features jemalloc и --features mimalloc локально.
  Files: Cargo.toml, src/main.rs, src/infrastructure/malloc_tune.rs
  Acceptance: три сборки (базлайн/jemalloc/mimalloc-тюнинг) с RSS-числами в Baseline Results; вердикт в Cargo.toml.
  (depends on 1)

### Phase 4: Twitch-транспорт
- [ ] Task 5: Один TwitchIRCClient на все каналы. В src/twitch/transport.rs: клиент — ресурс адаптера (OnceCell/поле контроллера), connect(channel) вызывает client.join(login) вместо создания нового клиента; supervisor следит за health единственного event-loop (crate сам реконнектит и делает rejoin). Проверить по исходникам twitch-irc 6.2.0 в ~/.cargo/registry (README/клиент: один клиент = одно TCP на N каналов); если крейт поведёт себя иначе (коннект на канал) — остановиться и доложить пользователю с выводом, не выдумывать пул. Обратно несовместимых изменений порта ChatTransport нет.
  LOGGING: [twitch.connect] INFO join через общий клиент (кол-во каналов на коннекте), WARN ошибки join, INFO реконнект крейта.
  Tests: юнит-тест фабрики — второй connect() не создаёт второй клиент (инъекция счётчика через трейт/внутреннее состояние); фикстурный прогон парсинга сообщений не меняется.
  Files: src/twitch/transport.rs, src/app/mod.rs (wiring), docs/src-reference.md
  Acceptance: 2 twitch-канала → 1 TCP-коннект к irc.chat.twitch.tv (ss -tn), поток сообщений обеих вкладок не регрессировал.
  (depends on 2)

### Phase 5: Кеши данных
- [ ] Task 6: Кап EmoteDictionary. В src/state/mod.rs: константа MAX_DICT_ENTRIES (50_000, коммент «7TV global ≈ тысячи кодов × каналы»), вставка сверх капа — скип с WARN-счётчиком (раз в N, не спамить); дифф-ре-сегментация в set_emote_dictionary: сравнить старый/новый словарь — если изменения только ДОБАВЛЕНИЕ новых кодов (ни один существующий код не изменил маппинг и не удалился), ре-сегментацию истории пропустить (сегменты не могли измениться), иначе полный пересбор как сейчас; INFO-лог решения [state] размер словаря + «resegment: skip/full (причина)».
  LOGGING: [state] INFO размер словаря и решение по ре-сегментации; WARN упёрлись в кап (с дедупликацией).
  Tests: (а) добавление-only не триггерит re-segment (флаг-счётчик в тесте); (б) ремап/удаление триггерит полный; (в) кап — вставки сверх капа скипаются, существующие живут.
  Files: src/state/mod.rs
  Acceptance: cargo test; подключение нового канала с чисто-добавочными смайлами не пересобирает 3000 строк (видно в логе).
  (depends on 1)

- [ ] Task 7: Кап ImageCache.known. В src/emotes/images.rs: HashSet known — кап 4096 (константа + коммент), при превышении — очистка наименее «свежих» (простая: очистить целиком при превышении — потеря только кеша stat-вызовов, дёшево) или FIFO-дроп; синхронно с evict_disk — known.clear(). DEBUG-лог [emotes.images] при очистке.
  LOGGING: [emotes.images] DEBUG очистка known + причина.
  Tests: юнит-тест капа (вставка 5000 путей → размер ≤4096).
  Files: src/emotes/images.rs
  Acceptance: cargo test; долгая сессия не растёт по known (heaptrack до/после — опционально).
  (depends on 1)

- [ ] Task 8: Честный recency в EmoteCache. В src/emotes/cache.rs: get() обновляет recency-метку записи; enforce_memory_cap сортирует по recency (вместо loaded_at). Существующие тесты кеша не ломать.
  LOGGING: [emotes.cache] DEBUG евикции с указанием выселённого ключа.
  Tests: юнит-тест — после get() старая-но-горячая запись переживает кап, недавно загруженная-но-мёртвая выселяется.
  Files: src/emotes/cache.rs
  Acceptance: cargo test зелёный.
  (depends on 1)

### Phase 6: UI и бюджеты
- [ ] Task 9: Дефолт imageCacheMb 96→64 + тултип 2x. В src/ui/preferences.rs поменять дефолт (и комментарий строки 72), существующие явные значения не трогаются (толерантная загрузка уже даёт это); обновить текст коммента и тесты дефолта, если фиксированы. В src/ui/views/chat_panel.rs::emote_tooltip — грузить фиксированный 2x URL (emote.url(2).unwrap_or(best_url)) вместо best_url (может быть 4x GIF на десятки кадров) — коммент со ссылкой на канон Chatterino #4145.
  LOGGING: [ui.prefs] существующий INFO покажет новый дефолт; [ui.chat] DEBUG url тултипа (масштаб).
  Tests: дефолт = 64 при отсутствии ключа; roundtrip явных 96/256 сохраняется (уже есть — не сломать).
  Files: src/ui/preferences.rs, src/ui/views/chat_panel.rs, docs/app-guide.md (настройка), docs/emotes.md (§11 цифры дефолта)
  Acceptance: свежий chat.json → 64; ховер смайла грузит 2x (лог), RSS при серии ховеров растёт заметно меньше.
  (depends on 1)

- [ ] Task 10: Лимит карточек зрителя. В src/ui/main.rs (менеджер доп. окон): не более 4 открытых карточек; открытие 5-й закрывает старейшую (по времени открытия); INFO-лог [ui.windows]. Строка локализации не требуется (закрытие молча), либо — если решим уведомлять — оба locales/en.yml и ru.yml синхронно.
  LOGGING: [ui.windows] INFO открытие/авто-закрытие с причиной «limit».
  Tests: юнит-тест менеджера окон (очередь ≤4, FIFO-выселение) — вынести логику в тестируемую структуру.
  Files: src/ui/main.rs (или src/ui/views/user_card.rs — где живёт менеджер)
  Acceptance: 5 открытий подряд → 4 окна; 20 циклов открыть/закрыть — RSS стабильна (±2МБ).
  (depends on 1)

### Phase 7: Событийный trim и аудит движка
- [ ] Task 11: Event-driven malloc_trim. В vendor/gpui/src/elements/image_cache.rs (наш патч): pub static EVICTED_BYTES_TOTAL: AtomicU64 — инкремент в evict_over_budget при каждом высвобождении; pub fn image_cache_evicted_bytes() -> u64. Обновить дифф vendor/patches/*.diff (рецепт переноса — docs/how-it-works.md). В src/infrastructure/malloc_tune.rs: trim-поток вместо только таймера 60с — дополнительно каждые 5с читает счётчик: дельта > 1МБ и с момента последнего trim ≥15с → malloc_trim(0) немедленно (паттерн Firefox: событийный purge дешевле и точнее фиксированного интервала). Периодический 60с остаётся fallback. INFO-лог [malloc] «event trim: +XМБ евикций за Yс».
  LOGGING: [malloc] INFO event-trim события; DEBUG счётчик при отсутствии дельты (можно выключить уровнем).
  Tests: юнит-тест логики поллера (инъекция фейкового счётчика/часов); смок vendor — cargo build с патчем.
  Files: vendor/gpui/src/elements/image_cache.rs, vendor/patches/ (дифф), src/infrastructure/malloc_tune.rs, docs/src-reference.md
  Acceptance: форс-евикция (100 GIF в кадре → уход из кадра) → RSS падает ≤20с без ожидания 60с.
  (depends on 1)

- [ ] Task 12: Аудит атласа и weak-handles (фикс по находкам). (а) heaptrack/RSS: 50 GIF показать/скрыть × 10 циклов — проверить, что drop_image из нашего LRU реально снимает текстуры с атласа (уроки zed#67995/#56667: атлас освобождается только через drop_image; в нашем 0.3.0 request_drop есть — подтвердить поведением, не кодом). (б) grep всех cx.spawn/tokio spawn-циклов (app/mod.rs pump, helix controller, ui/main.rs): убедиться, что циклы держат weak-handle и на .is_err() выходят (паттерн gpui-starter). Найденные утечки — чинить точечно; если найдено что-то крупное в vendor — сначала доложить.
  LOGGING: [app.audit] найденные проблемы фиксировать в комментарии к задаче; логи только при фиксах.
  Tests: существующие тесты не ломать; для каждого фикса — минимальный тест/сценарий.
  Files: src/app/mod.rs, src/ui/main.rs (+ точечные фиксы по находкам)
  Acceptance: RSS-дельта ≤5МБ после 10 циклов 50 GIF; ни одного detached strong-handle цикла в grep-отчёте.
  (depends on 1)

### Phase 7b: Нулевые аллокации рендера и приёма (запрошено пользователем 2026-12-27, по находкам heaptrack)
- [ ] Task 14: Кеш строк рендера и статические переводы. message_row::format (src/ui/views/chat_panel.rs) пересобирает текст строки на каждый кадр (heaptrack: цепочка t! → AtomicStr::from → String::to_owned — 52,9 млн вызовов за 11 мин; в короткой сессии — 9,2 млн = 39% пика кучи). Готовая строка кешируется во view-model сообщения (сборка при приходе/первой отрисовке), инвалидация при смене языка; горячие t!() рендера → &'static str через хелпер (match en/ru). Модели и сокет-парсинг не трогать (это Task 15).
  LOGGING: [ui.render] DEBUG при инвалидации кеша (смена языка).
  Tests: юнит-тест кеша (формат один раз — счётчик пересборок в тесте); тест статических строк en/ru.
  Files: src/ui/views/chat_panel.rs, src/ui/view_models.rs, docs/src-reference.md
  Acceptance: cargo test; heaptrack до/после (cargo build --profile profiling, одинаковый сценарий ~6 мин): вызовы цепочки to_owned/t! 9,2 млн → ~0.
  (depends on 12)
- [ ] Task 15: Zero-copy приём и общие строки моделей. Модели chat::models (ники/тексты/ID): String → Arc<str>; адаптеры twitch/kick/youtube/vk/goodgame — borrowed-парсинг #[serde(borrow)]/&str + Cow прямо из кадра WS (tokio-tungstenite Text = Utf8Bytes/Bytes-рефкаунт — заимствование без копии); аллокация ровно одна (Arc<str>) на сохраняемое поле при приходе; emotes::tokenize работает с Arc<str> без промежуточных копий. Граница: gpui-внутренние аллокации кадра не входят в скоуп (форк движка — вне плана).
  LOGGING: DEBUG первого borrowed-парсинга каждого адаптера (одноразовый).
  Tests: фикстуры адаптеров на Arc<str>-моделях (обновить существующие); тест Cow-ветки для экранированных строк.
  Files: src/chat/models.rs, src/twitch/, src/kick/, src/youtube/, src/vk/, src/goodgame/, src/state/, src/emotes/tokenize.rs, docs/src-reference.md
  Acceptance: cargo test; heaptrack-трак приёма: 1–2 аллокации на сообщение (to_owned-вызовы в траке приёма); RSS-плато не хуже базлайна.
  ROI-заметка: чурн приёма — единицы/сек; главный выигрыш — клоны становятся refcount-увеличениями по всему пайплайну (модели ↔ state ↔ UI ↔ оверлей).
  (depends on 14)

### Phase 8: Документация (чекпоинт)
- [ ] Task 13: Доки-чекпоинт (обязательный, Docs: yes). docs/optimizations.md — новый раздел «Память (рантайм)»: сводка ресёрча (таблица «приём → источник → применили/отклонили»), Baseline + результаты A/B аллокаторов, методика повторных замеров. Синхронизация по правилам: docs/src-reference.md (ws.rs/images.rs/cache.rs/state/malloc_tune/transport изменения), docs/app-guide.md (настройки imageCacheMb/карточки), docs/how-it-works.md (vendor-патч дифф, если менялся), .ai-factory/DESCRIPTION.md + AGENTS.md — только если менялась структура файлов.
  LOGGING: n/a.
  Files: docs/optimizations.md, docs/src-reference.md, docs/app-guide.md, docs/how-it-works.md (по факту), .ai-factory/DESCRIPTION.md (по факту)
  Acceptance: grep по изменённым константам не находит расхождений с доками (метод «Синхронизация» из rules/base.md).
  (depends on 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 15)

## Commit Plan
- **Commit 1** (после Task 2-3): "feat(infrastructure): cap websocket buffers and http connection pools"
- **Commit 2** (после Task 4): "feat(allocator): optional jemalloc and tuned mimalloc behind features"
- **Commit 3** (после Task 5): "refactor(twitch): share one IRC client across channels"
- **Commit 4** (после Task 6-8): "feat(emotes,state): bound emote caches and dictionary with true recency"
- **Commit 5** (после Task 9-10): "feat(ui): lower default image budget to 64MB and cap user cards"
- **Commit 6** (после Task 11-12): "feat(infrastructure): event-driven malloc_trim; fix findings from engine audit"
- **Commit 8** (после Task 14): "perf(ui): cache formatted message rows and use static translations"
- **Commit 9** (после Task 15): "refactor(chat): zero-copy ws parsing with shared-string models"
- **Commit 7** (после Task 13): "docs: runtime memory section with allocator A/B results"

## Baseline Results (Task 1, 2026-12-27)

Железо: тот же ПК, что и полевые данные malloc_tune (CachyOS, 24 ядра, 32 ГиБ, NVIDIA). Методика — docs/optimizations.md §7. Сессия пассивная (после подключения 5 каналов пользователь неактивен).

### RSS-кривая (release-бинарь, 5 чатов, ~32 мин, сэмпл 5 с, rss-watch.sh)
- Старт без чатов: **184 МБ** committed.
- Подключение 5 каналов: +287 МБ за первые 10 с, затем +144/+80 МБ; догрузка смайлов/GIF до +107/+115/+76 МБ (01:34–01:38).
- Плато (последние 15 мин): медиана **1146 МБ**, среднее **1151 МБ**; максимум сессии **1235 МБ**; финал 1225 МБ.
- LazyFree = 0 всю сессию — честная память, не MADV_FREE-фантом. glibc-арен ≥64 МБ: 1 (malloc_tune работает). Потоки: 46–56.
- Ползучий рост второй половины: ~+40 МБ/10 мин (5-мин окна средних: 1095 → 1140 → 1179 МБ).
- CSV: /tmp/opencode/baseline-rss.csv; попытка №1 — /tmp/opencode/*.attempt1.*.csv.

### heaptrack (сессия №2, ~11 мин под профилем, те же 5 чатов)
- Summary: peak heap **359.54M**, peak RSS с оверхедом 624.60M, leaked **349.80M** (kill SIGTERM → leaked ≈ живая куча на момент смерти); **60.7 млн аллокаций** (82 тыс/с).
- Вклад в пик кучи: **concurrent-queue unbounded (сегменты очередей событий) — 172.14M ≈ 48% пика** (13 225 alloc_zeroed-вызовов больших блоков).
- Оборот за сессию (total consumed): GIF decode_animated_frames (image 0.25.10 → vendor gpui platform.rs, img.rs poll) — **169M**; rust-i18n t!/AtomicStr — **52.9 млн вызовов = 87% всех аллокаций**, оборот 132.68M; крупные футуры ~1 МБ (120 шт, 123.56M — состояние decode-задач).
- Сессия №1 (strip-бинарь, без символов, ~11 мин): peak heap 685.43M, leaked 669.35M — только контекст (отчёт heaptrack.povly-stream.227757.zst).
- heap-цифры не включают GPU-атлас драйвера: разница «RSS 1.2 ГБ − куча ~0.35–0.69 ГБ» — текстуры/драйвер.
- Бинарь сессии №2 собран временно с debug=line-tables-only, strip=false (только --config, Cargo.toml не менялся); обычная сборка снова strip.

### A/B аллокаторов (Task 4, 2026-12-27, сессии ~33 мин, 5 чатов, один ПК)
| Вариант | Плато (медиана 15 мин) | Макс | Рост |
|---|---|---|---|
| glibc (базлайн) | 1146 МБ | 1235 МБ | +40 МБ/10 мин |
| jemalloc memory-priority | **821 МБ** | **853 МБ** | плато плоское (818→799) |
| mimalloc тюнинг (env при старте) | ~896 МБ | 1112 МБ | не стабилизировался (902→976) |

Вердикт: победил jemalloc (−28% плато, −31% макс) — включён в default-фичи (гейт linux-gnu, рантайм-пресет в malloc_tune). mimalloc с тюнингом лучше базлайна (вердикт Ф5.5 исправлен), но проигрывает — фича опциональна. Отчёты: /tmp/opencode/ab-jemalloc-rss.csv, /tmp/opencode/ab-mimalloc-rss.csv; бинари /tmp/opencode/ab/.

### Выводы для задач
- Сегменты очередей (172M пик) → аудит pump/state на backlog при connect-бурсте (Task 12).
- GIF-декод (169M оборот) → бюджет кадров и событийный trim (Tasks 9/11).
- t!() churn (87% вызовов) — кандидат на оптимизацию рендера, вне скоупа плана (заметка в ROADMAP по факту Task 13).
