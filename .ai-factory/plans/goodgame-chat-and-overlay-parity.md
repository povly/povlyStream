# План: GoodGame-платформа + паритет чата приложения и оверлея + Twitch-гифки

- Дата: 2026-12-25
- Режим: full · plan_structure: classic · plan_id_format: slug
- Ветка: не создаётся (config `git.create_branches: false`) — работа на текущей ветке `main`
- Артефакт: `.ai-factory/plans/goodgame-chat-and-overlay-parity.md`

## Original Request

Сообщение 1 (запрос):

> Делай, и потом сделай настройки что есть в приложении и в редакторе внедрить, и чтобы одно и тодже было по дизайну практически. У нас почти одинаковый! вот кнопка не показывать бота нет! и вот план @aif-plan

Сообщение 2 (уточнение объёма):

> 2, все посмотри, что влияет на чат! и по дизайну пройдись! там же есть в чате реплай, а вот в обс чат, тоесть веб сокетах нет! что можем сделать?

Сообщение 3 (уточнение: смайлы GG включить в план; Twitch-гифки):

> все по рекомендации, и вот по твичу есть гифка, поизучай тоже, бывает в сообщение просто гифка!

К сообщению 3 приложен HTML-фрагмент веб-чата Twitch с 7TV (сохранён в сессии):
сообщение без текста, только GIF из Giphy — `seventv-chat-gif-container` c
`<img src="https://media3.giphy.com/media/hkqefnFjn2MWVl6xvq/giphy.gif?...">`,
`alt="[8-Bit Love GIF by PAC-MAN]"`, обычный Twitch `msg-id`. Расшифровка:
7TV-расширение рендерит гифку из URL в тексте сообщения; наш IRC-адаптер видит
только текст (ссылку). Обязательство «поизучай тоже» раскрыто в фазе D.

## Settings

- Testing: yes
- Logging: verbose
- Docs: yes

Commit strategy: incremental
Development methodology: implementation-first

## Roadmap Linkage

Milestone: "none"
Rationale: "Skipped by user"

## Requirements Reconciliation

Источники требований и их вес:

| Источник | Требования |
|---|---|
| Original Request (этот план) | GG-платформа; паритет настроек чата приложение⇄редактор оверлея (вкл. «не показывать бота»); реплай в оверлее; GG-смайлы; Twitch-гифки; дизайн панелей практически одинаков |
| `AGENTS.md` | Синхронизация дублирующихся фактов (версия/стек/структура/README⇄README.ru/лендинг); коммиты только EN (Conventional Commits, хук отклоняет кириллицу); разбиение shell-команд |
| `.ai-factory/ARCHITECTURE.md` | Направление зависимостей `ui → chat/emotes → порты → адаптеры`; `overlay` потребляет `chat`/`state`, не `ui`; новые доменные типы — в ядрах, исключение state→ui не тиражировать |
| `.ai-factory/rules/base.md` | Табы (rustfmt), tracing с тегами `[module.tag]`, thiserror в доменах, без unwrap в рабочих путях |
| Глобальные правила пользователя | Браузерные проверки — вручную пользователем; агент верифицирует тестами/сборкой. Точечные прогоны тестов |

Конфликты источников: не обнаружены. Одно уточнение архитектуры: предикат
упоминаний `is_mention_token` живёт в `ui/view_models.rs`, а понадобится
`overlay` — перенос в ядро `chat` с реэкспортом (Task C4), что соответствует
правилу «новые доменные типы — в ядрах».

Комбинации поведения (перечислены до задач, каждая покрыта верификацией):

| Измерение | Варианты | Верификация |
|---|---|---|
| Оверлей `hide_bots` | вкл/выкл × сообщение от бота/не бота × демо-строки | unit roundtrip overlay.json + вручную в превью |
| Реплай в оверлее | родитель есть / родитель удалён / не реплай | unit `from_view` (VK-фикстура) + вручную |
| `Delete` push | строка в DOM / строки нет (уже скрыта) | интеграционный WS-тест + вручную |
| Подключение GG | валидное имя / неизвестное имя / сеть недоступна | unit api (фикстуры) + вручную |
| GG-смайлы | глобальные / канальные / коллизия кода с BTTV/7TV | unit парсинга + тест словаря |
| Giphy-сообщение | `giphy.com/gifs/{id}` / `mediaN.giphy.com/media/{id}/giphy.gif` / обычный текст | unit маппинга |

Meaning preservation: PASS — задачи перефразируют запрос без изменения
обязательств: добавить GG (чтение), протянуть настройки чата приложения в
редактор оверлея с сохранением дизайна, добавить реплай/удаления/упоминания/
фильтр ботов в оверлей, GG-смайлы, гифки Twitch; тесты и документация.

## Подтверждённые факты (разведка 2026-12-25)

- GG чат v2: `wss://chat-1.goodgame.ru/chat2/`, JSON `{type, data}`, гость —
  readonly (docs: GitHub GoodGame/API, `Chat/protocol2.md`; v1 deprecated).
- Резолв имени в числовой `channel_id`: `https://goodgame.ru/api/getchannelstatus?id={key}`
  → XML `<stream_id>5</stream_id>` (живая проба: Miker → 5). `/api/4/channel/{key}` → 404.
- `ChatMessageView.reply: Option<ReplyContext>` уже существует (VK, запрос
  2026-12-24), но `OverlayMessage::from_view` его не маппит — оверлей не
  показывает реплаи.
- Сервер шлёт `OverlayPush::Delete` (Twitch CLEARMSG, Kick), но `handlePush`
  в `overlay.js` не обрабатывает `delete` — удалённые строки остаются на экране.
- `ChatPrefs.hide_bots` (chat.json, тумблер «chat-hide-bots» в настройках) —
  есть только в приложении; оверлей показывает всё.
- Регистрация emote-провайдеров: `src/app/mod.rs:95` (`providers: Vec<Arc<dyn EmoteProvider>>`).
- GG-смайлы: `https://goodgame.ru/js/minified/global.json` — `Smiles` (общие) +
  `Channel_Smiles` (по числовому id канала), поля `name/img/img_big/img_gif/donat/premium/paid`.

## Tasks

### Фаза A — GoodGame: чтение чата (адаптер + каскад)

- [x] Task A1: Ресёрч живыми пробами и докуменация протокола GG
  - Файлы: `docs/research/goodgame-chat-api.md` (по образцу `vk-live-chat-api.md`)
  - Подтвердить пробами: welcome `protocolVersion: 2` на `wss://chat-1.goodgame.ru/chat2/`;
    `join {channel_id}` гостем без auth; точный состав `message` (цвет `color` — hex
    или имя права; `user_rights`; id сообщения; смайл-коды в тексте); поведение при
    неизвестном `channel_id` (`error`); формат XML `getchannelstatus` (устойчивость,
    варианты `key_format=json`; парсить `stream_id` без новых зависимостей — ручной
    разбор тега или `quick-xml`, решить по факту); найти официального GG-бота (ник/id)
    для фильтра ботов.
  - Логи: `[research]` INFO каждой пробы (эндпоинт, статус, ключевые поля).
  - Приёмка: дока с таблицей сообщений v2, примерами кадров и решением по резолву.
- [x] Task A2: `Platform::GoodGame` в домене
  - Файлы: `src/chat/models.rs` (вариант enum, `label()` → "GoodGame", `from_label`)
  - Логи: N/A (чистая модель); тест roundtrip `label/from_label`.
  - Приёмка: `cargo test chat` зелёный.
- [x] Task A3: Модуль `src/goodgame/` — адаптер порта `ChatTransport`
  - Файлы: `src/goodgame/mod.rs` (//! док), `models.rs` (serde-модели кадров v2,
    `#[serde(tag = "type")]`; неизвестные типы — DEBUG и игнор), `api.rs`
    (`resolve_channel(key) -> channel_id`, UA как в kick/vk, таймаут 10 c,
    thiserror `GoodGameError`), `transport.rs` (`GoodGameChatTransport`:
    connect = резолв → WS → join → pump; watchdog тишины 90 c как в VK;
    `message` → `ChatEvent::Message` с автором/цветом/бейджами по `user_rights`
    (stream_moder/streamer/premium/staff) и палитре GG из A1; системные кадры
    (ban/poll/motd) → `ChatEvent::System`; `send` → `Unsupported` — фаза MVP).
  - Паттерн: `src/vk/transport.rs` (WS + watchdog), `src/kick/api.rs` (REST+UA).
  - Логи: `[gg.connect]` INFO статус/join, DEBUG события (тип кадра), ERROR обрывы,
    WARN смена контракта (неизвестный кадр) — как VK (Task 25).
  - Приёмка: фикстурные тесты кадров; мануальный коннект к живому каналу.
- [x] Task A4: Фикстуры и тесты GG
  - Файлы: `src/goodgame/fixtures/` (welcome/join/message/error по образцу kick),
    юнит-тесты маппинга (автор, цвет, бейджи, id, time, системные), тест watchdog.
  - Логи: тесты фиксируют через `tracing::capture`-паттерн проекта (если нет — assert по результату).
  - Приёмка: `cargo test goodgame`.
- [x] Task A5: UI-каскад платформы
  - Файлы: `src/ui/platforms.rs` (`ALL` → 5, `color()` — фирменный цвет GG из A1,
    `icon_path` → `icons/platform/goodgame.svg`, `placeholder()`), `locales/ru.yml` +
    `locales/en.yml` (`platform.placeholder.goodgame`: «имя канала» / "channel name"),
    `src/ui/connect.rs` (ветка фабрики `Platform::GoodGame`), новый
    `assets/icons/platform/goodgame.svg` (монохромный глиф GG в стиле соседних).
  - Логи: `[ui.connect]` DEBUG ветка фабрики (по образцу Kick/VK строк).
  - Приёмка: `cargo test` по ALL-зависимым (вкладки, карточки подключения).
- [x] Task A6: Оверлейный каскад GG
  - Файлы: `src/overlay/models.rs` (`platform_slug` → "goodgame" + тест),
    `overlay-ui/overlay/overlay.js` (`PLATFORM_COLORS.goodgame` — цвет из A5),
    `overlay-ui/overlay/overlay.css` (`.msg[data-platform='goodgame']`).
  - Логи: `[overlay.models]` DEBUG в `from_view` (уже есть).
  - Приёмка: unit `platform_slug(Platform::GoodGame) == "goodgame"`; превью GG-строки
    в редакторе (вручную пользователем).

### Фаза B — GG-смайлы (EmoteProvider)

- [x] Task B1: `Provider::GoodGame` + провайдер
  - Файлы: `src/emotes/models.rs` (вариант `GoodGame`), новый `src/emotes/goodgame.rs`
    (`global_set()` — GET `global.json` → `EmoteSet` из `Smiles`; `channel_set(key)` —
    `Channel_Smiles[stream_id]`; URL: `img`/`img_big`/`img_gif` по масштабам, gif —
    для анимированных), `src/app/mod.rs:95` (регистрация в providers).
  - Фикстура: урезанный `global.json` в тестах.
  - Логи: `[emotes.goodgame]` INFO загрузка наборов, DEBUG размеры; ошибки — WARN/ERROR.
  - Приёмка: `cargo test emotes`; смайл GG виден в чате GG-канала (вручную).
- [x] Task B2: Токенизация GG-сообщений
  - Файлы: `src/emotes/tokenize.rs` (только при необходимости — словарь уже общий),
    тест end-to-end: GG-фикстура message с кодами → сегменты Text/Emote.
  - Проверить коллизии кодов GG с BTTV/7TV/FFZ; при коллизии — приоритет набора
    GG для GG-сообщений (решение зафиксировать в докстринге).
  - Логи: `[emotes.tokenize]` DEBUG (если добавится ветка).
  - Приёмка: тест сегментации; визуально в приложении и оверлее.

### Фаза C — Паритет чата оверлея (часть B запроса)

- [x] Task C1: Фильтр ботов в оверлее («не показывать бота»)
  - Файлы: `src/overlay/models.rs` (`OverlayStyle.hide_bots: bool`, `#[serde(default)]`,
    ручной Default → false), тест roundtrip overlay.json;
    `overlay-ui/overlay/editor.html` (чекбокс в группе «Сообщения» — та же вёрстка,
    что `hide_enabled`/`demo_messages`), `editor.js` (`readStyle`/`writeStyle` +
    словари I18N ru/en: «Скрывать ботов» / "Hide bots" + тултип-подсказка как в
    `settings.chat.hide_bots_hint`), `overlay.js` (эвристика как в приложении:
    "bot" в нике без учёта регистра → строка не рендерится; `renderAll` на смене
    стиля применяет фильтр к уже показанным строкам).
  - Логи: `[overlay.page]` DEBUG количество скрытых ботов при рендере.
  - Приёмка: unit roundtrip; вручную: тумблер в редакторе скрывает/возвращает ботов
    живого чата и демо остаётся.
- [x] Task C2: Реплаи в оверлее
  - Файлы: `src/overlay/models.rs` (новый `OverlayReply { author, text, deleted,
    deleted_label, parent_id: Option<String> }`; поле `reply` в `OverlayMessage` c
    `skip_serializing_if = "Option::is_none"`; `from_view` маппит `view.reply`,
    `deleted_label` = `t!("chat.reply.deleted")` — язык приложения, паттерн highlights),
    тест `from_view` (VK-реплай, реплай с удалённым родителем, без реплая);
    `overlay-ui/overlay/overlay.js` (цитата над телом: приглушённая строка
    «@автор: текст» или `deleted_label`; клик по цитате с `parent_id` —
    `scrollIntoView` к `[data-message-id]` + подсветка-флеш как в приложении),
    `overlay-ui/overlay/overlay.css` (стили цитаты и флеша — зеркало
    `chat_panel.rs` вёрстки).
  - Логи: `[overlay.page]` DEBUG клик-скролл (parent найден/не найден).
  - Приёмка: unit-тесты; вручную VK-канал с реплаями в OBS.
- [x] Task C3: Удаления сообщений в оверлее
  - Файлы: `overlay-ui/overlay/overlay.js` (`handlePush`: case `delete` — убрать
    строку по `data-message-id` (`hideNow`) и из массива `rendered`; нет строки — noop),
    `src/overlay/server.rs` (тест: push `type=delete` доходит клиентам после
    `MessageDeleted` — расширить `ws_init_then_live_message`).
  - Логи: `[overlay.page]` DEBUG удалённых строк.
  - Приёмка: интеграционный WS-тест; вручную удалить сообщение модером на Twitch/Kick.
- [x] Task C4: Подсветка упоминаний в оверлее
  - Файлы: `src/chat/models.rs` или новый `src/chat/mentions.rs` (перенос
    `is_mention_token` из `src/ui/view_models.rs` + `pub use` для ui — реэкспорт,
    вызовы в `chat_panel`/`view_models` обновить), `src/overlay/server.rs`
    (`ServerState.mention_nicks`: Mutex<Vec<String>>; UI-pump обновляет из
    `chat_render_prefs`), `src/overlay/models.rs` (`from_view` принимает
    `&[String]`, сегменты `Text` размечает `mention: bool` по словам сегмента;
    `OverlaySegment::Text { text, mention }` с `#[serde(default)]`),
    `overlay-ui/overlay/overlay.js` (`span.mention`), `overlay.css` (акцент-цвет
    упоминания — как в приложении), тесты `from_view` (токен с @ и пунктуацией).
  - Логи: `[overlay.server]` DEBUG обновление mention_nicks.
  - Приёмка: unit; вручную сообщение с @ником своего канала в OBS.
- [x] Task C5: Дизайн-проход «редактор ⇄ настройки приложения»
  - Файлы: `overlay-ui/overlay/editor.html`/`editor.css`/`editor.js` — сверка групп
    и подписей RU/EN с секциями настроек приложения (labels, подсказки, порядок
    контролов «Сообщения»: порядок → лимит → скрывать через → боты → демо).
    Расхождения — правки; всё в той же стилистике (тёмная пластина, те же контролы).
  - Логи: не требуются (только разметка и словари i18n).
  - Приёмка: пользователь глазами сверяет обе панели (браузер — по правилам пользователь).
- [x] Task C6: Точечные тесты фазы C
  - Команда: `cargo test overlay` + `cargo test chat` + `cargo fmt` + `cargo clippy`.
  - Логи: вывод тестов в отчёте задачи.
  - Приёмка: зелёно.

### Фаза D — Twitch-гифки (7TV/Giphy)

- [x] Task D1: Ресёрч формата «сообщение-гифка»
  - Источники: исходники `SevenTV/Extension` (модуль giphy), живой лог IRC канала
    с гифкой (пользователь может прислать пример текста сообщения).
  - Ожидаемо: в тексте сообщения приходит URL Giphy (`giphy.com/gifs/{id}...` и/или
    `mediaN.giphy.com/media/{id}/giphy.gif`); зафиксировать точные шаблоны и способ
    извлечения id; direct-URL гифки `https://media.giphy.com/media/{id}/giphy.gif`.
  - Файлы: `docs/research/` (дополнить integrations-заметки или отдельный файл).
  - Логи: `[research]` INFO.
- [x] Task D2: Рендер гифок в приложении и оверлее
  - Файлы: `src/twitch/transport.rs` (детект giphy-URL в тексте → аннотация
    `NativeEmote` с direct-URL гифки, `Provider::Native` — платформенный прямой URL,
    позиции start/end по матчингу в тексте), тесты парсинга (фикстура текста →
    сегмент Emote с URL гифки).
  - Рендер менять не нужно: Emote-сегменты уже рисуются и в приложении (gif —
    вендор-патч gpui), и в оверлее (`<img>`); `safeUrl` в overlay.js пропускает
    https — giphy пройдёт.
  - Логи: `[twitch.transport]` DEBUG найденная гифка (id, позиции).
  - Приёмка: unit-тесты; вручную сообщение-гифка в чате и в OBS.

### Фаза E — Документация и синхронизация (Docs: yes → обязательный чекпоинт)

- [x] Task E1: Синхронизация фактов (правило AGENTS «изменил факт — обнови все места»)
  - Файлы: `docs/integrations.md` (секция GoodGame + giphy), `docs/src-reference.md`
    (новые файлы и изменения), `docs/app-guide.md` (новый тумблер оверлея),
    `docs/emotes.md` (GG-провайдер), `README.md`⇄`README.ru.md` (список платформ,
    если упомянут), `.ai-factory/DESCRIPTION.md` (стек/структура/5 платформ),
    `.ai-factory/ARCHITECTURE.md` (адаптеры), `AGENTS.md` (дерево, стек, точки входа),
    `packaging/website/` (grep упоминаний платформ — обновить при наличии).
  - Логи: `[docs]`.
- [x] Task E2: Финальная верификация
  - Точечные тесты затронутых модулей (goodgame, emotes, overlay, chat, twitch, ui),
    `cargo fmt`, `cargo clippy`, `cargo build`.
  - Логи: сводка результатов.
- [ ] Task E3: Коммит документации (см. Commit Plan, группа 5)

## Commit Plan

Стратегия: incremental (коммиты EN, Conventional Commits — хук
`.githooks/commit-msg` отклоняет кириллицу; перед каждым — `cargo fmt`):

1. Группа 1 (Tasks A1–A6): `feat: goodgame chat adapter (guest read-only ws)`
2. Группа 2 (Tasks B1–B2): `feat: goodgame emotes via global.json provider`
3. Группа 3 (Tasks C1–C5): `feat: overlay chat parity (bots filter, replies, deletions, mentions)`
4. Группа 4 (Tasks D1–D2): `feat: twitch giphy gif messages as native emotes`
5. Группа 5 (Tasks E1–E2): `docs: sync docs for goodgame platform and overlay parity`

## Риски и открытые вопросы

- GG API — черновик; нода `chat-1` теоретически может меняться (константа + лог
  при коннекте). Резолв-эндпоинт подтверждён пробой (XML `stream_id`), но
  закрепить поведение в A1 до написания `api.rs`.
- Цвет GG и бейджи прав — снять с их веб-клиента в A1 (иначе эвристика).
- Формат giphy-сообщения не гарантирован — D1 обязательна до D2.
- Коллизии кодов смайлов GG с BTTV/7TV — проверить тестом (B2).
- Кол-во задач: 19 (A6 + B2 + C6 + D2 + E3). Порядок: A → B → C → D → E (зависимости внутри фаз указаны).