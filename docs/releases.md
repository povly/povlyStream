# Релизы: сборка на 3 ОС и публикация (GitHub)

Схема «один публичный репозиторий» (с 2026-12-20; раньше было два):

**`povly/povlyStream`** — код, тесты, workflow И релизы в одном месте.
Публикация релиза — встроенным `GITHUB_TOKEN` (workflow имеет
`permissions: contents: write`): никаких PAT, секретов и variables.

## Публикация без токенов

`GITHUB_TOKEN` — встроенный токен джобы: имеет права на СВОЙ
репозиторий, релиз создаётся в том же `povly/povlyStream`, откуда
взят код. Публиковать в чужой репозиторий встроенным токеном нельзя —
но нам больше и не нужно.

## Настройка: не требуется

Ничего настраивать не надо: секреты, variables и PAT не используются.
Единственное «настроенное» — `updater::RELEASES_REPO` в коде
(`povly/povlyStream`): форки и переименования переопределяют при
сборке через `POVLY_RELEASES_REPO=owner/name cargo build --release`.

Схема в работе: тег → Actions в povlyStream → сборка по уровням →
джоба `publish` создаёт Release в том же репозитории
(`softprops/action-gh-release`, токен по умолчанию).

### Если публикация упала

| Симптом в логе *Publish* | Причина | Лечение |
|---|---|---|
| релиз создался, но файлов нет | упала сборка одной из ОС (`fail-fast: false` — publish ждёт все) | смотреть лог соответствующей джобы *Build* |
| `403 Resource not accessible` | permissions workflow урезаны | вернуть `permissions: contents: write` |
| `Billing: job was not started` | исчерпаны минуты приватного репо | для публичного povlyStream неактуально |

## Включить обновления в приложении (чек-лист)

Ничего настраивать не надо: `RELEASES_REPO = povly/povlyStream` вшит
в бинарник по умолчанию (`updater.rs`; форки переопределяют при сборке
через `POVLY_RELEASES_REPO=owner/name cargo build --release`).

1. Выпустить тег (`git tag vX.Y.Z && git push origin vX.Y.Z`) — релиз
   соберётся автоматически; `install.sh` и `checksums.txt` появятся
   в ассетах.
2. Установленное приложение при старте показывает уведомление и
   индикатор «⬆ vX.Y.Z» в шапке; кнопка «Обновить до vX.Y.Z» —
   portable самообновится, пакеты уйдут в свой менеджер.
3. Пакетные менеджеры — порядок внедрения и пошаговые инструкции:
   `docs/packaging.md` (AUR ×3 варианта CPU; APT/RPM —
   продвинутый вариант; winget/Scoop/Homebrew — убраны 2026-12-23:
   прямые загрузки с сайта покрывают те же платформы).

## Выпуск версии

### Описание релиза

Тело релиза = `docs/release-notes/vX.Y.Z.md` («что сделали») + автоматическая
ссылка сравнения «предыдущий тег → текущий» (CI вычислит сам по git-тегам).
**Заведи файл до тега** — и CI приклеит описание к релизу автоматически;
если файла нет — в релиз попадёт только ссылка сравнения.
Формат: один абзац = одна длинная строка, без жёстких переносов (конвенция
2026-12-24 — в исходнике перенесённые строки выглядят «обрезанными»).

```bash
git tag v0.1.0
git push origin v0.1.0
```

Дальше автоматически (Actions → Release):
1. матрица сборок: Linux и Windows — базовый + уровни x86-64 v2/v3/v4
   (`-C target-cpu=x86-64-vN`, как пакеты CachyOS), macOS —
   Apple Silicon (`-C target-cpu=apple-m1`);
2. упаковка: бинарник + `themes/` (рантайм-каталог тем — держать
   рядом!), в Linux-архивы также `.desktop` + иконки — их используют
   пакетные менеджеры (`docs/packaging.md`);
3. публикация всех артефактов релизом в том же репозитории.

## Ссылки для сайта

```
Страница релизов:  https://github.com/povly/povlyStream/releases
Последний релиз:   …/releases/latest
Прямая ссылка:     …/releases/download/v0.1.0/povly-stream-linux-amd64.tar.gz
```

**«Всегда последний»** (имена архивов без версии — ссылки вечные,
GitHub сам ведёт на новейший релиз; менять на сайте ничего не надо):

```
Linux:           …/releases/latest/download/povly-stream-linux-amd64.tar.gz
Linux (.deb):    …/releases/latest/download/povly-stream-linux-amd64.deb
Linux (.rpm):    …/releases/latest/download/povly-stream-linux-amd64.rpm
Windows:         …/releases/latest/download/povly-stream-windows-amd64.zip
Windows setup:   …/releases/latest/download/povly-stream-windows-amd64-setup.exe
macOS:           …/releases/latest/download/povly-stream-macos-arm64.tar.gz
Linux v3:        …/releases/latest/download/povly-stream-linux-amd64-v3.tar.gz
Windows v3:      …/releases/latest/download/povly-stream-windows-amd64-v3-setup.exe
```

## Интеграция с сайтом

**Готовые файлы — `packaging/website/`** (упрощают раздел ниже):

- `download.html` — целая страница скачивания: автоопределение ОС
  посетителя, большая кнопка под платформу, все форматы, команды
  пакетных менеджеров с копированием. Залить на сайт как
  `…/download/` — и готово.
- `embed.html` — компактный виджет (кнопка + версия) для вставки
  в любую страницу.

Сайт статический или на любом хостинге — бэкенд не нужен. Три части:

**Ссылки на скачивание** — «вечные» (см. выше), не зависят от API и от
версии: GitHub сам редиректит на файл последнего релиза. Кнопки ставим
раз и навсегда.

**Номер последней версии** — `release.yml` публикует `latest.json`
(ассет релиза), `package-managers.yml` копирует его на Pages — вместе со
страницей скачивания: `packaging/website/download.html` кладётся как
`index.html`, поэтому по корню `https://povly.github.io/povlyStream/`
сразу открывается страница с кнопками, рядом `embed.html` и `latest.json`.
JS на сайте пробует сначала Pages (без API-лимитов), затем `api.github.com`
(CORS открыт, лимит 60/час/IP) с `localStorage`-кешем на час. Если оба
недоступны — кнопки работают, пропадает только цифра. Pages включается
в релизном репо: Settings → Pages → Deploy from a branch → `gh-pages`.

**Минимальный блок** (если не хочется тянуть файлы из
`packaging/website/`; заменить `OWNER` на ник; стили подогнать под сайт):

```html
<div id="povly-download">
  <p>povly-stream <b id="povly-version"></b></p>
  <a data-os="windows" href="https://github.com/OWNER/povlyStream/releases/latest/download/povly-stream-windows-amd64-setup.exe">Windows — установщик</a>
  <a data-os="windows" href="https://github.com/OWNER/povlyStream/releases/latest/download/povly-stream-windows-amd64.zip">Windows — portable</a>
  <a data-os="linux" href="https://github.com/OWNER/povlyStream/releases/latest/download/povly-stream-linux-amd64.deb">Linux — .deb</a>
  <a data-os="linux" href="https://github.com/OWNER/povlyStream/releases/latest/download/povly-stream-linux-amd64.rpm">Linux — .rpm</a>
  <a data-os="linux" href="https://github.com/OWNER/povlyStream/releases/latest/download/povly-stream-linux-amd64.tar.gz">Linux — portable</a>
  <a data-os="macos" href="https://github.com/OWNER/povlyStream/releases/latest/download/povly-stream-macos-arm64.tar.gz">macOS — Apple Silicon</a>
</div>
<script>
(function () {
  var REPO = "OWNER/povlyStream";

  // Рекомендованная кнопка по платформе посетителя.
  var ua = navigator.userAgent;
  var os = /Windows/.test(ua) ? "windows"
    : /Mac/.test(ua) ? "macos"
    : /Linux|X11/.test(ua) ? "linux" : null;
  if (os) document.getElementById("povly-download").dataset.os = os;

  // Номер последней версии; кэш на час в localStorage.
  var el = document.getElementById("povly-version");
  try {
    var cached = JSON.parse(localStorage.getItem("povly-version") || "null");
    if (cached && Date.now() - cached.at < 3600e3) {
      el.textContent = "v" + cached.v;
      return;
    }
  } catch (e) { /* приватный режим и т.п. — просто идём в сеть */ }
  fetch("https://api.github.com/repos/" + REPO + "/releases/latest")
    .then(function (r) { if (!r.ok) throw new Error(r.status); return r.json(); })
    .then(function (rel) {
      var v = (rel.tag_name || "").replace(/^v/, "");
      if (!v) return;
      el.textContent = "v" + v;
      try {
        localStorage.setItem("povly-version", JSON.stringify({ v: v, at: Date.now() }));
      } catch (e) { /* некритично */ }
    })
    .catch(function () { /* кнопки-ссылки работают и без цифры */ });
})();
</script>
<style>
  /* Подсветка рекомендованной кнопки для платформы посетителя */
  #povly-download[data-os] a[data-os] { opacity: 0.6; }
  #povly-download[data-os="windows"] a[data-os="windows"],
  #povly-download[data-os="linux"]   a[data-os="linux"],
  #povly-download[data-os="macos"]   a[data-os="macos"] { opacity: 1; font-weight: 600; }
</style>
```

Для сайта на PHP можно вместо клиентского fetch кэшировать ответ API
серверно (cron раз в час пишет `tag_name` в файл) — но это опция: блок
выше самодостаточен (полный вариант — `packaging/website/download.html`).

## Локальная release-сборка (проверка перед тегом)

```bash
cargo build --release
# рядом с target/release/povly-stream положить themes/
```

Профиль `[profile.release]` (Cargo.toml): LTO thin + strip — бинарник
маленький, RAM/CPU — как измеряли (CPU < 1% на гифках).

## Форматы дистрибутивов

| Файл | Что это |
|------|---------|
| `…-linux-amd64.tar.gz` | portable: распаковать, `themes/` рядом с бинарником |
| `…-linux-amd64.deb` | установка в FHS: `/usr/bin/povly-stream`, темы в `/usr/share/povly-stream/themes`, иконка в меню (`sudo dpkg -i …`) |
| `…-linux-amd64.rpm` | то же для Fedora/openSUSE (`sudo dnf install ./…rpm`) |
| `…-windows-amd64.zip` | portable: распаковать, запустить `povly-stream.exe` |
| `…-windows-amd64-setup.exe` | Inno Setup: per-user в `%LOCALAPPDATA%\Programs\povly-stream`, ярлыки, деинсталлятор |
| `…-amd64.tar.gz` / `…-setup.exe` с суффиксом `-v2/-v3/-v4` | те же форматы под `-C target-cpu=x86-64-vN` — только для соответствующих CPU (см. «Варианты x86-64») |
| `…-linux-amd64-pgo.tar.gz` | PGO-сборка Linux (workflow `pgo.yml` — тем же тегом, прикрепляется к релизу автоматически) |
| `…-linux-amd64.AppImage` | универсальный одиночный файл: `chmod +x` и запуск |
| `install.sh` | авто-установка Linux: определяет уровень CPU и ставит v4/v3/v2/базовый (`docs/packaging.md`) |
| `checksums.txt` | sha256 всех файлов релиза (проверка целостности, используется install.sh) |
| `…-macos-arm64.tar.gz` | portable (Apple Silicon) |

Пакеты собирает nfpm (`packaging/linux/nfpm.yaml`), установщик — Inno Setup
(`packaging/windows/installer.iss`, UTF-8 с BOM!). Версия тега прокидывается
в оба (PKG_VERSION / /DAppVersion). VERSIONINFO в
`packaging/windows/povly-stream.rc` (FILEVERSION и строки) обновляется руками.
Иконка: мастер `assets/icon/povly-stream.png` — логотип 1024×1024
(скруглённый квадрат, углы прозрачные). Размеры и .ico рендерит ImageMagick
(`magick … -resize …`; для .ico — `-define icon:auto-resize=…`).
OpenSSL в depends не указан: имя пакета (libssl3/libssl3t64) различается между
релизами дистрибутивов, а библиотека есть везде из коробки.

## Локальная проверка пакетов (перед тегом)

```bash
mkdir -p povly-stream-linux-amd64/themes
cp target/release/povly-stream povly-stream-linux-amd64/
cp themes/*.json povly-stream-linux-amd64/themes/
PKG_VERSION=0.1.0 PKG_HOMEPAGE=https://github.com/povly/povlyStream \
  nfpm package -f packaging/linux/nfpm.yaml -p deb -t /tmp/opencode/test.deb
dpkg -I /tmp/opencode/test.deb   # метаданные и файлы пакета
```

nfpm — однажды поставить бинарник с GitHub Releases (goreleaser/nfpm) в PATH.
Установщик Windows локально без Windows не собрать: в CI он собирается на
windows-latest; руками на машине с Windows — команда из шапки installer.iss.

## Варианты x86-64 (v1–v4) и PGO

Релиз содержит несколько вариантов одного бинарника — по уровням
микроархитектуры, как пакеты CachyOS:

| Суффикс | Флаг | Минимальный CPU |
|---------|------|-----------------|
| (без) | — | любой 64-битный |
| `-v2` | `-C target-cpu=x86-64-v2` | ~Nehalem 2009+ (SSE4.2) |
| `-v3` | `-C target-cpu=x86-64-v3` | ~Haswell 2013+ (AVX2) |
| `-v4` | `-C target-cpu=x86-64-v4` | ~Skylake-X/Zen4 2017+ (AVX-512) |

Бинарник уровня vN на CPU без нужных инструкций не запустится
(SIGILL/illegal instruction): автодиспетчеризации в Rust-стабильном нет,
поэтому уровни — отдельные артефакты. deb/rpm всегда базовые:
системные пакеты должны ставиться на любых машинах.

**Локальная сборка под своё железо** (CachyOS и любые современные):

```bash
RUSTFLAGS="-C target-cpu=native" cargo build --release
```

Как на CachyOS определить свой уровень и выбрать вариант установки —
отдельный раздел в `docs/packaging.md` («CachyOS: как настроить v1–v4»).

**PGO** — workflow `pgo.yml`, запускается автоматически тем же тегом
релиза (и вручную из Actions): инструментированная сборка → прогон под
Xvfb с авто-выходом (`POVLY_AUTOQUIT_SECS`, см. `src/app/mod.rs`;
тренировочный сценарий горячих путей — план P0 в
`docs/optimizations.md`) → `llvm-profdata merge` → сборка с
`-Cprofile-use`. Артефакт `povly-stream-linux-amd64-pgo.tar.gz`
прикрепляется к релизу автоматически.
Выигрыш обычно 5–15%. Карта приёмов CachyOS и план развития
оптимизаций — `docs/optimizations.md`.

## Напоминания

- Обновление gpui-стека → перенести `PATCH(povly-stream)` в новые вендорные
  копии (см. docs/emotes.md §12).
- В `themes/` файлы формата gpui-kit; если реестр не принял какой-то файл —
  причина появится в логе (`[app.init] файл тем не загрузился: …`).
