# Архитектура: Structured Modules (фичевые модули)

## Обзор

Лёгкая модульная архитектура: каждый модуль инкапсулирует фичевую область со своими rich-моделями, портами (trait) и оркестрацией. Паттерн даёт ключевые преимущества DDD — богатые модели и инверсию зависимостей — без жёсткой папочной формалистики Explicit Architecture, и оставляет тривиальный путь миграции к ней при росте проекта.

Для **povly-stream** это подтверждено практикой: мультичат пяти платформ распадается на платформо-независимое ядро (`chat`, `emotes`), платформенные адаптеры (`twitch`, `kick`, `youtube`, `vk`, `goodgame`), состояние (`state`) и UI (`ui`). Ядро не знает ни одного SDK — адаптеры подключаются через порты.

## Обоснование выбора

- **Тип проекта:** десктоп-приложение мультичат (gpui-kit + tokio), каркас → ранняя зрелость
- **Стек:** Rust 2024, gpui-kit 1.1.0 (движок gpui 0.3.0 и платформы gpui_platform_linux/windows 0.3.0 вендорятся с патчами), twitch-irc 6.2.0, reqwest 0.13 (`rustls-no-provider`, TLS-провайдер — rustls/ring), tokio-tungstenite 0.30, axum 0.8 (сервер OBS-оверлея); аллокатор mimalloc — опциональная фича
- **Ключевой фактор:** команда ~1 человек, домен растёт «платформами» → новые платформы добавляются новым адаптером без касания ядра и UI; эволюция к Explicit Architecture по мере усложнения домена

## Структура папок (реальная)

```text
src/
├── main.rs                        # Composition Root: объявление модулей, логирование → app::run()
├── app/                           # каркас приложения: tokio-рантайм, хаб, окно, глобалы GPUI
├── assets.rs                      # rust-embed: ресурсы и темы вшиты в бинарник
├── chat/                          # ── ЯДРО ЧАТА (платформо-независимое) ──
│   ├── models.rs                  # Rich-модели: ChatMessage, ChatEvent, Platform, NativeEmote
│   ├── transport.rs               # порт ChatTransport (+ TransportError, MockTransport)
│   └── hub.rs                     # ChatHub: актор-на-транспорт, backoff, TransportFactory
├── emotes/                        # ── МОДУЛЬ СМАЙЛОВ (BTTV/7TV/FFZ/GoodGame) ──
│   ├── models.rs                  # Emote, EmoteSet, Provider, EmoteScope, EmoteError
│   ├── provider.rs                # порт EmoteProvider
│   ├── bttv.rs / ffz.rs / seventv.rs  # адаптеры провайдеров (HTTP-контракты API)
│   ├── http_util.rs               # общие GET-хелперы провайдеров (ретраи транзиентных сбоев)
│   ├── cache.rs                   # двухуровневый кеш: память + диск (infrastructure::paths::cache_dir)
│   ├── tokenize.rs                # словарь и сегментация сообщений (Text/Emote)
│   └── images.rs                  # дисковый кеш картинок: загрузка + дедуп in-flight (InFlightGuard)
├── state/                         # AppState (GPUI Entity): сообщения, статусы связей, словарь смайлов
├── infrastructure/                # кросс-модульная инфраструктура:
│   ├── logging.rs                 #   tracing + мост log→tracing (gpui пишет через log)
│   ├── http_client.rs             #   мост gpui→reqwest (единый HTTP-клиент для UI-картинок)
│   ├── http.rs                    #   общие UA/таймауты + client_builder (единые HTTP-клиенты)
│   ├── paths.rs                   #   APP_ID + каталоги конфига/кеша/данных (единая точка)
│   ├── config.rs                  #   толерантное чтение + атомарная запись JSON-конфигов
│   ├── ws.rs                      #   watchdog-чтение кадров WS (vk/goodgame)
│   ├── opener.rs                  #   открытие ссылок в системном браузере
│   ├── update_check.rs / updater.rs #   проверка и установка обновлений
│   ├── malloc_tune.rs             #   (linux-gnu) авто-тюнинг glibc malloc: THP-глушение prctl, лимит арен + mmap-порог mallopt, malloc_trim — Ф5.4
│   └── process.rs                 #   спавн дочерних процессов без консольных окон (CREATE_NO_WINDOW, no-op вне Windows)
├── twitch/                        # ── АДАПТЕР TWITCH ── transport.rs (IRC), helix.rs, eventsub.rs
├── kick/                          # ── АДАПТЕР KICK ── api.rs, realtime.rs (гостевой JWT), transport.rs (Centrifugo-WS)
├── youtube/                       # ── АДАПТЕР YOUTUBE ── bootstrap.rs, models.rs, transport.rs (innertube)
├── vk/                            # ── АДАПТЕР VK ── transport.rs (Centrifugo v2, анонимно)
├── goodgame/                    # ── АДАПТЕР GOODGAME ── api.rs, models.rs, transport.rs (WS v2, гость)
├── overlay/                       # ── OBS-ОВЕРЛЕЙ ── models.rs, prefs.rs, presets.rs, server.rs (axum: /overlay /editor /ws /api/*)
└── ui/                            # ── МОДУЛЬ UI ──
    ├── main.rs                    # корневой view: вкладки с точками статуса, чат, тайтлбар (+ UI-pump)
    ├── views/                     # chat_panel.rs, user_card.rs — рендер и обработка событий
    ├── view_models.rs             # вкладки-фильтры (Tab), предикат упоминаний
    ├── platforms.rs               # реэкспорт доменного Platform + цвета/подсказки, LinkState
    ├── connect.rs                 # окно подключения платформ: карточки (статус/инпут/кнопка), фабрика транспортов
    ├── preferences.rs             # настройки чата (chat.json), размер текста
    ├── settings.rs                # окно настроек: темы, размер текста чата, обновление, диагностика
    ├── locale.rs                  # локализация EN⇄RU (строки в locales/)
    ├── chat.rs                    # пустая заготовка (объявлена в ui.rs)
    └── theme.rs                   # темы gpui-kit: поставка + каталог пользователя (theme.json)
```

Нейминг: `snake_case.rs`, каждая директория-модуль начинается с `mod.rs` с `//!` doc-комментарием; новые фичевые модули — по образцу `chat/`.

## Правила зависимостей

Направление — строго вниз: `ui → публичные API ядра (chat, emotes) → порты → адаптеры (сетевые SDK)`. Ядро не знает ни адаптеры, ни UI.

- ✅ `ui` зависит от публичных API `chat`, `emotes`, `state`, `infrastructure`
- ✅ `twitch`/`kick`/`youtube`/`vk`/`goodgame` реализуют порт `chat::transport::ChatTransport`; SDK/WS-протоколы платформ упоминаются только внутри своего адаптера
- ✅ адаптеры `emotes` (`bttv`/`seventv`/`ffz`/`goodgame`) реализуют порт `EmoteProvider`; кеш и UI работают только с трейтом
- ✅ хаб получает `TransportFactory` извне (Composition Root) — не знает конкретных адаптеров
- ✅ `state` потребляет `ChatEvent` (`chat::models`) и `EmoteDictionary` (`emotes::tokenize`); нормализация — `AppState::apply`
- ⚠️ **Осознанные исключения** в `state`: типы `ui::platforms` (`Platform`/`LinkState`) и `twitch::eventsub::SuspiciousStatus`. Не тиражировать этот приём в новом коде без обсуждения — новые доменные типы жить в ядрах (`chat`/`emotes`)
- ❌ `ui` не импортирует `twitch_irc`/reqwest/SDK платформ и не дёргает транспорт в обход хаба (перескок слоёв)
- ❌ `chat`/`emotes` не зависят от `ui` и адаптеров; модели не импортируют оркестрацию
- ❌ Модули не обращаются во внутренности друг друга — только `pub use` в их `mod.rs`
- ❌ Циклические зависимости (`A → B → A`) — общие типы выносить в ядро или `infrastructure`

## Взаимодействие слоёв/модулей

- **UI → хаб:** команды (подключить/отключить/отправить) через публичный API `ChatHub`.
- **Сеть — актор на транспорт:** каждая связь «(платформа, канал)» живёт в отдельной tokio-задаче, единолично владеющей `Box<dyn ChatTransport>` (методы порта требуют `&mut self`), и слушает командный канал. События транспорта и синтезированные хабом жизненные события (`Connected`/`Disconnected` — по контракту порта их в трейте нет) идут в общий `mpsc::Sender<ChatEvent>`.
- **Переподключение:** экспоненциальный backoff внутри задачи связи (продакшн 1 c → 30 c, тестовый 10 мс — инъецируется), перезапуск через фабрику: после обрыва старый клиент непригоден.
- **Сеть → UI:** UI-pump задача читает поток событий и пишет в состояние через `entity.update` — это назначает перерисовку. `AppState::apply` нормализует `ChatEvent` в `ChatMessageView`: токенизация смайлов выполняется один раз при поступлении, render только отрисовывает готовые сегменты.
- **Composition Root:** `main.rs` → `app::run()` создаёт конкретные адаптеры/фабрики и передаёт их хабу — единственное место, где известны конкретные типы.

## Ключевые принципы

1. **Границы модулей.** Публичный API — `pub use` в `mod.rs`; остальное приватно. Соседние модули используют только публичный API.
2. **Инверсия зависимостей через порты.** `ChatTransport` и `EmoteProvider` объявлены ядром; адаптеры реализуют. Любая реализация взаимозаменяема (`MockTransport` — тесты и UI без сети). Хаб получает фабрику транспортов, не зная SDK.
3. **Rich-модели.** Бизнес-правила и ошибки (`thiserror`: `TransportError`, `HubError`, `EmoteError`) живут в моделях/модулях; хаб и задачи — только оркестрация.
4. **Render не блокируется.** Сеть и тяжёлый парсинг — в tokio-задачах; состояние — GPUI `Entity`, мутации только через `entity.update`; pre-токенизация сообщений при поступлении.
5. **Минимальный контракт порта.** Жизненные события синтезирует хаб, MVP-ограничения (`send → Unsupported` до авторизации) фиксируются в типах ошибок, а не раздуванием трейта.
6. **Инфраструктура минимальна.** `infrastructure/` (логирование, HTTP-мост, пути, JSON-конфиги, WS-хелперы) маленькая и кросс-модульная; доменные типы туда не сваливать.

## Примеры кода

### Порт и адаптер (реальный код `src/chat/transport.rs`)

```rust
/// Порт транспорта чата. Любая реализация взаимозаменяема (в т.ч.
/// MockTransport в тестах и UI без сети).
#[async_trait]
pub trait ChatTransport: Send + Sync {
	async fn connect(&mut self, channel: &str) -> Result<(), TransportError>;
	async fn disconnect(&mut self) -> Result<(), TransportError>;
	/// До фазы авторизации — Err(TransportError::Unsupported).
	async fn send(&mut self, text: &str) -> Result<(), TransportError>;
	/// None — поток завершён; блокирует до события: вызывать из tokio-задачи.
	async fn next_event(&mut self) -> Option<ChatEvent>;
}

// АДАПТЕР: реализация в twitch/transport.rs, kick/transport.rs,
// youtube/transport.rs, vk/transport.rs; SDK виден только там.
```

### Хаб: фабрика вместо знания адаптеров (`src/chat/hub.rs`)

```rust
/// Каждый вызов даёт свежий транспорт для попытки подключения.
/// Даётся извне — хаб не знает twitch-irc и прочих SDK.
pub type TransportFactory = Box<dyn Fn() -> Box<dyn ChatTransport> + Send + Sync>;

// Composition Root (app) собирает фабрику конкретного адаптера:
let factory: TransportFactory = Box::new(|| Box::new(TwitchTransport::new(...)));
hub.connect(ConnectionKey::new(Platform::Twitch, channel), factory).await?;
```

### Состояние как GPUI Entity (`src/state/mod.rs`)

```rust
/// GPUI-глобал с entity состояния — доступ из любой точки приложения,
/// регистрируется в Composition Root.
pub struct StateGlobal {
	pub state: Entity<AppState>,
}
impl Global for StateGlobal {}

// UI-pump: сетевой поток пишет в состояние только через entity.update —
// это назначает перерисовку; AppState::apply нормализует ChatEvent.
```

## Анти-паттерны

- ❌ **Анемичные модели** — struct из одних pub-полей, вся логика в оркестрации. Правила и инварианты — в модели.
- ❌ **Перескок слоёв** — вьюха создаёт IRC/WS-клиент или дёргает транспорт в обход хаба.
- ❌ **Восходящие зависимости** — `chat` импортирует `ui`; модели импортируют оркестрацию.
- ❌ **Циклы между модулями** — общие типы: в ядро (`chat`/`emotes`) или `infrastructure`.
- ❌ **Блокировка UI-потока** — `.await`, `std::thread::sleep`, тяжёлый парсинг/токенизация в render; сеть — только tokio-задачи, в UI — через pump и `entity.update`.
- ❌ **Разброс SDK платформ по кодовой базе** — twitch-irc/тунгстен/центрифуга упоминаются только внутри своего адаптера.
- ❌ **Раздувание порта** — жизненный цикл подключения (переподключение, статусы) не протаскивается в трейт: это зона хаба.
