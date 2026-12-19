# gpui-kit — справочник API и возможностей

> Цель: «не бегать» по внешним докам. Собрано 2026-12-11 из актуальной документации
> gpui-kit (Context7 `/longbridge/gpui-kit`: README, `website/docs/*`, `website/component/*`,
> `skills/gpui-kit/references/*`) и практики проекта (`src/app/mod.rs`, `docs/ui.md` §8).
> **Внимание к версиям:** справочник составлен на gpui-kit **0.13**; индексированные доки ведут ветку `main`.
> **2026-12-19:** проект мигрировал на gpui-kit **1.0.0** (вендор с патчами — `vendor/patches`); API-факты §1–13 подтверждены работающим кодом после миграции. При следующем апгрейде сверяйте отличия по docs.rs/CHANGELOG. Смежное: `docs/ui.md`
> (разбор нашего кода), `docs/how-it-works.md` (запуск/сборка).

## 1. Bootstrap: как поднимается приложение

Порядок обязателен (`src/app/mod.rs`):

```rust
application()                    // платформенный слой (Wayland/X11/Win/Mac)
    .with_assets(assets::Assets) // ресурсы: иконки Lucide и пр. — без них виджеты не найдут картинки
    .run(|cx| {
        init(cx);                // gpui_kit::component::init — ОБЯЗАТЕЛЬНО ПЕРВЫМ (реестр тем/виджетов)
        open_window(TitleBar::window_options(), cx, |_, cx| {
            cx.new(|_| BaseRender::new())   // корневой view → Entity<BaseRender>
        })
        .detach_and_log_err(cx);
    });
```

- `init(cx)`: корневой `component::init`, не `base::init` — последний не включает компоненты.
- `open_window` монтирует **Root** — слой диалогов, sheets, уведомлений, тултипов, меню.
  Один Root на окно; отдельные Root «на страницу» не делать.
- В 0.13 `open_window` возвращает `Task` (окно откроется после старта event loop) →
  только `.detach_and_log_err(cx)`; `.expect()` не скомпилируется. В примерах из `main`
  встречается `.expect(...)` — API между версиями отличается, сверяйте.
- `TitleBar::window_options()` вместо `WindowOptions::default()`: прозрачный нативный
  титлбар + перетаскивание окна отдаётся нашему `TitleBar` (client-side decorations).

## 2. Модель UI: Render / Entity / Context / Window

```rust
impl Render for BaseRender {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { ... }
}
```

- `render` вызывается **многократно** (изменение состояния, resize…). Это чистая функция
  «состояние → дерево элементов»: без сети, без `push`, без блокировок. Рисует не он — gpui.
- **Entity<T>** — «живой» указатель на состояние. Доступ только через
  `entity.read(cx)` / `entity.update(cx, |data, cx| ...)`. Изменение через `update`
  назначает перерисовку — никакого «обновить UI вручную» нет.
- `cx.new(|cx| View::new(window, cx))` создаёт entity; `cx.entity()` — handle на себя.
  В замыкания-обработчики entity передаётся **клоном** с `move`.
- `Context<T>` разыменовывается до `App` — `&mut Context<T>` передаётся туда, где ждут `&mut App`.
- **Window** — операции окна (фокус, текст инпута). Доступен только в `render` и обработчиках.
  Отсюда ленивые инпуты: `InputState::new(window, cx)` создаётся в первом render с проверкой
  `is_none()` (иначе пересоздание на каждый фрейм сбрасывает текст/фокус) — см. `docs/ui.md` §4.

## 3. События

```rust
let view = cx.entity();                  // клон для замыкания
Button::new("id").label("…")
    .on_click(move |_, window, cx| {     // (&ClickEvent, &mut Window, &mut App)
        view.update(cx, |root, cx| { root.поле = …; });
    });
```

- Сигнатуры зависят от виджета: `Button` — `(&ClickEvent, &mut Window, &mut App)`;
  `Switch` — `(&bool, &mut Window, &mut App)` (новое значение чекбокса).
- Поменял состояние через `update` → gpui сам вызовет `render`.

## 4. Async → UI (главный паттерн для сетевых транспортов)

```rust
cx.spawn(async move |this, cx| {
    let data = cx.background_spawn(async move { load_data() }).await; // CPU/IO — вне UI-потока
    this.update(cx, |state, cx| {
        state.data = data;
        cx.notify();                     // пометить: состояние изменилось
    }).ok();
})
.detach();
```

- `cx.spawn` — foreground-таск (главный поток, `AsyncApp`); `cx.background_spawn` —
  background-потоки. `Task::then` **не существует**: результат фоновой задачи
  await-ится внутри foreground-таска (пример выше).
- **Наша схема** (ARCHITECTURE.md + задачи 7–10): транспорты живут в **tokio**
  (Runtime держится живым в Composition Root). Канал `tokio::sync::mpsc` не требует
  tokio-реактора (это просто синхронизация) → UI-сторона делает
  `cx.spawn` и `.await receiver.recv()`, затем `entity.update` + `cx.notify()`.
  Никакого `.await`/`sleep` в `render`.
- Мост с legacy-фасадом `log` (gpui пишет в `log`) — через `tracing-log`
  (`src/infrastructure/logging.rs`).

## 5. Картинки: `img()` — основа рендера смайлов

```rust
img("https://cdn.7tv.app/emote/<id>/2x.webp")
    .id("emote-<id>")                    // ОБЯЗАТЕЛЬНО для loading-состояния
    .size(px(24.))
    .with_loading(|| div().child("…").into_any_element())   // placeholder после ~200 ms
    .with_fallback(|| div().child("—").into_any_element())  // при ошибке загрузки
```

- Источник — URL или локальный путь; загрузка асинхронная. Ни `with_loading`,
  ни `with_fallback` не ретраят.
- Размер: `.w(px(..))/.h(px(..))/.size(px(..))`; вписывание — `.object_fit(ObjectFit::…)`:
  `Contain` (по умолчанию) / `Cover` / `Fill` / `ScaleDown` / `None`. Ещё `.rounded(..)`,
  `.grayscale(true)`.
- Для смайлов (Task 15): URL отдаёт кеш-слой `emotes/` (локальный файл `dirs::cache_dir()`
  или CDN), размеры 1x/2x, webp/gif. Анимация GIF — кадрами, таймер смены кадров:
  поддержку анимации проверять при реализации на 0.13.

## 6. Ввод текста: `Input` / `InputState`

```rust
// создание (лениво, в render — нужен window)
self.message_input = Some(cx.new(|cx| InputState::new(window, cx).placeholder("Сообщение…")));

// в дереве
Input::new(self.message_input.as_ref().unwrap())

// чтение
let text = input.read(cx).value().trim().to_string();  // .content() — текст + референсы

// установка/очистка (чистит undo, НЕ шлёт InputEvent::Change)
input.update(cx, |state, cx| state.set_value("", window, cx));
```

## 7. Тема

```rust
Theme::change(ThemeMode::Dark, None, cx);      // светлая/тёмная
Theme::update(cx, |theme| theme.radius = px(8.)); // правка полей: держит colors/tokens/Base синхронно
let primary = cx.theme().primary;              // трейт ActiveTheme (use gpui_kit::component::ActiveTheme as _)
```

- Цвета брать только через `cx.theme()` — никаких захардкоженных фонов.
- Локальный hex: `rgb(0xRRGGBB)`; полупрозрачность — `.opacity(0.5)` на элементе.
- Акцентные цвета — наша надстройка (`ui/theme.rs`), применяется вручную к своим элементам:
  тема gpui-component primary «на лету» простой ручкой не меняет (см. `docs/ui.md` §7).

## 8. Скролл и длинные списки

- Скролл: `div().id("messages").overflow_y_scroll()` — **`.id(...)` обязателен**,
  иначе скролл не привяжется к элементу.
- Для длинных чатов смотрим виртуализацию из ядра gpui (`uniform_list` — наличие/сигнатуру
  в 0.13 проверить при реализации Task 10; если недоступна — окно-фильтр последних N сообщений).

## 9. TitleBar

- `TitleBar::window_options()` — опции окна под клиентский титлбар.
- Сам `TitleBar` рендерится первым элементом корневого flex_col.

## 10. Состав gpui-kit

- `gpui_kit::*` — всё ядро gpui (`div`, `px`, `rgb`, `Entity`, `Render`, `img`, …).
- `gpui_kit::component` — 75+ виджетов: `button::{Button, ButtonVariants}`, `label::Label`,
  `input::{Input, InputState}`, `switch`, `TitleBar`, `Theme`, `ActiveTheme`, dock, таблицы…
  Точный список/сигнатуры — docs.rs `gpui-kit/0.13.0` → `gpui_kit::component`.
- `gpui_kit::assets` — встроенные ресурсы (`assets::Assets`).
- Инициализация: компонентный `component::init` (не `base::init`).

## 11. Грабли проекта (проверено на 0.13)

- `.expect()` на `open_window` не компилируется — метод возвращает `Task`; только
  `.detach_and_log_err(cx)`.
- `.id(...)` обязателен для `overflow_y_scroll` (и для loading-состояния `img`).
- `render` чистый: никаких push/сети/`println` на каждый фрейм.
- Замыкания во view — всегда `move` + клон `Entity`.
- `window` доступен только в render и обработчиках — всё, что требует окна
  (фокус, текст инпута), делается в этих двух местах.
- Секреты в полях `InputState` (будущие токены) никогда не логировать.
- Linux: без `DISPLAY`/`Wayland` окно не откроется; `ERROR wgpu_hal::vulkan` в консоли —
  диагностика системного Vulkan (слой lsfg-vk), не ошибка приложения (`docs/how-it-works.md` §8).

## 12. Уведомления (toast, справа сверху) — проверено в коде 2026-12-11

```rust
use gpui_kit::component::{
    notification::{Notification, NotificationType},
    WindowExt,
};

// Краткая форма: (тип, текст); типы: Info / Success / Warning / Error
window.push_notification((NotificationType::Success, "Подключено: Twitch#povly"), cx);

// Полный билдер
Notification::new()
    .title("Соединение потеряно")
    .message("Переподключаемся…")
    .with_type(NotificationType::Error)
    .autohide(false)                     // default true (5 с)
    .placement(Anchor::TopRight);        // default TopRight; use gpui_kit::Anchor
```

- Рендерятся слоем `Root` — `open_window` монтирует его сам; отдельный Root не создавать.
- Отправка — метод окна: `window.push_notification(note, cx)` (trait `WindowExt`).
- Из async-задачи (pump) окна нет: держим `AnyWindowHandle` (`window.window_handle()`
  в момент создания view) и в `cx.update_window(handle, |_, window, cx| { … })`.
- Импорт в 0.13: `gpui_kit::component::{notification::{…}, WindowExt}` —
  модуль `component::title_bar` приватный, но `TitleBar` реэкспортится из `component::`.

## 13. TitleBar (контролы окна: закрыть/растянуть) — проверено в коде 2026-12-11

```rust
TitleBar::new().child(Label::new("povly-stream"))   // первым элементом корневого flex_col
```

- `TitleBar::window_options()` в `open_window` — опции окна под клиентский титлбар
  (прозрачный нативный, drag отдаётся компоненту).
- Контролы (minimize/maximize/close) рисуются автоматически справа: Windows — через
  `window_control_area` (клики обрабатывает ОС), Linux — кнопки сами: minimize/maximize,
  close — `on_close_window` или `window.remove_window()`.
- Бар сам является drag-областью — произвольные `child` остаются перетаскиваемыми.
- `TitleBar::window_controls(false)` — если рисуем свои кнопки в баре.

## Источники

- Context7 `/longbridge/gpui-kit`: `README.md`, `website/docs/getting-started.md`,
  `website/docs/image.md`, `website/component/image.md`, `website/component/input.md`,
  `website/component/theme.md`, `skills/gpui-kit/references/usage.md`,
  `skills/gpui-kit/references/gpui/async.md`, `skills/gpui-kit/references/gpui/entity-patterns.md`
  (актуальная документация main, 2026-12-11).
- Наш код: `src/app/mod.rs`, `src/main.rs`, `src/infrastructure/logging.rs`.
- Проектные заметки: `docs/ui.md` §2–§9, `docs/how-it-works.md` §1–§3.
