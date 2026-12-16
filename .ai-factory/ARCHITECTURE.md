# Архитектура: Structured Modules (по техническим слоям)

## Обзор

Лёгкая модульная архитектура: каждый модуль инкапсулирует фичевую область (UI, Twitch-чат, состояние) со своими моделями, сервисами и адаптерами к внешнему миру. Паттерн даёт ключевые преимущества DDD — богатые модели и инверсию зависимостей — без жёсткой папочной формалистики Explicit Architecture, и оставляет тривиальный путь миграции к ней при росте проекта.

Для **povly-stream** это оптимально: десктоп-приложение на GPUI с сетевой интеграцией twitch-irc распадается на естественные модули (`ui`, `chat`), пока без БД — «репозитории» вырождаются в адаптеры внешних сервисов.

## Обоснование выбора

- **Тип проекта:** десктоп-приложение для стримов Twitch (GPUI + twitch-irc), ранний каркас
- **Стек:** Rust 2024, gpui-kit 0.13.0, twitch-irc 6.2.0 (tokio)
- **Ключевой фактор:** команда ~1 человек, требования ещё формируются → быстрый старт с мягкими, но явными границами модулей; эволюция к Explicit Architecture по мере усложнения домена

## Структура папок

```text
src/
├── main.rs                        # Composition Root: запуск, сборка и передача зависимостей
├── app/                           # каркас приложения: инициализация GPUI, окна, глобальные экшены
│   └── mod.rs
├── ui/                            # ── МОДУЛЬ UI ──
│   ├── mod.rs                     # публичный API модуля (pub use)
│   ├── views/                     # «Контроллеры»: GPUI-компоненты, рендер, обработка событий
│   │   ├── chat_panel.rs
│   │   └── ...
│   └── view_models.rs             # модели отображения (DTO для вьюх)
├── chat/                          # ── МОДУЛЬ TWITCH-ЧАТА (фича) ──
│   ├── mod.rs                     # публичный API модуля
│   ├── service.rs                 # «Сервис»: сценарии — подключение, подписка, обработка сообщений
│   ├── transport.rs               # «Репозиторий»: порт (trait) + адаптер twitch-irc
│   └── models.rs                  # Rich-модели домена: ChatMessage, Channel, Chatter, Badges
├── emotes/                          # ── МОДУЛЬ СМАЙЛОВ (BTTV/7TV/FFZ) ──
│   ├── mod.rs                     # публичный API модуля
│   ├── models.rs                  # Rich-модели: Emote, EmoteSet, Provider, EmoteScope
│   ├── provider.rs                # порт EmoteProvider: глобальный + канальный наборы
│   └── cache.rs                   # двухуровневый кеш: память + диск (TTL, инвалидация)
├── state/                         # модуль состояния приложения (настройки, сессии)
│   └── mod.rs
└── infrastructure/                # ── кросс-модульная инфраструктура ──
    ├── mod.rs
    ├── config.rs                  # загрузка конфигурации
    └── logging.rs                 # логирование (tracing/log)
```

Нейминг файлов — `snake_case.rs`, модуль объявляется в `mod.rs`; новые фичевые модули добавляются по образцу `chat/`.

## Правила зависимостей

Направление — строго вниз: `ui → service → transport (порт) → twitch-irc`.

- ✅ `ui` зависит от публичного API модуля `chat` (`chat/mod.rs`) и от `infrastructure`
- ✅ `chat::service` зависит от трейта `chat::transport::ChatTransport` (порт), а не от twitch-irc напрямую
- ✅ `chat::transport` — единственное место, знающее twitch-irc; `models` — чистые типы без внешних зависимостей
- ❌ `ui` не импортирует `twitch_irc` и не обращается к транспорту в обход сервиса (перескок слоёв)
- ❌ `chat` не зависит от `ui`; модели не импортируют сервисы
- ❌ Модули не обращаются во внутренности друг друга — только через `pub use` в их `mod.rs`
- ❌ Циклические зависимости модулей (`A → B → A`) — общие типы выносить в `infrastructure` или события

## Взаимодействие слоёв/модулей

- **UI → сервис:** вызовы публичных методов `chat::service` из обработчиков событий GPUI.
- **Фон → UI:** фоновые tokio-задачи (транспорт twitch-irc) отправляют события через каналы (`tokio::sync::mpsc` / `futures::StreamExt`); GPUI-экшены/инвал идация обновляют вьюхи на главном потоке.
- **Composition Root:** `main.rs` создаёт конкретный адаптер (`TwitchIrcTransport`) и передаёт его сервису в конструкторе — единственное место, где известны конкретные типы.
- **Порты:** внешние зависимости (IRC-клиент, файлы настроек, будущие API) объявляются как `trait` в домене, реализуются адаптерами.

## Ключевые принципы

1. **Границы модулей.** Каждый модуль имеет публичный API (`mod.rs`); остальное — приватно. Соседние модули используют только публичный API.
2. **Инверсия зависимостей (лёгкая).** Сервисы получают зависимости через конструктор (трейт-объекты `Arc<dyn ChatTransport>` или дженерики). Трейт-порты готовят почву для будущих подмен и тестируемости.
3. **Rich-модели.** Бизнес-правила и инварианты (валидация сообщений, разбор бейджей, лимиты) живут в `models.rs`; сервисы только оркестрируют: получить → вызвать метод модели → отдать результат.
4. **Инфраструктура минимальна.** Кросс-модульные `infrastructure/` (config, logging) остаются маленькими; общие доменные типы не сваливать туда.
5. **Строгое направление зависимостей.** Без перескоков слоёв и без восходящих импортов; внутренние слои ничего не знают о внешних.

## Примеры кода

### Rich-модель: инварианты внутри модели

```rust
// src/chat/models.rs
pub struct ChatMessage {
    channel: Channel,
    author: Chatter,
    text: String,
}

impl ChatMessage {
    pub fn new(channel: Channel, author: Chatter, text: &str) -> Result<Self, MessageError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(MessageError::Empty);
        }
        if text.len() > MAX_MESSAGE_LEN {
            return Err(MessageError::TooLong(text.len()));
        }
        Ok(Self { channel, author, text: text.to_owned() })
    }

    /// Бизнес-правило живёт в модели, а не в сервисе или вьюхе.
    pub fn is_from_moderator(&self) -> bool {
        self.author.badges.contains(&Badge::Moderator)
    }
}
```

### Порт и адаптер (инверсия зависимостей)

```rust
// src/chat/transport.rs — ПОРТ (объявляет домен)
#[async_trait::async_trait]
pub trait ChatTransport: Send + Sync {
    async fn connect(&self, channel: &str) -> anyhow::Result<()>;
    async fn messages(&mut self) -> anyhow::Result<Option<ChatMessage>>;
}

// src/chat/transport.rs — АДАПТЕР (знает twitch-irc; единственный такой модуль)
pub struct TwitchIrcTransport { /* twitch_irc::Client ... */ }

#[async_trait::async_trait]
impl ChatTransport for TwitchIrcTransport {
    async fn connect(&self, channel: &str) -> anyhow::Result<()> { /* ... */ }
    async fn messages(&mut self) -> anyhow::Result<Option<ChatMessage>> { /* ... */ }
}

// src/chat/service.rs — СЕРВИС зависит от порта, а не от twitch-irc
pub struct ChatService {
    transport: Arc<dyn ChatTransport>,
}

impl ChatService {
    pub fn new(transport: Arc<dyn ChatTransport>) -> Self {
        Self { transport }
    }
}

// src/main.rs — COMPOSITION ROOT: конкретный тип появляется только здесь
let transport = Arc::new(TwitchIrcTransport::new(config.twitch));
let chat = ChatService::new(transport);
```

### Оркестрация в сервисе без бизнес-правил

```rust
// src/chat/service.rs
impl ChatService {
    /// Только оркестрация: поток сообщений → rich-модель → событие в UI.
    pub async fn run(&mut self, ui_tx: mpsc::Sender<ChatEvent>) -> anyhow::Result<()> {
        while let Some(raw) = self.transport.messages().await? {
            let msg = ChatMessage::parse(raw)?;      // правила — в модели
            let _ = ui_tx.send(ChatEvent::Message(msg)).await;
        }
        Ok(())
    }
}
```

## Анти-паттерны

- ❌ **Анемичные модели** — `struct` из одних `pub`-полей, вся логика в сервисах/вьюхах. Правила — внутрь моделей.
- ❌ **Перескок слоёв** — GPUI-вьюха напрямую создаёт `twitch_irc::Client` или дёргает транспорт в обход `ChatService`.
- ❌ **Восходящие зависимости** — `chat` импортирует `ui`; модели импортируют сервисы.
- ❌ **Циклы между модулями** — `ui → chat → ui`; общие типы — в `infrastructure` или через события.
- ❌ **Блокировка UI-потока** — `.await`, `std::thread::sleep`, тяжёлый парсинг в рендере GPUI; сетевая работа — только в tokio-задачах, в UI — через каналы.
- ❌ **Разброс twitch-irc по кодовой базе** — библиотека упоминается только внутри `chat::transport`.
