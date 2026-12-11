# AGENTS.md

> Карта проекта для AI-агентов. Обновляйте при существенных изменениях структуры. Файлы документации сопровождает `/aif-docs`.

## Обзор проекта

**povly-stream** — десктоп-приложение на Rust для работы со стримами Twitch: UI на gpui-kit (экосистема GPUI/Zed) и чат через twitch-irc. Проект на ранней стадии (каркас).

## Технологический стек

- **Язык:** Rust (edition 2024)
- **UI-фреймворк:** gpui-kit 0.13.0
- **Интеграция:** twitch-irc 6.2.0
- **База данных:** нет
- **ORM:** нет

## Структура проекта

```
povly-stream/
├── src/                  # исходный код
│   ├── main.rs           # точка входа: логирование → app (Composition Root)
│   ├── app/              # каркас приложения: tokio-рантайм, хаб, окно (глобалы GPUI)
│   ├── chat/             # ядро чата (фича): модели, порт ChatTransport, хаб
│   ├── infrastructure/   # кросс-модульная инфраструктура: логирование
│   ├── state/            # AppState: сообщения + статусы связей (Entity)
│   ├── twitch/           # адаптер Twitch (IRC, twitch-irc) — единственный знающий крейт
│   └── ui/               # UI-модуль (gpui-kit / gpui-component)
│       ├── main.rs       # корневой view: сайдбар, вкладки, чат, подключения
│       ├── platforms.rs  # реэкспорт доменного Platform + цвета/подсказки, LinkState
│       ├── view_models.rs# вкладки-фильтры (Tab)
│       ├── views/        # chat_panel: рендер списка сообщений
│       ├── chat.rs       # заготовка (пустой файл)
│       └── theme.rs      # заготовка акцентов (пустой файл)
├── docs/                 # документация (integrations.md и др.)
├── target/               # артефакты сборки Cargo (не редактировать)
├── .ai-factory/          # контекст AI Factory: описание, правила, планы
├── .opencode/            # скиллы и конфигурация OpenCode
├── Cargo.toml            # манифест: пакет и зависимости
├── Cargo.lock            # зафиксированные версии зависимостей
├── opencode.json         # MCP-конфигурация (github, filesystem)
└── .ai-factory.json      # реестр установленных скиллов AI Factory
```

## Ключевые точки входа

| Файл | Назначение |
|------|-----------|
| `src/main.rs` | Точка входа: tracing-subscriber → `app::run()` (Composition Root) |
| `src/app/mod.rs` | Запуск GPUI-платформы, окно, корневой view |
| `src/chat/` | Ядро чата: модели (`models.rs`), порт `ChatTransport` + `MockTransport` (`transport.rs`) |
| `src/infrastructure/logging.rs` | Инициализация логов: tracing + мост `log` (gpui) |
| `Cargo.toml` | Манифест пакета: имя, версия, зависимости |
| `opencode.json` | Конфигурация MCP-серверов проекта |

## Документация

| Документ | Путь | Описание |
|----------|------|----------|
| README | — | Отсутствует; можно создать через `/aif-docs` |
| Интеграции | `docs/integrations.md` | API платформ (Twitch/YouTube/Kick/VK), смайлы, пакеты |
| Устройство UI | `docs/ui.md` | Разбор кода интерфейса для разработчика |
| Референс `src/` | `docs/src-reference.md` | Каждый файл, тип и функция — что делает и почему |
| Как всё работает | `docs/how-it-works.md` | Запуск, сборка, зависимости, конфиги, git — с обоснованиями |

## Файлы AI-контекста

| Файл | Назначение |
|------|-----------|
| `AGENTS.md` | Этот файл — структурная карта проекта для агентов |
| `.ai-factory/DESCRIPTION.md` | Описание стека, паттернов и состояния проекта |
| `.ai-factory/ARCHITECTURE.md` | Архитектурные правила: Structured Modules, границы модулей и зависимости |
| `.ai-factory/rules/base.md` | Базовые конвенции кода проекта |

## Правила для агентов

- Разбивайте составные shell-команды на отдельные вызовы инструментов.
  - Неверно (объединённая команда): `git checkout master && git pull`
  - Верно (по частям): сначала `git checkout master`, затем `git pull origin master`
