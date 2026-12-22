# povly-stream

> A multichat for streamers: Twitch, YouTube, Kick and VK Video Live in one desktop window.

English | [Русский](README.ru.md)

A desktop app in Rust (gpui-kit / GPUI): reads chats from four platforms
without official tokens, shows native emotes, and keeps a Twitch viewer
dossier (profile, history, "suspicious" statuses from EventSub). The MVP is
read-only; sending messages and the povlyBot are a future authorization phase.

## Build and run

```bash
cargo build --release
./target/release/povly-stream
```

Requirements: Rust (edition 2024), Vulkan drivers (GPUI). Dev-profile build —
`cargo build`; tests — `cargo test` (all tests are offline, on fixtures).

Logs — `tracing` via `RUST_LOG` (default `debug`):

```bash
RUST_LOG=info ./target/release/povly-stream
```

## Features

- **Twitch** — anonymous IRC chat (twitch-irc), author colors, badge images
  (sub tiers; with a Helix token), real message deletions (CLEARMSG).
- **YouTube** — live stream chat via innertube without a token (video id or
  @handle); superchats / stickers / memberships as system messages, emoji runs
  as images.
- **Kick** — anonymous WS chat (Centrifugo, guest JWT): messages with native
  emotes, deletions, channel live statuses, gifts / rewards / pins highlighted.
- **VK Video Live** — anonymous WS chat (Centrifugo v2): messages with native
  emotes, mentions and links, channel live statuses.
- **Emotes** — BTTV / 7TV / FFZ + native platform emotes in message text,
  two-level cache (memory + disk).
- **Twitch viewer dossier** — a card on author click: profile and history
  (Helix REST, optional token), "suspicious" statuses (EventSub WS).
- **Languages** — English by default, Russian translation, live EN⇄RU toggle.

## Installation

Ready-made builds are in the
[releases](https://github.com/povly/povlyStream/releases); `install.sh`
detects your CPU level and installs the fastest compatible build. Integrity is
verified with `checksums.txt` (sha256 of every file).

| Platform | Method |
|----------|--------|
| Arch / Manjaro / CachyOS | `paru -S povly-stream-bin` (AUR); for newer CPUs — `povly-stream-v3-bin` / `povly-stream-v4-bin` |
| Ubuntu / Debian / Mint | APT repository `povly.github.io/povlyStream/apt` (see `docs/packaging.md`) |
| Fedora / openSUSE | RPM repository `povly.github.io/povlyStream/rpm` or COPR (`docs/packaging.md`) |
| NixOS | `nix run github:povly/povlyStream` |
| Linux (any) | `curl -fsSL <install.sh from a release> \| bash` |
| Windows 10/11 | `winget install PovlyStream.PovlyStream` or setup.exe from a release |
| Windows (Scoop) | `scoop bucket add povly https://github.com/povly/scoop-bucket` → `scoop install povly-stream` |
| macOS 12+ (Apple Silicon) | `brew tap povly/tap && brew install --cask povly-stream` |

All release artifacts:

| File | What it is |
|------|------------|
| `povly-stream-linux-amd64.tar.gz` (+ `-v2/-v3/-v4`) | portable: unpack and run; `themes/` sits next to the binary |
| `povly-stream-linux-amd64.deb` / `.rpm` | installs with an app-menu icon; always the base CPU level |
| `povly-stream-linux-amd64.AppImage` | single file: `chmod +x` and run |
| `povly-stream-linux-amd64.flatpak` | `flatpak install ./…flatpak` |
| `povly-stream-linux-amd64-pgo.tar.gz` | Linux build with PGO — see below |
| `povly-stream-windows-amd64-setup.exe` (+ `-v2/-v3/-v4`) | per-user installer: Start-menu shortcut, uninstaller |
| `povly-stream-windows-amd64.zip` (+ variants) | portable, no install |
| `povly-stream-macos-arm64.tar.gz` | Apple Silicon (M1 and newer); first run: `xattr -d com.apple.quarantine povly-stream` |

Package-manager channels are updated automatically after every release
(`package-managers.yml`); the maintainer guide for enabling the channels is
[`docs/packaging.md`](docs/packaging.md).

## Builds for your CPU

Every release is built four times — for different processor generations,
like CachyOS packages:

| Suffix | Instructions | Examples |
|--------|--------------|----------|
| *(no suffix)* | baseline x86-64 — works everywhere | any 64-bit Intel/AMD |
| `-v2` | SSE4.2 | Intel ~2009+, AMD Bulldozer+ |
| `-v3` | AVX2 | Intel Haswell 2013+, AMD Ryzen |
| `-v4` | AVX-512 | Intel Ice Lake+/Xeon, AMD Zen 4/5 |

Not sure what to pick — take the base build: it works everywhere and the
speed difference is not critical. CachyOS and newer machines — go straight
to `-v3` or `-v4`. Or just use `install.sh` (it detects your CPU level).
deb/rpm are always base.

## PGO — a build trained on real work

Every Linux release ships a PGO (Profile-Guided Optimization) build: the app
first "trains" on real tasks — reading chats, drawing the UI, processing
emotes — recording the hottest code paths, and the compiler optimizes exactly
those. Typically **+5–15%** on what matters. The file is
`povly-stream-linux-amd64-pgo.tar.gz`.

## In-app updates

The app checks for new versions on startup. When one is out, an
"⬆ vX.Y.Z" button appears in the window header:

1. Click → settings → "Update to vX.Y.Z";
2. The build for your CPU level is downloaded, sha256-verified, and the
   binary is replaced;
3. Restart — you are on the new version. Settings, themes and tokens are
   preserved.

On Linux installs via package managers, updates go through the manager itself
(`pacman -Syu`, `apt upgrade`) — the app will tell you.

## Tokens

The MVP reads chats **without tokens**. The only optional token is Twitch
Helix (viewer-card profile and badge images): entered in the app settings and
stored locally in a file with 0600 permissions; only a mask ever reaches the
logs. Environment variables / secrets are never committed to the repository.

## Documentation

| Document | About |
|----------|-------|
| [docs/how-it-works.md](docs/how-it-works.md) | running, building, dependencies, configs — with rationale |
| [docs/ui.md](docs/ui.md) | UI internals: how gpui draws and updates |
| [docs/src-reference.md](docs/src-reference.md) | a reference of every `src/` file |
| [docs/integrations.md](docs/integrations.md) | platform and emote APIs, "what's implemented" statuses |
| [docs/emotes.md](docs/emotes.md) | emote architecture, gpui vendor patches |
| [docs/gpui-kit.md](docs/gpui-kit.md) | gpui-kit API reference |
| [docs/research/](docs/research/) | research notes on third-party APIs and the VK protocol |
| [docs/releases.md](docs/releases.md) | releases and CI |
| [docs/app-guide.md](docs/app-guide.md) | guide: settings, themes, updates, directories |
| [docs/packaging.md](docs/packaging.md) | package managers for every distro |

## Support / Donate

If povly-stream is useful to you — tell other streamers about it, star the
repo, or support the development with a donation:

- **Boosty** — [boosty.to/povly0](https://boosty.to/povly0)
- **DonatePay** — [donatepay.ru/don/povly0](https://donatepay.ru/don/povly0) (cards, SBP)
- **MemAlerts** — [memealerts.com/povly](https://memealerts.com/povly) — support via memes
- **Telegram** — [t.me/povly0](https://t.me/povly0) — feedback and questions

## License

The code is [GPL-3.0](LICENSE): a free license — use, modify and distribute
in any way, including commercially. The only condition: forks and derivatives
must stay open under the same license — transparency is guaranteed by law.

Proprietary licensing for commercial integrations — by separate agreement
with the author.
