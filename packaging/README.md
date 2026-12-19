# Packaging: контракты артефактов и публикация по каналам

> Источник правды по артефактам релиза — job `publish` в `.github/workflows/release.yml`.
> Этот README фиксирует инвентарь и правила потребления; процессы конкретных каналов —
> в README подкаталогов (`aur/`, `winget/`, `homebrew/`, `scoop/`, `apt/`, `rpm/`, `nix/`, `flathub/`).

## Канонический инвентарь ассетов релиза v<VER>

Публикатор: job `publish` → `vars.POVLY_RELEASES_REPO` (публичный репо), секрет `POVLY_RELEASES_TOKEN`.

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
| `install.sh` | publish-джоба: sed подстановки `vars.POVLY_RELEASES_REPO` в `packaging/linux/install.sh` | автоустановка Linux |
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
- Публикация каналов — `<канал>/publish.sh` (добавляются планом package-manager-integrations).

## Ревизия

- Основано на `.github/workflows/release.yml` @ d28214d (матрица ассетов не менялась после 7c03db0), сверено 2026-12-19.
- Публичный релизный репо ещё не создан/не содержит релизов — после первого релиза сверить фактический список ассетов с этой таблицей (пометка для задачи 17: таблица «проверка → результат»).
