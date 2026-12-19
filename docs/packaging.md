# Пакетные менеджеры: интеграция по дистрибутивам

> Как попасть в пакетные менеджеры разных платформ при модели «два
> репозитория» (исходники приватные, релизы публичные): всё строится на
> **готовых артефактах релизов** — исходники не нужны. deb/rpm уже
> собираются (`nfpm.yaml`); здесь — способы «поставить и обновляться
> автоматически» на каждом канале.

## Матрица каналов

| Канал | Платформа | Трудоёмкость | Обновление | Исходники нужны |
|-------|-----------|--------------|------------|-----------------|
| AUR `povly-stream-bin` | Arch/Manjaro/**CachyOS** | низкая | yay/paru | нет |
| winget | Windows | низкая | winget upgrade | нет |
| Homebrew cask (свой tap) | macOS | низкая | brew upgrade | нет |
| Scoop bucket (свой) | Windows | низкая | scoop update | нет |
| APT-репозиторий | Debian/Ubuntu/Mint | средняя | apt upgrade | нет |
| RPM-репозиторий | Fedora/openSUSE | средняя | dnf upgrade | нет |
| Nix flake | NixOS | средняя | nix | нет |
| COPR | Fedora | средняя | dnf | **да** |
| Flatpak (Flathub) | Linux все | высокая | flatpak update | **да** |
| Snap Store | Linux все | средняя | snap refresh | нет |

**Рекомендуемый минимум на старте: AUR-bin + winget + Homebrew cask** —
все три не требуют исходников и работают прямо из артефактов релизов.
Файлы релиза уже содержат всё нужное: в Linux-архивах лежат
`povly-stream`, `themes/`, `povly-stream.desktop` и иконки PNG.

## Какой дистрибутив → что делать (шпаргалка)

| Дистрибутив | Способ | Команда пользователя |
|-------------|--------|----------------------|
| **CachyOS** | AUR `povly-stream-bin` (Arch-основы) + уровни v3/v4 из релиза | `paru -S povly-stream-bin` |
| **Arch / Manjaro / EndeavourOS** | AUR `povly-stream-bin` | `yay -S povly-stream-bin` |
| **Ubuntu 22.04+/Debian 12+** | deb из релиза | `sudo dpkg -i povly-stream-linux-amd64.deb` |
| **Debian/Ubuntu/Mint** (авто-обновления) | APT-репозиторий (GPG, GitHub Pages) | `sudo apt install povly-stream` |
| **Fedora** | rpm из релиза | `sudo dnf install ./povly-stream-linux-amd64.rpm` |
| **openSUSE** | rpm из релиза | `sudo zypper install ./povly-stream-linux-amd64.rpm` |
| **NixOS** | flake (fetchurl + autoPatchelf) | `nix run github:<owner>/povly-nix` |
| **Windows 10/11** | winget (или setup.exe) | `winget install PovlyStream` |
| **Windows (Scoop)** | свой bucket | `scoop install povly-stream` |
| **macOS 12+** | Homebrew cask | `brew install --cask povly-stream` |
| **любой Linux (portable)** | tar.gz из релиза | распаковать, `./povly-stream` (`themes/` рядом) |

Заметки по железу: на CachyOS для максимум-производительности качать
вариант `-v3`/`-v4` из релиза или собирать с `target-cpu=native`
(`docs/releases.md`); уровни v2/v3/v4 — только для CPU с SSE4.2/AVX2/
AVX-512 соответственно (список — `docs/releases.md`, раздел
«Варианты x86-64»).

## Arch / Manjaro / CachyOS — AUR (`povly-stream-bin`)

AUR — путь для CachyOS (устанавливается `paru -S povly-stream-bin`,
обновляется вместе с системой). Регистрация аккаунта на
aur.archlinux.org, затем:

```bash
git clone ssh://aur@aur.archlinux.org/povly-stream-bin.git
cd povly-stream-bin
```

`PKGBUILD` (скачивает готовый tar.gz релиза):

```bash
# Maintainer: Anatoly Porshnyov <povly19995@gmail.com>
pkgname=povly-stream-bin
pkgver=0.1.0
pkgrel=1
pkgdesc="Мультичат стримов: Twitch, YouTube, Kick, VK Video (готовый бинарник)"
arch=('x86_64')
url="https://github.com/<owner>/povly-stream-releases"
license=('LicenseRef-Proprietary')
depends=('libx11' 'libxcb' 'libxkbcommon' 'libxkbcommon-x11' 'openssl')
source=("$pkgname-$pkgver.tar.gz::$url/releases/download/v$pkgver/povly-stream-linux-amd64.tar.gz")
sha256sums=('')  # заполнить: sha256sum архива (или updpkgsums)

package() {
	install -Dm755 povly-stream-linux-amd64/povly-stream \
		"$pkgdir/usr/bin/povly-stream"
	install -Dm644 povly-stream-linux-amd64/themes/*.json \
		-t "$pkgdir/usr/share/povly-stream/themes"
	install -Dm644 povly-stream-linux-amd64/povly-stream.desktop \
		"$pkgdir/usr/share/applications/povly-stream.desktop"
	install -Dm644 povly-stream-linux-amd64/povly-stream-256.png \
		"$pkgdir/usr/share/icons/hicolor/256x256/apps/povly-stream.png"
	install -Dm644 povly-stream-linux-amd64/povly-stream-128.png \
		"$pkgdir/usr/share/icons/hicolor/128x128/apps/povly-stream.png"
}
```

Сгенерировать метаданные и запушить:

```bash
makepkg --printsrcinfo > .SRCINFO
git add PKGBUILD .SRCINFO && git commit && git push
```

Обновление версии: `pkgver=…` + `pkgrel=1` + `updpkgsums` + новая
`.SRCINFO`. Для CachyOS-железа продвинутые пользователи могут собрать
из AUR с `-C target-cpu=native` (см. `docs/releases.md`) — AUR
поддерживает `makepkg` с пользовательскими опциями через
`RUSTFLAGS` в `makepkg.conf`/окружении.

## CachyOS: как настроить v1–v4

### Шаг 1 — узнать уровень своего CPU

```bash
# свежий glibc сам перечисляет уровни (supported = ваш максимум):
/lib64/ld-linux-x86-64.so.2 --help | grep -E 'x86-64-v[234]'
# грубая проверка по флагам:
grep -q avx512f /proc/cpuinfo && echo 'v4-совместим'; \
grep -q avx2 /proc/cpuinfo && echo 'v3-совместим'; \
grep -q sse4_2 /proc/cpuinfo && echo 'v2-совместим'
```

### Как это устроено в самом CachyOS (для понимания аналогии)

CachyOS собирает свои репозитории по уровням: основной `cachyos`
(x86-64-v2-совместимый) и отдельные `[cachyos-v3]` / `[cachyos-v4]` в
`/etc/pacman.conf` — установщик ОС сам дописывает их, если CPU
поддерживает, и pacman берёт пакеты максимального доступного уровня.
Наши релизы работают так же, только уровень выбирается **суффиксом
файла**, а не отдельным репозиторием: `povly-stream-linux-amd64{-v2,-v3,-v4}`.

### Шаг 2 — поставить povly-stream нужного уровня

| Кто вы | Путь |
|--------|------|
| Обычный пользователь CachyOS/Arch | AUR `povly-stream-bin` — базовый, работает на любом CPU |
| Хочу максимум от своего железа | скачать из релиза `povly-stream-linux-amd64-v4.tar.gz` (или `-v3` по шагу 1) — распаковать, `themes/` рядом, `.desktop` в комплекте |
| Владелец исходников (вы) | локальная сборка с native:

```bash
RUSTFLAGS="-C target-cpu=native" cargo build --release
# подберёт максимум вашего CPU (CachyOS v4-железо → AVX-512 и т.д.)
```

Важно: `povly-stream-bin` из AUR — **бинарный** пакет (внутри готовый
артефакт релиза), поэтому «пересобрать под себя» из него нельзя —
native-вариант только из исходников или готовый `-vN` артефакт.
Собирать `-C target-cpu=native` в PKGBUILD для всех не имеет смысла:
native у каждого свой.

### Авто-установка одной командой (как в CachyOS)

`packaging/linux/install.sh` публикуется ассетом каждого релиза и делает
то же, что установщик CachyOS: сам определяет уровень CPU (glibc
`--help` + `/proc/cpuinfo`), качает соответствующий вариант
(v4/v3/v2/базовый), проверяет sha256 по `checksums.txt` и ставит
бинарник, темы, `.desktop` (с абсолютным Exec) и иконки:

```bash
curl -fsSL <ссылка install.sh из релиза> | bash   # в ~/.local
./install.sh --system                             # в /usr (sudo)
./install.sh v0.2.0                               # конкретная версия
./install.sh --uninstall                          # удаление (конфиг не трогается)
```

Темы: стандартные — в `<data>/povly-stream/themes` (обновляются при
переустановке), пользовательские правки — в каталоге конфига,
не затрагиваются. Обновление = повторный запуск.
`POVLY_RELEASES_REPO` внутри — константа: замените `<owner>` после
настройки релизного репозитория.

## Debian/Ubuntu/Mint — APT-репозиторий (продвинутый вариант)

 deb лежит в релизе — `sudo dpkg -i …deb` уже работает. Для
`apt upgrade` нужен собственный репозиторий: GitHub Pages публичного
релизного репо раздаёт статику — там можно держать apt-метаданные.

```bash
# в CI/локально: собрать индексы поверх папки с deb
dpkg-scanpackages --multiversion . > Packages
gzip -k Packages
# + обязательна GPG-подпись Release-файла (apt ругается на unsigned)
gpg --detach-sign --armor -o InRelease Release  # упрощённо: см. reprepro/aptly
```

Пользователь:

```bash
curl -fsSL https://<owner>.github.io/povly-stream-releases/apt/KEY.gpg \
  | sudo gpg --dearmor -o /usr/share/keyrings/povly-stream.gpg
echo "deb [signed-by=/usr/share/keyrings/povly-stream.gpg] https://<owner>.github.io/povly-stream-releases/apt ./" \
  | sudo tee /etc/apt/sources.list.d/povly-stream.list
sudo apt update && sudo apt install povly-stream
```

Без GPG-ключа apt будет выдавать предупреждения/отказ — ключ генерируется
один раз и живёт в секретах CI. Альтернатива без своего репо: PPA нельзя
(исходники закрыты), но можно сторонние PPA-зеркала — не рекомендуется.

## Fedora/openSUSE — RPM и COPR

- Прямая установка уже работает: `sudo dnf install ./povly-stream-linux-amd64.rpm`.
- Свой RPM-репозиторий — как apt: `createrepo_c` поверх папки rpm на
  GitHub Pages, `/etc/yum.repos.d/povly-stream.repo` (подпись GPG
  аналогично).
- **COPR** требует публичные исходники (собирает SRPM из git) — пока
  репозиторий кода приватный, недоступно. Разблокируется, если когда-нибудь
  откроете исходники или заведёте публичное зеркало исходников релизов.

## NixOS — flake

```nix
{
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  outputs = { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
    in {
      packages.${system}.default = pkgs.stdenv.mkDerivation {
        name = "povly-stream";
        version = "0.1.0";
        src = pkgs.fetchurl {
          url = "https://github.com/<owner>/povly-stream-releases/releases/download/v0.1.0/povly-stream-linux-amd64.tar.gz";
          sha256 = pkgs.lib.fakeSha256; # первый запуск подскажет хеш
        };
        sourceRoot = "povly-stream-linux-amd64";
        nativeBuildInputs = [ pkgs.autoPatchelfHook ];
        buildInputs = with pkgs; [
          stdenv.cc.cc libxcb libxkbcommon libxkbcommon-x11 openssl
          xorg.libX11 libGL
        ];
        installPhase = ''
          install -Dm755 povly-stream $out/bin/povly-stream
          cp -r themes $out/share/povly-stream/themes
        '';
      };
    };
}
```

Двоичный пакет: `autoPatchelfHook` переписывает пути к glibc/OpenSSL.
Ключ OpenSSL в buildInputs обязателен — нативный WS Kick идёт через
OpenSSL (tokio-tungstenite native-tls).

## macOS — Homebrew cask (свой tap)

```bash
# свой публичный репо <owner>/homebrew-tap, файл Casks/povly-stream.rb
cask "povly-stream" do
  version "0.1.0"
  sha256 "…" # sha256 архива tar.gz
  url "https://github.com/<owner>/povly-stream-releases/releases/download/v#{version}/povly-stream-macos-arm64.tar.gz"
  name "PovlyStream"
  desc "Stream chats in one window: Twitch, YouTube, Kick, VK"
  homepage "https://github.com/<owner>/povly-stream-releases"

  binary "povly-stream-macos-arm64/povly-stream"
end
```

Пользователь: `brew tap <owner>/tap && brew install --cask povly-stream`.

**Каверз Gatekeeper**: бинарь не подписан и не нотаризован — при первом
запуске macOS блокирует. Сейчас снимается вручную
(`xattr -d com.apple.quarantine povly-stream`); правильное решение —
Apple Developer ID + `codesign` + notarization в CI (отдельная задача,
нужен аккаунт Apple Developer $99/год).

## Windows — winget

Манифест подаётся PR'ом в публичный репозиторий
`microsoft/winget-pkgs` (издатель = вы, вендор подтверждается по
домену/репозиторию — для первого PR достаточно GitHub-аккаунта автора
проекта). Три файла на версию, например
`manifests/p/PovlyStream/PovlyStream/0.1.0/PovlyStream.PovlyStream.installer.yaml`:

```yaml
PackageIdentifier: PovlyStream.PovlyStream
PackageVersion: 0.1.0
Installers:
  - Architecture: x64
    InstallerType: inno
    InstallerUrl: https://github.com/<owner>/povly-stream-releases/releases/download/v0.1.0/povly-stream-windows-amd64-setup.exe
    InstallerSha256: <SHA256 установщика>
    Scope: user
```

Плюс `…locale.yaml` (описание) и `…yaml` (метаданные). Пользователь:
`winget install PovlyStream`, обновление — `winget upgrade`.
Тихая установка Inno Setup поддерживается из коробки
(`/VERYSILENT` — у нас per-user, см. `packaging/windows/installer.iss`).

## Windows — Scoop bucket (свой репозиторий)

Публичный репо `<owner>/scoop-bucket`, файл `bucket/povly-stream.json`:

```json
{
  "version": "0.1.0",
  "architecture": { "64bit": { "url": "https://github.com/<owner>/povly-stream-releases/releases/download/v0.1.0/povly-stream-windows-amd64.zip", "hash": "<SHA256 zip>" } },
  "extract_dir": "povly-stream-windows-amd64",
  "bin": "povly-stream.exe",
  "shortcuts": [ [ "povly-stream.exe", "PovlyStream" ] ],
  "checkver": { "github": "https://github.com/<owner>/povly-stream-releases" },
  "autoupdate": { "architecture": { "64bit": { "url": "https://github.com/<owner>/povly-stream-releases/releases/download/v$version/povly-stream-windows-amd64.zip" } } }
}
```

Пользователь: `scoop bucket add povly https://github.com/<owner>/scoop-bucket`
→ `scoop install povly-stream`. С `autoupdate` манифест обновляется
одной правкой `version` (или ботом `scoop checkup`-подобным в CI).

## Flatpak и Snap — почему не сейчас

- **Flathub** требует воспроизводимую сборку из **публичных исходников**
  (manifest в репозитории Flathub) — при приватном коде не пройти.
  Вариант «repack чужого бинарника» проходит только для проприетарного
  софта с подтверждением прав — флатхаб-модерация попросит доказательства.
- **Snap** — аккаунт издателя и snapcraft-манифест; бинарный repack
  возможен, но store-модерация и крэденсиалы — отдельная возня. Отложить,
  если спрос не появится.

## Обновления: по каждой ОС, ничего не ломается

Всё пользовательское живёт в каталоге конфига (`theme.json`, свои темы,
`twitch.json`) — установщики его не трогают, поэтому обновление и
удаление не теряют настройки. Приложение раз за запуск показывает
уведомление о новой версии (`src/infrastructure/update_check.rs`).

| Платформа | Как обновляться |
|-----------|-----------------|
| Из приложения | настройки → «Обновления»: portable — самообновление под свой уровень x86-64; Windows — запускает установщик; deb/rpm — pkexec (polkit-пароль), при неудаче терминал; pacman + хелперы (paru/yay/pikaur/trizen/aura, CachyOS/AUR) — терминал с готовой командой, без хелпера `sudo pacman -S`; Flatpak — подсказка; если всё недоступно — подсказка + страница релизов |
| Linux (install.sh) | повторный запуск скрипта — новые темы добавляются, правки в конфиге сохраняются |
| Linux (deb/rpm) | новый пакет поверх либо `apt/dnf upgrade` через свой репозиторий |
| Arch/CachyOS (AUR) | `pacman -Syu` (AUR-хелпер подхватит) |
| Windows (setup.exe) | новый установщик поверх — Inno обновляет in-place по AppId; `winget upgrade` |
| Windows (zip/Scoop) | новый zip поверх / `scoop update` |
| macOS | `brew upgrade --cask povly-stream` |

Полный пользовательский разбор — `docs/app-guide.md` (§7).

## Автоматизация (следующий шаг)

Один workflow (`package-managers.yml`) по завершении релиза:
1. считает sha256 артефактов;
2. открывает PR в winget-pkgs с манифестами новой версии;
3. коммитит новый `pkgver` в AUR (`git push` в aur-remote с SSH-ключом
   в секретах);
4. обновляет cask/bucket в своих tap-репозиториях (deploy key).

Пока версий мало (ежемесячные теги) — руками хватает; автоматизировать
стоит, когда релизы станут регулярными.

## Чек-лист первого запуска интеграции

1. Заменить `<owner>` во всех примерах на реальный owner релизного репо.
2. AUR: аккаунт → создать `povly-stream-bin` → PKGBUILD/.SRCINFO → push.
3. winget: PR с манифестами 3 файлов в winget-pkgs.
4. Homebrew: репо `homebrew-tap` → cask → «инструкция на сайте».
5. Проверить обновление: поднять `pkgver` в PKGBUILD → `paru -Syu`
   подхватывает; `winget upgrade` видит новую версию.