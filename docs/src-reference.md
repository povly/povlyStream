# Референс исходников — каждый файл `src/` по элементам

> Полный разбор: тип, поле, функция — что делает и почему так. Потоки и архитектура —
> `docs/ui.md` (§6 «Как работает подключение»), запуск/сборка — `docs/how-it-works.md`.
> Соответствует коду на 2026-12-11.

```
src/
├── main.rs               — точка входа
├── app/mod.rs            — Composition Root: глобалы, окно
├── chat/
│   ├── mod.rs            — корень модуля чата
│   ├── models.rs         — доменные модели + валидация
│   ├── transport.rs      — порт ChatTransport + MockTransport
│   └── hub.rs            — хаб-агрегатор (актор на связь)
├── infrastructure/
│   ├── mod.rs
│   └── logging.rs        — tracing-subscriber + мост log
├── state/mod.rs          — AppState, ChatMessageView, StateGlobal
├── twitch/
│   ├── mod.rs
│   └── transport.rs      — TwitchIrcTransport (крейт twitch-irc)
└── ui/
    ├── main.rs           — корневой view BaseRender
    ├── platforms.rs      — реэкспорт Platform + LinkState, цвета
    ├── view_models.rs    — Tab (вкладки-фильтры)
    ├── views/chat_panel.rs — рендер списка сообщений
    ├── settings.rs       — окно настроек (темы)
    ├── theme.rs          — хелперы ThemeRegistry
    ├── chat.rs, theme.rs — заготовки (пустые файлы)
```

---

## `src/main.rs` — точка входа

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `mod app/chat/infrastructure/state/twitch/ui` | объявления модулей | Rust требует явные `mod`; модуль без объявления компилятором игнорируется (однажды `chat` забыли подключить — он молча не компилировался) |
| `infrastructure::logging::init()` | лог-бэкенд **до** окна | gpui пишет в `log` — ранние ошибки не теряются |
| `tracing::info!("[app.init] …")` | лог запуска с версией | маркер старта в логах |
| `app::run()` | владение уходит приложению | `.run()` не возвращается до выхода |

## `src/app/mod.rs` — Composition Root

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `TokioGlobal(pub Runtime)` | GPUI-глобал с tokio-рантаймом | Runtime: Send+Sync; дроп убил бы задачи хаба — держим живым |
| `HubGlobal { hub: Mutex<ChatHub> }` | глобальный хаб | UI вызывает асинхронные методы через `handle.block_on` (спавн-операции — без IO на UI-потоке); Mutex для `&mut self`-методов |
| `run()` | порядок: init → темы → рантайм → канал → хаб → состояние → окно | Composition Root: конкретные типы только здесь |
| `ThemeRegistry::watch_dir("themes", …)` | загрузка 21 набора тем из каталога | встроены только Default Light/Dark; правка JSON подхватывается на лету |
| `mpsc::channel(256)` | буфер событий чата | decouples сеть и UI; переполнение при «подвисшем» UI не блокирует сеть до переполнения |
| `BaseRender::new(event_rx, window.window_handle(), cx)` | корневой view | приёмник событий + хендл окна для нотификаций из pump |

## `src/chat/models.rs` — домен

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `MAX_MESSAGE_LEN = 500` | лимит символов | самый строгий платформенный лимит (Twitch) |
| `MessageError` | Empty / TooLong(usize) / UnknownPlatform(String) | типизированные ошибки: thiserror в модулях (правило проекта) |
| `Platform` | Twitch/YouTube/Kick/VkLive — **единственный** enum платформ | UI реэкспортит его; два enum'а = вечные маппинги (ошибка, которую уже исправили) |
| `Platform::label/from_label` | имя; парсинг из строки (регистронезависимо, «vk»/«vkplay» → VkLive) | конфиги/CLI; отбраковка с `UnknownPlatform` |
| `Badge` | Broadcaster/Moderator/Subscriber/Vip/Other(String) | незнакомые бейджи не теряются |
| `Author` + `display_name()/is_moderator()` | автор + бизнес-правила | rich-модель: правила в моделях, не в сервисах |
| `ChatMessage::new(platform, channel, author, text)` | **единственный конструктор**: trim, пустой → Empty, `chars().count()` > 500 → TooLong | инвариант неотключаем; unicode по символам, не байтам (кириллица!) |
| геттеры `platform()/channel()/author()/text()` | доступ без мутации | приватные поля — испортить снаружи нельзя |
| `ChatEvent` | Message / System / Connected / Disconnected | единый поток всех платформ; lifecycle-события синтезирует хаб |
| логи в `new()` | DEBUG создание (платформа, длина), WARN отбраковка | требования логирования плана; cause в логе, не в UI |

## `src/chat/transport.rs` — порт

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `TransportError` | Unsupported / NotConnected / AlreadyConnected / Connection(String) | MVP read-only: `send` = Unsupported до фазы авторизации |
| `trait ChatTransport: Send + Sync` (async-trait) | `connect`, `disconnect`, `send`, `next_event` | порт объявляет домен; реализуют адаптеры; `next_event` блокируется до события — вызывать из tokio-задачи |
| контракт `next_event → None` | поток завершён | конец стрима/обрыв; хаб перезапускает связь |
| `MockTransport::new(script)` | мок со скриптом `Vec<ChatEvent>` | UI и тесты без сети; `send` → Unsupported «по сценарию» |

## `src/chat/hub.rs` — хаб

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `TransportFactory = Box<dyn Fn() -> Box<dyn ChatTransport>>` | фабрика свежих транспортов | после обрыва старый клиент непригоден; хаб не знает SDK (DIP) |
| `Backoff { initial_ms, max_ms }` + `production()/test()` | параметры переподключения | инъекция для тестов (10 мс вместо 1 с) |
| `ConnectionKey { platform, channel }` | ключ связи | одна платформа+канал = один транспорт |
| `ConnectionCmd` | Send(String) / Disconnect { reply } | команды задаче-владельцу (транспорт под `&mut self` живёт в задаче — актор) |
| `ConnectionCtl` (+Drop → abort) | командный канал + JoinHandle | дроп хаба останавливает задачи |
| `ChatHub::connect(key, factory)` | спавн задачи связи |(tokio::spawn) — вызывать в контексте рантайма |
| `ChatHub::disconnect(key)` | ждёт oneshot-подтверждение | порядок отключения виден в логах/UI |
| `ChatHub::send` | fire-and-forget в задачу | результат (Unsupported) логируется в задаче |
| `run_connection(...)` | цикл: connect → (`Connected`) → select{cmd, next_event} → `Disconnected` → backoff → повтор | переподключение по фабрике; backoff ×2 до max; Disconnect при offline-фазе тоже обрабатывается (иначе sleep блокировал бы команду) |
| `handle_cmd_while_offline` | Disconnect → выход; Send → «не подключено»; None (хаб дропнут) → тихий выход | парность событий: в offline `Disconnected` отправляется без предшествующего `Connected` только здесь — осознанно для UI-сброса |

## `src/twitch/transport.rs` — адаптер Twitch

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `normalize_channel` | trim + без `#` + lowercase | IRC-логины Twitch всегда lowercase; join валидирует формат |
| `map_badges / color_to_hex / author_from_twitch` | теги Twitch → `Author` | `broadcaster/moderator/subscriber/vip` → домен, остальное в `Other`; RGB → `#RRGGBB` |
| `server_message_to_event` | `ServerMessage` → `ChatEvent` | Privmsg → модель (валидация внутри), Notice/UserNotice → System, RoomState/Join/Ping/UserState/GlobalUserState → None, Generic: CAP/001–004/353/366/372/375/376 → тихо (служебные), прочее → WARN |
| `TwitchIrcTransport::connect` | `ClientConfig::default()` (анонимный justinfan) + `client.join(channel)` | чтение без токена (доки крейта); OAuth `RefreshingLoginCredentials` — future-фаза |
| `disconnect` | `incoming = None` + `client.part()` (синхронный) | recv() после закрытия канала отдаст None → хаб видит завершение |
| `send` | `Err(Unsupported)` | фаза авторизации позже; тогда здесь `client.say()` |
| `next_event` | цикл recv; непримапленное — читает дальше; None → сброс клиента | поток-архив; хаб сделает backoff-reconnect фабрикой |
| `parse_raw` (тесты) | `IRCMessage::parse` → `ServerMessage::try_from` | путь из доков крейта; маппинг без сети; строгие теги Twitch учтены в фикстурах |

## `src/state/mod.rs` — состояние приложения

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `ChatMessageView` | строка для UI: платформа, автор, цвет, текст, время, `system` | DTO вьюх; время форматируется заранее — render не форматирует |
| `now_hhmm()` | UTC «ЧЧ:ММ» арифметикой по SystemTime | без chrono — лишняя зависимость не нужна |
| `AppState { messages, links }` | единый источник правды | фильтрация по вкладкам — при построении дерева, копий нет |
| `apply(&ChatEvent)` | событие → мутация состояния | единственная точка входа сетевых данных в UI |
| `with_demo()` | демо-сообщения до первого подключения | UI живой без сети; заменяется реальными событиями |
| `StateGlobal { state: Entity<AppState> }` | глобал GPUI | доступ из pump/обработчиков любого окна |

## `src/infrastructure/logging.rs`

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `LogTracer::init()` | мост `log` → `tracing` | gpui/компоненты пишут в `log`; собираем всё в один бэкенд |
| `EnvFilter` (`RUST_LOG`, default `debug`) | уровень из окружения | verbose по умолчанию (настройки плана), тише — одной переменной |
| `set_global_default` | подписчик | ошибка — eprintln (логгер ещё не готов) |

## `src/ui/main.rs` — корневой view

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `BaseRender::new(event_rx, window_handle, cx)` | старт pump + сбор начального состояния | pump — `cx.spawn`: recv → `AppState.apply` → notify |
| pump: `update_window(handle, …)` | toast на Connected/Disconnected | у AsyncApp нет `window` — только через хендл |
| `render` — 10 стадий | ленивые инпуты → view → цвета → сайдбар → вкладки → список → composer → chat_only → TitleBar → корень | последовательность docs/ui.md §5 |
| `connect_button(...)` | Online → «Отключить» (Disconnecting + hub.disconnect; ошибка → Offline + Error); иначе «Подключить» (пустой канал → Warning; hub.connect; ошибка → Offline + Error) | честные состояния: точка «подключение…» не может зависнуть навсегда |
| `tab_button` | вкладка + подчёркивание активной | состояние — `root.tab`; перерисовка через notify |
| `transport_factory(platform, channel)` | Twitch → `TwitchIrcTransport`; прочие → мок с демо-скриптом | платформы включаются по мере фаз плана |
| `chat_only` | сайдбар/вкладки исключаются из дерева | state-driven вёрстка: не рисуем — не существует |
| TitleBar-кнопки | тумблер «только чат» (иконка меняется), настройки | иконки Lucide: PanelRightClose/Open, Settings |

## `src/ui/views/chat_panel.rs`

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `PanelColors` | снимок цветов темы | панель — чистая функция, не ходит в `cx.theme()` сама |
| `messages_list(state, tab, colors) -> Stateful<Div>` | фильтр + строки + пустая заглушка; `.id("messages")` + `overflow_y_scroll` | `.id()` до скролла (Stateful); скролл привязан к id |
| `message_row` | точка платформы, автор (цвет из tags или темы), время, текст; системные — «⚙ система» | рендер — построение дерева, без IO |
| `parse_hex_color` | `"#RRGGBB"` → u32 | невалидные цвета платформ не роняют UI (fallback) |

## `src/ui/platforms.rs`

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `pub use crate::chat::models::Platform` | единый тип | реэкспорт вместо дублирующего enum |
| `impl Platform { ALL, index, color, placeholder }` | UI-методы доменного типа | impl-блок в своём слое — легально и без маппингов |
| `LinkState` | Offline/Connecting/Disconnecting/Online + label/color | маленький автомат; Disconnecting — по фидбеку: «отключение» ≠ «подключение» |

## `src/ui/settings.rs`, `src/ui/theme.rs` — темы

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `theme::available_themes(cx)` | имена из `ThemeRegistry::global(cx).themes()` | реестр: встроенные Default + каталог themes/ |
| `theme::apply_theme(name, cx)` | `Theme::update(|t| t.apply_config(&cfg))` | gpui-kit синхронизирует colors/tokens/Base |
| `SettingsView` | Switch dark/light + сетка кнопок тем; клик применяет немедленно | события подписки Select не нужны — кнопки проще и нагляднее |
| `open_settings_window(cx)` | второе `open_window` с `SettingsView` | gpui держит сколько угодно окон |

## `src/ui/view_models.rs`

| Элемент | Что делает | Почему так |
|---------|-----------|------------|
| `Tab { All, Channel(Platform) }` | вкладка-фильтр | enum вместо `Option<Platform>`: «Все» — отдельное осмысленное состояние |
| `Tab::matches/label` | фильтрация и текст вкладки | используется при построении дерева сообщений |

## Куда расти (без ломки описанного)

- Фазы 3+ плана: `emotes/` (BTTV/7TV/FFZ + кеш + токенизация — сегменты в `ChatMessageView`), досье зрителя (Helix + EventSub), YouTube innertube, Kick Pusher, VK.
- Фаза авторизации: `send()` адаптеров включится вместо `Unsupported`; бот povlyBot — отдельное планирование (Backlog плана).
