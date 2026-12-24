# Как работает проект — от `main()` до пикселей

> Продолжение `docs/ui.md` (там — разбор интерфейса). Здесь — всё остальное: запуск, сборка, зависимости, конфиги, git. Для каждой решения — «почему так». Уровень: база Rust.

## 1. Жизненный цикл запуска (`src/main.rs`, построчно)

```rust
env_logger::init();                          // (1)
application()                                // (2)
  .with_assets(assets::Assets)               // (3)
  .run(|cx| {                                // (4)
      init(cx);                              // (5)
      open_window(TitleBar::window_options(), cx, |_, cx| {
          cx.new(|_| BaseRender::new())      // (6)
      })
      .detach_and_log_err(cx);               // (7)
  });                                        // (8)
```

1. **Логгер первым.** `infrastructure::logging::init()` — `tracing-subscriber` (env-filter, `RUST_LOG`, по умолчанию `debug`) как главный бэкенд + мост `tracing-log`: gpui и компоненты пишут в старый фасад `log`, и без моста мы бы потеряли их сообщения. Если инициализировать после старта GUI — ранние записи пропадут.
2. **`application()`** поднимает платформенный слой gpui (на Linux — Wayland/X11). Пока `run()` не вызван, приложение ещё ничего не рисует — только готовит конфигурацию.
3. **`with_assets(assets::Assets)`** подключает встроенные в gpui-kit ресурсы (иконки Lucide и пр.). Без этого часть компонентов не найдёт картинки.
4. **`run(closure)`** — колбэк выполняется **один раз до** старта event loop. Здесь нельзя блокироваться: event loop, который будет обслуживать окно, ещё не запущен — заблокируете его колбэком, получите вечное ожидание.
5. **`init(cx)`** — инициализация компонентного слоя gpui-kit (реестр тем, виджетов). Обязателен до создания окна, иначе компоненты не найдут тему. Важно: **корневой** `component::init`, а не `base::init` — последний не включает компоненты.
6. **`cx.new(|_| BaseRender::new())`** создаёт `Entity<BaseRender>` — gpui забирает владение состоянием корневого view. Дальше всё обновление — только через entity-механику (см. `docs/ui.md` §6).
7. **`detach_and_log_err(cx)`** — `open_window` возвращает `Task` (окно откроется асинхронно, после старта loop). `detach` = «живи своей жизнью»; `_log_err` = при ошибке — в лог. Дропнуть таск нельзя — отмена открытия окна.
8. **`.run()` не возвращает управление** до выхода из приложения — event loop крутится внутри. Всё «после» в `main` писать бессмысленно.

**Почему окно создаётся в колбэке, а не до `run()`**: платформа ещё не инициализирована до `run()` — дескрипторов дисплея не существует.

## 2. Почему gpui-kit

GPUI — это UI-фреймворк Zed (Rust, immediate-retention гибрид, рендер через **wgpu → Vulkan/Metal/DX**). Проблема «чистого» gpui: он раскидан по нескольким крейтам (ядро, платформы, компоненты, ассеты) с непростой матрицой feature-флагов. **gpui-kit** — фасад «одной зависимостью»: `gpui_kit::*` = весь gpui, `gpui_kit::component` = готовые виджеты (Button, Input, Switch, TitleBar…), `gpui_kit::assets` = ресурсы.

Следствия:
- **Рендер — GPU.** Отсюда, например, `ERROR wgpu_hal::vulkan::instance` в консоли — это диагностика Vulkan-загрузчика системы (у вас — битый слой lsfg-vk), не ошибка приложения.
- **ТitleBar рисуем сами** (client-side decorations) — поэтому `TitleBar::window_options()` с `appears_transparent` и `app_owns_titlebar_drag`.
- **Linux**: без `DISPLAY`/`Wayland` окно не откроется — увидите ошибку в stderr от `detach_and_log_err`.

## 3. Зависимости (`Cargo.toml`) — каждая и зачем

| Крейт | Зачем | Почему такой |
|-------|-------|--------------|
| `gpui-kit 1.0` | UI | см. §2; тянет gpui+компоненты сам; см. §3.1 про вендор |
| `twitch-irc 6.2` | IRC-чат Twitch | умеет анонимный вход (чтение без токена), rustls, reconnect |
| `tokio` | async-runtime | twitch-irc и будущие транспорты на нём; фичи `rt-multi-thread, macros, sync` |
| `reqwest` (json, rustls-tls) | HTTP: Helix, BTTV/7TV, YouTube innertube | `rustls` вместо openssl — нет системной зависимости, проще кросс-сборка |
| `axum 0.8` (ws) | локальный сервер OBS-оверлея: страница чата, редактор, WS-фид, прокси бейджей | только 127.0.0.1; rust-embed вшивает ассеты, node в сборке не нужен |
| `serde` + `serde_json` | все JSON-контракты | де-факто стандарт |
| `async-trait` | `trait ChatTransport` с async-методами | до нативных async-trait'ов в языке — идиоматичный путь |
| `thiserror` | типы ошибок (`MessageError` и др.) | для библиотечных слоёв: каждая ошибка — тип, а не строка |
| `anyhow` | склейка на верхнем уровне | правило: `thiserror` в модулях, `anyhow` в application-слое |
| `tracing` / `tracing-subscriber` | главный лог-бэкенд (env-filter, `RUST_LOG`) | см. §4 про два фасада |
| `tracing-log` | мост `log` → `tracing` | gpui пишет в `log`; без моста его записи не попадут в подписчик |
| `tokio` (rt-multi-thread, macros, sync, **time**) | async-runtime транспортов; `time` — для backoff хаба | см. `docs/ui.md` §6 (актор на связь) |
| `futures` | комбинаторы потоков/каналов | хаб агрегирует стримы платформ |
| `log` | legacy-фасад для gpui | в наш код идёт через мост `tracing-log` |

**Два лог-фасада — почему:** экосистема расколота на `log` (старый, простой) и `tracing` (структурированный, спановый). gpui-компоненты пишут в `log`. С появлением сетевого слоя перешли на `tracing` + мост `tracing-log`: наш код — `tracing::*`, записи gpui мостятся в тот же подписчик. `env_logger` из старого каркаса убран.

### 3.1. Вендорные патчи gpui (`vendor/`) и рецепт обновления

Три крейта экосистемы вендорятся с нашими правками (маркеры `PATCH(povly-stream)`,
диффы в `vendor/patches/`, включение — секция `[patch.crates-io]` в `Cargo.toml`):

| Вендор | Источник | Что патчится |
|--------|----------|--------------|
| `vendor/gpui` | crates.io `gpui 0.3.0` (движок) | `elements/img.rs` — GIF-анимация без гейта активности окна, wake-таймер по длительности кадра, **один активный таймер на картинку** (`wake_pending`, фикс шторма таймеров — §3.2); `elements/image_cache.rs` — LRU-выгрузка по бюджету 96 МБ декодированных кадров |
| `vendor/gpui_platform_linux` | crates.io `gpui_platform_linux 0.3.0` (платформа) | `linux/x11/client.rs` — refresh-луп для скрытых окон; `linux/wayland/window.rs` — локальный retry кадров для перекрытых окон |
| `vendor/gpui_platform_windows` | crates.io `gpui_platform_windows 0.3.0` (платформа) | `events.rs` — press на `HTCAPTION` с `prevent_default()` считается handled: кнопки шапки получали клик со второго раза (апстрим #865, фикс PR #868 не вышел в 0.3.0) |

**Обновление на следующую версию gpui-kit:**

```bash
# 1. Проверить, что вышло
cargo search gpui-kit --limit 3

# 2. В Cargo.toml поднять версии: gpui-kit = "1.x" и алиас http_client
#    (package = "gpui_http_client") — под версию, которую тянет новый gpui-kit.

# 3. Разрешить и скачать новые исходники
cargo update -p gpui-kit

# 4. Освежить вендор движка (версию смотри в Cargo.lock после шага 3)
rm -rf vendor/gpui
cp -r ~/.cargo/registry/src/index.crates.io-*/gpui-<версия> vendor/gpui
cd vendor/gpui
git apply -p1 ../patches/gpui-*.diff
# запасной путь, если контекст разъехался: patch -p1 --fuzz=3 < ../patches/gpui-img.diff
# если apply отказался совсем — правки переносятся руками, diff и маркеры служат картой
cd ../..

# 5. То же для платформ, если они менялись в новой версии
rm -rf vendor/gpui_platform_linux
cp -r ~/.cargo/registry/src/index.crates.io-*/gpui_platform_linux-<версия> vendor/gpui_platform_linux
cd vendor/gpui_platform_linux
git apply -p1 ../patches/gpui_platform_linux-*.diff
cd ../..

# 5b. То же для windows-платформы (вендорится целиком, как linux):
rm -rf vendor/gpui_platform_windows
cp -r ~/.cargo/registry/src/index.crates.io-*/gpui_platform_windows-<версия> vendor/gpui_platform_windows
cd vendor/gpui_platform_windows
git apply -p1 ../patches/gpui_platform_windows-*.diff
cd ../..

# 6. Проверка: 16 маркеров (5 img + 7 image_cache + 2 x11 + 1 wayland + 1 windows)
grep -rc 'PATCH(povly-stream)' vendor --include='*.rs'
cargo check
cargo check -p gpui_platform_windows --target x86_64-pc-windows-msvc  # вин-патч компилируем отдельно на линуксе
```

Semver-совместимые обновления (`0.3.x`) обычно накатываются без правок;
скачки минорной части апстрима могут потребовать переноса руками.

### 3.2. Разбор: гифки не анимируются и кнопки шапки (2026-12-20)

Три независимые проблемы, найденные и исправленные за одну сессию. Замеры и
воспроизведение — на Linux (niri), выводы по win/mac — из кода платформенных
крейтов 0.3.0 и апстрима.

**1. Шторм таймеров (все ОС; наш патч img.rs от 16.12).** Каждый layout
анимированной картинки взводил НОВЫЙ wake-таймер — и в ветке «кадр ещё не
дозрел» тоже. Перерисовки чата перемножались с таймерами: 7 видимых гифок
порождая ~7 задач на каждый draw, всплески срабатывали одновременно и
экспоненциально росли. Замер: ~2500 `refresh` за 3 с (дельты между
срабатываниями — 0 мс), executor захлёбывается, main-loop замирает
(собственный quit-таймер примера не срабатывал вовсе) — гифки «замерзают».
Фикс: `ImgState::wake_pending` (Arc<AtomicBool>) — максимум один висящий
таймер на картинку; флаг снимает само пробуждение, поэтому следующий
layout перевооружает таймер только если нужно.

**2. Системный reduce-motion глушит анимацию эмодзи (все ОС; поведение
gpui-kit 1.0).** `gpui_base::init` (вызывается из `gpui_component::init`)
читает настройку ОС «уменьшить движение» и пишет её в `App::reduce_motion`:
Linux — XDG-портал `org.freedesktop.appearance` → `reduced-motion`
(у пользователя `enable-animations=false` в DE), Windows —
`SPI_GETCLIENTAREAANIMATION`, macOS — `NSWorkspace.accessibilityDisplay
ShouldReduceMotion`. Апстримный img.rs гейтит продвижение кадров на
`!cx.reduce_motion()` — все гифки стоят на первом кадре. Диагностика:
лог `rm=` на каждом layout (59× `true` против 1× `false` на старте — портал
отвечает асинхронно). Фикс: приложение после `init` зовёт
`gpui_kit::base::set_reduce_motion_preference(Allow)` — смоулы это контент
чата, а не декорация интерфейса; решение ОС их не замораживает.

**3. Windows: кнопки шапки срабатывали со второго клика (апстрим #865).**
Шапка помечена `WindowControlArea::Drag` → клики в ней идут как
не-клиентские (`WM_NCLBUTTONDOWN`, `HTCAPTION`). Кнопка при нажатии делает
только `prevent_default()` — платформа считала press «необработанным» →
`DefWindowProc` стартовал modal move-loop → loop съедал mouse-up → `on_click`
не вызывался; второй быстрый клик приходил как double-click и разворачивал
окно. Фикс — апстрим PR #868: на `HTCAPTION` предотвращённый дефолт считается
handled (вендорный патч `gpui_platform_windows`, см. таблицу выше). На macOS
клики шапки шли напрямую через `mouseDown` (NC-слоя нет) — симптом
«второго клика» там, если оставался, связан со штормом таймеров (исполнителя
догонял очередь ввода с задержкой) и уходит вместе с фиксом 1.

### 3.3. Совместимость: композиторы, DE, дистрибутивы (аудит 2026-12-20)

Аудит вендорной платформы и приложения по окружениям. Проверено на Linux
(niri + DMS, NVIDIA/Vulkan); остальное — по коду платформенных крейтов 0.3.0.

| Окружение | Статус | Механика / примечания |
|-----------|--------|----------------------|
| niri, sway, Hyprland (wlroots) | ✅ проверено/ожидаемо | CSD (niri не даёт SSD — платформа просит ClientSide явно), `WmCapabilities` уважаются, старт окна без портала деградирует мягко |
| KDE KWin Wayland | ✅ | Платформа **просит** `ClientSide` (window.rs:2239), так что двойной шапки быть не должно; если пользователь форсирует SSD в KWin — появится системная рамка поверх нашей (косметика) |
| GNOME Mutter Wayland | ✅ | SSD не даёт → CSD; `button_layout()` платформа 0.3.0 не отдаёт → gpui-component берёт linux-default (кнопки справа), позицию кнопок GNOME не зеркалит — косметика |
| X11 (i3, любые WM) | ✅ | Наш патч refresh-лупа; appearance через XSETTINGS; reduce-motion — через тот же портал (X11-сессии с запущенным DE-порталом) |
| Wayland без xdg-desktop-portal | ✅ | `Settings::new()` в reduce_motion.rs возвращает `None` → флаг не трогается (и мы всё равно ставим Allow); color-scheme — дефолт, тема выбирается в приложении |
| Фракционное масштабирование | ✅ | `wp_fractional_scale` опционально биндится; смешанные DPI — per-display scale платформы |
| Старые GPU / VM / софтрендер | ✅ | wgpu: Vulkan → GL fallback (видно в логах выбора адаптера); llvmpipe — медленно, но работает |
| Дистрибутивы (updater) | ✅ | `LinuxChannel`: AppImage ($APPIMAGE), Flatpak (FLATPAK_ID), Dpkg/Rpm/Arch — обновление через пакетный менеджер, Portable — замена бинарника + `.old` |
| Темы | ✅ | Seeds: `themes/` рядом с бинарником + `/usr/share/povly-stream/themes` (deb/rpm) → копия в XDG-конфиг пользователя |
| app_id / таскбар | ✅ | `app_id = "povly-stream"` (Wayland) + StartupWMClass в .desktop |
| Открытие ссылок | ⚠️ мелочь | Только `xdg-open`: на голых WM без xdg-utils клик по ссылке молча не сработает (ошибка — только в лог). Можно добавить фолбэк `gio open` / `kde-open` |
| Раскладки (RU и пр.) | ✅ | platform keyboard + RU-текст в чате проверены использованием |

Известных блокеров для других окружений не найдено; два «мелочи» выше —
кандидаты на низкоприоритетные улучшения.

## 4. Конфиги вокруг кода

### `.cargo/config.toml` — параллелизм сборки

```toml
[build]
jobs = 12
```

На 24-ядерной машине полный параллелизм грузит CPU на 100%. `jobs` в конфиге действует на **все** cargo-команды проекта (build/test/check/rust-analyzer), в отличие от разового флага `-j`. Половина ядер — компромисс «быстро, но не печка».

### `opencode.json` — MCP-серверы

GitHub и filesystem MCP для агента. Ключ — **плейсхолдер** `"${GITHUB_TOKEN}"`: секреты никогда не хранятся в репозитории, значение подставляется из окружения.

### `.ai-factory/` — контекст для AI-агентов

- `config.yaml` — правила работы: языки (ru), git-поведение (`create_branches: false` — планы не создают ветки).
- `DESCRIPTION.md` / `ARCHITECTURE.md` — стек и архитектурные правила (Structured Modules: порт `ChatTransport`, зависимость `ui → сервис → транспорт → twitch-irc`).
- `plans/multi-platform-chat-mvp.md` — дорожная карта фич (27 задач, 8 фаз).
- `docs/` и `AGENTS.md` — документация и карта проекта для агентов/новичков.

**Почему это в репозитории:** контекст версионируется вместе с кодом — любой (или любой агент) открывает репо и сразу знает стек, правила и план.

## 5. Git

- Ветка **`main`** (переименована с `master`), remote — `origin` (GitHub).
- Коммиты — **Conventional Commits** (`feat:`, `fix:`, `docs:`, `chore:`, `build:`): машиночитаемость для будущего changelog/CI, `type(scope)` показывает затронутую область.
- `.gitignore`: `/target` — артефакты сборки (сотни МБ, зависят от машины) в git не попадают. `Cargo.lock` наоборот коммитится — это бинарное приложение, воспроизводимая сборка важнее «свежих» версий.

## 6. Модули: как Rust находит файлы

`mod ui;` в `src/main.rs` ищет `src/ui.rs` **или** `src/ui/mod.rs` — третий вариант `src/ui/main.rs` сам по себе не работает. У нас: `src/ui.rs` (корень: `pub mod main;` и др.) + `src/ui/*.rs` (подмодули). Альтернатива — `#[path = "ui/main.rs"] mod ui;`, если хочется держать корень в каталоге. Пути подмодулей резолвятся относительно каталога их корня; файл без `mod`-объявления компилятор просто игнорирует.

## 7. Как работают интеграции (уже в коде) и что дальше

Архитектура: `ui → chat::hub → transport(порт) → адаптеры`. Реальное подключение
разобрано в `docs/ui.md` §6 (актор на связь, backoff, парные Connected/Disconnected),
поэлементный разбор — `docs/src-reference.md`.

**Уже в коде:**
1. **Ядро** — домен с валидацией, порт `ChatTransport`, хаб с backoff, `AppState`.
2. **Twitch** — `TwitchIrcTransport`: анонимный вход (чтение без токена), маппинг
   PRIVMSG/Notice/UserNotice, служебные IRC-сообщения отфильтрованы; досье
   зрителя — Helix REST + EventSub WS (`src/twitch/`), карточка в `ui/views/user_card.rs`.
3. **UI чата** — подключения из отдельного окна (кнопка 🔌 в тайтлбаре;
   окна по центру и перетаскиваемые), вкладки с точками статуса, уведомления,
   темы (каталог `themes/`), окно настроек.
4. **Смайлы** — `src/emotes/`: BTTV/7TV/FFZ, двухуровневый кеш, токенизация
   сообщений с нативными смайлами (URL-картинки для YouTube/Kick).
5. **YouTube** — `src/youtube/` (разбор ниже).
6. **Kick** — `src/kick/`: публичный API канала (`api.rs`) + Centrifugo-транспорт
   чата (гостевой JWT, фиды `chatrooms.<id>.v2` / `channel.<id>` / `chatroom_<id>`):
   чат, удаления, live-статусы, подарки/награды/пины — системными строками с акцентом.
7. **Twitch — бейджи и удаления** — картинки бейджей (Helix `chat/badges/*`,
   резолв по тирам сабов, дисковый кеш); `CLEARMSG` удаляет сообщение из истории.

**YouTube-модуль (`src/youtube/`):** подключение начинается с `bootstrap` —
`GET youtube.com/watch?v=<id>` или `GET /@<handle>/live` (редирект на активный
стрим), UA как у браузера, cookie `CONSENT=YES+` (EU) и `PREF=tz=`; из HTML
`ytInitialData` и `ytcfg` (`INNERTUBE_API_KEY`, `INNERTUBE_CONTEXT`) достаются
аккуратным сканом сбалансированных `{...}` с подсчётом скобок (не жадный regex).
Транспорт (`transport.rs`) поллит `POST youtubei/v1/live_chat/get_live_chat`,
пейсинг — пауза **ровно `timeoutMs`** из ответа: дедлайн сохраняется между
вызовами `next_event`, поэтому интервал не может стать быстрее. Суперчат,
стикеры и мембершип становятся системными сообщениями; пустой `continuations`
— терминальное событие `Ended` (в чате «Стрим завершён») и закрытие связи
**без** переподключения — платформа сама сказала, что стрим окончен, фабрика
не дёргается; `send` даёт `Unsupported` — MVP читает чат, без отправки.

**Надёжность (аудит 2026-12-19):** задачи связей мониторятся хабом — паника
транспорта синтезирует `Disconnected` и запускает переподключение с backoff
(±20% jitter, чтобы связи не реконнектились синхронно); временные ошибки
poll YouTube (сеть/разбор) переживаются in-place retry (паузы 1с → 2с → 4с,
бюджет 3 попытки) без «переподключено» в UI, а re-bootstrap при невалидном
continuation ограничен 3 подряд с паузой `timeoutMs` после каждого; WS-потоки Twitch
EventSub и VK стоят под watchdog'ем неактивности (90 с без кадров →
реконнект); UI-pump не блокируется на загрузке смайлов; картинки качаются с
негативным кешом (60 c → 10 мин) и лимитом тела 16 МБ; дисковый кеш
каринок чистится при старте (512 МБ, mtime LRU). При закрытии окна —
graceful shutdown (`on_app_quit`): всем связям уходит штатный disconnect
(IRC part, WS close-фреймы) с общим таймаутом 2 c; abort задач — страховка.

**Дальше по плану:** отправка сообщений и бот povlyBot — будущая фаза
авторизации (Backlog плана). Токены — файл 0600 или keyring, в логи
только маски.

## 8. Оптимизированные сборки: x86-64 v1–v4 и PGO

`[profile.release]` уже даёт thin-LTO, `codegen-units = 1`, `strip`.
Поверх — уровни микроархитектуры и PGO.

**Уровни x86-64** (`-C target-cpu=…`):

- базовый (v1) — любой 64-битный CPU; так собраны deb/rpm и основные
  артефакты релиза;
- `x86-64-v2` (~2009+, SSE4.2), `x86-64-v3` (~2013+, AVX2),
  `x86-64-v4` (~2017+, AVX-512) — бинарник уровня на CPU без нужных
  инструкций не запустится (SIGILL): в Rust-стабильном нет
  автодиспетчеризации, поэтому в релизе уровни идут отдельными
  артефактами (`linux-amd64-v3.tar.gz` и т.п., см. `docs/releases.md`);
- локальная сборка под своё железо:
  `RUSTFLAGS="-C target-cpu=native" cargo build --release`.

**PGO** (четыре шага из rustc dev guide):

1. `RUSTFLAGS="-Cprofile-generate=/tmp/pgo" cargo build --release`;
2. запустить приложение и поработать (сейчас — открытие окна + простой
   с авто-выходом; тренировочный сценарий горячих путей — план P0 в
   `docs/optimizations.md`; нужен корректный выход — в приложении есть
   `POVLY_AUTOQUIT_SECS`, см. `src/app/mod.rs`);
3. `"$(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/llvm-profdata" merge -o merged.profdata /tmp/pgo/*.profraw`
   (`rustup component add llvm-tools-preview`);
4. `RUSTFLAGS="-Cprofile-use=merged.profdata" cargo build --release`.

Флаги совместимы между собой и с LTO (PGO+v3 — просто складываются).
В CI — ручной workflow `.github/workflows/pgo.yml` (Linux, Xvfb;
артефакт `*-pgo.tar.gz`), детали — `docs/releases.md`.
Глубокий разбор оптимизаций — карта приёмов CachyOS, гейт качества
профиля, BOLT, методика замеров — `docs/optimizations.md`.

### 8.1. Локальная сборка на Windows (PowerShell)

Ровно то, что делает windows-джоба `release.yml`. Разово: Rust stable
(`x86_64-pc-windows-msvc`) + **VS Build Tools** с workload
«Разработка классических приложений на C++» (`link.exe`, Windows SDK);
для установщика — **Inno Setup 6** (`choco install innosetup`).
Больше ничего: `native-tls` на Windows = schannel (OpenSSL не нужен),
вендор с патчами подключается сам через `[patch.crates-io]`.

```powershell
# Release: crt-static как в CI — exe не требует VC Redistributable
$env:RUSTFLAGS = "-C target-feature=+crt-static"
cargo build --release
# результат: target\release\povly-stream.exe

# Вариант под свой CPU (уровни v2/v3/v4 — см. выше)
$env:RUSTFLAGS = "-C target-feature=+crt-static -C target-cpu=x86-64-v3"
cargo build --release
```

Установщик setup.exe (staging + Inno Setup — те же шаги, что в
джобе `Package (installer)`):

```powershell
$staging = "povly-stream-windows-amd64"
New-Item -ItemType Directory -Force -Path "$staging/themes" | Out-Null
Copy-Item target\release\povly-stream.exe "$staging/"
Copy-Item themes\*.json "$staging/themes/"
Copy-Item LICENSE "$staging/"

& "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" `
  "/DAppVersion=0.1.1" "/DStagingDir=$staging" "/DOutBase=$staging-setup" `
  packaging\windows\installer.iss
# результат: windows\povly-stream-windows-amd64-setup.exe
```

Нюансы: первая сборка долгая (компилируется вендорный gpui);
AppVersion передавай равным версии из `Cargo.toml`; portable-zip —
тот же staging + `Compress-Archive`; PGO локально избыточен (см. выше).

## 9. FAQ

- **Почему ERROR wgpu в консоли при старте?** Это Vulkan-загрузчик системы (битый слой `lsfg-vk`), приложение при этом работает. Чинится на стороне системы или фильтром `RUST_LOG=wgpu_hal=off`.
- **Где README?** В корне репозитория (Task 27, 2026-12-19): лендинг — что это, сборка/запуск, `RUST_LOG`, токены. Роль «как это устроено внутри» выполняют `docs/ui.md`, `docs/src-reference.md` + этот файл.
- **Почему тема не меняет акцентные элементы?** Два уровня: глобальная тема (`Theme::change`) красит компоненты, акцент — наше состояние, применяемое вручную к конкретным элементам (см. `docs/ui.md` §7).
- **Почему кнопки не перекрашиваются акцентом?** Их красит тема gpui-component; перекраска = либо собственный элемент на `div`, либо правка темы компонента (задел на будущее).
