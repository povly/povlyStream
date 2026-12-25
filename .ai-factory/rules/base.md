# Базовые правила проекта — povly-stream

> Автоматически определённые конвенции по анализу кодовой базы. Редактируйте по мере развития проекта.

## Соглашения об именовании (Rust, стандартные)

- Файлы: `snake_case.rs`
- Переменные и функции: `snake_case`
- Типы и трейты: `PascalCase`
- Константы и статика: `SCREAMING_SNAKE_CASE`
- Модули: `snake_case`, объявляются через `mod` / `pub mod`

## Форматирование

- **Табы, не пробелы**: `rustfmt.toml` задает `hard_tabs = true` — вся кодовая база на табах; без этого файла `cargo fmt` конвертирует табы в пробелы по всему репозиторию.
- Перед коммитом: `cargo fmt`.

## Структура модулей

- Каждая директория-модуль имеет `mod.rs`: `//!` doc-комментарий в первой строке (назначение модуля), затем `pub mod`-объявления.
- Публичный API модуля — через `pub use` в `mod.rs`; соседние модули не обращаются во внутренности друг друга (см. `.ai-factory/ARCHITECTURE.md`).
- Новые платформенные адаптеры — по образцу существующих (`twitch/`, `kick/`, `youtube/`, `vk/`): домен знает их через порт (trait), Composition Root (`main.rs` → `app`) связывает конкретные типы.

## Обработка ошибок

- Доменные и API-слои: типизированные ошибки через `thiserror` (`chat`, `twitch`, `emotes`, `youtube`, `kick`).
- Инфраструктура и IO-утилиты: допустим `anyhow::Result` (`infrastructure/http_client.rs`, `emotes/images.rs`, `assets.rs`).
- Без `unwrap()`/`panic!` в рабочих путях; ошибки логируются с контекстом, не глотаются молча.

## Поток управления

- Предпочитайте плоский, читаемый поток управления глубоко вложенным условным конструкциям. Используйте guard-условия, ранний `return`/`continue`, небольшие именованные хелперы или явную классификацию, когда они делают код понятнее. Обрабатывайте граничные случаи и нерелевантные ветки рано, чтобы основной путь оставался видимым. (Для Rust это естественно выражается через `?`, `match` с исчерпывающими ветками и ранние возвраты.)

## Логирование

- Фасад — `tracing`; в сообщениях тег модуля в квадратных скобках: `tracing::info!("[ui.settings] режим темы: {mode:?}")`.
- Структурные поля синтаксисом `tracing`: `login = %login`, `%err`.
- gpui и компоненты пишут через `log` — мост `tracing_log::LogTracer` собирает всё в `tracing-subscriber` (`infrastructure/logging.rs`).
- Инициализация — один раз в `main()` до старта GUI; уровень управляется `RUST_LOG`, по умолчанию `debug`.
- Не подключать другие бэкенды логирования (env_logger и т.п.) — только tracing-subscriber.

## Состояние и UI (GPUI)

- Состояние приложения — `state::AppState` как GPUI `Entity`; мутации только через `entity.update` (это назначает перерисовку).
- Тяжелый парсинг и сетевая работа — вне render: фоновые tokio-задачи пишут в состояние через UI-pump.
- Блокирующие вызовы (`.await`, `std::thread::sleep`, тяжелый разбор) в рендере запрещены — анти-паттерн из ARCHITECTURE.md.

## Инструменты качества

- Форматирование: `cargo fmt` (табы)
- Линт: `cargo clippy`
- Сборка/тесты: `cargo build` / `cargo test`


## Git-коммиты (обязательно)

- Сообщения коммитов — **только английский** (решение пользователя 2026-12-25):
  subject и тело — EN, формат Conventional Commits (`feat:`, `fix(scope):`, `docs:`).
  Кириллица в сообщении отклоняется хуком `.githooks/commit-msg`
  (`core.hooksPath=.githooks` уже прописан в конфиге репо; разовый обход —
  `git commit --no-verify`).

## Синхронизация дублирующейся информации (обязательно)

Факты о проекте — версия, стек, структура, фичи — дублируются во многих файлах. Изменив один факт, обнови все места, где он повторяется; не оставляй расхождений.

### Версия приложения (источник истины: `version` в `Cargo.toml`)
- Вручную при подготовке релиза: `packaging/windows/povly-stream.rc` (FILEVERSION/PRODUCTVERSION + строки VERSIONINFO), `packaging/windows/installer.iss` (AppVersion), `docs/release-notes/vX.Y.Z.md` (создать ДО тега), `.ai-factory/DESCRIPTION.md` (таблица стека).
- Ведёт CI автоматически — руками не править: AUR ×3, apt/rpm репозитории, `nix/flake.nix` (version + hash), gh-pages сайт, `packaging/linux/*.metainfo.xml` (`update_metainfo.py`), `checksums.txt`.
- Упоминания версии в комментариях/примерах (`v0.2.0` в докстрингах, docs) — проверять по контексту и обновлять при смысловой устарелости.
- **Описания пакетов — только английский** (AUR — международная аудитория): `pkgdesc` в `packaging/aur/PKGBUILD*`, `description` в `packaging/linux/nfpm.yaml`, `Summary` в `packaging/rpm/povly-stream.spec`, `Comment` в `packaging/linux/povly-stream.desktop`. Правка pkgdesc без смены версии: `publish.sh` коммитит по факту diff'а PKGBUILD; применение — re-run workflow «Package managers» (фидбек 2026-12-24: русское pkgdesc в AUR — «я писал чтобы английское было»).
- **Версии релиза** — полный чек-лист мест (ручные vs CI-ведомые) в `AGENTS.md` → «Синхронизация дублирующейся информации → Версия». Уроки 2026-12-24: Nix flake — строку `sha256` заменять ЦЕЛИКОМ (хвостовой комментарий с версией иначе протухает); AUR — шаблон `packaging/aur/PKGBUILD*` источник истины, no-op-проверка `git diff` выполнять в клоне AUR (`cd "$clone"`), `.SRCINFO`-поля идут с таб-отступом (grep без якоря `^`).

### Стек и зависимости (источник истины: `Cargo.toml`, `vendor/`)
- `.ai-factory/DESCRIPTION.md` — таблица «Стек»; `.ai-factory/ARCHITECTURE.md` — строка «Стек»; `AGENTS.md` — раздел «Технологический стек».
- Профильные доки: `docs/gpui-kit.md`, `docs/emotes.md`, `docs/integrations.md`, `docs/how-it-works.md`.

### Структура каталогов и модулей
- `AGENTS.md` (дерево + таблица точек входа), `.ai-factory/DESCRIPTION.md` (дерево), `.ai-factory/ARCHITECTURE.md` («Структура папок»).
- Изменения в `src/` → `docs/src-reference.md`; изменения UI-кода → `docs/ui.md`.

### Публичные тексты и фичи
- `README.md` ⇄ `README.ru.md` — менять синхронно (EN⇄RU).
- HTML-лендинг `packaging/website/` (`index.html`, `download.html`, `embed.html`) дублирует README; CI публикует эти исходники в gh-pages — править исходники здесь, а не на сайте.
- `docs/app-guide.md` — гайд по фичам; новые строки UI — в оба `locales/en.yml` и `locales/ru.yml`.

### Метод
`grep -rn "старое_значение" --exclude-dir=target --exclude-dir=vendor` → обновить каждое попадание или убедиться, что файл ведёт CI (см. `docs/releases.md`, `docs/packaging.md`).
