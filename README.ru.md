# povly-stream

> Мультичат для стримеров: Twitch, YouTube, Kick и VK Видео Live в одном десктоп-окне.

[English](README.md) | Русский

Десктоп-приложение для стримеров: чаты четырёх платформ в одном окне, родные
смайлы (BTTV / 7TV / FFZ) и досье зрителя Twitch. Для просмотра **не нужны
токены и аккаунты**; отправка сообщений — будущая фаза авторизации.
Бесплатно и с открытым кодом.

[![Скачать для Windows](https://img.shields.io/badge/%E2%AC%87%20%D0%A1%D0%BA%D0%B0%D1%87%D0%B0%D1%82%D1%8C-Windows-0078D4?logo=windows&logoColor=white)](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-windows-amd64-setup.exe)
[![Скачать для macOS](https://img.shields.io/badge/%E2%AC%87%20%D0%A1%D0%BA%D0%B0%D1%87%D0%B0%D1%82%D1%8C-macOS-111111?logo=apple&logoColor=white)](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-macos-arm64.dmg)
[![Взять для Linux](https://img.shields.io/badge/%E2%AC%87%20%D0%92%D0%B7%D1%8F%D1%82%D1%8C-Linux-f9bc00?logo=linux&logoColor=black)](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-linux-amd64.deb)
**[Все загрузки →](https://github.com/povly/povlyStream/releases/latest)**

---

## 📥 Установка

### 🪟 Windows 10/11

**[Скачать установщик](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-windows-amd64-setup.exe)**
— запусти, найди povly-stream в меню «Пуск». Готово.

- Не хочешь ставить? Возьми
  [портативный .zip](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-windows-amd64.zip) — распакуй и запускай.
- Работает на любом 64-битном CPU. Если у тебя новый (Intel 2013+, любой Ryzen) —
  возьми побыстрее:
  [-v3 установщик](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-windows-amd64-v3-setup.exe).

### 🍎 macOS 12+ (Apple Silicon)

**[Скачать для Mac](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-macos-arm64.dmg)**
— открой образ, перетащи **PovlyStream** в «Программы». Готово.

- Первый запуск: правый клик по приложению → **Открыть** (или
  `xattr -d com.apple.quarantine povly-stream` в терминале).
- Любишь терминал? [Портативная tar.gz](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-macos-arm64.tar.gz)
  — голый бинарник для ручной установки.

### 🐧 Linux

Выбирай дистрибутив — каждый пакет это готовая загрузка, собирать ничего не надо:

- **Ubuntu / Debian / Mint** — подключи наш apt-репозиторий один раз, затем
  `sudo apt install povly-stream` (обновления приходят с `apt upgrade`, как у
  любого системного пакета):

  ```bash
  curl -fsSL https://povly.github.io/povlyStream/apt/KEY.gpg | sudo gpg --dearmor -o /usr/share/keyrings/povly-stream.gpg
  echo "deb [signed-by=/usr/share/keyrings/povly-stream.gpg] https://povly.github.io/povlyStream/apt stable main" | sudo tee /etc/apt/sources.list.d/povly-stream.list
  sudo apt update && sudo apt install povly-stream
  ```

  Не хочешь репо? [Скачай .deb](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-linux-amd64.deb)
  → `sudo apt install ./povly-stream-linux-amd64.deb`.
- **Fedora / openSUSE** — подключи rpm-репозиторий один раз, затем
  `sudo dnf install povly-stream`:

  ```bash
  sudo dnf config-manager addrepo --from-repofile=https://povly.github.io/povlyStream/rpm/povly-stream.repo
  sudo dnf install povly-stream        # openSUSE: sudo zypper ar <тот же .repo> && sudo zypper in povly-stream
  ```

  Не хочешь репо? [Скачай .rpm](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-linux-amd64.rpm)
  → `sudo dnf install ./povly-stream-linux-amd64.rpm`.
- **Arch / Manjaro / CachyOS** — из AUR: `paru -S povly-stream-bin`;
  новые CPU: `paru -S povly-stream-v3-bin` / `povly-stream-v4-bin`
- **Любой дистрибутив** — [AppImage](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-linux-amd64.AppImage):
  один файл, `chmod +x` и запуск · или [Flatpak](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-linux-amd64.flatpak):
  `flatpak install ./povly-stream-linux-amd64.flatpak`
- **NixOS** — `nix run github:povly/povlyStream`
- **Хочешь самую быструю сборку?** [install.sh](https://github.com/povly/povlyStream/releases/latest/download/install.sh)
  (`curl … | bash`) определит уровень CPU и поставит самую быструю совместимую
  сборку; или возьми [портативный .tar.gz](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-linux-amd64.tar.gz)
  вручную (держи `themes/` рядом с бинарником)

**Debian / Ubuntu / Mint через apt-репозиторий** — подключи один раз, обновления
приходят вместе с `apt upgrade`:

```bash
curl -fsSL https://povly.github.io/povlyStream/apt/KEY.gpg | sudo gpg --dearmor -o /usr/share/keyrings/povly-stream.gpg
echo "deb [signed-by=/usr/share/keyrings/povly-stream.gpg] https://povly.github.io/povlyStream/apt stable main" | sudo tee /etc/apt/sources.list.d/povly-stream.list
sudo apt update && sudo apt install povly-stream
```

### ❓ Какую сборку брать под мой CPU?

Каждый релиз собирается в четырёх скоростях, как пакеты CachyOS:

| Суффикс | Нужны | Типичный CPU |
|---------|-------|--------------|
| *(без суффикса)* | ничего — работает везде | любой 64-битный Intel/AMD |
| `-v2` | SSE4.2 | Intel ~2009+, AMD Bulldozer+ |
| `-v3` | AVX2 | Intel Haswell 2013+, весь AMD Ryzen |
| `-v4` | AVX-512 | Intel Ice Lake+/Xeon, AMD Ryzen 7000+ |

**Сомневаешься — бери базовую**: работает везде (разница в скорости не
критична). `install.sh` и автообновление в приложении всегда выбирают
подходящую сами. deb/rpm — всегда базовые.

---

## ✨ Что внутри

- **Четыре платформы, одно окно** — Twitch, YouTube, Kick, VK Видео Live;
  объединяй всё или фильтруй вкладками (зелёные/жёлтые точки показывают, что
  подключено).
- **Родные смайлы** — BTTV / 7TV / FFZ и платформенные прямо в тексте, с
  быстрым двухуровневым кешем.
- **Досье зрителя Twitch** — клик по нику: профиль, последние сообщения и
  «подозрительные» статусы из EventSub. Бот-спам в истории схлопывается в
  одну строку со счётчиком ×N.
- **Все чаты читаются анонимно** — без токенов и аккаунтов.
- **21 тема**, тёмные и светлые, переключение на лету.
- **Английский и русский** — переключение в шапке окна.
- **Самообновляется** — приложение проверяет новые версии и предлагает
  обновление в один клик (проверка sha256).

Подробности по платформам: Twitch (IRC, цвета автора, картинки бейджей,
удаление сообщений), YouTube (live-чат через innertube, суперчаты/стикеры/мембершипы),
Kick (Centrifugo WS, подарки/награды/пины), VK Видео Live (Centrifugo v2).

## 🔄 Обновления

Приложение проверяет новые версии при старте. Когда выходит новая, в шапке
окна появляется кнопка **«⬆ vX.Y.Z»**: клик → настройки → «Обновить до
vX.Y.Z» — обновление скачается, проверится по sha256 и установится.
Настройки, темы и токены сохраняются.

На Linux установка через пакетные менеджеры обновляется самим менеджером
(`pacman -Syu`, `apt upgrade`) — приложение подскажет.

## 🔑 Токены

Для просмотра **токены не нужны**. Единственный необязательный — Twitch Helix
(профиль в карточке зрителя и картинки бейджей): вводится в настройках
приложения, хранится локально в файле с правами 0600; в логи попадает только
маска. Переменные окружения / секреты в репозиторий не коммитятся.

## 📦 Все файлы релиза

| Файл | Что это |
|------|---------|
| `povly-stream-windows-amd64-setup.exe` (+ `-v2/-v3/-v4`) | установщик «для себя»: ярлык в «Пуск», деинсталлятор |
| `povly-stream-windows-amd64.zip` (+ варианты) | портативная, без установки |
| `povly-stream-linux-amd64.tar.gz` (+ `-v2/-v3/-v4`) | портативная: распакуй и запускай; `themes/` держи рядом с бинарником |
| `povly-stream-linux-amd64.deb` / `.rpm` | ставится с иконкой в меню приложений; всегда базовый уровень CPU |
| `povly-stream-linux-amd64.AppImage` / `.flatpak` | один файл / устанавливаемый бандл |
| `povly-stream-linux-amd64-pgo.tar.gz` | Linux-сборка, обученная PGO (+5–15% на горячих путях) |
| `povly-stream-macos-arm64.tar.gz` | Apple Silicon (M1 и новее) |
| `checksums.txt` / `install.sh` | sha256 каждого файла / установщик с определением CPU |

Каналы пакетных менеджеров обновляются автоматически после каждого релиза;
гайд мейнтейнера — [docs/packaging.md](docs/packaging.md).

---

## 🛠 Сборка из исходников

```bash
cargo build --release
./target/release/povly-stream
```

Требования: Rust (edition 2024), Vulkan-драйверы (GPUI). Сборка dev-профиля —
`cargo build`; тесты — `cargo test` (все офлайновые, на фикстурах). Логи —
`tracing` через `RUST_LOG` (по умолчанию `debug`):
`RUST_LOG=info ./target/release/povly-stream`.

## ⚙️ На чём это написано

- **Rust** (edition 2024), один процесс: UI и актёры чатов в tokio-рантайме.
- **gpui-kit / GPUI** — UI-движок редактора Zed, вендорится с патчами.
- **Адаптеры платформ**: `twitch-irc` (IRC), innertube YouTube (без токена),
  Kick и VK Видео Live через Centrifugo-WebSocket — каждый за портом
  `ChatTransport`, так что новая платформа не трогает ядро.
- **Смайлы**: адаптеры BTTV / 7TV / FFZ за портом `EmoteProvider`, кеш
  память + диск, токенизация сообщений — один раз при поступлении.

Более глубокий тур — [docs/how-it-works.md](docs/how-it-works.md).

## 📚 Документация

| Документ | О чём |
|----------|-------|
| [docs/app-guide.md](docs/app-guide.md) | гайд: настройки, темы, обновления, каталоги |
| [docs/how-it-works.md](docs/how-it-works.md) | запуск, сборка, зависимости, конфиги — с обоснованиями |
| [docs/ui.md](docs/ui.md) | устройство UI: как gpui рисует и обновляется |
| [docs/src-reference.md](docs/src-reference.md) | справочник каждого файла `src/` |
| [docs/integrations.md](docs/integrations.md) | API платформ и смайлов, статусы «что реализовано» |
| [docs/emotes.md](docs/emotes.md) | архитектура смайлов, вендор-патчи gpui |
| [docs/gpui-kit.md](docs/gpui-kit.md) | справочник API gpui-kit |
| [docs/releases.md](docs/releases.md) | релизы и CI |
| [docs/packaging.md](docs/packaging.md) | пакетные менеджеры для всех дистрибутивов |
| [docs/research/](docs/research/) | заметки исследований чужих API и протокола VK |

## ❤️ Поддержать

Если povly-stream полезен — расскажи о нём другим стримерам, поставь звезду
репозиторию или поддержи разработку:

- **Boosty** — [boosty.to/povly0](https://boosty.to/povly0)
- **DonatePay** — [donatepay.ru/don/povly0](https://donatepay.ru/don/povly0) (карты, СБП)
- **MemAlerts** — [memealerts.com/povly](https://memealerts.com/povly) — поддержка мемами
- **Telegram** — [t.me/povly0](https://t.me/povly0) — обратная связь и вопросы

## ⚖️ Лицензия

Код — [GPL-3.0](LICENSE): свободная лицензия — используй, меняй и
распространяй как угодно, включая коммерчески. Единственное условие: форки и
производные остаются открытыми под той же лицензией — прозрачность
гарантирована законом.

Проприетарное лицензирование для коммерческих интеграций — по отдельной
договорённости с автором.