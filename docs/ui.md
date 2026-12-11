# Как устроен интерфейс — разбор по коду

> Для разработчика, знающего базу Rust. Здесь — как связаны файлы `src/ui/`, как gpui
> рисует и обновляет интерфейс, как происходит подключение к чатам и почему именно так.
> Справочник по каждому типу/функции — `docs/src-reference.md`; API gpui-kit — `docs/gpui-kit.md`;
> внешние API платформ — `docs/integrations.md`. Документ соответствует коду на 2026-12-11.

## 1. Карта модулей

| Файл | Роль |
|------|------|
| `src/main.rs` | Точка входа: tracing-логирование → `app::run()` |
| `src/app/mod.rs` | **Composition Root**: tokio-рантайм, хаб чата, `AppState`, окно — все глобалы GPUI |
| `src/state/mod.rs` | `AppState` (сообщения + статусы связей) + `ChatMessageView` + `StateGlobal` |
| `src/chat/models.rs` | Домен: `Platform`, `Author`, `ChatMessage`, `ChatEvent` (валидация внутри) |
| `src/chat/transport.rs` | Порт `ChatTransport` + `MockTransport` (UI и тесты без сети) |
| `src/chat/hub.rs` | Хаб-агрегатор: актор на каждую связь, backoff, единый поток событий |
| `src/twitch/transport.rs` | `TwitchIrcTransport` — единственный модуль, знающий twitch-irc |
| `src/infrastructure/logging.rs` | tracing-subscriber + мост `log` (gpui пишет в `log`) |
| `src/ui/main.rs` | `BaseRender` — корневой view: TitleBar, сайдбар, вкладки, чат, подключения |
| `src/ui/views/chat_panel.rs` | Рендер списка сообщений (чистая функция состояния → дерево) |
| `src/ui/settings.rs` | Окно настроек: выбор темы из стандартных наборов gpui-kit |
| `src/ui/theme.rs` | Хелперы тем: список из `ThemeRegistry`, применение по имени |
| `src/ui/platforms.rs` | Реэкспорт доменного `Platform` + цвета/подсказки + `LinkState` |
| `src/ui/view_models.rs` | `Tab` — вкладки-фильтры сообщений |
| `themes/*.json` | 21 стандартный набор тем gpui-kit (с cmap от репозитория gpui-kit), грузятся в реестр при старте |

Зависимости — в одну сторону: `ui → state/chat → transport(порт) → адаптеры(twitch)`. Циклы запрещены (ARCHITECTURE.md).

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
     ├─ StateGlobal(Entity<AppState>)    демо-сообщения до первого подключения
     └─ open_window(TitleBar::window_options(), BaseRender::new(event_rx, window_handle))
```

Почему так: gpui владеет главным потоком, а сети нужен tokio — поэтому рантайм
держится живым в GPUI-глобале (`Drop` рантайма убил бы задачи хаба). Канал
`tokio::sync::mpsc` не требует tokio-реактора (это просто синхронизация), поэтому
pump-задача gpui спокойно `.await`-ит его (docs/gpui-kit.md §4).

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
| `state` | `Entity<AppState>` | общий источник правды (сообщения + `links`) |
| `tab` | `Tab` | активная вкладка-фильтр (`All` / `Channel(Platform)`) |
| `chat_only` | `bool` | режим «только чат» — сайдбар и вкладки исключаются из дерева |
| `window_handle` | `AnyWindowHandle` | уведомления из pump-задачи (там нет `window`) |
| `message_input` | `Option<Entity<InputState>>` | поле сообщения, ленивое |
| `channel_inputs` | `[Option<Entity<InputState>>; 4]` | поля «канал» платформ, ленивые |

`BaseRender::new(event_rx, window_handle, cx)` стартует **UI-pump** — `cx.spawn`-задачу,
которая в цикле читает события хаба: обновляет `AppState` (→ перерисовка) и, для
`Connected`/`Disconnected`, шлёт toast-уведомление через
`cx.update_window(handle, |_, window, cx| window.push_notification(...))`.

## 5. Render по порядку (src/ui/main.rs)

1. **Ленивые инпуты** — поля канала с подсказкой платформы (`placeholder()`).
2. **`let view = cx.entity()`** — клоны уходят во все замыкания.
3. **Цвета темы** — `cx.theme().colors` (ActiveTheme), собираются в `PanelColors`
   (панель остаётся чистой функцией, не ходит в тему сама).
4. **Сайдбар**: для каждой `Platform::ALL` — карточка: точка статуса (`LinkState::color()`),
   имя, поле канала, кнопка:
   - `Online` → красная «Отключить»: состояние → `Disconnecting` («отключение…»,
     оранжевая точка — чтобы не путалось с подключением), `hub.disconnect()`;
     ошибка → откат в `Offline` + Error-уведомление.
   - иначе → «Подключить»/«Подключение…»: читаем канал, `hub.connect(key, factory)`;
     пустой канал → Warning-уведомление и никакого запуска.
5. **Вкладки**: `Tab::All` + по платформе; активная подчёркивается цветом платформы.
6. **Список сообщений** — `chat_panel::messages_list(state, tab, colors)`:
   фильтрация — обычный `filter` при построении дерева; `.id("messages")` обязателен
   для `overflow_y_scroll` (gpui привязывает скролл к идентификатору).
7. **Поле ввода + «Отправить»**: текст из инпута → эхо-сообщение в `AppState`
   (MVP: реальная отправка появится в фазе авторизации — адаптеры логируют
   `Unsupported`) → `set_value("")` → перерисовка.
8. **Режим «только чат»**: `chat_only=true` — сайдбар и вкладки **не попадают в дерево**
   (state-driven вёрстка), чат занимает всё окно. Тумблер в TitleBar меняет иконку
   (`PanelRightClose` ↔ `PanelRightOpen`).
9. **TitleBar**: заголовок + тумблер + кнопка настроек (иконка `Settings` —
   открывает отдельное окно). Контролы закрытия/растягивания рисует gpui-kit сам.

## 6. Как работает подключение — и почему именно так

Порт и адаптер (DIP, ARCHITECTURE.md): домен объявляет трейт `ChatTransport`
(`connect`/`disconnect`/`send`/`next_event`), адаптеры реализуют, конкретный тип
выбирается только в **фабрике** (`ui/main.rs::transport_factory`): Twitch — реальный
`TwitchIrcTransport` (крейт twitch-irc, анонимный вход `ClientConfig::default()` —
чтение без токена), остальные платформы — `MockTransport` с демо-скриптом до своих фаз.

**Почему актор**: методы порта принимают `&mut self`, значит один транспорт не может
читать события и принимать команды одновременно из разных мест. Поэтому хаб
(`chat/hub.rs`) создаёт на каждую связь «(платформа, канал)» отдельную tokio-задачу,
которая **единолично владеет** транспортом и слушает командный канал:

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

- **Connected/Disconnected синтезирует хаб** (контракт порта) — транспорт отдаёт
  только содержательные события; пара Connected/Disconnected всегда сбалансирована.
- **Backoff** (1 c → ×2 → 30 c): неудачный `connect` и обрыв потока перезапускают
  подключение через фабрику (старый клиент twitch-irc после обрыва непригоден —
  нужен свежий). В тестах задержки инъецируются (`Backoff::test` — 10 мс).
- **Twitch — исключение по переподключению**: пул twitch-irc сам пере-подключается
  и делает rejoin; наш backoff срабатывает только при полном закрытии потока.
- **Состояния в UI** (`LinkState`): `Offline` → `Connecting` → `Online`; при
  отключении — `Disconnecting`. Точка в сайдбаре красится `LinkState::color()`,
  подпись — `label()`. Событие Connected/Disconnected переводит точку из pump —
  UI никогда не «угадывает» успех по факту клика.
- **Twitch-специфика маппинга** (`twitch/transport.rs::server_message_to_event`):
  `Privmsg` → `ChatMessage` (автор, бейджи, цвет из tags — валидацию делает модель,
  невалидные сообщения отбраковываются с WARN), `Notice`/`UserNotice` → системные,
  `RoomState`/`Join`/`Ping` и служебные IRC-ответы (CAP, 001–004, MOTD, NAMES) — тихо
  пропускаются; незнакомые типы — WARN в лог.

## 7. Окно настроек и темы

- `ui/settings.rs::open_settings_window(cx)` открывает **второе окно** (`open_window`
  + `SettingsView`) — gpui-приложения свободно держат несколько окон. Важно: в каждом
  окне `TitleBar` должен **рисоваться в дереве view** — `TitleBar::window_options()`
  лишь отдаёт компоненту drag/контролы, сам бар без элемента не появится (грабля
  2026-12-11: окно настроек осталось без кнопок закрытия, пока не добавили `TitleBar::new()`).
- Список тем — `ThemeRegistry::global(cx).themes()` (реестр): встроенные
  Default Light/Dark **плюс** 21 стандартный набор gpui-kit, загруженный при старте
  из `themes/` (`ThemeRegistry::watch_dir` — правка файлов тем на диске подхватывается
  на лету). Клик по кнопке: `Theme::update(cx, |t| t.apply_config(&cfg))` — gpui-kit
  синхронизирует colors/tokens/Base, перерисовываются все окна.
- Тумблер «Тёмная тема» — `Theme::change(ThemeMode::Dark|Light, None, cx)`.
- Почему Switch хранит `dark: bool` дублирующе: прочитать текущий режим темы из
  gpui-kit напрямую нельзя (см. docs/gpui-kit.md §7).

## 8. Уведомления

Тосты справа сверху (`NotificationType::Info/Success/Warning/Error`, autohide 5 с).
Из обработчиков — `window.push_notification(...)` (trait `WindowExt`); из pump —
через `cx.update_window(window_handle, …)`. Держим `AnyWindowHandle` в `BaseRender`
именно поэтому. Полный разбор — `docs/gpui-kit.md` §12–13.

## 9. Кухонные грабли (уже встретились)

- Замыкания: `move` + клон entity, иначе borrow-checker ад (каждый on_click).
- Guard `MutexGuard` хаба нельзя держать через мутации `cx` — блокируем область `{}`
  (send-обработчик).
- `handle.block_on` допустим только для **спавн-операций** хаба (без сетевого IO
  на вызывающем потоке) — тяжёлые вещи делает задача связи.
- `Div` → `Stateful<Div>`: `.id(...)` должен идти **до** `overflow_y_scroll`
  (метод скролла есть только у stateful-обёртки).
- Два разных enum `Platform` (доменный и UI) — путь к вечным маппингам; у нас один
  доменный тип + UI-методы через `impl` в `ui/platforms.rs`.
- У twitch-irc строгий парсер тегов: PRIVMSG требует `badge-info`, USERNOTICE —
  `msg-param-sub-plan`/`should-share-streak`/`tmi-sent-ts`, ROOMSTATE — `room-id`
  (в фикстурах тестов это учтено).
