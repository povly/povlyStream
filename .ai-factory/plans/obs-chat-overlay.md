# Implementation Plan: OBS-оверлей чата (Browser Source + конструктор стилей и пресеты тем)

Branch: main (ветка не создаётся — git.create_branches=false, работа на текущей ветке)
Created: 2026-12-24

## Original Request
1) «хочу сделать интеграцию с OBS, чтобы там чат показывался, как сделал бы? ну я понимаю через веб сокеты, через ссылку и какие-то варианты»
2) Уточнение: «Все по рекомендации, но вот еще думаю еще стили настраивать. Тоесть какой-то конструктор и превью был чтоли»
3) Уточнение: «если можно сделать на порту и сохраняется, это будет круто!»
4) Уточнение: «и еще варианты темы для чата делать, можем же?»

Принятые решения (ответы пользователя): вариант **Browser Source** (локальный HTTP+WS-сервер, источник «Браузер» в OBS); режим Full; тесты — да; логирование verbose; коммиты incremental; методология implementation-first; доки — обязательный чекпоинт; конструктор — HTML-редактор на том же сервере (`/editor`) с превью в браузере (WYSIWYG 1:1 с OBS); набор стилей v1 — согласованный (п. 4 ниже); порт настраиваемый и сохраняется.

## Settings
- Testing: yes
- Logging: verbose
- Docs: yes  # yes => mandatory docs checkpoint in /aif-implement
- Commit strategy: incremental
- Development methodology: implementation-first

## Requirements Reconciliation
Authority: Original Request (сообщения пользователя) — поведенческая истина; правила проекта (AGENTS.md, .ai-factory/ARCHITECTURE.md, .ai-factory/rules/base.md) — как реализуем; дизайн-исследование (публичные источники, ссылки в строках) — значения дефолтов, не догма.

| Decision / supported combination | Source path and section | Verification evidence |
|----------------------------------|-------------------------|-----------------------|
| Чат показывается в OBS через Browser Source: встроенный HTTP+WS-сервер, URL `http://127.0.0.1:<порт>/overlay` | Original Request (1) + выбранный вариант | интеграционный тест сервера (Task 6) |
| Порт настраиваемый, сохраняется между запусками | Original Request (3) | unit-тест overlay.json (Task 2); ручная проверка в OBS |
| Конструктор стилей с живым превью = страница `/editor` (gpui-редактор и «оба» отклонены) | Original Request (2) + выбор пользователя | интеграционный тест POST /api/prefs → WS push (Task 9) |
| Набор стилей v1 — ровно 8 согласованных групп: шрифт+размер; тема тёмная/светлая+акценты платформ; фон/прозрачность; порядок; лимит+авто-скрытие; размер смайлов; бейджи платформ; анимация появления | ответ пользователя «набор ок» | ассерты OverlayStyle::default (Task 1) |
| Пресеты тем: встроенные в поставку + каталог пользователя; правки пользователя обновления не затирают | Original Request (4) + паттерн src/ui/theme.rs (bootstrap копирует только отсутствующие) | тест bootstrap пресетов (Task 3) |
| Дефолт-пресет читаемости: ≥32px @1080p, bold sans-serif, тёмная пластина 60–80% непрозрачности, тень 2–4px контрастная к тексту, светлый текст на тёмном | https://streamlint.com/blog/twitch-overlay-text-size-readability ; https://streamspecialists.com/accessible-stream-overlay-design/ | ассерты дефолтов (Task 1); ручной тест «480px» пользователем |
| Оверлей переживает перезапуск источника OBS (Shutdown source when not visible) | https://support.streamlabs.com/hc/en-us/articles/52815318480283 | авто-reconnect JS + снапшот истории при коннекте — WS-тест (Task 6) |
| Привязка сервера только к 127.0.0.1, без авторизации (не выставлять в LAN) | решение планирования (безопасность) | тест bind-адреса (Task 6) |
| Нормализация сообщений — только в AppState::apply; сервер не повторяет токенизацию; hub и mpsc не трогаются | .ai-factory/ARCHITECTURE.md + разведка src/state, src/chat/hub | cargo clippy; ревью диффа state/ui |
| Границы модулей: ui → overlay::публичный API; axum-типы не протекают в ui | .ai-factory/ARCHITECTURE.md («Направление — строго вниз») | cargo check/clippy |
| obs-websocket автонастройка — вне скоупа (не выбрана); второе окно gpui — отклонено | выбор пользователя (вариант 1) | N/A |

Поддерживаемые комбинации поведения:
| Комбинация | Поведение | Проверка |
|---|---|---|
| Сервер вкл/выкл × порт свободен/занят | занят → OverlayError::ServerBind + error-лог + статус «Ошибка» в настройках; приложение работает дальше | тест bind (Task 6); ручная |
| WS-клиент подключился до/после сообщений | снапшот истории + статусы, затем live-события | WS-тест (Task 6) |
| POST /api/prefs при открытых оверлеях | сохранение overlay.json + push Style без перезагрузки страницы | тест (Task 9) |
| Выбор пресета × правленный пользователем стиль | выбор пресета перезаписывает текущие значения стиля; «Сохранить как пресет» пишет только в каталог пользователя | тест bootstrap (Task 3) |
| Платформы подключены/нет | статусы Online/Offline в оверлее; опциональный фильтр ?channels= | тест сериализации (Task 5) |

Meaning preservation: PASS — все требования перенесены в задачи без изменения модальности и объёма: «чат показывался в OBS» → Browser Source-оверлей; «через ссылку» → URL источника браузера; «через веб сокеты» → WS-фид сообщений; «конструктор и превью» → /editor с живым превью; «на порту и сохраняется» → порт в overlay.json с толерантной загрузкой; «варианты темы» → пресеты тем.

## Tasks

### Фаза 1: Конфиг, модели и пресеты (модуль src/overlay/)

- [x] Task 1: Создать модуль `src/overlay/` и модели стиля/конфига/пресета
  - `src/overlay/mod.rs`: `//!` doc-комментарий (назначение модуля) + `pub mod` + `pub use` публичного API (models, prefs, presets, server, OverlayEvent, OverlayError) — по образцу `src/chat/mod.rs`
  - `src/overlay/models.rs`:
    - `OverlayStyle` — ровно согласованный набор v1: `font_family: FontPreset` (энум системных web-safe стеков: SystemUi/Arial/Roboto/OpenSans/Inter), `font_size_px: u16` (дефолт 32), `theme: OverlayTheme` (Dark|Light), `accent_mode: AccentMode` (Platform|Monochrome), `message_bg_opacity: f32` (0.0..=1.0, дефолт 0.70), `direction: MessageDirection` (TopDown|BottomUp, дефолт BottomUp), `max_visible: u16` (дефолт 30), `hide_after_sec: Option<u16>` (дефолт Some(20); None = всегда показывать), `emote_scale: u8` (1..=4, дефолт 2), `show_platform_badges: bool` (дефолт true), `animation: MessageAnimation` (None|Fade, дефолт Fade)
    - `OverlayPrefs`: `port: u16` (дефолт 8791, валидация 1024..=65535), `server_enabled: bool` (дефолт true), `style: OverlayStyle`
    - `OverlayPreset`: `name: String` + `style: OverlayStyle` (serde)
    - `OverlayError` (thiserror): InvalidPort, InvalidStyle(String), Io, Json, ServerBind(String)
    - Дефолты по дизайн-гайдам: 32px bold, тёмная пластина 70%, светлый текст, тень 2–4px (см. Requirements Reconciliation)
  - Тесты: serde roundtrip OverlayStyle/OverlayPrefs/OverlayPreset; валидация порта; ассерты дефолтов (32px, 0.70, BottomUp, Fade)
  - LOGGING REQUIREMENTS: `tracing::debug!("[overlay.models] ...")` при валидации порта/стиля; WARN при отбрасывании некорректных значений
  - Files: src/overlay/mod.rs, src/overlay/models.rs
  - Evidence: Original Request (2)(3); Requirements Reconciliation строки 4–5; паттерн .ai-factory/rules/base.md (thiserror в домене, табы)

- [x] Task 2: Файловый IO `overlay.json` (паттерн ui/preferences.rs) (depends on 1)
  - `src/overlay/prefs.rs`: `preference_path()` → `dirs::config_dir()/povly-stream/overlay.json`; `read_from(path)`/`write_to(path)` толерантно (нет файла → тихо Default; битый JSON → `tracing::warn!` + Default; сохранение — create_dir_all + pretty + "\n"); `load()`/`save()`; файловые операции отдельно от пути — тестируемые
  - Тесты (temp dir, по образцу тестов src/ui/preferences.rs): roundtrip; битый JSON → дефолты + warn; нет файла → дефолты
  - LOGGING REQUIREMENTS: `[overlay.prefs]` — warn при битом JSON, debug при сохранении, info при первой загрузке (порт + версия стиля)
  - Files: src/overlay/prefs.rs
  - Evidence: разведка src/ui/preferences.rs (ChatPrefsGlobal-паттерн); AGENTS.md «каждая категория предпочтений — отдельный файл»

- [x] Task 3: Пресеты тем — «поставка + каталог пользователя» (паттерн ui/theme.rs) (depends on 1)
  - `src/overlay/presets.rs`: `OverlayPreset`-файлы; встроенные — `assets/overlay/presets/*.json` (4 пресета: «Тёмная классика» = default, «Светлая», «Неон» (тёмный + яркие акценты, без пластины), «Компакт» (24px, TopDown, лимит 50)); `bootstrap_presets(embedded, user_dir)` — копирует только отсутствующие файлы, существующие не трогает
  - Пользовательский каталог: `<config>/povly-stream/overlay/presets/`; API `list_presets()` (встроенные + пользовательские), `save_user_preset(name, style)`
  - Тесты (temp dir): bootstrap копирует только отсутствующие; повторный bootstrap не перезаписывает правленный пользователем файл; save_user_preset создаёт валидный JSON
  - LOGGING REQUIREMENTS: `[overlay.presets]` — info сколько скопировано при первом запуске, debug при list/save
  - Files: src/overlay/presets.rs, src/overlay/mod.rs
  - Evidence: Original Request (4); разведка src/ui/theme.rs (bootstrap_seed — «копирует только отсутствующие»)

### Фаза 2: Сервер и мост данных

- [x] Task 4: Публичный аксессор ассетов + каркас страницы оверлея (depends on 3)
  - `src/assets.rs`: `Embedded` сейчас приватный → добавить `pub fn read(path: &str) -> Option<Cow<'static, [u8]>>` (+ mime по расширению — в сервере); расширить существующий тест резолва путями `overlay/index.html`, `overlay/presets/dark-classic.json`
  - Каркас `assets/overlay/`: `index.html`, `editor.html`, `overlay.css`, `overlay.js`, `editor.css`, `editor.js` — минимальные заглушки (заполнение в Фазах 3–4), `assets/overlay/presets/*.json` из Task 3
  - LOGGING REQUIREMENTS: n/a (статические ресурсы); тест резолва путей обязателен
  - Files: src/assets.rs, assets/overlay/*
  - Evidence: разведка src/assets.rs (rust-embed, `Embedded::get` возвращает `&'static [u8]`)

- [x] Task 5: Шина событий `OverlayEvent` + публикация из UI-pump (depends on 1, 2)
  - Решение зафиксировано: нормализация остаётся в `AppState::apply` (один раз); сервер НЕ повторяет токенизацию; хаб и mpsc-канал хаба не трогаются. Альтернатива «mpsc → broadcast raw ChatEvent» отклонена (дубль нормализации + правки hub.rs)
  - `src/overlay/models.rs`: `enum OverlayEvent { Message(Arc<ChatMessageView>), Status { platform: Platform, channel: String, online: bool } }` (Clone, Send)
  - `src/state/mod.rs`: `AppState::apply` возвращает созданные `Vec<Arc<ChatMessageView>>` (маленький рефактор сигнатуры; точки вызова обновить)
  - `src/ui/main.rs`: UI-pump после `apply` публикует `OverlayEvent::Message` в `tokio::sync::broadcast::Sender<OverlayEvent>`; при `ChatEvent::Connected/Disconnected` публикует `OverlayEvent::Status`; нет получателей / лаг — тихо (debug)
  - `src/app/mod.rs`: `broadcast::channel(64)` между шагами 2 и 4; Sender уходит в `BaseRender::new` (новый параметр) и — в Task 6 — серверу
  - Тесты: сериализация `ChatMessageView` → JSON payload (сегменты Text/Emote с `Emote::best_url()`, `BadgeImage.url`, color, platform, time, system, superchat) — руками собранные вьюхи + existing fixtures-паттерн; Status-событие сериализуется
  - LOGGING REQUIREMENTS: `[overlay.bus]` — debug публикация, warn при lag (не должно случаться: единственный подписчик — сервер)
  - Files: src/overlay/models.rs, src/state/mod.rs, src/ui/main.rs, src/app/mod.rs
  - Evidence: разведка src/state (snapshot/apply/ChatMessageView, segments с URL), src/chat/hub (один mpsc, один потребитель); .ai-factory/ARCHITECTURE.md («state потребляет ChatEvent»)

- [x] Task 6: HTTP+WS-сервер axum в `src/overlay/server.rs` (depends on 4, 5)
  - `Cargo.toml`: `axum` (с ws-feature; hyper/tower уже транзитивно через reqwest)
  - Роуты: `GET /overlay` → index.html; `GET /editor` → editor.html; `GET /assets/overlay/*` → встроенные байты (mime по расширению); `GET /ws` → WS-upgrade; `GET /api/prefs` → OverlayPrefs JSON; `POST /api/prefs` → валидация → `prefs::save` → WS-push Style всем клиентам; `GET /api/presets` → список; `POST /api/presets` → save_user_preset; `GET /api/health`
  - Состояние `Arc<ServerState>`: подписка на broadcast<OverlayEvent>, кольцевой буфер истории `VecDeque<Arc<ChatMessageView>>` (cap 100), карта статусов `HashMap<(Platform, String), bool>`, список WS-клиентов (per-client mpsc)
  - Протокол WS: при коннекте клиенту — `{ type: "init", style, history, statuses }`; далее live — `{ type: "message", ... }`, `{ type: "status", ... }`, `{ type: "style", style }`
  - Bind только `127.0.0.1:port`; ошибка занятого порта → `OverlayError::ServerBind` + `tracing::error!` + статус Failed в `OverlayGlobal`; приложение продолжает работать
  - `OverlayGlobal` (impl Global): `Arc<RwLock<ServerStatus>>` (Disabled | Starting | Listening { port } | Failed(String)) — читается настройками
  - Спавн из `app::run()` по образцу `update_check::spawn`/`spawn_helix_controller` (tokio handle из TokioGlobal); при `server_enabled=false` не стартует; graceful shutdown через существующий `cx.on_app_quit`
  - Тесты `#[tokio::test]` (injectable prefs/presets пути — temp dir; bind на 127.0.0.1:0): GET /overlay → 200 text/html; GET /api/health → 200; WS-клиент (tokio-tungstenite уже в deps) подключается и получает init-снапшот; POST /api/prefs обновляет файл + не падает без клиентов; GET/POST /api/presets
  - LOGGING REQUIREMENTS: `[overlay.server]` — info «слушаю http://127.0.0.1:{port}», info подключение/отключение WS-клиента, error при bind, debug при push Style
  - Files: src/overlay/server.rs, src/overlay/mod.rs, src/app/mod.rs, Cargo.toml, Cargo.lock
  - Evidence: Requirements Reconciliation строки 1, 7, 8; разведка app/mod.rs (порядок сборки, TokioGlobal, on_app_quit)

### Фаза 3: Страница оверлея

- [x] Task 7: Рендер чата на странице `/overlay` (depends on 6)
  <!-- итерации фидбека 2026-12-24: коммиты cf0cec5..последний (см. git log),
       включая плоские строки «как в приложении», кеш-превью и Vite dev-тулинг -->
  - `overlay.js`: WS connect `ws://127.0.0.1:<порт>/ws`; авто-reconnect с backoff (1с → 30с) — переживает перезапуск Browser Source OBS; обработка init/message/status/style
  - Шрифты: web-safe стеки + ленивое подключение Google Fonts (`<link>` c `display=swap`, веса 400/700) для Roboto/OpenSans/Inter — только когда такой шрифт выбран; SystemUi/Arial без CDN (дополнение пользователя 2026-12-24 «если в системе нет — от гугла»)
  - Рендер: author с цветом из payload (fallback — платформенный акцент), бейджи платформ (SVG из `assets/icons/` через `/assets/...`), сегменты Text/Emote (`<img>`, масштаб по `emote_scale`, GIF работают), системные сообщения приглушённо, superchat/highlight акцентирование, время
  - Параметры через CSS-переменные из `style`: шрифт/размер, тема (dark/light vars), пластина (opacity), направление (flex reverse), `max_visible` (DOM-prune), `hide_after_sec` (JS-таймер + fade-out; None = не скрывать), анимация появления (Fade; уважать `prefers-reduced-motion`), `accent_mode`
  - `body` прозрачный; опциональный фильтр `?channels=platform:channel,...`; `?preview=1` — встроенный набор тестовых сообщений (все 4 платформы, длинные ники, системные, superchat, смайлы) — заготовка превью для редактора
  - Приёмка дизайна: дефолт = тёмная пластина 70%, текст ≥32px bold sans-serif, тень 2–4px, ≤2 размеров шрифта; при ширине 480px читается с одного взгляда
  - LOGGING REQUIREMENTS: на странице — console.debug только reconnect-цикла (виден в OBS-консоли/devtools)
  - Files: assets/overlay/overlay.js, assets/overlay/overlay.css, assets/overlay/index.html
  - Evidence: Requirements Reconciliation строки 5–7; дизайн-исследование (Streamlabs/StreamElements параметры, streamlint числа)

### Фаза 4: Редактор стилей

- [ ] Task 8: Редактор `/editor` с живым WYSIWYG-превью и пресетами (depends on 7)
  - `editor.html/js/css`: панель контролов по группам (точно 8 групп из OverlayStyle): Шрифт (select стеков + размер), Схема (тёмная/светлая, акценты платформ), Сообщения (фон/прозрачность slider), Порядок (сверху-вниз/снизу-вверх), Лимит + авто-скрытие (число + «всегда показывать»), Смайлы (масштаб 1x–4x), Бейджи платформ (toggle), Анимация (нет/fade)
  - Пресеты: dropdown `GET /api/presets` (встроенные + пользовательские) → применяет стиль к превью; кнопка «Сохранить как пресет» → `POST /api/presets` (имя запрашивается, встроенные не перезаписываются)
  - Превью: `iframe src="/overlay?preview=1"` — тот же overlay.js-рендер (WYSIWYG 1:1 с OBS); изменения применяются в iframe локально без сохранения
  - «Сохранить» → `POST /api/prefs` → сервер пишет overlay.json и пушит Style живым оверлеям (OBS обновляется без перезагрузки источника)
  - LOGGING REQUIREMENTS: `[overlay.editor]` — console.debug сохранения/ошибок; серверная часть уже логируется в Task 6
  - Files: assets/overlay/editor.html, assets/overlay/editor.js, assets/overlay/editor.css
  - Evidence: Original Request (2)(4); выбор пользователя «HTML-редактор, WYSIWYG»

- [x] Task 9: Интеграционный тест цикла «правка → сохранение → live-применение» (depends on 8)
  - `#[tokio::test]`: сервер на 127.0.0.1:0 с temp-dir prefs; POST /api/prefs с изменённым стилем → файл содержит новые значения; подключённый WS-клиент получает push `{ type: "style" }` с новыми значениями; POST /api/presets → пресет появился в GET /api/presets и на диске в каталоге пользователя
  - LOGGING REQUIREMENTS: тестовый прогон через tracing (уровень по умолчанию), ассерты на JSON-содержимое
  - Files: src/overlay/server.rs (секция tests)
  - Evidence: Requirements Reconciliation комбинации «POST prefs при открытых оверлеях», «Выбор пресета × правленный стиль»

### Фаза 5: Настройки в приложении

- [x] Task 10: Секция «OBS-оверлей» в настройках + управление сервером (depends on 6)
  - `src/ui/settings.rs`: `overlay_section` по образцу `chat_section`: статус-строка (Listening: «Работает: http://127.0.0.1:{port}» / «Выключен» / «Ошибка: {причина}» — из OverlayGlobal), `Input` порт (кнопка «Применить» → валидация → prefs.save + restart сервера), `Switch` «Запускать сервер оверлея» (server_enabled → старт/стоп), `Button` «Открыть редактор» (`infrastructure::opener::open_in_browser("http://127.0.0.1:{port}/editor")`), `Button` «Скопировать URL оверлея» (gpui clipboard + `push_notification(Success)`)
  - `src/overlay/server.rs`: API restart (shutdown + respawn с новым портом) для смены порта без перезапуска приложения
  - `src/app/mod.rs`: условный старт при загрузке prefs (server_enabled)
  - Строки UI: `locales/en.yml` + `locales/ru.yml` — неймспейс `settings.overlay.*`, ключи симметричны (правило AGENTS.md)
  - LOGGING REQUIREMENTS: `[ui.settings]` изменение порта/тумблера; `[overlay]` старт/остановка/restart сервера (info)
  - Files: src/ui/settings.rs, src/overlay/server.rs, src/overlay/prefs.rs, src/app/mod.rs, locales/en.yml, locales/ru.yml
  - Evidence: разведка settings.rs (chat_section ~строки 282–303, Button/Switch/Input, centered_window_options не нужен — секция в существующем окне), opener.rs (open_in_browser)

### Фаза 6: Документация (обязательный чекпоинт /aif-docs)

- [x] Task 11: Документация и синхронизация контекста (depends on 7, 8, 9, 10)
  - `docs/src-reference.md`: строка в дереве + секции `## src/overlay/...` (таблицы «Элемент / Что делает / Почему так»), обновить дату актуальности
  - `docs/ui.md`: §1 карта модулей + новая секция про настройки оверлея
  - `docs/app-guide.md`: §2 (overlay.json и пресеты в конфиг-каталоге) + новая пользовательская секция «OBS-оверлей» (как добавить Browser Source: URL, размеры, прозрачность, советы OBS)
  - `docs/how-it-works.md`: §3 — axum (зачем), §7 или новая секция — как устроен оверлей/сервер
  - `docs/integrations.md`: контракт оверлея (URL, WS-протокол, параметры стилей)
  - `README.md` ⇄ `README.ru.md` синхронно: буллет в «What you get»/«Что внутри»
  - `AGENTS.md`: дерево структуры (+src/overlay/, +assets/overlay/), «Технологический стек» (+axum), таблица точек входа, таблица документации
  - `.ai-factory/DESCRIPTION.md`: таблица «Стек» (+axum), дерево «Структура»
  - `.ai-factory/ARCHITECTURE.md`: строка «Стек», дерево «Структура папок»
  - LOGGING REQUIREMENTS: n/a; чекпоинт обязателен — /aif-implement проводит его через /aif-docs
  - Files: docs/src-reference.md, docs/ui.md, docs/app-guide.md, docs/how-it-works.md, docs/integrations.md, README.md, README.ru.md, AGENTS.md, .ai-factory/DESCRIPTION.md, .ai-factory/ARCHITECTURE.md
  - Evidence: чеклист синхронизации из AGENTS.md («Синхронизация дублирующейся информации») и разведки доков

## Commit Plan
- **Commit 1** (после задач 1–4; объединено с первой половиной группы 2 по решению пользователя 2026-12-24): "feat(overlay): фундамент оверлея — модели стиля, overlay.json и пресеты тем"
  <!-- aif:commit-receipt:start id="classic-1" -->
  {"task_id":"classic-1","state":"verified","pre_head":"89feb757dbd5d353c7e8d4c92f7ee90019aacfc1","commit":"cf0cec5d9417d030f4be2d0d0f1f75c6d492be64","manifest_paths":[".ai-factory/plans/obs-chat-overlay.md","assets/overlay/* (11)","src/assets.rs","src/main.rs","src/overlay/* (4)"],"note":"17 files, +1320; merge-base --is-ancestor ok"}
  <!-- aif:commit-receipt:end id="classic-1" -->
- **Commit 2** (после задачи 5): "feat(overlay): шина событий из UI-pump"
  <!-- aif:commit-receipt:start id="classic-2" -->
  {"task_id":"classic-2","state":"verified","pre_head":"af58924961974e6f4a4284b0eab323ba3c9f367f","manifest_paths":["src/overlay/models.rs","src/state/mod.rs","src/ui/main.rs","src/app/mod.rs"]}
  <!-- aif:commit-receipt:end id="classic-2" -->
- **Commit 3** (после задачи 6): "feat(overlay): локальный HTTP+WS-сервер для OBS"
  <!-- aif:commit-receipt:start id="classic-3" -->
  {"task_id":"classic-3","state":"verified","pre_head":"d6038175825ab0ba07187b1957cbd9a6ed81e8b4","manifest_paths":["Cargo.toml","Cargo.lock","src/overlay/* (5)","src/app/mod.rs","assets/overlay/index.html","assets/overlay/editor.html"]}
  <!-- aif:commit-receipt:end id="classic-3" -->
- **Commit 4** (после задачи 7): "feat(overlay): страница оверлея с live-обновлениями и reconnect"
  <!-- aif:commit-receipt:start id="classic-4" -->
  {"task_id":"classic-4","state":"verified","pre_head":"735c4d4","manifest_paths":["assets/overlay/overlay.css","assets/overlay/overlay.js","vite.config.js","package.json","bun.lock",".gitignore"]}
  <!-- aif:commit-receipt:end id="classic-4" -->
- **Commit 5** (после задач 8–9): "feat(overlay): редактор стилей с пресетами и живым превью"
- **Commit 6** (после задачи 10): "feat(ui): секция OBS-оверлея в настройках"
- **Commit 7** (после задачи 11): "docs: документация OBS-оверлея и синхронизация контекста"
