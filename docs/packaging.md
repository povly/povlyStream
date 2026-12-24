# Пакетные менеджеры: интеграция по дистрибутивам

> Модель «один публичный репозиторий»: код, тесты и релизы — в
> публичные (`povlyStream`). Каналы потребляют **готовые
> артефакты** — исходники нигде не нужны. Автоматизация после первой
> (ручной) подачи: `.github/workflows/package-managers.yml` срабатывает
> после каждого релиза и обновляет все каналы.
>
> Контракт артефактов релиза — `packaging/README.md`. Рецепты каналов и
> их локальные проверки — `packaging/<канал>/README.md`.

## Матрица каналов

| Канал | Платформа | Первая подача | Последующие релизы | Исходники |
|-------|-----------|---------------|--------------------|-----------|
| AUR `povly-stream-bin` | Arch/Manjaro/CachyOS | 🖐 аккаунт + SSH-ключ + первый push | ✅ CI (git push в AUR) | нет |
| ~~winget~~ | Windows | — | ❌ убран 2026-12-23 (прямые загрузки setup.exe/zip) | — |
| ~~Homebrew tap~~ | macOS | — | ❌ убран 2026-12-23 (DMG вместо tap) | — |
| ~~Scoop bucket~~ | Windows | — | ❌ убран 2026-12-23 (прямая загрузка zip) | — |
| APT-репозиторий | Debian/Ubuntu/Mint | 🖐 GPG-ключ в секреты CI | ✅ CI (reprepro + gh-pages) | нет |
| RPM-репозиторий | Fedora/openSUSE | 🖐 тот же GPG-ключ | ✅ CI (createrepo_c + gh-pages) | нет |
| Nix flake | NixOS | 🖐 `nix/` в релизном репо | ✅ CI (version+hash) | нет |
| AppImage (zsync) | Linux все | ✅ уже собирается | ✅ уже собирается | нет |
| AppImageHub | Linux все | 🖐 PR в appimage.github.io | ⚠️ отложено до стабилизации | нет |
| COPR | Fedora | 🖐 аккаунт Fedora + SRPM | ⚠️ опционально, вручную (build_srpm.sh) | нет¹ |
| Flatpak (Flathub) | Linux все | 🖐 PR + ревью + manifest | ✅ после принятия без повторной подачи | нет² |
| Snap | Linux все | — | отложен | нет |

¹ COPR требует публичный **рецепт сборки** (SRPM), а не исходники: `Source0`
указывает на публичный артефакт релиза (`packaging/rpm/povly-stream.spec`).
² Flathub: приложение GPL-3.0 — стандартная FOSS-подача (публичный manifest,
metainfo, ревью) — см. `packaging/flathub/README.md`.

---

## Пошаговая инструкция владельца: что и как делать руками

> Порядок подобран так, чтобы каждый шаг был маленьким и проверяемым.
> После шагов 0–2 пакетная инфраструктура уже полезна пользователям;
> остальное добавляется по желанию.

### Шаг 0. Первый релиз (база для всего)

Репозиторий `povlyStream` публичен, релизы публикуются **в него же**
встроенным `GITHUB_TOKEN` (`permissions: contents: write` в workflow) —
секреты и variables для публикации НЕ нужны.

1. Первый релиз:

   ```bash
   git tag v0.1.0 && git push origin v0.1.0   # Release соберёт и опубликует
   ```

4. Проверить: на странице релиза лежат `povly-stream-linux-amd64.tar.gz`,
   `.deb`, `.rpm`, `.flatpak`, `.AppImage`, windows zip/setup.exe,
   `install.sh`, `checksums.txt`. Сверить с таблицей контракта
   (`packaging/README.md`).
5. Смоук: `curl -fsSL <ссылка install.sh> | bash` в домашний каталог
   (`--system` — в /usr, `--uninstall` — удалить).

### Шаг 1. AUR (CachyOS / Arch / Manjaro)

1. Аккаунт: [aur.archlinux.org/register](https://aur.archlinux.org/register/).
2. Отдельный SSH-ключ и профиль:

   ```bash
   ssh-keygen -f ~/.ssh/aur
   # публичный ~/.ssh/aur.pub вставить в профиль → My Account → SSH Keys
   cat >> ~/.ssh/config <<'EOF'
   Host aur.archlinux.org
     IdentityFile ~/.ssh/aur
     User aur
   EOF
   ```

3. Первая подача по `packaging/aur/README.md` (клон пустого репо →
   `PKGBUILD` + `LICENSE` + `.SRCINFO` → push). Версию/sha256 подставить
   через `packaging/common/release_meta.sh`.

   ```bash
   git -c init.defaultBranch=master clone ssh://aur@aur.archlinux.org/povly-stream-bin.git
   ```

4. После первой подачи: приватный ключ в секрет CI `AUR_SSH_PRIVATE_KEY`.
5. Проверка: `paru -S povly-stream-bin` (или yay) на Arch-машине.

### Шаг 2. winget (Windows 10/11)

1. Fork [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) под аккаунтом `povly`.
2. Сгенерировать манифесты версии (локально, из `checksums.txt` релиза):

   ```bash
   python3 packaging/winget/generate_manifests.py \
     --version 0.1.0 --checksums checksums.txt --out /tmp/winget --layout pkgs
   python3 packaging/winget/generate_manifests.py --validate /tmp/winget
   ```

3. Положить 3 файла в fork: `manifests/p/PovlyStream/PovlyStream/0.1.0/`
   → PR в `master` (гайд: doc/FirstContribution.md в winget-pkgs).
4. На Windows проверить перед PR: `winget install --manifest … -e` и
   `winget validate`.
5. CLA-бот → автовалидация → ревью. После принятия:
   - Secret `WINGET_TOKEN` — **classic** PAT со скоупами
     `public_repo` + `workflow`.
6. Проверка: следующая версия → `package-managers.yml` сам откроет PR;
   локально `winget upgrade` подхватит после мержа.

### Шаг 3. Homebrew tap (macOS 12+, Apple Silicon)

1. Создать публичный пустой репо `povly/homebrew-tap` (ветка `main`).
2. Скопировать `packaging/homebrew/Casks/povly-stream.rb` в
   `Casks/povly-stream.rb`, подставив version/sha256 из `checksums.txt`
   (артефакт `povly-stream-macos-arm64.tar.gz`). Закоммитить.
3. Secret `TAP_TOKEN` — fine-grained PAT (Contents: read/write, только этот репо).
4. Проверка на Mac:

   ```bash
   brew tap povly/tap && brew install --cask povly-stream
   ```

   Gatekeeper при первом запуске снимается `xattr -d com.apple.quarantine`
   (caveat в cask подсказывает).

### Шаг 4. Scoop bucket (Windows portable)

1. Создать публичный пустой репо `povly/scoop-bucket` (ветка `main`).
2. Скопировать `packaging/scoop/bucket/povly-stream.json` в
   `bucket/povly-stream.json`, подставив version/hash. Закоммитить.
3. Secret `BUCKET_TOKEN` — аналогично TAP_TOKEN.
4. Проверка: `scoop bucket add povly https://github.com/povly/scoop-bucket && scoop install povly-stream`.

### Шаг 5. APT и RPM-репозитории (Debian/Ubuntu/Mint, Fedora/openSUSE)

1. GPG-ключ подписи репозитория (можно один на оба канала):

   ```bash
   gpg --batch --gen-key <<'EOF'
   %no-protection
   Key-Type: RSA
   Key-Length: 4096
   Name-Real: povly-stream repo
   Name-Email: povly19995@gmail.com
   Expire-Date: 0
   %commit
   EOF
   # секрет в CI:
   gpg --list-secret-keys --with-colons | awk -F: '/^sec/{print $5; exit}'  # KEYID
   gpg --export-secret-keys --armor <KEYID> | base64 -w0   # → Secret GPG_PRIVATE_KEY
   ```

   (`%no-protection` — ключ без passphrase: защита уровнем CI-секрета,
   обычная практика для подписи репозиториев.)

2. Первый прогон `package-managers.yml` по тегу выложит в gh-pages и
   `apt/`, и `rpm/`, и `KEY.gpg` рядом.
3. Проверка (Ubuntu/Debian/Mint):

   ```bash
   curl -fsSL https://povly.github.io/povlyStream/apt/KEY.gpg \
     | sudo gpg --dearmor -o /usr/share/keyrings/povly-stream.gpg
   echo "deb [signed-by=/usr/share/keyrings/povly-stream.gpg] https://povly.github.io/povlyStream/apt stable main" \
     | sudo tee /etc/apt/sources.list.d/povly-stream.list
   sudo apt update && sudo apt install povly-stream
   ```

4. Проверка (Fedora): `packaging/rpm/README.md` (dnf config-manager +
   `rpm --import`); (openSUSE): `zypper ar`.

### Шаг 6. Nix flake (NixOS)

1. В релизном репо: каталог `nix/` ← `packaging/nix/flake.nix`.
   Плейсхолдеры можно оставить — CI закроет при первом прогоне.
2. Проверка: `nix run github:povly/povlyStream`.

### Шаг 7. Проверка автоматизации целиком

1. Поднять версию (`cargo smart-release`/руками) → тег `vX.Y.Z` → push.
2. Дождаться: `Release` → `Package managers` (секунд 20 — все каналы).
3. Каналы без секретов покажут `::notice::…skipped` — это норма;
   добавите секрет — канал включится сам.
4. AUR: `paru -Syu` видит `povly-stream-bin X.Y.Z` (после шагов 1).

### Шаг 6.5. Сайт: скачивание с сайта (удобнее GitHub)

1. Скопировать `packaging/website/download.html` на сайт как
   `…/download/index.html` (или вставить `embed.html`-виджет).
2. Включить Pages в релизном репо: Settings → Pages → Deploy from a
   branch → `gh-pages` (ветка появится после первого прогона
   `package-managers.yml`).
3. Проверка: на сайте видна версия; кнопки ведут на последний релиз;
   `https://povly.github.io/povlyStream/latest.json` отвечает.

### Таблица секретов и переменных CI

| Имя | Тип | Что это | Для какого канала |
|-----|-----|---------|-------------------|
| `AUR_SSH_PRIVATE_KEY` | Secret | приватный ключ аккаунта AUR | aur |
| `WINGET_TOKEN` | Secret | classic PAT (`public_repo`+`workflow`) | winget |
| `TAP_TOKEN` | Secret | PAT на `homebrew-tap` | tap |
| `BUCKET_TOKEN` | Secret | PAT на `scoop-bucket` | bucket |
| `GPG_PRIVATE_KEY` | Secret | `gpg --export-secret-keys --armor … \| base64 -w0` | apt/rpm |
| `GPG_PASSPHRASE` | Secret | пусто, если ключ без passphrase | apt/rpm |

---

## Каналы: детали

Коротко здесь; пошагово — `packaging/<канал>/README.md`.

### Arch / Manjaro / CachyOS — AUR (`povly-stream-bin`)

Суффикс `-bin` обязателен (prebuilt-пакет — правило ArchWiki). Зависимости
`libx11 libxcb libxkbcommon libxkbcommon-x11 openssl`; файлы — бинарник в
`/usr/bin`, темы, `.desktop`, иконки hicolor, metainfo. CachyOS-железо:
AUR: `install.sh` на Arch-семействе с `paru`/`yay` сам ставит пакет нужного
уровня из AUR (`povly-stream-bin` / `-v3-bin` / `-v4-bin`) — CachyOS-стиль;
отключается `--no-aur`, проверка — `--dry-run`. AUR ставит baseline; максимум — `install.sh` (сам выберет v4/v3/v2) или
сборка из исходников с `RUSTFLAGS="-C target-cpu=native"` (см.
`docs/releases.md`).

### Windows — winget и Scoop

winget: Inno Setup per-user (`packaging/windows/installer.iss`, тихая
установка поддерживается). Scoop: portable zip, `extract_dir`, ярлык,
`checkver: github` + `autoupdate` с hash из `checksums.txt`.

### macOS — Homebrew cask

Tap без критериев нотабельности (официальный `homebrew/cask` требует
30+ forks/watchers или 75+ stars — дорога на будущее). Бинарник без
подписи: caveat с `xattr`; полное решение — Apple Developer ID +
notarization в CI (отдельная задача, $99/год).

### Linux — APT/RPM-репозитории на GitHub Pages

`reprepro` (InRelease) и `createrepo_c` (подпись repomd) поверх gh-pages
релизного репо; пользовательские команды — `packaging/apt/README.md` и
`packaging/rpm/README.md`. Без GPG-ключа apt/dnf работать не будут —
ключ обязателен.

### Linux — NixOS

Flake с `fetchurl` + `autoPatchelfHook`; `openssl` в buildInputs
обязателен (native-tls для Kick). Flake живёт в релизном репо.

### Linux — AppImage

Уже собирается в релизе; с `updateinformation` + `.zsync` включается
самообновление через `appimageupdatetool`. AppImageHub (каталог
appimage.github.io) — подача отдельным PR, отложена до стабилизации.

### Fedora — COPR (опционально)

SRPM собирает `packaging/rpm/build_srpm.sh` (docker fedora); `Source0`
spec'а — публичный URL релиза; исходники тоже публичны, так что COPR без ограничений.
Загрузка SRPM в COPR — вручную (автоматизации нет).

## Flatpak и Snap — статус

- **Flathub** принимает GPL-3.0 приложение по стандартной FOSS-процедуре:
  публичный manifest, metainfo (готов), линтер и ревью permissions.
  Отложено — см. `packaging/flathub/README.md` (критерии старта).
- **Snap** — аккаунт издателя + snapcraft-манифест; бинарный repack
  возможен, но store-модерация — отдельная возня. Отложен до спроса.

## Обновления: ничего не ломается

Пользовательское живёт в каталоге конфига (`theme.json`, свои темы,
`twitch.json`) — ни один канал его не трогает. Приложение показывает
уведомление о новой версии (`src/infrastructure/update_check.rs`).

| Платформа | Как обновляться |
|-----------|-----------------|
| Из приложения | настройки → «Обновления»: portable — самообновление под уровень CPU; Windows — запускает установщик; deb/rpm — pkexec (polkit); pacman-хелперы (paru/yay/…) — терминал с готовой командой; AppImage — appimageupdatetool (.zsync); иначе — страница релизов |
| install.sh | повторный запуск (новые темы добавляются, конфиг сохраняется) |
| deb/rpm | `apt/dnf upgrade` через свой репозиторий |
| Arch/CachyOS | `pacman -Syu` (AUR-хелпер подхватит) |
| Windows setup | установщик поверх (Inno по AppId); `winget upgrade` |
| Windows zip | новый zip поверх; `scoop update` |
| macOS | `brew upgrade --cask povly-stream` |
| NixOS | `nix profile upgrade` / `nix run` |

Полный пользовательский разбор — `docs/app-guide.md` (§7).

## Диагностика

- Логи каналов: Actions → `Package managers` → конкретный job; пропуски
  — `::notice::…` с причиной (нет секрета / первый PR не принят /
  версия уже опубликована).
- Правки PKGBUILD/описаний **без смены версии** (re-run «Package
  managers»): у пользователей `paru`/`yay` может остаться закешированный
  клон AUR-репо — версия та же, помощник не предлагает обновление.
  Лечение: `rm -rf ~/.cache/paru/clone/<имя-пакета>` и повторный
  `paru -S <пакет>` (фидбек 2026-12-24: пути v3 в PKGBUILD).
- Локальная проверка любого канала: `packaging/<канал>/publish.sh
  --dry-run --keep-temp` (+ `--release-json/--checksums-file` фикстуры
  без сети). Сводная таблица проверок — `packaging/README.md` §Верификация.