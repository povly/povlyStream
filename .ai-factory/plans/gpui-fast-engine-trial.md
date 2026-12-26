# План: пробный переход на движок gpui-fast (Longbridge fork)

Branch: none (эксперимент — ветка от `main` при старте работ)
Created: 2026-12-22
Status: PAUSED — приостановлено (2026-12-26, решение пользователя «пока забудем»:
фокус сессии — память Linux/арены glibc). NOT STARTED, см. «Контекст решения».

## Original Request

Пользователь (2026-12-22): «На будущее оставь тоже, все равно пробовать будем,
это же хорошая оптимизация и улучшение» — про движок gpui-fast, обнаруженный
в `Cargo.lock` после обновления gpui-kit 1.0.0 → 1.1.0.

## Контекст: что такое gpui-fast

Форк GPUI от **Longbridge** (https://github.com/longbridge/gpui-fast,
Apache-2.0, ~840 звёзд): «GPUI extracted from the Zed monorepo as a standalone
workspace, **with the layout engine reworked to keep what did not change
between frames**». Главная оптимизация — инкрементальный layout: то, что не
изменилось между кадрами, не пересобирается.

Семья крейтов 0.1.24 — полный стек на замену `gpui` + `gpui_platform_*`:
ядро `gpui-fast`, платформы `-linux/-windows/-macos/-apple/-ios/-web`,
рендереры `-d3d11/-wgpu`, `-scheduler`.

**Почему он в нашем `Cargo.lock`, хотя не в сборке**: gpui-kit 1.1.0 выбирает
движок фичей `gpui-kit/gpui-fast` (включает `dep:gpui-fast`,
`dep:gpui-fast-platform`, `dep:gpui-fast-web`, форварды в
`gpui-base/gpui-fast`, `gpui-component?/gpui-fast`). Cargo резолвит все
optional-зависимости в локфайл даже невключённые — `cargo tree -i gpui-fast`
пуст даже с `--target all`. Это норма, действий не требует.

## Мотивация: два ортогональных лечения одной CPU-боли

`docs/emotes.md` §11: CPU пересобирает сцену (layout + квады) на каждый кадр;
непрерывная GIF-анимация = постоянные полные layout-проходы.

| Подход | Что делает | Статус у нас |
|--------|-----------|--------------|
| Темпирование кадров (вендор-патч `img.rs`) | Меньше **кадров** (частота гифки ~10–20/с вместо vsync) | ✅ сделано |
| Инкрементальный layout (gpui-fast) | Дешевле **каждый кадр** (не пересобирать неизменное) | ❌ не пробовали |

Подходы ортогональны и складываются: дешёвый кадр + темпирование = минимум
работы дважды. Потенциальный выигрыш виден на живом канале с множеством
гифок (главный сценарий povly-stream).

## Ключевой риск: вендор-патчи

Все 5 патчей (`vendor/patches/*.diff`) сделаны против классического стека
и при переходе требуют переноса в исходники форка (рецепт —
`docs/how-it-works.md`):

1. `gpui-img.diff` — GIF без фокуса, wake-таймер (`ImgState::wake_pending`),
   clamp задержек < 10 мс. Нетривиальный; проверить, не сделал ли форк
   собственную анимационную логику (тогда патч перепроектировать, не копировать).
2. `gpui-image_cache.diff` — LRU 96 МБ декодированных кадров. Проверить,
   оставил ли форк upstream retain-all — скорее всего да, патч нужен тем более.
3. `gpui_platform_windows-caption_press.diff` — фикс кликов шапки
   (upstream zed-industries/gpui#865 → PR #868). **Проверить, не забрал ли
   форк этот PR** — если да, патч выбрасываем.
4. `gpui_platform_linux-x11_client.diff` — refresh loop для скрытого окна.
5. `gpui_platform_linux-wayland_window.diff` — retry presentation.

Дополнительные неизвестные: свой `-scheduler` (наш код вызывает
`background_executor().timer` — контракт должен сохраниться), `-d3d11`
рендерер вместо нашего пути на Windows, поведение gpui-component 1.1.0
поверх форка.

## Tasks

### Phase 1: разведка без переключения (полдня)

- [x] Task 1: Изучить исходники форка на предмет наших зон патчей:
  `crates/gpui/src/elements/img.rs` и `image_cache.rs` форка — что изменилось
  против upstream 0.3.0 (анимация GIF, кеш картинок); платформенный
  `windows/events.rs` — есть ли фикс #868; presence/структура x11/wayland.
- [x] Task 2: Changelog/коммиты форка — совместимость с gpui-kit 1.1.0:
 Issues форка и gpui-kit на предмет «gpui-fast + gpui-component» багов.

### Phase 2: эксперимент на ветке (день)

- [ ] Task 3: Ветка `trial/gpui-fast`: `gpui-kit = { version = "1.1.0",
  features = ["gpui-fast"] }`, убрать/заглушить `[patch.crates-io]` секцию
  (вендор к классическому `gpui` не применяется к форку — это отдельные крейты).
  Сборка на Windows; зафиксировать ошибки компиляции, если API разошёлся.
- [ ] Task 4: Замеры на фиксированном сценарии (тот же канал, тот же набор
  гифок, окно активное и перекрытое): CPU (диспетчер задач, 5-мин окно),
  RAM (private working set), частота кадров гифок визуально.
  База сравнения — `main` на том же сценарии.
- [ ] Task 5: Smoke фич, завязанных на патчи: GIF в неактивном окне,
  ховер-превью смайлов, клики по шапке окна, скролл истории с гифками.

### Phase 3: решение

- [ ] Task 6: Вердикт в этот файл: выигрыш CPU/RAM, список перенесённых
  патчей, риск-заметки. Критерий перехода: CPU на сценарии ниже хотя бы на
  треть при паритете RAM и без регрессий smoke-фич. Иначе — ветка в архив,
  форк перепроверять при мажорах gpui-kit.

## Контекст решения (почему NOT STARTED)

gpui-kit получил фичу только в 1.1.0 — свежо; текущий стек обкатан месяцами
живыми стримами. Выигрыш гипотетический, цена ошибки — регрессии анимации
(главная боль прошлого: «гифки замирают», лечилось четырьмя патчами).
Возвращаться к теме — при наблюдаемой CPU-проблеме на живых каналах или при
стабилизации форка (мажор gpui-kit с фичей по умолчанию).

## Результаты разведки — Task 1 (2026-12-26, форк origin/main, крейты 0.1.x)

| Зона | Вердикт | Детали (файл:строка в форке) |
|------|---------|------------------------------|
| img.rs GIF | ПЕРЕПРОЕКТИРОВАТЬ (малый) | Гейты `is_window_active` остались: img.rs:335 (продвижение кадров), :399 (запрос следующего), сброс `last_frame_time` :352. Форк сам дал аналог нашего механизма: `fast/animated_image.rs` — wake-таймеры (`background_executor().timer` → `notify`), клэмп `MIN_FRAME_DELAY = 16ms` (наш — 10ms), дедуп через `ImgState.fast_next_frame` (img.rs:266, вызов :400-409). Переносить: только снятие двух гейтов + нашу overshoot-логику («пауза» вместо бёрста), вписывая в API `request_next_frame` |
| image_cache.rs | ПЕРЕНОС КАК ЕСТЬ | Upstream retain-all без изменений: `RetainAllImageCache` (image_cache.rs:215), бюджетов/вытеснения нет; `ImageCacheItem::get()/use_image()` и `cx.drop_image` на месте — наш LRU 96 МБ ляжет с минимальной подгонкой |
| Windows шапка | ПЕРЕНОС КАК ЕСТЬ | Фикса #868 нет: `handle_nc_mouse_down_msg` (events.rs:1175) содержит upstream-паттерн `let handled = !func(input).propagate;` (:1199); `default_prevented` в events.rs не упоминается. Наш 2-строчный патч ложится в тот же метод. Есть родственное своё: eager-активация WM_MOUSEACTIVATE (:90-98), `WindowControlArea::Drag → HTCAPTION` (:1049) |
| x11 refresh | ПЕРЕНОС КАК ЕСТЬ | `RefreshState::Hidden` жив (client.rs:116-122); `update_refresh_loop` с тем же match — снятие `PeriodicRefresh` у скрытого окна (client.rs:2007-2024). Побочные удаления токенов (:258-263, :349-357) с патчем совместимы |
| wayland retry | ЗОНА ИЗМЕНИЛАСЬ | Форк имеет развитую машину ретраев (`PresentationState`, `schedule_frame_retry`, window.rs:753-768, 1020-1029), но наша ветка `PresentationFailed + RetryAfterPresent` (window.rs:1004-1013) сознательно отдаёт темп композитору («let the compositor pace retries so an occluded window does not keep polling»). Механический перенос тривиален, но откатывает их документированное дизайн-решение. Для нас окклюдированное окно = замёрзшие GIF — решение принять при порте на ветке (Task 3) |
| scheduler | ПАТЧ НЕ НУЖЕН | `BackgroundExecutor::timer(Duration) -> Timer` сохранён (executor.rs:170, :367; trait — gpui_scheduler.rs:130), семантика как upstream («zero duration is immediately ready»); есть `now()`. Форк сам пользуется API в animated_image.rs:72. `window.refresh()` (window.rs:3097) и `cx.update_window` (gpui.rs:234) на месте |
| Масштаб | Лёгкий форк | База — официальный gpui 0.3.0 (`docs/upstream-sync.md`: official_release = 0.3.0); философия: upstream-файлы держат только маленькие хуки `crate::fast::…`, вся логика — в `src/fast/` (одна тема — один файл) → наши патчи в upstream-файлах мержатся без конфликтов. Инкрементальный layout: `fast/layout.rs` (LayoutRetention + style-фингерпринты), стек хешей `WindowLayout` в window.rs (:1584, :2799, :4399, :6301) — в img.rs не отразился, выигрыш автоматический. img.rs: 1280 строк форка против ~1240 upstream-базы (наш vendor = база + 64 строки патча); полный дифф форк↔vendor — 223 строки в 9 ханках |

## Результаты Task 2 — changelog/совместимость (2026-12-26)

**Совместимость gpui-kit 1.1.0 ⇄ форк:** точный пин `gpui-fast = "0.1.24"` (Cargo.toml gpui-kit:363) — совпадает с нашим локом. Дефолт-фичи gpui-kit: `gpui-pre, component, assets, x11, web-threads` — при включении `gpui-fast` **поверх дефолтов** линкуются ОБА движка (issue #3863 «pulls two cores»; gpui/gpui_platform стали optional в #4119, но фича gpui-pre в default осталась). Для чистого перехода в Task 3: `default-features = false` + явный список `[gpui-fast, component, assets, x11]`. Абстракция движка полная: `gpui_kit::*` ре-экспортирует `gpui_fast::*` при фиче (lib.rs:103-106), prelude — :135, `GPUI_FAST: bool` — :143; у нас 0 прямых `use gpui::` (весь код через gpui_kit, 14 файлов) → код приложения не меняется.

**Windows-манифест (закрытый #4723):** без манифеста приложение умирает ДО main с 0xC0000139 (`comctl32!TaskDialogIndirect` требует comctl32 v6 через side-by-side). С 0.12 манифест встраивает `gpui-fast-platform` через `gpui-fast-windows`; фича `windows-manifest-provided-by-host` — для хостов со своим манифестом (у нас его нет — встраивание платформой подходит; в gpui-kit фича gpui-pre включает её чтобы не дублировать).

**Каденс форка:** недельные релизы (v0.1.20 2026-11-30 → v0.1.24 2026-12-21), последний коммит 2026-12-27; PR-driven, issues почти все — PR. В v0.1.24 есть «fast: Reduce CPU work when scrolling retained lists and chat views (#275)» — прямое попадание в наш сценарий чата. Дельта v0.1.23..24: 30+ фиксов fast/windows/wgpu (VSync при закрытии окна #272, #268; macos idle #259).

**Issues gpui-kit по gpui-fast — карта рисков:**
- Закрытые (попадают в ≥0.1.23): #4723 манифест; #4880 Windows-текст не рисовался до движения окна; #4922 вид вокруг скролл-списка; #4119 двойная компиляция ядер; PR #4776 — форк починил полосу ресайза поверх кнопок шапки (gpui-fast#252, v0.1.23; gpui-kit#4598 открыто, ждёт пина).
- Открытые: #4416 попапы не держатся внутри окна (fast); #4752 text_selection перерисовка каждый кадр (CPU); #4753 MessageScroller вне scroll layer; #4754 macOS idle CPU 1.5–2% против 0.1% (не наша платформа); #4350 cached view в deferred() — stale ranges/паники Scene (репорт на gpui-pre 0.11/macOS); #3863 чужие Windows-фиксы не всплывшие (live resize, startup flash, path-texture memory, DirectWrite fast path).
- Капч-зона уточнение: форк fixing #252 — полоса HTTOP игнорировала найденную control area (handle_hit_test_msg) — ДРУГОЙ баг, не наш #865/#868 (тот про default_prevented в handle_nc_mouse_down_msg); оба требуют нашего патча и уже частично прикрыты форком.

## Refs

- Проверено 2026-12-22: `gpui 0.3.0` — последний релиз crates.io;
  вендор-патчи на месте; `gpui-fast` не в графе сборки (пустой
  `cargo tree -i gpui-fast` даже с `--target all`).
- Коммит обновления: `2f58d8f chore(deps): update lockfile — gpui-kit 1.1.0, zbus 6.8`.
- CPU-контекст: `docs/emotes.md` §10–11 (гейты анимации, темпирование).
