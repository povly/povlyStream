# povly-stream

> Мультичат для стримеров: Twitch, YouTube, Kick и VK Видео Live в одном десктоп-окне.

[English](README.md) | Русский

Десктоп-приложение на Rust (gpui-kit / GPUI): читает чаты четырёх платформ
без официальных токенов, показывает родные смайлы, ведёт досье зрителя Twitch
(профиль, история, «подозрительные» статусы из EventSub). MVP — только чтение;
отправка сообщений и бот povlyBot — будущая фаза авторизации.

## Сборка и запуск

```bash
cargo build --release
./target/release/povly-stream
```

Требования: Rust (edition 2024), Vulkan-драйверы (GPUI). Сборка dev-профиля —
`cargo build`; тесты — `cargo test` (все тесты офлайновые, на фикстурах).

Логи — `tracing` через `RUST_LOG` (по умолчанию `debug`):

```bash
RUST_LOG=info ./target/release/povly-stream
```

## Возможности

- **Twitch** — анонимный IRC-чат (twitch-irc), цвета автора, картинки бейджей
  (тиры сабов; по Helix-токену), реальные удаления сообщений (CLEARMSG).
- **YouTube** — чат live-стримов через innertube без токена (video id или @хэндл),
  суперчат/стикеры/мембершип — системными сообщениями, эмодзи-runs картинками.
- **Kick** — анонимный WS-чат (Centrifugo, гостевой JWT): сообщения с родными
  смайлами, удаления, live-статусы канала, подарки/награды/пины акцентом.
- **VK Видео Live** — анонимный WS-чат (Centrifugo v2): сообщения с родными
  смайлами, упоминания и ссылки, live-статусы канала.
- **Смайлы** — BTTV / 7TV / FFZ + родные смайлы платформ в тексте сообщений,
  двухуровневый кеш (память + диск).
- **Досье зрителя Twitch** — карточка по клику на автора: профиль и история
  (Helix REST, токен по желанию), «подозрительные» статусы (EventSub WS).
- **Языки** — английский по умолчанию, русский перевод, переключение EN⇄RU на лету.

## Установка

Готовые сборки — в [релизах](https://github.com/povly/povlyStream/releases);
`install.sh` сам определит уровень вашего CPU и поставит самую быструю
подходящую сборку. Целостность проверяется `checksums.txt` (sha256 всех файлов).

| Платформа | Способ |
|-----------|--------|
| Arch / Manjaro / CachyOS | `paru -S povly-stream-bin` (AUR); под новые CPU — `povly-stream-v3-bin` / `povly-stream-v4-bin` |
| Ubuntu / Debian / Mint | APT-репозиторий `povly.github.io/povlyStream/apt` (см. `docs/packaging.md`) |
| Fedora / openSUSE | RPM-репозиторий `povly.github.io/povlyStream/rpm` или COPR (`docs/packaging.md`) |
| NixOS | `nix run github:povly/povlyStream` |
| Linux (любой) | `curl -fsSL <install.sh из релиза> \| bash` |
| Windows 10/11 | `winget install PovlyStream.PovlyStream` либо setup.exe из релиза |
| Windows (Scoop) | `scoop bucket add povly https://github.com/povly/scoop-bucket` → `scoop install povly-stream` |
| macOS 12+ (Apple Silicon) | `brew tap povly/tap && brew install --cask povly-stream` |

Все артефакты релиза:

| Файл | Что это |
|------|---------|
| `povly-stream-linux-amd64.tar.gz` (+ `-v2/-v3/-v4`) | portable: распаковать и запустить, рядом с бинарником лежит `themes/` |
| `povly-stream-linux-amd64.deb` / `.rpm` | установка с иконкой в меню приложений; всегда базовый уровень CPU |
| `povly-stream-linux-amd64.AppImage` | одиночный файл: `chmod +x` и запуск |
| `povly-stream-linux-amd64.flatpak` | `flatpak install ./…flatpak` |
| `povly-stream-linux-amd64-pgo.tar.gz` | Linux-сборка с PGO — см. ниже |
| `povly-stream-windows-amd64-setup.exe` (+ `-v2/-v3/-v4`) | per-user установщик: ярлык в «Пуск», деинсталлятор |
| `povly-stream-windows-amd64.zip` (+ варианты) | portable без установки |
| `povly-stream-macos-arm64.tar.gz` | Apple Silicon (M1 и новее); первый запуск: `xattr -d com.apple.quarantine povly-stream` |

Каналы пакетных менеджеров обновляются автоматически после каждого релиза
(`package-managers.yml`); инструкция сопровождающего по включению каналов —
[`docs/packaging.md`](docs/packaging.md).

## Сборки под ваш процессор

Каждый релиз собирается четыре раза — под разные поколения процессоров,
как пакеты в CachyOS:

| Суффикс | Инструкции | Примеры |
|---------|------------|---------|
| *(без суффикса)* | базовый x86-64 — работает везде | любой 64-битный Intel/AMD |
| `-v2` | SSE4.2 | Intel ~2009+, AMD Bulldozer+ |
| `-v3` | AVX2 | Intel Haswell 2013+, AMD Ryzen |
| `-v4` | AVX-512 | Intel Ice Lake+/Xeon, AMD Zen 4/5 |

Не знаете, что выбрать — берите базовую: работает везде, разница в скорости
не критична. CachyOS и новые машины — смело `-v3` или `-v4`. Или ставьте
через `install.sh` (он сам определит уровень вашего CPU). deb/rpm — всегда
базовые.

## PGO — сборка, натренированная на реальной работе

В каждом релизе Linux есть сборка с PGO (Profile-Guided Optimization):
приложение сначала «тренируется» на реальных задачах — читает чаты,
рисует интерфейс, обрабатывает смайлы — записывает самые горячие участки
кода, и компилятор оптимизирует именно их. Обычно даёт **+5–15%** на
том, что важно. Файл — `povly-stream-linux-amd64-pgo.tar.gz`.

## Обновления из приложения

Приложение само проверяет новые версии при запуске. Если вышла новая —
в шапке окна появляется кнопка «⬆ vX.Y.Z»:

1. Клик → настройки → «Обновить до vX.Y.Z»;
2. Скачивается сборка под ваш уровень CPU, проверяется sha256,
   заменяется бинарник;
3. Перезапуск — вы на новой версии. Настройки, темы и токены
   сохраняются.

На Linux-установках через пакетные менеджеры обновление идёт через
сам менеджер (`pacman -Syu`, `apt upgrade`) — приложение подскажет.

## Токены

MVP читает чаты **без токенов**. Единственный опциональный токен — Twitch Helix
(профиль в карточке зрителя и картинки бейджей): вводится в окне настроек
приложения и хранится локально в файле с правами 0600; в логи попадает только
маска. Переменные окружения/секреты в репозиторий не коммитятся никогда.

## Документация

| Документ | О чём |
|----------|-------|
| [docs/how-it-works.md](docs/how-it-works.md) | запуск, сборка, зависимости, конфиги — с обоснованиями |
| [docs/ui.md](docs/ui.md) | устройство интерфейса: как gpui рисует и обновляет |
| [docs/src-reference.md](docs/src-reference.md) | референс каждого файла `src/` |
| [docs/integrations.md](docs/integrations.md) | API платформ и смайлов, статусы «что реализовано» |
| [docs/emotes.md](docs/emotes.md) | архитектура смайлов, вендор-патчи gpui |
| [docs/gpui-kit.md](docs/gpui-kit.md) | справочник API gpui-kit |
| [docs/research/](docs/research/) | заметки исследований чужих API и протокола VK |
| [docs/releases.md](docs/releases.md) | релизы и CI |
| [docs/app-guide.md](docs/app-guide.md) | гайд: настройка, темы, обновления, каталоги |
| [docs/packaging.md](docs/packaging.md) | пакетные менеджеры всех дистрибутивов |

## Поддержка / Донат

Если povly-stream полезен — расскажите о нём другим стримерам, поставьте
звезду репозиторию или поддержите разработку донатом:

- **Boosty (бусти)** — [boosty.to/povly0](https://boosty.to/povly0)
- **DonatePay** — [donatepay.ru/don/povly0](https://donatepay.ru/don/povly0) (карты, СБП)
- **MemAlerts** — [memealerts.com/povly](https://memealerts.com/povly) — поддержка мемами
- **Telegram** — [t.me/povly0](https://t.me/povly0) — обратная связь и вопросы

## Лицензия

Код — [GPL-3.0](LICENSE): свободная лицензия — использовать, изменять
и распространять можно любым способом, в том числе коммерческим.
Единственное условие: форки и производные обязаны оставаться открытыми
под той же лицензией — прозрачность гарантирована законом.

Проприетарное лицензирование для коммерческих интеграций — по
отдельному соглашению с автором.
