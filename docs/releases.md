# Релизы: сборка на 3 ОС и публикация (GitHub)

Схема «два репозитория» (решение 2026-12-12):

| Репозиторий | Видимость | Что внутри |
|-------------|-----------|------------|
| **povly-stream** (код) | 🌍 публичный (с 2026-12-20) | весь исходный код, вендор, тесты, этот workflow |
| **povly-stream-releases** | 🌍 публичный | только README + **Releases** с архивами под Linux/Windows/macOS |

Исходный код в публичном репозитории-релизов отсутствует — там только
описание и файлы дистрибутивов. Сайт ссылается на страницу Releases.

## Почему нельзя без токена

Actions запускаются в репозитории кода (публичном — Actions безлимитны), а релиз создаётся в
**публичном** `povly-stream-releases`. Встроенный `GITHUB_TOKEN` джобы
имеет права только на свой репозиторий — писать в чужой (даже свой же
публичный) он не может. Поэтому публикации нужен personal access token с
точечным правом записи в релизный репозиторий. Код при этом нигде не
публикуется: наружу уходят только готовые архивы/пакеты.

## Разовая настройка (руки, ~10 минут)

1. **Публичный релизный репозиторий** (github.com/new):
   - имя: `povly-stream-releases`, видимость Public;
   - создать с README (репозиторий обязан иметь хотя бы один коммит).
2. **Токен публикации**: github.com → Settings → Developer settings →
   Personal access tokens → **Fine-grained** → Generate new token:
   - Token name: `povly-stream-releases-publish` (чтобы потом опознать);
   - Repository access → **Only select repositories** → `povly-stream-releases`;
   - Permissions → Repository permissions → Contents: **Read and write**
     (единственное разрешение, остальное — No access);
   - срок — по желанию (например, год; истечёт — см. «Если публикация упала»);
   - скопировать токен сразу: повторно он не показывается.
3. **В povly/povly-stream** (Settings → Secrets and variables → Actions):
   - **Secrets** → New repository secret: `POVLY_RELEASES_TOKEN` =
     токен из п. 2 (секрет, не переменная: значение не должно светиться в логах);
   - **Variables** → New repository variable: `POVLY_RELEASES_REPO` =
     `povly/povly-stream-releases` (это не секрет — «owner/name»);
     **ЕДИНСТВЕННОЕ место задания owner** — значение вшивается в бинарник
     при сборке (проверка обновлений, контакты) и подставляется в
     публикуемый install.sh.

Схема в работе: тег → Actions в povly-stream → сборка по уровням → джоба
`publish` качает артефакты и создаёт Release в публичном репо
(`softprops/action-gh-release` c `repository:` + `token:`).

**Проверка настройки** (после п. 1–3): запушить тестовый тег
`git tag v0.0.0-test && git push origin v0.0.0-test` → в Actions дождаться
джобы *Publish (public releases repo)* → релиз с шестью файлами появился на
странице релизов публичного репо. Удалить тестовый релиз и тег:

```bash
gh release delete v0.0.0-test -y -R povly/povly-stream-releases
git push origin :refs/tags/v0.0.0-test
```

### Если публикация упала

| Симптом в логе *Publish* | Причина | Лечение |
|---|---|---|
| `401 Bad credentials` / `Bad credentials` | истёк или отозван токен | выпустить новый (п. 2) и обновить secret `POVLY_RELEASES_TOKEN` |
| `404 Not Found` | неверный `POVLY_RELEASES_REPO` (опечатка, без `owner/`) | поправить variable — формат `owner/name` |
| `Resource not accessible by integration` | токен fine-grained без Contents: Read and write | пересоздать токен с нужным разрешением |
| релиз создался, но файлов нет | упала сборка одной из ОС (`fail-fast: false` — publish ждёт все) | смотреть лог соответствующей джобы *Build* |

## Включить обновления в приложении (чек-лист)

Обновления и кнопка «⬆ …» в шапке заработают после разовой настройки
(variable + secret) и первого релиза:

1. Разовая настройка (секция выше): публичный релизный репозиторий,
   secret `POVLY_RELEASES_TOKEN`, variable `POVLY_RELEASES_REPO`.
2. Единственное место правды — GitHub variable
   `POVLY_RELEASES_REPO` («owner/name», заведена в п.1): сборка
   вшивает её в бинарник (кнопка обновлений, проверка при старте,
   контакты), публикация подставляет её в публикуемый install.sh.
   Локальная сборка для себя:
   `POVLY_RELEASES_REPO=owner/name cargo build --release` — или
   ничего: останется плейсхолдер.
3. Выпустить тег (`git tag v0.1.0 && git push origin v0.1.0`) — релиз
   соберётся автоматически; `install.sh` и `checksums.txt` появятся
   в ассетах релиза.
4. Пакетные менеджеры — по мере надобности, порядок внедрения и
   пошаговые инструкции: `docs/packaging.md` (AUR → winget →
   Homebrew; APT/RPM-репозитории — продвинутый вариант).
5. Проверка всей цепочки: поднять версию в `Cargo.toml` → тег
   `v0.1.1` → приложение v0.1.0 при старте показывает уведомление и
   индикатор «⬆ v0.1.1» в шапке; в настройках кнопка «Обновить до
   v0.1.1» — portable самообновится, пакеты уйдут в свой менеджер.

Если variable не задана, в бинарник вшивается плейсхолдер и проверки
обновлений тихо не проходят (GitHub API вернёт 404, причина — в
debug-логе) — приложение работает как обычно.

## Выпуск версии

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
3. публикация всех артефактов релизом `povly-stream v0.1.0` в публичный репо.

## Ссылки для сайта

```
Страница релизов:  https://github.com/povly/povly-stream-releases/releases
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
(ассет релиза), `package-managers.yml` копирует его на Pages:
`https://povly.github.io/povly-stream-releases/latest.json`. JS на
сайте пробует сначала Pages (без API-лимитов), затем `api.github.com`
(CORS открыт, лимит 60/час/IP) с `localStorage`-кешем на час. Если оба
недоступны — кнопки работают, пропадает только цифра. Pages включается
в релизном репо: Settings → Pages → Deploy from a branch → `gh-pages`.

**Минимальный блок** (если не хочется тянуть файлы из
`packaging/website/`; заменить `OWNER` на ник; стили подогнать под сайт):

```html
<div id="povly-download">
  <p>povly-stream <b id="povly-version"></b></p>
  <a data-os="windows" href="https://github.com/OWNER/povly-stream-releases/releases/latest/download/povly-stream-windows-amd64-setup.exe">Windows — установщик</a>
  <a data-os="windows" href="https://github.com/OWNER/povly-stream-releases/releases/latest/download/povly-stream-windows-amd64.zip">Windows — portable</a>
  <a data-os="linux" href="https://github.com/OWNER/povly-stream-releases/releases/latest/download/povly-stream-linux-amd64.deb">Linux — .deb</a>
  <a data-os="linux" href="https://github.com/OWNER/povly-stream-releases/releases/latest/download/povly-stream-linux-amd64.rpm">Linux — .rpm</a>
  <a data-os="linux" href="https://github.com/OWNER/povly-stream-releases/releases/latest/download/povly-stream-linux-amd64.tar.gz">Linux — portable</a>
  <a data-os="macos" href="https://github.com/OWNER/povly-stream-releases/releases/latest/download/povly-stream-macos-arm64.tar.gz">macOS — Apple Silicon</a>
</div>
<script>
(function () {
  var REPO = "OWNER/povly-stream-releases";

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
PKG_VERSION=0.1.0 PKG_HOMEPAGE=https://github.com/povly/povly-stream-releases \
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
Xvfb с демо-чатом и авто-выходом (`POVLY_AUTOQUIT_SECS`, см.
`src/app/mod.rs`) → `llvm-profdata merge` → сборка с
`-Cprofile-use`. Артефакт `povly-stream-linux-amd64-pgo.tar.gz`
прикрепляется к релизу автоматически.
Выигрыш обычно 5–15%.

## Напоминания

- Обновление gpui-стека → перенести `PATCH(povly-stream)` в новые вендорные
  копии (см. docs/emotes.md §12).
- В `themes/` файлы формата gpui-kit; если реестр не принял какой-то файл —
  причина появится в логе (`[app.init] файл тем не загрузился: …`).
