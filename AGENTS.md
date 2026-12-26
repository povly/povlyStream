# AGENTS.md

> Карта проекта для AI-агентов. Обновляйте при существенных изменениях структуры. Файлы документации сопровождает `/aif-docs`.

## Обзор проекта

**povly-stream** — десктоп-мультичат для стримеров на Rust (UI на gpui-kit / GPUI): чаты Twitch, YouTube, Kick, VK Видео Live и GoodGame в одном окне, смайлы BTTV/7TV/FFZ/GoodGame, досье зрителя Twitch. Интерфейс: чат на всю ширину, вкладки-фильтры с точками статуса (только подключённые платформы), дополнительные окна (подключение, настройки, карточка зрителя) — отдельные перетаскиваемые окна с центрированной инициализацией. MVP (только чтение) реализован и работает; отправка сообщений и бот povlyBot — будущая фаза авторизации.

## Технологический стек

- **Язык:** Rust (edition 2024)
- **UI-фреймворк:** gpui-kit 1.1.0 (движок gpui 0.3.0 и платформы gpui_platform_linux/windows 0.3.0 вендорятся с патчами — см. `vendor/patches`)
- **Интеграции:** twitch-irc 6.2.0 (IRC Twitch); Kick, VK Видео Live и GoodGame — WS-адаптеры на tokio-tungstenite (Centrifugo / GG chat v2); YouTube — innertube через reqwest; OBS-оверлей — локальный сервер на axum (встроенный в приложение)
- **HTTP/TLS:** reqwest 0.13 (`rustls-no-provider`) + rustls 0.23 (TLS-провайдер ring, tls12); общие клиенты приложения — `HttpGlobal { app, browser }` собираются в `infrastructure/http.rs` и Composition Root
- **Аллокатор:** mimalloc 3.7.3 — опциональная фича `mimalloc` (сборка по умолчанию — std)
- **UI-оверлей:** исходники `overlay-ui/overlay/` (js/css/html) → esbuild --minify → `assets/overlay/` (rust-embed); разработка: `bun run dev:overlay` (watch)
- **База данных:** нет
- **ORM:** нет

## Структура проекта

```
povly-stream/
├── src/                  # исходный код
│   ├── main.rs           # точка входа: логирование → app (Composition Root)
│   ├── assets.rs         # встраивание ресурсов (rust-embed): иконки платформ и gpui-kit (Lucide)
│   ├── app/              # каркас приложения: tokio-рантайм, хаб, окно (глобалы GPUI)
│   ├── chat/             # ядро чата (фича): модели, порт ChatTransport, хаб
│   ├── emotes/           # смайлы BTTV/7TV/FFZ/GoodGame: модели, порт EmoteProvider, кеш (память+диск)
│   ├── infrastructure/   # кросс-модульная инфраструктура: логирование, HTTP-мост gpui→reqwest, общие пути (paths) и сборка HTTP-клиентов (http), JSON-конфиги (config), WS-хелперы (ws), открытие ссылок, проверка/установка обновлений, спавн процессов без консоли (CREATE_NO_WINDOW), авто-тюнинг glibc malloc (malloc_tune: THP/арены/trim, linux-gnu)
│   ├── kick/             # адаптер Kick: публичный API канала + Centrifugo-транспорт чата (гостевой JWT), фикстуры
│   ├── overlay/          # OBS-оверлей: HTTP+WS-сервер (axum), редактор, пресеты тем, overlay.json
│   ├── state/            # AppState: сообщения + статусы связей (Entity)
│   ├── twitch/           # адаптер Twitch (IRC twitch-irc, Helix REST, EventSub WS) — единственный знающий API Twitch
│   ├── vk/               # адаптер VK Видео Live: Centrifugo v2, чтение анонимно
│   ├── goodgame/         # адаптер GoodGame: WS v2 (гость), api-резолв канала, фикстуры
│   ├── youtube/          # адаптер YouTube (innertube без токена): bootstrap, модели live_chat, транспорт + фикстуры
│   └── ui/               # UI-модуль (gpui-kit); корень модуля — src/ui.rs
│       ├── main.rs       # корневой view: вкладки с точками статуса, чат, тайтлбар (окна подключения/настроек)
│       ├── connect.rs    # окно подключения платформ: карточки (статус/инпут/кнопка), автомат connect, фабрика транспортов
│       ├── connections.rs # сохранённые каналы платформ (connections.json): предзаполнение полей окна подключения
│       ├── platforms.rs  # реэкспорт доменного Platform + цвета/подсказки, LinkState
│       ├── preferences.rs # настройки чата (chat.json) + ChatPrefsGlobal, фильтр ботов
│       ├── settings.rs   # окно настроек (по центру, перетаскиваемое): темы, фильтр ботов чата, обновление, диагностика + переключатель логирования; centered_window_options
│       ├── locale.rs     # локализация (language.json), переключение EN⇄RU
│       ├── view_models.rs# вкладки-фильтры (Tab), предикат упоминаний
│       ├── views/        # chat_panel + user_card: рендер чата и карточки зрителя
│       ├── chat.rs       # пустая заготовка (объявлена в ui.rs, содержимого нет)
│       └── theme.rs      # темы gpui-kit: поставка + каталог пользователя, выбор в theme.json
├── docs/                 # документация (integrations.md и др.)
├── target/               # артефакты сборки Cargo (не редактировать)
├── .ai-factory/          # контекст AI Factory: описание, правила, планы
├── .opencode/            # скиллы и конфигурация OpenCode
├── .github/              # workflows: release.yml (сборка 3 ОС + публикация), package-managers.yml (каналы), pgo.yml (PGO)
├── packaging/            # каналы: README (контракт артефактов), aur/ apt/ rpm/ nix/ flathub/ website/ (HTML-лендинг),
│                         #   windows/ (povly-stream.rc + installer.iss), linux/ (install.sh, nfpm, metainfo),
│                         #   common/ (release_meta.sh, publish_pages.sh), new-release.sh; winget/homebrew/scoop убраны 2026-12-23
├── assets/icon/          # иконка приложения: PNG-мастер (логотип) + PNG/ICO
├── Cargo.toml            # манифест: пакет, зависимости, [patch] вендора gpui-pre-linux (+ build-deps embed-resource)
├── Cargo.lock            # зафиксированные версии зависимостей
├── vendor/               # вендорные gpui + gpui_platform_linux/windows с патчами (GIF-анимация, LRU-кеш, клики шапки) + patches/ с диффами
├── opencode.json         # MCP-конфигурация (github, filesystem)
└── .ai-factory.json      # реестр установленных скиллов AI Factory
```

## Ключевые точки входа

| Файл | Назначение |
|------|-----------|
| `src/main.rs` | Точка входа: tracing-subscriber → `app::run()` (Composition Root) |
| `src/app/mod.rs` | Запуск GPUI-платформы, окно, корневой view |
| `src/chat/` | Ядро чата: модели (`models.rs`), порт `ChatTransport` + `MockTransport` (`transport.rs`) |
| `src/emotes/` | Смайлы: модели (`models.rs`), порт `EmoteProvider` (`provider.rs`), кеш память+диск (`cache.rs`) |
| `src/youtube/` | YouTube-чат (innertube, без токена): `bootstrap.rs` → `transport.rs` (порт `ChatTransport`), модели, фикстуры |
| `src/kick/` | Kick-чат: `api.rs` + `realtime.rs` (публичный API, guest-JWT) → Centrifugo-транспорт `transport.rs` |
| `src/vk/` | VK Видео Live: `transport.rs` — Centrifugo v2, чтение анонимно |
| `src/goodgame/` | GoodGame: `api.rs` (резолв канала), `models.rs` (кадры v2), `transport.rs` (WS-порт) |
| `src/infrastructure/` | `logging.rs` — логи (tracing + мост `log`, переключатель на лету, ротация экспортов); `http_client.rs` — HTTP-мост gpui→reqwest; `http.rs` — общие UA/таймауты + сборка HTTP-клиентов (`client_builder`); `paths.rs` — APP_ID и каталоги конфига/кеша/данных; `config.rs` — толерантное чтение и атомарная запись JSON-конфигов; `ws.rs` — watchdog-чтение кадров WS (vk/goodgame); `opener.rs` — открытие ссылок; `update_check.rs`/`updater.rs` — проверка и установка обновлений; `malloc_tune.rs` (linux-gnu) — авто-тюнинг памяти: THP-глушение `prctl`, лимит арен и mmap-порог `mallopt`, `malloc_trim` по таймеру; `process.rs` — спавн дочерних процессов без консольных окон (CREATE_NO_WINDOW) |
| `Cargo.toml` | Манифест пакета: имя, версия, зависимости |
| `opencode.json` | Конфигурация MCP-серверов проекта |

## Документация

| Документ | Путь | Описание |
|----------|------|----------|
| README | `README.md` | Лендинг: что это, сборка/запуск, `RUST_LOG`, токены, ссылки на доки |
| Ресёрч API | `docs/research/` | заметки исследований: чужие чат-API (Twitch GQL, Kick, VK); обзор донат/OBS/бот-интеграций (`integrations-survey.md`) |
| Интеграции | `docs/integrations.md` | API платформ (Twitch/YouTube/Kick/VK), смайлы, пакеты |
| Смайлы | `docs/emotes.md` | Архитектура модуля смайлов, вендор-патчи gpui, CPU/RAM-оптимизации |
| Справочник gpui-kit | `docs/gpui-kit.md` | API и возможности gpui-kit (сверено с 1.0.0) |
| Устройство UI | `docs/ui.md` | Разбор кода интерфейса для разработчика |
| Референс `src/` | `docs/src-reference.md` | Каждый файл, тип и функция — что делает и почему |
| Как всё работает | `docs/how-it-works.md` | Запуск, сборка, зависимости, конфиги, git — с обоснованиями |
| Релизы | `docs/releases.md` | Описание релиза = `docs/release-notes/vX.Y.Z.md` (завести ДО тега) + автоссылка сравнения; каналы (AUR×3/apt/rpm/Nix/сайт) обновляет CI сам; уровни x86-64 v1–v4, PGO |
| Оптимизации | `docs/optimizations.md` | Глубокий разбор PGO/LTO/уровней x86-64/BOLT: что уже включено, карта применимости приёмов CachyOS, план P0–P3, методика замеров |
| Пакетные менеджеры | `docs/packaging.md` | AUR/APT/COPR/Nix/Flathub + AppImage; winget/Homebrew/Scoop убраны 2026-12-23 (прямые загрузки) |
| Гайд приложения | `docs/app-guide.md` | Полный разбор: настройка, темы, обновления, каталоги, диагностика |

## Файлы AI-контекста

| Файл | Назначение |
|------|-----------|
| `AGENTS.md` | Этот файл — структурная карта проекта для агентов |
| `.ai-factory/DESCRIPTION.md` | Описание стека, паттернов и состояния проекта |
| `.ai-factory/ARCHITECTURE.md` | Архитектурные правила: Structured Modules, границы модулей и зависимости |
| `.ai-factory/ROADMAP.md` | Идеи и планы будущих фаз: интеграции (токены, бот, баллы, донаты, OBS) + read-only-бэклог |
| `.ai-factory/rules/base.md` | Базовые конвенции кода проекта |

## Правила для агентов

### Релизы (автопилот CI)

- Релиз = `git tag vX.Y.Z && git push origin main vX.Y.Z` — CI сам: сборка 3 ОС ×
  CPU-уровни, публикация, обновление AUR ×3 / apt / rpm / Nix / сайта и версии на нём.
- **До тега** заведи `docs/release-notes/vX.Y.Z.md` («что сделали») — CI приклеит
  его к описанию релиза + добавит ссылку сравнения «предыдущий тег → текущий».
- apt/rpm/pages-джобы публикуют в gh-pages строго последовательно (needs-цепочка) —
  не добавляй им параллельности.
- Раннеры: `macos-15` (arm64, нативно; macos-13/14 ретирнуты, arm64-пул перегружен);
  `hdiutil` на хостед-раннерах сломан — macOS артефакт это **app.zip через ditto**, не DMG.

- Разбивайте составные shell-команды на отдельные вызовы инструментов.
  - Неверно (объединённая команда): `git checkout master && git pull`
  - Верно (по частям): сначала `git checkout master`, затем `git pull origin master`

### Язык коммитов — только английский

Subject и тело — EN, Conventional Commits (решение 2026-12-25). Кириллица в
сообщении отклоняется хуком `.githooks/commit-msg` (`core.hooksPath=.githooks`;
разовый обход — `--no-verify`).

### Синхронизация дублирующейся информации

Изменил факт — обнови ВСЕ места, где он повторяется. Полная карта: `.ai-factory/rules/base.md` → «Синхронизация дублирующейся информации».

**Описания пакетов — только английский** (AUR — международная аудитория, фидбек 2026-12-24): `pkgdesc` в `packaging/aur/PKGBUILD*`, `description` в `packaging/linux/nfpm.yaml`, `Summary` в `packaging/rpm/povly-stream.spec`, `Comment` в `packaging/linux/povly-stream.desktop` — правишь одно, синхронизируй все. Применение pkgdesc без смены версии: re-run workflow «Package managers» (publish.sh коммитит по diff'у PKGBUILD).

- **Версия** (источник истины — `version` в `Cargo.toml`). Ручные места при релизе:
  `packaging/windows/povly-stream.rc` (FILEVERSION/PRODUCTVERSION + строки),
  `packaging/windows/installer.iss` (AppVersion — параметр сборки; обнови и
  пример в шапке файла), `docs/release-notes/vX.Y.Z.md` (завести ДО тега),
  `.ai-factory/DESCRIPTION.md`. Всё остальное ведёт CI — руками не править:
  AUR — `packaging/aur/publish.sh` (pkgver/pkgrel/sha256/pkgdesc-EN; шаблон
  `packaging/aur/PKGBUILD*` — источник истины, копируется в клон AUR целиком;
  no-op — `git diff` В КЛОНЕ, `cd "$clone"`), .SRCINFO (поля с таб-отступом —
  grep без якоря `^`); apt/rpm — `nfpm.yaml`/spec; Nix flake —
  `packaging/nix/update_flake.sh` (version + sha256-SRI + хвостовой
  комментарий «SRI от … vX.Y.Z» — строка заменяется ЦЕЛИКОМ); сайт +
  latest.json; metainfo `<releases>` (`update_metainfo.py` из тегов).
  Аудит после релиза: `grep` старой версии вне release-notes/metainfo/
  Cargo.lock; AUR — RPC `aur.archlinux.org/rpc/v5/info?arg[]=имя`
  (имя | версия | описание, все три пакета).
- **Стек/зависимости**: `DESCRIPTION.md` (таблица «Стек»), `ARCHITECTURE.md` (строка «Стек»),
  этот файл («Технологический стек»), профильные доки.
- **Структура**: этот файл (дерево), `DESCRIPTION.md`, `ARCHITECTURE.md` («Структура папок»),
  `docs/src-reference.md` — при изменениях в `src/`.
- **Публичные тексты/фичи**: `README.md` ⇄ `README.ru.md` синхронно; HTML-лендинг
  `packaging/website/` (index/download/embed.html); `docs/app-guide.md`; строки UI — в оба `locales/*.yml`.
- Метод: `grep` по старому значению (без `target/` и `vendor/`) → обновить попадания
  или убедиться, что место ведёт CI (`docs/releases.md`, `docs/packaging.md`).
