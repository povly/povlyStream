# Как устроен интерфейс — разбор по коду

> Для разработчика, знающего базу Rust. Здесь — как связаны файлы `src/ui/`, как gpui
> рисует и обновляет интерфейс, как происходит подключение к чатам и почему именно так.
> Справочник по каждому типу/функции — `docs/src-reference.md`; API gpui-kit — `docs/gpui-kit.md`;
> внешние API платформ — `docs/integrations.md`. Документ соответствует коду на **2026-12-22**
> (полировка читаемости: тема вместо хардкода, упоминания, награды, настройки чата).

## 1. Карта модулей

| Файл | Роль |
|------|------|
| `src/main.rs` | Точка входа: tracing-логирование → `app::run()` |
| `src/app/mod.rs` | **Composition Root**: tokio-рантайм, хаб чата, смайлы, Helix-глобал досье, окно — все глобалы GPUI |
| `src/state/mod.rs` | `AppState` (сообщения + связи + suspicious) + `ChatMessageView` + `StateGlobal` |
| `src/chat/models.rs` | Домен: `Platform`, `Author`, `ChatMessage`, `NativeEmote`, `ChatEvent` (валидация внутри) |
| `src/chat/transport.rs` | Порт `ChatTransport` + `MockTransport` (тесты без сети) |
| `src/chat/hub.rs` | Хаб-агрегатор: актор на каждую связь, backoff, единый поток событий |
| `src/twitch/` | `transport.rs` (IRC) + `helix.rs` (досье) + `eventsub.rs` (suspicious WS) |
| `src/youtube/` | `bootstrap.rs` + `models.rs` + `transport.rs` (innertube, пейсинг `timeoutMs`) |
| `src/kick/` | `api.rs` + `realtime.rs` (REST, guest-JWT) + `transport.rs` (Centrifugo-WS через native-tls) |
| `src/vk/` | `transport.rs` — Centrifugo v2, чтение анонимно |
| `src/emotes/` | Провайдеры BTTV/7TV/FFZ, кеш (память+диск), токенизация сообщений |
| `src/infrastructure/logging.rs` | tracing-subscriber + мост `log` (gpui пишет в `log`) |
| `src/infrastructure/http_client.rs` | мост gpui `http_client` → reqwest (один клиент на всё) |
| `src/ui/main.rs` | `BaseRender` — корневой view: TitleBar (окна подключения/настроек), вкладки с точками статуса, чат |
| `src/ui/connect.rs` | Окно подключения платформ (отдельное, по центру): карточки «статус+канал+кнопка», автомат `connect_button`, фабрика транспортов |
| `src/ui/connections.rs` | Сохранённые каналы платформ (`connections.json`): предзаполнение полей окна подключения (репорт 2026-12-24) |
| `src/ui/views/chat_panel.rs` | Рендер списка сообщений (чистая функция состояния → дерево) |
| `src/ui/views/user_card.rs` | Карточка зрителя (досье): окно по центру, профиль/история Helix, suspicious; история со схлопыванием дубликатов ×N и меткой ботов |
| `src/ui/settings.rs` | Окно настроек (компактное, по центру главного, скролл): темы + фильтр ботов чата |
| `src/ui/preferences.rs` | Настройки чата (`chat.json`): фильтр ботов + GPUI-глобал `ChatPrefsGlobal` |
| `src/ui/locale.rs` | Локализация (rust-i18n): `language.json`, переключение EN⇄RU на лету |
| `src/ui/theme.rs` | Хелперы тем: список из `ThemeRegistry`, применение по имени |
| `src/ui/platforms.rs` | Реэкспорт доменного `Platform` + цвета/подсказки + `LinkState` |
| `src/ui/view_models.rs` | `Tab` — вкладки-фильтры; точки статуса (`channel_tabs`, `status_dot`); принадлежность сообщения зрителю; схлопывание истории (`dedupe_history`, `is_bot_author`) |
| `themes/*.json` | 21 стандартный набор тем gpui-kit, грузятся в реестр при старте |

Зависимости — в одну сторону: `ui → state/chat → transport(порт) → адаптеры(twitch/youtube/kick/vk)`.
Циклы запрещены (ARCHITECTURE.md).

## 2. Как приложение запускается (полный путь)

```
main()
 ├─ infrastructure::logging::init()      tracing-subscriber + мост log→tracing
 └─ app::run()
     ├─ init(cx)                         компонентный слой gpui-kit (темы, виджеты)
     ├─ ThemeRegistry::watch_dir("themes")  21 набор стандартных тем → реестр
     ├─ tokio Runtime (multi-thread)     TokioGlobal — живут транспорты
     ├─ mpsc::channel(256)               общий поток ChatEvent: хаб → UI
     ├─ ChatHub::new(tx, Backoff)        HubGlobal (Mutex — UI дергает через block_on)
     ├─ emote_global(&shared_http)       кеш + провайдеры смайлов на общем клиенте
     ├─ HelixGlobal::new(shared_http)    досье: токен из файла 0600 (может не быть)
     ├─ spawn_helix_controller(cx)       EventSub по узнанным каналам → suspicious
     ├─ StateGlobal(Entity<AppState>)    пустой журнал — живые сообщения от платформ
     ├─ ChatPrefsGlobal(Entity<ChatPrefs>) настройки чата из chat.json (ui/preferences.rs)
     └─ open_window(TitleBar::window_options(), BaseRender::new(event_rx, window_handle))
```

Почему так: gpui владеет главным потоком, а сети нужен tokio — поэтому рантайм
держится живым в GPUI-глобале. Канал `tokio::sync::mpsc` не требует tokio-реактора,
поэтому pump-задача gpui спокойно `.await`-ит его (docs/gpui-kit.md §4).

## 3. Модель UI gpui — четыре факта

1. **`render` — чистая функция** «состояние → дерево элементов». Вызывается
   многократно; мутировать состояние и блокироваться в нём нельзя.
2. **`Entity<T>`** — единственный доступ к данным: `read(cx)` / `update(cx, |s, cx| …)`.
   Изменение через `update` само назначает перерисовку — «обновить UI вручную» не существует.
3. **Замыкания обработчиков** забирают **клон entity** (`let view = cx.entity()` + `move`),
   потому что живут дольше render. В каждом обработчике (`on_click`) — `view.update(...)`.
4. **`window` есть только в render и обработчиках** — поэтому инпуты (`InputState::new(window, cx)`)
   создаются **лениво** в первом render с проверкой `is_none()` (пересоздание сбрасывало
   бы текст и фокус на каждом кадре).

## 4. `BaseRender` — состояние корневого view

| Поле | Тип | Зачем |
|------|-----|-------|
| `state` | `Entity<AppState>` | общий источник правды (сообщения + `links` + suspicious) |
| `tab` | `Tab` | активная вкладка-фильтр (`All` / `Channel(Platform)`) |
| `window_handle` | `AnyWindowHandle` | уведомления из pump-задачи (там нет `window`) |
| `message_input` | `Option<Entity<InputState>>` | поле сообщения, ленивое |

Поля `chat_only` и `channel_inputs` удалены (план platform-connect-modal, 2026-12-23):
сайдбар убран целиком — чат на всю ширину, подключения переехали в окно
`ui/connect.rs` (отдельное перетаскиваемое окно, центрируется при открытии;
каждое открытие — свой `ConnectView`, инпуты каналов живут в нём).

`BaseRender::new(event_rx, window_handle, cx)` стартует **UI-pump** — `cx.spawn`-задачу,
которая в цикле читает события хаба: обновляет `AppState` (→ перерисовка) и, для
`Connected`/`Disconnected`, шлёт toast через `cx.update_window(handle, |_, window, cx| …)`.

## 5. Render по порядку (src/ui/main.rs)

1. **Ленивые инпуты** — только поле сообщения (`placeholder()`); поля каналов
   платформ живут в `ConnectView` (окно подключения).
2. **`let view = cx.entity()`** — клоны уходят во все замыкания.
3. **Цвета темы** — `cx.theme().colors` (ActiveTheme), собираются в `PanelColors`.
4. **Сайдбар удалён** (запрос 2026-12-23: «сайдбар вообще убираем»): чат — на всю
   ширину. Подключение — кнопка 🔌 (`icons/plug-zap.svg`) в TitleBar → окно
   `connect.rs` (по центру, перетаскиваемое): карточка каждой платформы — иконка +
   статус + поле канала + кнопка; автомат и фабрика транспортов — там же
   (`connect_button`, `transport_factory`), поведение прежнее. Поле «канал»
   предзаполняется сохранённым каналом (`ui/connections.rs`, `connections.json` —
   репорт 2026-12-24: ник пропадал при повторном открытии окна, а без ника
   невозможен Disconnect — ключ берётся из поля); канал запоминается при нажатии
   Connect, подключение при старте приложения не выполняется автоматически.
   В строке сообщения цитата ответа (реплай VK, запрос 2026-12-24): приглушённая
   строка «↩ @автор: текст» над текстом — как в веб-чате VK; удалённый родитель —
   «Сообщение удалено».
5. **Вкладки — динамические**: «Все» всегда; канальная платформа — только пока её
   связь не `Offline` (`view_models::channel_tabs`). На канальной вкладке — точка
   статуса: жёлтая Connecting, зелёная Online, красная Disconnecting
   (`status_dot` → цвет темы), tooltip — текст статуса; счётчик зрителей живой
   вкладки — в подписи кнопки («YouTube · 1234»). Ряд — горизонтальный скролл.
6. **Список сообщений** — `chat_panel::messages_list(state, tab, colors, scroller)` — виртуализация
    `MessageScroller` + follow-tail; пустой журнал — empty state (иконка и
    подсказка по центру, фидбек 2026-12-22).
   `filter` при построении дерева; перенос по словам — флекс-чанки (длинные
   слова/URL >16 символов — сегментами, фидбек 2026-12-22), межстрочный
   интервал `line_height` 1.0, между строками — тонкий разделитель.
   Текст переносится по словам (слово = флекс-чанк, зазор = ширина пробела шрифта,
   запрос 2026-12-21); у автора роли/бейджи: картинки платформ (Twitch
   catalog; Kick `badges_v2.image_url`) и уровень зрителя «Уровень N», а
   роли без картинки — Lucide-иконки с
   тултипом («Модератор», «VIP»…). Хайлайты (первое сообщение / возвращается /
   чир / награда баллов канала) подсвечивают строку (полоса слева) и рисуют
   плашки справа наверху; текст плашек и ники
   зрителей подгоняются по контрасту WCAG к фону темы. Чир-токены в тексте
   («Cheer100») — плашкой с суммой; `@логин` подключённых Twitch-каналов —
   акцентной плашкой (авто, без ручной настройки). Клик по автору Twitch
   открывает **карточку зрителя** (`user_card.rs`: профиль/история Helix,
   suspicious-статусы; без токена — локальная история).
7. **Поле ввода + «Отправить»**: текст → эхо в `AppState` (MVP: реальная отправка —
   в фазе авторизации, адаптеры логируют `Unsupported`).
8. **TitleBar**: заголовок + 🔌 подключение + индикатор обновления + EN⇄RU + ⚙ настройки
   (все дополнительные окна — отдельные перетаскиваемые, центрируются при открытии;
   тумблер «только чат» удалён вместе с сайдбаром).

## 6. Как работает подключение — и почему именно так

Порт и адаптер (DIP): домен объявляет трейт `ChatTransport`, адаптеры реализуют,
конкретный тип выбирается только в **фабрике** (`ui/connect.rs::transport_factory`):

| Платформа | Транспорт | Статус |
|---|---|---|
| Twitch | `TwitchIrcTransport` (twitch-irc, анонимный justinfan) | работает |
| YouTube | `YouTubeChatTransport::default()` (innertube) | работает |
| Kick | `KickChatTransport::new()` (REST + Centrifugo-WS, гостевой JWT) | работает |
| VkLive | `VkChatTransport::default()` (Centrifugo v2) | работает; контракт неофициальный |

Мок-ветки в фабрике больше нет — у всех платформ реальные адаптеры.

**Почему актор**: транспорт под `&mut self` живёт в tokio-задаче-владельце, которая
`select`-ит командный канал и `next_event`:

```
UI-кнопка → hub.connect(key, factory)        hub.disconnect(key)          hub.send(key, text)
                   │ spawn                               │ cmd                  │ cmd
                   ▼                                     ▼                      ▼
        ┌── задача связи (владелец транспорта) ───────────────────────────────┐
        │ connect → Ok → ChatEvent::Connected → tx                            │
        │ loop select { cmd(Send/Disconnect), transport.next_event() }        │
        │   событие → tx → UI-pump → AppState.apply → перерисовка             │
        │   поток кончился → ChatEvent::Disconnected → backoff → factory()    │
        └─────────────────────────────────────────────────────────────────────┘
```

- **Connected/Disconnected синтезирует хаб** — транспорт отдаёт только содержательные
  события; пара всегда сбалансирована. `Disconnect` в offline-фазе тоже обрабатывается
  (`handle_cmd_while_offline`) — иначе sleep блокировал бы команду отмены.
- **Backoff** (1 c → ×2 → 30 c): неудачный `connect` и обрыв потока перезапускают
  подключение через фабрику. В тестах задержки инъецируются (`Backoff::test` — 10 мс).
- **Twitch — исключение**: пул twitch-irc сам пере-подключается; наш backoff — при
  полном закрытии потока.
- **Состояния в UI** (`LinkState`): `Offline` → `Connecting` → `Online`; отключение —
  `Disconnecting`. Точка красится `LinkState::color()`, событие приходит из pump —
  UI никогда не «угадывает» успех по факту клика.
- **Специфика маппинга** — в референсе каждого адаптера (`docs/src-reference.md`).

## 7. Окно настроек, токен и темы

- `ui/settings.rs` открывает **второе окно** (`open_window` + `SettingsView`); в каждом
  окне `TitleBar` должен рисоваться в дереве view (грабля 2026-12-11). Окно
  компактное — 500×680 по центру главного (`centered_window_options`), вся
  страница скроллится (`overflow_y_scrollbar`, фидбек 2026-12-22).
- **Настройки чата**: фильтр ботов («bot» в нике); стилевое — в редакторе оверлея
  (Маленький/Обычный/Крупный) — `ChatPrefsGlobal` + `chat.json`
  (`ui/preferences.rs`; мутации только `entity.update` + сохранение файла +
  refresh всех окон). Ник для упоминаний не настраивается — выводится из
  подключённых Twitch-каналов.
- **Живая диагностика и бюджеты кеша (Ф5.3)**: строка «RSS процесса · наборы
  смайлов в памяти · строк в журнале» + поля `imageCacheMb`/`diskCacheMb`
  (`chat.json`). Смена лимита — `preferences::apply_cache_budgets`: бюджет
  декодированных кадров движка перекрывается на лету
  (`gpui_kit::set_image_cache_budget_bytes`), дисковый кеш подрезается по mtime.
- **Экспорт состояния (debug)**: кнопка в разделе «Диагностика» пишет JSON-снимок
  `AppState::debug_dump()` (журнал сообщений с бейджами/хайлайтами/реплаями +
  статусы связей и счётчики) в `<data>/povly-stream/dumps/state-<unixstamp>.json` —
  файл присылается для разбора, когда «не те данные»; только по клику, никаких
  автоматических дампов.
- **Helix-токен (досье)**: секция ввода скрыта (решение 2026-12-19);
  учётные данные читаются при старте из `<config>/povly-stream/twitch.json`.
  Значение **никогда не логируется**; сохранение — `HelixGlobal::set_credentials` +
  `HelixCredentials::save()` (файл 0600). Без токена карточка деградирует до локальной
  истории (подхват замены — за один тик контроллера).
- Список тем — `ThemeRegistry::global(cx).themes()`: встроенные Default + 21 набор из
  `themes/` (`watch_dir` — правки подхватываются на лету). Клик: `Theme::update(|t| t.apply_config(&cfg))`.
- Тумблер «Тёмная тема» — `Theme::change(ThemeMode::Dark|Light, None, cx)`; Switch хранит
  `dark: bool` дублирующе — текущий режим из gpui-kit не прочитать (docs/gpui-kit.md §7).

## 8. Уведомления

Тосты справа сверху (`NotificationType::Info/Success/Warning/Error`, autohide 5 с).
Из обработчиков — `window.push_notification(...)` (trait `WindowExt`); из pump —
через `cx.update_window(window_handle, …)`. Полный разбор — `docs/gpui-kit.md` §12–13.

## 9. Кухонные грабли (уже встретились)

- Замыкания: `move` + клон entity, иначе borrow-checker ад (каждый on_click).
- Guard `MutexGuard` хаба нельзя держать через мутации `cx` — блокируем область `{}`.
- `handle.block_on` допустим только для **спавн-операций** хаба (без сетевого IO
  на вызывающем потоке).
- `Div` → `Stateful<Div>`: `.id(...)` должен идти **до** `overflow_y_scroll`.
- Два разных enum `Platform` — путь к вечным маппингам; у нас один доменный тип
  + UI-методы через `impl` в `ui/platforms.rs`.
- У twitch-irc строгий парсер тегов: PRIVMSG требует `badge-info`, USERNOTICE —
  `msg-param-sub-plan`/`should-share-streak`/`tmi-sent-ts`, ROOMSTATE — `room-id`.

## 10. OBS-оверлей и редактор

Чат для сцены OBS — отдельная веб-страница, которую обслуживает само приложение
(модуль `src/overlay/`, сервер axum на `127.0.0.1:8791`). Поток данных:

```
хаб → mpsc → UI-pump (нормализация в AppState::apply)
  ├→ AppState (render чат-панели)
  └→ broadcast<OverlayEvent> → overlay::server → WS → страница /overlay
```

- Нормализация одна (`AppState::apply` → готовые `ChatMessageView`); сервер
  потребляет готовые вьюхи, повторной токенизации нет.
- Инициация страницы: init-снапшот (стиль + палитра + история до 100
  сообщений + статусы), затем живые кадры Message/Status/Style/Delete.
- Отставший клиент отключается и переподключается со свежим снапшотом —
  перезапуск Browser Source в OBS ничего не теряет.
- Удалённое модератором сообщение (`MessageDeleted`) уходит и из истории
  сервера, и с экрана — паритет с чат-панелью.
- Палитра — из тем приложения (`themes/*.json`, резолв по имени варианта,
  `app_theme` в `overlay.json`); фолбэк — встроенные тёмная/светлая.

Редактор (`/editor`) — та же страница в iframe (`?preview=1`, встроенный
набор тестовых сообщений) + панель контролов. Применение в превью —
`applyOverlayStyle()` того же `overlay.js` (WYSIWYG 1:1 с OBS); «Сохранить» →
`POST /api/prefs` → `overlay.json` + Style-push живым оверлеям. Пресеты —
встроенные + пользовательские (`presets.rs`, паттерн `theme.rs`: bootstrap
копирует только отсутствующие). Переключатель языка RU/EN — в шапке
редактора; плашки хайлайтов и «⚙ система» на оверлее следуют языку
приложения (подписи приходят в payload из локалей).
