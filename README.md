# povly-stream

> Мультичат для стримеров: Twitch, YouTube, Kick и VK Видео Live в одном десктоп-окне.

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
- **VK Видео Live** (экспериментально) — анонимное чтение по Centrifugo-протоколу.
- **Смайлы** — BTTV / 7TV / FFZ + родные смайлы платформ в тексте сообщений,
  двухуровневый кеш (память + диск).
- **Досье зрителя Twitch** — карточка по клику на автора: профиль и история
  (Helix REST, токен по желанию), «подозрительные» статусы (EventSub WS).

## Установка

Готовые сборки — в [релизах](https://github.com/povly/povlyStream/releases);
`install.sh` сам выбирает вариант под уровень CPU (x86-64 v1–v4).

| Платформа | Способ |
|-----------|--------|
| Arch / Manjaro / CachyOS | `paru -S povly-stream-bin` (AUR) |
| Ubuntu / Debian / Mint | свой APT-репозиторий (см. `docs/packaging.md`) |
| Fedora / openSUSE | свой RPM-репозиторий или COPR (`docs/packaging.md`) |
| NixOS | `nix run github:povly/povlyStream` |
| Linux (любой) | `curl -fsSL <install.sh из релиза> \| bash` |
| Windows 10/11 | `winget install PovlyStream` либо setup.exe из релиза |
| Windows (Scoop) | свой bucket (`docs/packaging.md`) |
| macOS 12+ | `brew tap povly/tap && brew install --cask povly-stream` |

Каналы обновляются автоматически после каждого релиза
(`package-managers.yml`); инструкция сопровождающего по включению
каналов — [`docs/packaging.md`](docs/packaging.md).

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

## Лицензия

Код и бинарники — [PolyForm Noncommercial 1.0.0](LICENSE):

- **можно** — использовать, копировать, модифицировать для личных и любых
  некоммерческих целей;
- **нельзя** — продавать и использовать в коммерческих продуктах
  (коммерческая лицензия только у автора);
- **форки прозрачны** — получатели кода получают ту же лицензию,
  производные не могут «уйти в закрытые».
