# Оптимизации сборок: глубокий разбор и план внедрения

> Источник идей — годовой отчёт CachyOS о PGO/LTO-оптимизациях пакетов
> (Valkey +26%, nginx +16%, jq +44%, lz4-регрессия −21% на v3 и т.д.).
> Мы уже делаем часть этого: матрица x86-64 v1–v4, thin-LTO +
> `codegen-units = 1`, PGO-workflow. Документ отвечает на вопрос «что из
> практики CachyOS применимо к povly-stream» и фиксирует план (P0–P3).
> Соседние доки: `docs/releases.md` (артефакты релиза),
> `docs/how-it-works.md` §8 (локальные сборки), `docs/emotes.md`
> (рантайм-оптимизации рендера).

## 1. Инвентарь: что уже включено

| Механизм | Где живёт | Состояние |
|----------|-----------|-----------|
| `[profile.release]`: `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"` | `Cargo.toml` | ✅ постоянно |
| Уровни x86-64 v1–v4 (`-C target-cpu=x86-64-vN`), Linux + Windows | `.github/workflows/release.yml`, `docs/releases.md` | ✅ по тегу |
| macOS `-C target-cpu=apple-m1` | `release.yml` | ✅ по тегу |
| Windows статический CRT (`+crt-static`) | `release.yml` | ✅ exe без VC Redist |
| PGO Linux: instrumented → Xvfb-прогон → merge → profile-use | `.github/workflows/pgo.yml` | ⚠️ работает, но тренировка слабая (§3) |
| Авто-выход для headless-прогонов `POVLY_AUTOQUIT_SECS` | `src/app/mod.rs` | ✅ |
| Рантайм: LRU-кеш картинок (96 МБ), GIF-таймеры по wall-clock, фикс-ветки refresh-лупа | `vendor/patches/`, `docs/emotes.md` | ✅ замерено |

Итого: «скелет» как у CachyOS уже стоит. Разрыв — в **качестве
тренировки PGO** и в **отсутствии измерений** (нет бенчей → любую
оптимизацию нечем подтвердить).

## 2. Главные уроки CachyOS (применительно к нам)

1. **«What we run matters».** Git тренируют на дереве с ~70 000 файлов —
   компилятор видит именно те пути, которые греются у пользователя.
   У нас то же самое: профиль должен набираться на токенизации смайлов,
   потоке сообщений и рендере, а не на простое окна.
2. **Честные сравнения.** PCRE2 меряли на одинаковых Clang и LTO в обеих
   сборках, на одном железе (Ryzen 9 9950X), в cycles/op. Правило: одна
   изменяемая переменная за раз, иначе число ничего не значит.
3. **Per-workload таблица важнее geomean.** `lz4 -d` на v3 стал на 21%
   *медленнее* из-за векторизации XXH32 при общем среднем «в плюсе».
   Значит: каждый workload в отчёте отдельно, регрессия в одном —
   сигнал, даже если geomean зелёный.
4. **Один профиль обслуживает несколько целевых сборок.** CachyOS
   тренирует v3-пакеты на AVX-512-машинах: профиль не кодирует CPU
   хоста. У нас то же следствие (§5.2): один Xvfb-прогон → артефакты
   base/v2/v3/v4 с PGO.
5. **Качество профиля гейтится.** LLVM-сборки принимают профиль, только
   если ≥90% записанных indirect call разыменовываются. Нам нужен свой
   аналог — простой CI-гейт (§5.3).
6. **Малые branchy-инструменты выигрывают больше всех** (jq +44%,
   gawk +10%): icache + инлайнинг + предсказание ветвлений. Ближайшие
   аналоги у нас — токенизатор смайлов и старт приложения.
7. **Детерминизм тренировки** (урок «стабильные адреса функций LLVM»):
   без сети и рандома — фиксированные фикстуры, фиксированные объёмы.
   Недетерминированный прогон размывает профиль.

## 3. Критическая находка (2026-12-24): тренировочный workload не существует

Комментарий `pgo.yml` обещает: «демо-чат `AppState::with_demo()`
прокатывает рендер и токенизацию». Проверка `grep -rn with_demo src/` —
**такой функции нет**. Реальный прогон сейчас: окно открыто → 60 с
простоя → авто-выход. Профиль покрывает старт (шрифты, темы, executor,
чек обновления), но не горячие пути: `emotes::tokenize`, чат-пайплайн,
рендер сообщений, GIF-анимацию, WS-оверлей.

Следствие: текущая PGO-сборка ускоряет в основном старт; заявленный
«рендер и токенизация» в профиль не попадают. Это надо чинить до любых
дальнейших экспериментов (P0).

## 4. Карта применимости приёмов CachyOS

| Приём CachyOS | Наш статус | Действие |
|---------------|-----------|----------|
| PGO пакетов (Valkey/nginx/…) | `pgo.yml`, Linux only | P0: тренировочный сценарий; P1: Windows/macOS |
| PGO + ThinLTO вместе | уже: `lto = "thin"` в профиле применяется к обоим шагам | — |
| Реалистичная тренировка (Git 70k файлов) | отсутствует (§3) | **P0.1** |
| Один тренировочный прогон на все уровни vN (AVX2-training) | не используется | **P0.2** (IR-профиль не зависит от `target-cpu`) |
| Гейт качества профиля (90% indirect calls) | нет | **P0.3** |
| Профиль переживает этапы сборки (PHP) | профиль свежий на каждый тег — уже правильно | — |
| Корректное подключение профиля (фиксы Zsh/xz/zstd) | `-Cprofile-use` в RUSTFLAGS финального шага — ок | — |
| Детерминизм тренировки | авто-выход есть, сценария нет | **P0.1** (принцип: без сети, фикстуры, фиксированный seed) |
| Регресс-ловушки per-workload (lz4/XXH32) | бенчей нет | **P1.1** |
| Метрика старта (fish +9.4% startup) | нет | **P1.2** |
| Clang vs GCC (SVT-AV1 +5–7%) | Rust-код всегда LLVM; GCC влияет только на C-зависимости (OpenSSL в native-tls) | низкий приоритет |
| Статический libpython (+7.9%) | аналог — `crt-static` (Windows, есть); полный musl-static несовместим с fontconfig/X11 gpui | не применимо |
| BOLT-постлинковка (так собирают сам rustc) | нет | **P2.1** (эксперимент) |
| Сжатие артефактов/скорость инструментов | артефакты tar.gz | **P2.2** (tar.zst, аккуратно с каналами) |
| Серверные cycles-per-request (Valkey/nginx) | daemon-цикла такого масштаба нет; ближайший — WS-оверлей axum | покрывается тренировкой (P0.1) |

## 5. Дорожная карта

### P0 — достоверность PGO (без этого всё остальное — полумеры)

#### P0.1 Тренировочный сценарий

Ветка в `src/app/mod.rs` рядом с `POVLY_AUTOQUIT_SECS`:
`POVLY_TRAIN_SECS=N` — headless-прогон, который **действительно греет
горячие пути**, после чего штатный авто-выход:

```rust
// Эскиз (P0): словарь из фикстур провайдеров + сгенерированный корпус.
let dict = EmoteDictionary::from_sets(&fixture_sets()); // BTTV/7TV/FFZ фикстуры
for msg in corpus(20_000) { // en/ru/эмодзи/спам/упоминания, фикс. seed
    let _ = segment_with_native(&dict, &msg, &native_fixtures());
}
// Плюс: подать пачку сообщений в AppState и дать окну отрендерить
// и проскроллить (Xvfb). Плюс: прокатить WS-фид оверлея (axum),
// чтобы tokio/axum-пути тоже попали в профиль.
```

Принципы: **без сети** (фикстуры из репозитория — `src/kick/fixtures`,
`src/youtube/fixtures`, тесты `src/emotes/tests`), фиксированный seed,
фиксированные объёмы. Словарь реалистичного размера (тысячи кодов) —
иначе словарный хит-паттерн не тот, что в бою.

#### P0.2 Один тренинг → все уровни x86-64

IR-PGO-профиль хранится на уровне функций и весов ветвлений и не
кодирует целевую архитектуру — его можно переиспользовать для сборок
с другим `-C target-cpu` (ограничения: другой тулчейн/ОС — отдельный
тренинг; мажорный апдейт LLVM может потребовать свежий профиль).
Поэтому `pgo.yml` расширяется так: инструментированная сборка и прогон —
**один раз**, дальше цикл:

```bash
for extra in "" "-C target-cpu=x86-64-v2" "-C target-cpu=x86-64-v3" "-C target-cpu=x86-64-v4"; do
  RUSTFLAGS="-Cprofile-use=/tmp/pgo-data/merged.profdata $extra" \
    cargo build --release --target x86_64-unknown-linux-gnu
  # package povly-stream-linux-amd64[-vN]-pgo
done
```

Стоимость — только финальные сборки; Windows и macOS тренируются
отдельными джобами (другая платформа/линковка).

#### P0.3 Гейт качества профиля

Аналог «90% indirect calls» CachyOS — простой и дешёвый:

```bash
test "$(ls /tmp/pgo-data/*.profraw | wc -l)" -ge 1 || exit 1
test "$(stat -c%s /tmp/pgo-data/merged.profdata)" -gt 1000000 || exit 1
# горячие функции обязаны быть в профиле:
"$(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/llvm-profdata" \
  show --all-functions /tmp/pgo-data/merged.profdata \
  | grep -qE "emotes::tokenize|chat::" \
  || { echo "workload не покрыл горячие пути"; exit 1; }
```

Гейт стоит после merge, до финальной сборки: сломанная тренировка
должна ронять workflow, а не отдавать «PGO»-артефакт с пустым профилем.

### P1 — измеримость (уроки №2 и №3)

#### P1.1 Bench-харнесс

`benches/tokenize.rs` (criterion): словарь из фикстур, корпус из P0.1,
бенчи `segment` и `segment_with_native`. Сравнение базлайнов:
`cargo bench -- --save-baseline v3-no-pgo` → PGO-сборка →
`--baseline v3-no-pgo`. Формат результата — **таблица всех workload'ов**,
не только среднее (урок lz4).

#### P1.2 Метрика старта

Время до первого кадра — трейс-строка в логе (`[app.init]` уже есть)
+ `hyperfine` на запуск/выход. Аналог fish +9.4% startup: PGO сильнее
всего виден на старте (branchy-код, icache). Цель — число в release
notes рядом с «PGO».

#### P1.3 PGO Windows и macOS

- Windows: `windows-latest` имеет интерактивную сессию — GUI запускается;
  `LLVM_PROFILE_FILE` и `llvm-profdata` (llvm-tools-preview) работают;
  `+crt-static` совместим с PGO. Тот же тренировочный сценарий.
- macOS: `macos-15` (arm64), `apple-m1` + `profile-use`.

### P2 — продвинутое

#### P2.1 BOLT (Linux x86-64, эксперимент)

Так собирают сам rustc (`opt-dist`: PGO + BOLT). Для нашего бинаря:

```bash
RUSTFLAGS="-Cprofile-use=... -Clink-arg=-Wl,--emit-relocs" cargo build --release
perf record -e branches:u -o perf.data ./povly-stream  # тренировочный сценарий
perf2bolt ./povly-stream -o perf.fdata -p perf.data
llvm-bolt ./povly-stream -o povly-stream.bolt -data=perf.fdata \
  -reorder-blocks=ext-tsp -reorder-functions=hfsort -split-functions=3
```

Переписывается только наш код — системные .so не трогаются. Чеклист
приёмки: все окна открываются, GIF едут, оверлей отвечает, бенчи не хуже,
startup-метрика не хуже. Более безопасная альтернатива — только порядок
функций: `llvm-profdata order` (temporal profiling,
`-C llvm-args=-pgo-temporal-instrumentation`, экспериментально) + lld
`--symbol-ordering-file`. Нужен lld.

#### P2.2 Артефакты tar.zst

Быстрее качать и распаковывать (урок «compression» CachyOS, с поправкой:
их история — про *скорость* декомпрессии как продукта). Затрагивает
`install.sh`, AUR pkgbuild (pacman умеет zstd), CI-каналы apt/rpm/pages —
менять по одному с проверкой. Сначала замерить разницу размера
gzip vs zstd на нашем бинаре.

#### P2.3 Мелкие кодген-эксперименты

- `lto = true` (full) vs thin на bench-харнессе: +1–2% типично, время
  сборки растёт заметно.
- локально `cargo-pgo` (`cargo install cargo-pgo`; `cargo pgo build`) —
  удобная обёртка для экспериментов; CI остаётся на явных RUSTFLAGS.

### P3 — код-уровень (после появления бенчей)

`emotes/tokenize.rs`: в горячем цикле на каждую позицию аллоцируется
`String`-кандидат (`chars[i..i+len].iter().collect()`), словарь —
`HashMap<String, Emote>`. Направления: сравнение по `&str`-срезам без
collect, переиспользуемый буфер, Aho-Corasick (`aho-corasick` crate)
вместо посимвольного скана. Трогать **только после** P1.1 — иначе нечем
доказать, что стало лучше (и не сломали ли границы слов на кириллице —
тесты уже есть).

## 6. Ожидания по выигрышу (честно)

- GUI-приложение — не Valkey: рендер упирается в GPU/композитор,
  CPU-кодоген двигает старт, токенизацию, пайплайн сообщений.
  Реалистичный порядок — **единицы–десяток процентов** на CPU-части
  (наш же комментарий в `pgo.yml`: 5–15%).
- Точечные горячие функции (токенизатор) — кандидаты на 10–30%
  локально после P3.
- Главный эффект P0 — не проценты, а **достоверность**: профиль начнёт
  соответствовать реальной работе приложения, и все последующие
  эксперименты (vN+PGO, BOLT, full-LTO) станут измеримыми.

## 7. Методология замеров

1. До/после — на одном железе и ОС; меняется ровно одна переменная
   (урок PCRE2: одинаковые clang/LTO в обеих сборках).
2. Criterion: `--save-baseline` / сравнение с baseline, 95% CI.
3. Локальные CPU-замеры: `perf stat -e cycles,instructions` —
   cycles/op, как у CachyOS.
4. Geomean по workload'ам + полная таблица в release notes; регрессия
   в одном workload'е = блокер, даже при зелёном geomean (урок lz4).
5. FPS/frame pacing под Xvfb непоказателен (llvmpipe) — рендер-метрики
   только на реальном железе, руками.

## 8. Ссылки

- rustc dev guide: PGO — <https://rustc-dev-guide.rust-lang.org/profile-guided-optimization.html>
- cargo-pgo (Kobzol) — <https://github.com/Kobzol/cargo-pgo>
- BOLT — <https://arxiv.org/abs/1807.06735>
- `llvm-profdata order` / temporal profiling — <https://llvm.org/docs/CommandGuide/llvm-profdata.html>
- Наши: `.github/workflows/pgo.yml`, `.github/workflows/release.yml`,
  `docs/releases.md` («Варианты x86-64 и PGO»), `docs/how-it-works.md` §8.