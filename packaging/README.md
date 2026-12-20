# Packaging: контракты артефактов и публикация по каналам

> Источник правды по артефактам релиза — job `publish` в `.github/workflows/release.yml`.
> Этот README фиксирует инвентарь и правила потребления; процессы конкретных каналов —
> в README подкаталогов (`aur/`, `winget/`, `homebrew/`, `scoop/`, `apt/`, `rpm/`, `nix/`, `flathub/`).

## Канонический инвентарь ассетов релиза v<VER>

Публикатор: job `publish` → встроенный `GITHUB_TOKEN` (`contents: write`) — публикация в этот же репозиторий `povly/povlyStream`.

| Файл | Откуда в release.yml | Потребители |
|---|---|---|
| `povly-stream-linux-amd64.tar.gz` | matrix `linux-amd64`, `archive: tar.gz` | install.sh, AUR, Nix |
| `povly-stream-linux-amd64{-v2,-v3,-v4}.tar.gz` | matrix v2/v3/v4 (`target-cpu=x86-64-vN`) | install.sh (автовыбор уровня) |
| `povly-stream-linux-amd64.deb` | шаг Package (deb + rpm), `packages: true` только у базового | APT-репозиторий |
| `povly-stream-linux-amd64.rpm` | тот же шаг | RPM-репозиторий, COPR |
| `povly-stream-linux-amd64.flatpak` | шаг Package (flatpak bundle), baseline, APP_ID `io.github.PovlyStream.PovlyStream` | прямая установка `flatpak install ./…flatpak` |
| `povly-stream-linux-amd64.AppImage` | шаг Package (AppImage), baseline | портативный запуск, AppImageHub |
| `povly-stream-windows-amd64.zip` (+-v2/-v3/-v4) | matrix windows (zip) | Scoop, portable |
| `povly-stream-windows-amd64{,-v2,-v3,-v4}-setup.exe` | шаг Package (installer), `installer: true` у всех windows-вариантов | winget, прямая установка |
| `povly-stream-macos-arm64.tar.gz` | matrix macos-arm64 (`target-cpu=apple-m1`) | Homebrew cask, portable |
| `install.sh` | publish-джоба: копирование `packaging/linux/install.sh` — репо зашит по умолчанию, подстановки не нужны | автоустановка Linux |
| `checksums.txt` | publish-джоба: `sha256sum *` по всем файлам dist/ | ВСЕ каналы — обязательная проверка перед публикацией |

## Формат checksums.txt

Вывод `sha256sum *` из каталога dist: строка на файл, `<hex-ш256>␠␠<имя_файла>` (два пробела).
Правило: каждый канал обязан брать sha256 из этого файла (`packaging/common/release_meta.sh --get sha256 --artifact …`), а не пересчитывать по-своему.

## Конвенция имён

`povly-stream-<target>[-<level>][-setup].<ext>`:

- `target`: `linux-amd64` | `windows-amd64` | `macos-arm64`
- `level`: пусто (baseline — любой 64-бит CPU) | `v2` (SSE4.2) | `v3` (AVX2) | `v4` (AVX-512); только linux/windows, уровень стоит **до** суффикса `-setup`
- deb/rpm/flatpak/AppImage — только baseline; уровни в системных пакетах не собираются

## Артефакт × канал

| Канал | Потребляет | Уровень |
|---|---|---|
| install.sh | любой linux tar.gz, выбирает по CPU (glibc --help + /proc/cpuinfo) | v4 → v3 → v2 → base |
| AUR `povly-stream-bin` | `povly-stream-linux-amd64.tar.gz` | base |
| APT-репозиторий | `povly-stream-linux-amd64.deb` | base |
| RPM-репозиторий | `povly-stream-linux-amd64.rpm` | base |
| Nix flake | `povly-stream-linux-amd64.tar.gz` | base |
| AppImage (ссылки, zsync, AppImageHub) | `povly-stream-linux-amd64.AppImage` | base |
| Flatpak (прямая установка) | `povly-stream-linux-amd64.flatpak` | base |
| winget | `povly-stream-windows-amd64-setup.exe` | base |
| Scoop | `povly-stream-windows-amd64.zip` | base |
| Homebrew cask | `povly-stream-macos-arm64.tar.gz` | base |

## Скрипты

- `common/release_meta.sh` — версия, URL и sha256 артефактов релиза (используется всеми publish-скриптами).
- `website/` — готовая страница скачивания и виджет для сайта + `latest.json` (см. `website/README.md`).
- Публикация каналов — `<канал>/publish.sh` (добавляются планом package-manager-integrations).

## Ревизия

- Основано на `.github/workflows/release.yml` @ d28214d (матрица ассетов не менялась после 7c03db0), сверено 2026-12-19.
- Публичный релизный репо ещё не создан/не содержит релизов — после первого релиза сверить фактический список ассетов с этой таблицей (пометка для задачи 17: таблица «проверка → результат»).

## Верификация (Task 17)

Дата: 2026-12-19 · коммит релизной инфраструктуры: 746b35a. Окружения: host (Linux, jq/python3/docker), docker `debian:stable-slim`, docker `archlinux:base`, docker `fedora:latest`, docker `ruby:3-alpine`, docker `rhysd/actionlint`, docker `koalaman/shellcheck`.

| Проверка | Инструмент | Результат |
|---|---|---|
| bash -n всех publish-скриптов (8 шт.) | bash | OK |
| shellcheck 8 скриптов | docker koalaman/shellcheck:stable | SHELLCHECK_CLEAN (0 находок) |
| release_meta.sh: поля/ошибки (T1–T7, вкл. живой 404) | fixtures + curl | OK, 7/7 |
| apt/publish.sh dry-run: reprepro + подпись + gpg --verify InRelease | docker debian | OK — Good signature |
| rpm/publish.sh dry-run: createrepo_c + подпись repomd + self-verify + KEY.gpg | docker debian | OK — Good signature |
| winget: генерация 3 манифестов + validate + негативный sha | python3 | OK (баг indented-regex найден и починен) |
| PKGBUILD: makepkg --printsrcinfo + сверка .SRCINFO | docker archlinux:base | OK (в т.ч. после metainfo-правки) |
| cask: ruby -c | docker ruby:3-alpine | Syntax OK |
| scoop: jq empty + jq-трансформ + jq -e валидация | jq 1.8.2 | OK |
| nix: sed-обновление + hex→SRI | python3 | OK (nix flake check недоступен локально — CI) |
| actionlint обоих workflow | docker rhysd/actionlint | release.yml: 3 pre-existing info; package-managers.yml: 0 |
| py_compile: generate_manifests.py, update_metainfo.py | python3 3.14 | OK |
| metainfo: xmllint well-formed + генерация <releases> из реального тега | xmllint, git | OK (v0.1.0) |
| rpmbuild -bs (COPR SRPM) | docker fedora | OK: povly-stream-0.2.0-1.fc45.src.rpm |
| AUR publish.sh: git clone/push runtime | — | NOT RUN локально: permission-блок harness на git clone/push; ядро (sed, guards, .SRCINFO) проверено; полный прогон — в CI |
| release_meta.sh против живого релиза | — | BLOCKED: репо релизов ещё не существует; повторить после первого релиза |
| publish_pages.sh: push в gh-pages | — | NOT RUN локально (git push заблокирован harness); guard-путь проверен |
