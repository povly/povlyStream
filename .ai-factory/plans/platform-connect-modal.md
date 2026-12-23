# Implementation Plan: Перенос подключения платформ в отдельное окно, мультичат по умолчанию

Branch: main (создание ветки отключено в конфиге: git.create_branches: false — работа в текущей ветке)
Created: 2026-12-23

## Original Request
Я вот думаю там где плфтормы подключить их надо перенести, и изначально оставить только мультичат. И где-то кнопку поставить, как дизайнер посмотри куда лучше поставить? и там вылезет окно небольшое чтобы подключиться! а системное уведомление работает интеграция, или лучше в приложении оставить?

## Settings
- Testing: yes
- Logging: verbose
- Docs: yes  # обязательный докс-чекпоинт через /aif-docs
- Commit strategy: incremental
- Development methodology: implementation-first

## Requirements Reconciliation
Authority: запрос пользователя (Original Request) + уточнения из обсуждения плана (2026-12-23, зафиксированы как дизайн-решения ниже). Иных нормативных источников нет (ROADMAP.md и RESEARCH.md отсутствуют).

| Решение / поддерживаемая комбинация | Источник | Проверка |
|--------------------------------------|----------|----------|
| Подключение платформ переезжает из карточек сайдбара в небольшое окно; сайдбар удаляется ЦЕЛИКОМ (уточнение пользователя 2026-12-23: «сайдбар вообще убираем, лишнее») — карточки, счётчик online: N/M и контейнер; статусы видны на точках вкладок и в окне подключения | Original Request («подключить их надо перенести», «окно небольшое чтобы подключиться») + уточнение пользователя: статус дублировать в сайдбаре не нужно, он будет в окне подключения | ручной прогон флоу (Task 8) |
| Кнопка «Подключить платформы» — в TitleBar рядом с кнопкой настроек (иконка PlugZap) | дизайн-решение по запросу («где-то кнопку поставить, как дизайнер посмотри»); обоснование: готовый паттерн «кнопка в тайтлбаре → окно» (Button::new("open-settings"), main.rs:803–810), доступность при скрытом сайдбаре (chat_only) | ручной прогон (Task 8) |
| Статус подключения — точка-индикатор на канальной вкладке в фильтре чата: yellow = Connecting, green = Online, red = Disconnecting; при наведении tooltip с текстом статуса (LinkState::label()) | уточнение пользователя («может внутри фильтра чата оставить статус, типо кружочек красный, зелёный или жёлтый... при наведении показывает статус»); красный отвёл под Disconnecting, т.к. offline-вкладки скрыты | unit-тест маппинга цвета (Task 7) |
| Изначально видна только вкладка «Все» (мультичат); канальные вкладки появляются только пока связь платформы не Offline (Connecting/Online/Disconnecting) | интерпретация «изначально оставить только мультичат»; бейдж зрителей на канальных вкладках сохраняется | unit-тест предиката (Task 7) |
| Уведомления остаются in-app (тосты gpui-kit + точки-статусы); системных уведомлений в проекте нет (крейтов и кода нет — проверено разведкой), их добавление вне скоупа | ответ на вопрос запроса («системное уведомление работает интеграция, или лучше в приложении оставить?»): интеграции нет → остаёмся in-app | grep + текущее поведение тостов сохраняется |
| Модалка закрыта — запущенные подключения продолжаются в фоне (хаб живёт в tokio, не в UI) | существующий контракт ChatHub (src/chat/hub.rs) — поведение не меняется | ручной прогон (Task 8) |

Комбинации состояний (инвариант: состояние связей живёт в AppState.links, окно и вкладки — только рендер и команды):
- Окно открыто, связь Offline → инпут канала активен, кнопка «Connect»; пустой канал → warning-тост main.notif.channel_required (поведение текущего connect_button сохраняется).
- Окно открыто, Connecting/Disconnecting → кнопка «Disconnect» / неактивная «Disconnecting…», инпут заблокирован.
- Окно открыто, Online → кнопка «Disconnect»; в окне можно сменить канал: disconnect текущего → connect нового.
- Окно закрыто → подключения продолжаются; вкладки с точками обновляются от UI-pump.
- Окна подключения/настроек/карточки зрителя — отдельные перетаскиваемые OS-окна, инициализируются по центру главного (уточнение 2026-12-23: «окно чтобы могли перетащить в любое место, или нельзя» — Dialog не перетаскивается); проверка — ручной прогон (Task 8).

## Tasks

### Phase 1: Подготовка
- [x] Task 1: Верифицировать API Dialog gpui-kit в вендоренном gpui-kit 1.1.0: сигнатуры .trigger()/.content()/.title()/.centered()/.w(), программное WindowExt::open_dialog/DialogId, закрытие по Esc/клику вне, поведение с Input внутри content. Сверить с docs/gpui-kit.md и исходниками vendor/ (~/.cargo: gpui-kit 1.1.0 ≠ 1.0.0 из доков). Итог: выбор «Dialog» или фолбэк «компактное отдельное окно» (open_settings_window + centered_window_options, src/ui/settings.rs:736–764) с обоснованием.
  Files: (read-only) docs/gpui-kit.md, vendor/, Cargo.lock
  Logging: решение и причины — в чат; tracing здесь не нужен.

### Phase 2: Окно подключения (новый модуль)
- [x] Task 2: Создать src/ui/connect.rs — view окна подключения: для каждой платформы из Platform::ALL строка «иконка + название + цветной статус (LinkState::label()) + Input канала + кнопка Connect/Disconnect». Перенести сюда поле channel_inputs: [Option<Entity<InputState>>; Platform::ALL.len()] из BaseRender (src/ui/main.rs). Модуль объявить и реэкспортнуть в src/ui.rs (по конвенции pub use в mod.rs). Ширина окна ~420px, центрирование — по выбору из Task 1. BaseRender хранит Entity<ConnectView>; ConnectView держит WeakEntity<BaseRender> (для kick_profile в Task 3).
  Files: src/ui/connect.rs (новый), src/ui.rs, src/ui/main.rs (удаление перенесённого)
  Logging: tracing тег [ui.connect] — открытие/закрытие окна (debug).
  (depends on 1)
- [x] Task 3: Перенести в src/ui/connect.rs конечный автомат connect_button (src/ui/main.rs:836–1139) без изменения поведения: ConnectionKey::new → transport_factory(platform, &channel) (main.rs:1195) → hub.connect/hub.disconnect в tokio; тосты push_notification; из фоновых задач — через AnyWindowHandle + cx.update_window (хелпер notify_window, settings.rs:767); warning-тост при пустом канале; блокировка инпута при link != Offline; смена канала подключённой платформы = disconnect старого ключа → connect нового. Существующие сообщения логов подключений сохранить, новые — с тегом [ui.connect] (verbose: каждый вызов connect/disconnect — debug, успех — info как сейчас, ошибки и пустой канал — warn).
  Files: src/ui/connect.rs, src/ui/main.rs
  Logging: см. выше.
  (depends on 2)

### Phase 3: Интеграция в корневой view
- [x] Task 4: Сайдбар удалить целиком (карточки перенесены в Task 2): убрать счётчик online_counter, контейнер сайдбара и ветку sidebar.w(px(300.)) в сборке body (main.rs §10) — body = только chat_area. Тумблер chat_only остаётся (теперь скрывает только вкладки). Кнопку «Подключить платформы» добавить в TitleBar рядом с open-settings (main.rs:803–810): иконка Icon::default().path("icons/plug-zap.svg") (полный каталог AllAssets, Task 1), tooltip из локали; клик — window.open_dialog (Task 1) с content = child(Entity<ConnectView>). kick_profile (Kick-шапка, main.rs:534–594) не трогать. По Prevention пача №3 добавить "icons/plug-zap.svg" в тест резолва ассетов (src/assets.rs).
  Files: src/ui/main.rs
  Logging: [ui] debug — открытие окна подключения.
  (depends on 3)
- [x] Task 5: Динамические вкладки с точкой-статусом. В src/ui/view_models.rs — чистые функции: channel_tabs(links) -> Vec<Tab> (канальная вкладка платформы видна только пока связь не Offline; «Все» — всегда, рендер в main.rs:510–526) и status_dot(link) -> цвет точки на вкладке (Connecting → yellow, Online → green, Disconnecting → red). Точка — svg/div кружок рядом с иконкой платформы на вкладке; tooltip — существующий LinkState::label(); бейдж зрителей на канальных вкладках (main.rs:1146–1159) сохранить рядом с точкой.
  Files: src/ui/view_models.rs, src/ui/main.rs
  Logging: без новых логов (чистые функции); существующие логи вкладок не менять.
  (depends on 4)
- [x] Task 6: Локализация locales/en.yml + locales/ru.yml: новые ключи (tooltip кнопки тайтлбара, заголовок окна подключения, подписи в окне) по образцу существующих main.connect/disconnect, platform.placeholder.*, main.notif.* (en.yml:114–144); параметры — %{platform}. Переиспользовать существующие ключи; ничего не удалять без необходимости.
  Files: locales/en.yml, locales/ru.yml
  Logging: нет.
  (depends on 4)

- [x] Task 10: Дополнительные окна — отдельные ПЕРЕТАСКИВАЕМЫЕ окна с центрированной инициализацией. История: сначала сделаны Dialog («настройку тоже такое окно...», «также и сессия сообщений пользователей»), затем пользователь уточнил: «окно чтобы могли перетащить в любое место... инициализация по центру» — Dialog в gpui-kit не перетаскивается (drag API нет), поэтому settings.rs и user_card.rs откатлены к HEAD (оконный вариант), карточка получает centered_window_options(460×640) вместо дефолтной позиции; окно подключения — новое open_connect_window(cx, weak_root) в connect.rs (420×500, центрируется, отдельный ConnectView на открытие). main.rs: кнопки «Настройки»/«Обновить до …» → open_settings_window, 🔌 → open_connect_window; поле BaseRender.connect удалено. Ключ main.connect_window.title остался в локалях (не используется — не удалять без необходимости).
  Files: src/ui/main.rs, src/ui/settings.rs, src/ui/views/user_card.rs, src/ui/views/chat_panel.rs
  Logging: [ui.settings]/[ui.user_card] debug — открытие диалогов (существующие сообщения сохранить).
  (depends on 4)

- [x] Task 12: Скроллбары везде, где контент не влезает (запрос пользователя 2026-12-23: «скроллбар нужен везде!»). Аудит: невидимых overflow_y_scroll в коде не осталось (только в комментариях); в окне подключения добавлен скролл-контейнер connect-scroll (flex_1/min_h_0/overflow_y_scrollbar) — сужение окна не режет карточки; история карточки зрителя переведена на видимую полосу (overflow_y_scroll → overflow_y_scrollbar, как в настройках 2026-12-22). Вкладки — overflow_x_scrollbar, сообщения — MessageScroller с видимой полосой (Task 15.4).
  Files: src/ui/connect.rs, src/ui/views/user_card.rs
  Logging: нет.
  (depends on 10)

- [x] Task 13: Карточка зрителя — схлопывание дубликатов в истории + метка бота (запрос 2026-12-23: «есть бот, и там дублируются много сообщений в истории... обычно по нику bot, бывает bot или Bot большой»). view_models.rs — чистые функции: dedupe_history(&[Arc<ChatMessageView>]) -> Vec<HistoryEntry> (одинаковый текст одного автора после trim → одна запись со счётчиком ×N, показывается свежий экземпляр, порядок «свежие сверху» сохраняется) и is_bot_author(login, display) -> bool (регистронезависимо: «bot»/«Bot» в логине или имени). user_card.rs: история рендерит записи через dedupe_history, при count>1 — приглушённый бейдж «×N», ботам — метка 🤖 рядом с ником. Основной чат НЕ трогать (дубли там — реальные события).
  Files: src/ui/view_models.rs, src/ui/views/user_card.rs
  Logging: нет (чистые функции); рендер без новых логов.
  (depends on 10)

### Phase 4: Тесты и проверка
- [x] Task 7: Unit-тесты чистых функций в src/ui/view_models.rs (по образцу тестов is_mention_token там же): channel_tabs — Offline → вкладка скрыта; Connecting/Online/Disconnecting → видна; после disconnect (Offline) → скрыта. status_dot — Connecting → yellow; Online → green; Disconnecting → red. Запуск точечно: cargo test view_models.
  Files: src/ui/view_models.rs
  Logging: вывод cargo test в чат; падение — чинить только этот тест.
  (depends on 5)
- [ ] Task 8: Точечная проверка: cargo check, cargo test view_models. Ручной флоу: открыть окно кнопкой в тайтлбаре → подключить Twitch (валидный канал) → тост, жёлтая точка → зелёная точка на вкладке Twitch с бейджем зрителей → закрыть окно → сообщения продолжают приходить → в окне сменить канал → пересоединение → Disconnect → вкладка скрылась; сайдбар: только счётчик. chat_only: кнопка в тайтлбаре доступна при скрытом сайдбаре.
  Files: (verification)
  Logging: RUST_LOG=debug — убедиться, что [ui.connect] события видны в логах.
  (depends on 3, 4, 5, 6)

### Phase 5: Документация (обязательный чекпоинт Docs: yes; Task 11)
- [ ] Task 11: Докс-чекпоинт через /aif-docs: обновить docs/ui.md (сайдбар удалён, окно подключения, вкладки с точками-статусами), AGENTS.md (структура src/ui/: новый connect.rs), docs/src-reference.md (новые типы/функции), при необходимости docs/how-it-works.md и README (флоу первого запуска). Описать дизайн-решение «кнопка в тайтлбаре → окно подключения, статусы — точки на вкладках».
  Files: docs/ui.md, AGENTS.md, docs/src-reference.md, docs/how-it-works.md, README.md
  Logging: перечислить изменённые доки в чат.
  (depends on 8, 10)

## Commit Plan
- **Commit 1** (tasks 1–3): "feat(ui): окно подключения платформ (перенос карточек и логики из сайдбара)" — создан: 2cec4ae
- **Commit 2** (after tasks 4–8 и 10): "feat(ui): окна подключения/настроек по центру и перетаскиваемые, сайдбар удалён, вкладки с точками статуса"
- **Commit 3** (after task 13): "feat(ui): карточка зрителя — схлопывание дубликатов истории (×N) и метка ботов"
- **Commit 4** (after task 11): "docs: UI — окна подключения/настроек, сайдбар удалён, вкладки с точками статуса"

Правило коммитов проекта: перед каждым git add / git commit — проверка staged-диффа на секреты (креды/токены не коммитить). Составные shell-команды разбивать на отдельные вызовы.