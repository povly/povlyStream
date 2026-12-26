# Аудит кода: сводный план оптимизаций (2026-12-26)

> Пять параллельных ревизий всех 64 файлов src/ (~29k строк) + веб-ресёрч
> (`optimization-roundup-2026-12.md`). Каждая находка: file:line, суть,
> фикс. Приоритеты: P0 баги корректности/безопасности → P1 горячие пути →
> P2 надёжность → P3 дедуп/централизация → P4 размер/память.

## P0 — Баги корректности и безопасности (чинить первым)

### B1. Паника YouTube на кириллице — youtube/transport.rs:373
`content.truncate(chars_count)` — truncate принимает БАЙТЫ, подаётся число
СИМВОЛОВ. Не-ASCII контент → срез внутрь многобайтового символа → паника
«byte index is not a char boundary» в tokio-задаче → обрыв канала.
Фикс: `let mark = content.len()` перед `push_str`, `truncate(mark)` в ветке ошибки.

### B2. Kick: потеря остатка батч-кадра — kick/transport.rs:1348
Насос при первом Pub-событии делает `return Pump::Event` — остальные
сообщения кадра выбрасываются. Батчи растут с частотой чата → потери.
Фикс: остаток дозаписать в `state.pending` (механизм есть, drain :1285).

### B3. VK: handshake без таймаута — vk/transport.rs:482
`stream.next().await` без timeout; в hub.rs:375 таймаута на connect тоже нет.
Молчащий сервер = вечное «подключается…», реконнект не срабатывает.
Фикс: `timeout(15 c)` по образцу kick (HANDSHAKE_FRAME_TIMEOUT).

### B4. VK: дроп сообщений до ack — vk/transport.rs:476-515
Кадры чата между subscribe и ответом теряются («кадр до нужного ответа»).
Фикс: буфер VecDeque<Value> + раздать после подписки (образец — kick).

### B5. Апдейтер: молчаливый пропуск checksums — infrastructure/updater.rs:231-237
`if let Ok(response)` + `if let Ok(text)`: сетевая ошибка/5xx при получении
checksums.txt → установщик запускается НЕПРОВЕРЕННЫМ.
Фикс: 404 — штатный пропуск, прочие ошибки — bail/warn.
Рядом: артефакт целиком в памяти (:219 — стримить чанками); нет отката
при провале fs::copy (:315-330 — rollback .old → exe).

### B6. Emotes: утечка in_flight — emotes/images.rs:139-141
Паника/отмена задачи между request() и mark_done/mark_failed → URL
остаётся в HashSet навсегда → вечный скелетон, загрузка не повторяется.
Фикс: RAII-guard со снятием в Drop.

### B7. YouTube: нет дедупликации после re-bootstrap — youtube/transport.rs:641-649
Начальный continuation отдаёт историю, пересекающуюся с уже выданной.
`with_id(text.id)` (:398) есть, потребитель дедупа — нет.
Фикс: кольцевой seen-set на 500–1000 id в Connected.

### B8. Twitch EventSub: закрытый приёмник не завершает сессию — eventsub.rs:535-537
Вопреки doc-комментарию (:500): debug-лог и чтение дальше → мёртвая
WS-сессия с живыми подписками. Фикс: return при events.send().is_err().

### B9. WS-connect без таймаутов — twitch/eventsub.rs:396, goodgame/transport.rs:292,
twitch/badges_catalog.rs:167 (reqwest::get без таймаута вообще).
DNS/TLS-зависание → подвисание без backoff-тика. Фикс: timeout(15 c).

### B10. GG: расщепление канала у pending-сообщений — goodgame/transport.rs:257 vs 570
Хендшейк маппится с key (ввод пользователя), дальше — с каноническим
channel_key. Регистр/нормализация ввода → строки уйдут в другой канал
вкладок/фильтров. Фикс: ремап pending после success_join.

## P1 — Горячие пути (рендер × 60 fps, каждое сообщение)

### H1. chat_render_prefs() на КАЖДУЮ строку на КАЖДЫЙ кадр
ui/views/chat_panel.rs:368 → ui/preferences.rs:133: клон логинов + sort()
= ~1800 аллокаций/с при 30 строках. Фикс: снять один раз на кадр в
BaseRender::render, передавать по ссылке.

### H2. path.exists() (stat) на каждый смайл/бейдж на каждый кадр
emotes/images.rs:161 (вызовы chat_panel.rs:894, 1320) + вставка String-ключа
в in_flight даже при попадании (:176). Два агента сошлись независимо.
Фикс: кеш известных путей + contains-проверка. Подтверждено ревизией ui.

### H3. visible_indices собирается дважды на кадр
ui/main.rs:568 ради .len() (Vec на 3000 элементов выбрасывается) +
chat_panel.rs:92 повторно. Фикс: один раз, Rc<Vec<usize>> вниз.

### H4. Токенизатор (сверх docs/optimizations.md §P3)
- emotes/tokenize.rs:108 — проверку левой границы слова ДО перебора длин
  (большинство позиций отсеется бесплатно);
- битмаска существующих длин кодов — пропуск невозможных длин;
- tokenize.rs:115 — emote.clone() (глубокий: id, code, BTreeMap×3) на каждый
  смайл → HashMap<String, Arc<Emote>>;
- tokenize.rs:184/205/217 — двойной collect chars → segment_chars(&[char]);
- tokenize.rs:240 — нативные Twitch-Emote пересобираются на каждое вхождение
  (3× format! CDN) → кеш HashMap<id, Arc<Emote>>;
- aho-corasick УЖЕ в Cargo.lock (транзитивно) — прямая зависимость почти
  бесплатно, O(n) вместо O(n·max_len), семантика через пост-проверку границ.

### H5. Оверлей работает при нуле подписчиков
overlay/server.rs:193-206 — from_view (клоны строк, split_mention, локали)
и :384 serde_json::to_string per-client даже без WS-страниц.
Фикс: гвард receiver_count() > 0; сериализовать один раз, бродкастить Arc<str>.

### H6. Хаб: send блокирует команды — chat/hub.rs:474, 490
Полный канал (256) → задача связи висит на отправке события, Disconnect/
shutdown ждут таймаута. Фикс: try_send + warn-дроп.

### H7. Мелкие аллокации рендера (пачка)
- view_models.rs:132 — 2× to_lowercase() на сообщение на кадр (фильтр ботов)
  → allocation-free сравнение;
- state.rs:581-614 — apply клонирует ~6–8 (badges.clone, to_vec) → по значению
  с move;
- chat_panel.rs:250 — hex-парс + 6× powf на строку на кадр → готовый Hsla в
  сообщении;
- chat_panel.rs:1190 — space_width на каждую строку → один раз на кадр;
- chat_panel.rs:597-729 — split_links + format!-id + to_owned на кадр →
  предрасчёт при apply (поэтапно);
- main.rs:818 — format!-id вкладок → статические &'static str;
- locale.rs:31 — locale().to_string() на кадр → &'static str;
- twitch/transport.rs:335 — to_ascii_lowercase всей строки на каждый PRIVMSG
  до проверки на giphy → дешёвый префильтр;
- goodgame/transport.rs:559 — 2 клона key на каждый WS-кадр → лениво в ветках;
- kick/transport.rs:1338 — debug-превью (chars().take(160).collect())
  вычисляется безусловно → гейт tracing::enabled!;
- chat_panel.rs:1392 — badge_cache_id (split+uuid+FNV) на каждый бейдж на
  кадр → считать при создании.

## P2 — Надёжность

- Неатомарная запись конфигов: locale.rs:89, connections.rs:106,
  preferences.rs:91, theme.rs:273, overlay/prefs.rs:76, logging.rs:245,
  presets.rs:199, server.rs:675, updater.rs:225 → tmp+rename единым хелпером.
- state.rs:151,507 — suspicious HashMap без cap (два агента сошлись) —
  единственная неограниченная коллекция → cap ~1000.
- GG: проглоченная ошибка send(Pong) → 90 c «зомби» (transport.rs:604) →
  Err → connected=None.
- theme.rs:66-81 — watch_dir перезаписывает theme.json на каждое касание.
- overlay server.rs:86 — overlay.json перезаписывается при каждом старте.
- settings.rs:808,841 — установка обновления после закрытия окна сама
  закрывает приложение (без подтверждения).
- logging.rs:108 — is_enabled() читает файл при каждом вызове → AtomicBool.
- logging.rs:130 — save_logs() никогда не чистит старое → ротация.
- emotes/images.rs:367 — запись гифки до 16 МБ синхронно в async →
  spawn_blocking/tokio::fs.
- bttv/ffz/7tv: загрузка наборов без ретраев (пров. выпадает из словаря
  при рваной сети) — переиспользовать retry-паттерн download.
- user_card.rs:233 — карточка зрителя не подписана на state: история не
  обновляется, пока открыта (решить: снапшот или observe).

## P3 — Дедуп/централизация

ЧАСТИЧНО СДЕЛАНО (не закоммичено): infrastructure/paths.rs (APP_ID,
config/cache/data_dir) + infrastructure/http.rs (APP_USER_AGENT,
REQUEST_TIMEOUT, client_builder(), BROWSER_UA) + 23 замены path-литералов
и app_id. НЕ прогнан cargo check.

Осталось:
- client_builder(): app/mod.rs:147, twitch/helix.rs:334, youtube/transport.rs:149,
  goodgame/api.rs:44, kick/realtime.rs:242, vk/transport.rs:117, bttv/ffz/seventv/gg new();
- BROWSER_UA: kick/api.rs:20, youtube/bootstrap.rs:24, goodgame/api.rs:17,
  goodgame/transport.rs:41 → re-export; vk/transport.rs:43 (X11-UA!) —
  задокументировать или унифицировать после пробы;
- emotes: fetch_json/fetch_json_optional ×3 файла (~180 строк) → http_util
  (+ переиспользовать retry-паттерн);
- kick curl-хвост ×3 (api.rs:172 не использует собственный get_status_body:318,
  realtime.rs:379) → curl_get/curl_post; TTL-кеш channel_ids (~10 мин) →
  −1 curl на реконнект;
- kick ack-цикл ×4 (transport.rs:843/878/1019/1141) → subscribe_lenient
  (live-фид — копия), счётчик команд вместо ручных +1/+2;
- конфиг read/write ×10+ → infrastructure::config (read_json/write_json_atomic);
- locale-toggle кнопка ×3 (main/settings/connect) → locale::locale_toggle_button();
- refresh всех окон ×4 → хелпер; open_in_browser(releases) ×6 в settings.rs
  → updater::open_releases_page();
- connect.rs:192-366 — ветки Online/Connecting дублируют ~60 строк ожидания;
- HELIX_BASE ×2 (helix.rs:31, eventsub.rs:56); watchdog-хелпер GG↔EventSub;
- bttv/ffz/7tv/gg fetch_json и mod.rs:29/66 — см. выше;
- vk: двойной рендер v8-блоков (999 vs 1136) → render_v8_blocks.

Ди-ай-ди общий клиент: kick/vk/goodgame/youtube строят свой Client на каждый
реконнект → новые пулы/TLS-сессии; vk with_client уже написан (dead_code).
HttpGlobal в Composition Root → фабрики передают клон. Kick: TlsConnector::new()
на каждый connect (:973) → кешируемый.

## P4 — Размер бинаря / память (из optimization-roundup-2026-12.md)

- S1 TLS-провайдер aws-lc-rs → ring (−3–4 МБ, ОДИН провайдер
  в бинаре — ring не слинкован; reqwest rustls-no-provider + rustls
  default-features=false features=["ring",...] + install_default());
  S2/S3 СНЯТЫ: дубликат reqwest 0.12 и quinn — wasm-only записи в lock,
  в десктопный бинарь не попадают (cargo tree --target linux: «nothing
  to print»); 
- M1 tokio worker_threads clamp(2..4) + env-override (сейчас = ядрам);
- M2 mimalloc за feature-флагом (эксперимент, Zed-паттерн);
- M3 бюджеты кешей в настройки + живые RSS-цифры в диагностику;
- M4 malloc_trim по таймеру (Linux);
- НЕ делать: UPX (AV false positives), panic=abort (ломает catch_unwind
  hub.rs:275), musl-static (fontconfig/X11).

## Память структуры (добор)

- EmoteCache::get — глубокий клон EmoteSet (сотни Emote) при попадании в память
  (cache.rs:144) → Arc<EmoteSet>;
- Emote { String, String, BTreeMap } → Box<str>/Arc<str> + массив;
- ChatMessageView хранит text + Text-сегменты (2× текст истории, state.rs:52-70)
  → осознанно или Arc<[MessageSegment]>;
- resolve_history_badges пересчитывает всю историю на каждый set_*_badges
  (state.rs:355-379) → фильтр по channel_id набора.

## Мёртвый код (безопасные удаления)

HelixClient::new (helix.rs:332, прод идёт через with_client), GoodGameChatTransport::with_api
(gg-тесты не используют), Default for SettingsView (settings.rs:56), Emote-модели
find()/scales()/is_empty() (models.rs:225-268), задвоенный #[cfg(test)]
(kick/transport.rs:1601), doc-дубль message_body (chat_panel.rs:576), tooltip-парсинг
youtube (models.rs:281 — разбирается и никогда не читается), _image_url_1x/4x
без #[serde(default)] (helix.rs:282 — хрупкость + лишние аллокации).

## UX-заметки (решить отдельно)

- Время в чате всегда UTC (state.rs:82) — у стримера не местное;
- EventSub/backoff-пороги разсинхронизированы (kick 40 c vs vk 90 c).

## Порядок работ (предложение)

1. B1–B10 (баги) — каждый с тестом на фикстурах;
2. H1–H3 + H5 (дешёвые, максимальный эффект на кадр);
3. P3-доб централизации (продолжение начатого) + cargo check;
4. H4 (токенизатор) — после bench-харнесса из docs/optimizations.md §P1.1;
5. P2 (надёжность) пачкой;
6. S1/S2 + M1 (размер/память) — с замерами size/heaptrack до-после;
7. M2/M4 — эксперименты с A/B.

Замеры: до/после на одном железе, одна переменная за раз (методика §7
optimizations.md). Ожидание: рендер-кадр — минус десятки аллокаций;
бинарь 47 → ~39–42 МБ; RSS на Windows −10–25%.


---

# Приложение (2026-12-26, вечер)

## А. Что значит «на каждый кадр» — пояснение

GUI работает как видео: окно перерисовывается много раз в секунду (60–144
кадров/с). Один кадр = один вызов render(): он заново СТРОИТ описание
интерфейса (div()...child(...)), прошлый кадр выбрасывается. Даже без
изменений код построения выполняется снова. У нас кадры идут непрерывно —
GIF-смайлы анимируются (vendor-патч gpui держит их живыми).

Стоимость находок умножается дважды: элементы × кадры.
- `chat_render_prefs()` из ревизии ui: 30 видимых сообщений × клон логинов
  + sort() × 60 кадров/с = ~1800 аллокаций/с ради неизменного списка.
- `path.exists()` из ревизии emotes: 20 смайлов × 60 fps = ~1200 stat-сисколлов
  в секунду к ОС.

Правило: не вычислять в цикле то, что одинаково для итераций.
- «Снять один раз на кадр»: посчитать в начале render, передать ссылкой
  (1800 → 60 раз/с).
- Ещё лучше «предрасчёт при поступлении»: цвет ника/сплит ссылок/цитата
  вычисляются один раз при приходе сообщения, кадры читают готовое.
  Цена = 1 раз на сообщение вместо тысяч за жизнь на экране.

Именно поэтому рендер-находки выше остальных: постоянный фоновый жор CPU,
конкурирующий с OBS и игрой на машине стримера.

## Б. gpui-kit 1.1.0: как устроен (манифесты + gpui-kit.com)

Архитектура: крейт `gpui-kit` — тонкий фасад (src/lib.rs + driver/ + test/)
над workspace-семьёй: gpui-base (примитивы), gpui-component 0.13
(75+ компонентов), gpui-kit-assets 1.1 (иконки), gpui-pre-* (веб-шимы).

Features (default = gpui-pre, component, assets, x11, web-threads):
- `assets` — дефолтный набор иконок gpui-component (мы используем через
  AllAssets — полный каталог Lucide, 1830 иконки; наш assets.rs делегирует);
- `tree-sitter` / `syntect` — подсветка кода (МБ), по умолчанию ВЫКЛ —
  нам не нужно, ничего не тащит;
- `speech`, `decimal`, `inspector`, `hot-reload` — выключены;
- `driver` — UI-автотесты (управление окном/скриншоты, только debug,
  GPUI_KIT_DRIVER) — задел на будущее QA;
- `profiler` — frame-инструментация, opt-in — пригодится для perf-работ;
- `web-threads` — wasm-специфика, на десктопе безвредна.

Из коробки мы УЖЕ используем: init(cx), TitleBar, Theme/ThemeRegistry/
ThemeMode/ActiveTheme (темы кита), Icon, Label, Tooltip, NotificationType,
Input, ScrollableElement, MessageScroller/MessageScrollerState —
виртуализация чата построена на компоненте кита.

Есть и не используется (и не надо без задачи): DataTable, DockArea,
кодовый редактор (rope/tree-sitter/LSP), speech.

Дока (gpui-kit.com): «75+ components and primitives, WebAssembly,
accessibility, UI integration testing, data tables, docking, charts…».
AccessKit-доступность вшита в interaction layer (accesskit присутствует
в нашем lock — она и тянулась).

## В. Другие пакеты: манифесты × наше использование

- **twitch-irc 6.2.0** — default = transport-tcp + transport-tcp-native-tls
  (Windows → schannel, Linux → динамический OpenSSL). reqwest у него
  OPTIONAL (только фичи refreshing-token-*/…, мы не включаем) → twitch-irc
  НЕ тянет reqwest вообще. chrono — без default-features (без clock/serde).
  Тримить нечего.
- **tokio** — наши фичи rt-multi-thread/macros/sync/time/process; process
  нужен (kick tokio::process), net/io-util приходят через
  tungstenite/twitch-irc (feature-unification), fs/signal не используем
  и не включены. macros включён и twitch-irc — трим наших фич ничего
  не уберёт.
- **reqwest 0.13.5** — единственный HTTP-клиент бинаре; фичи json + rustls
  (= aws-lc-rs + platform-verifier). См. S1 про ring.
- **axum 0.8** — можно урезать default-features (form/matched-path/
  original-uri/tower-log/tracing не используем; нужны http1/json/query/
  tokio/ws). Выигрыш минорный.
- **gpui-component 0.13** — default = gpui-pre only; syntect/tree-sitter/
  speech выключены → лишнего нет.
- **gpui_http_client 0.3** — тонкий мост, url/serde_urlencoded перекрываются
  со стеком reqwest.

Итог по зависимостям: единственный значимый трим — S1 (ring вместо
aws-lc-rs). Остальное — косметика. Мой ранний тезис «брать у gpui-kit
вместо своих пакетов» не применим: кит — UI-слой, HTTP/TLS/чат-крейтов он
не даёт; иконки и компоненты мы уже берём у него.

Метод-фикс: первый проход читал target-agnostic Cargo.lock (union всех
целей, включая wasm gpui-kit) — это дало ложные S2/S3. Исправлено
проверкой `cargo tree --target x86_64-unknown-linux-gnu -e normal -i`.
