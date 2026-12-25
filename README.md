# povly-stream

> A multichat for streamers: Twitch, YouTube, Kick, VK Video Live and GoodGame in one desktop window.

English | [Русский](README.ru.md)

A desktop app for streamers: watch chats from five platforms in one window, with native emotes (BTTV / 7TV / FFZ / GoodGame) and a Twitch viewer dossier. Watching needs **no tokens or accounts**; sending messages is a future authorization phase. Free and open source.

[![Download for Windows](https://img.shields.io/badge/%E2%AC%87%20Download-Windows-0078D4?logo=windows&logoColor=white)](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-windows-amd64-setup.exe) [![Download for macOS](https://img.shields.io/badge/%E2%AC%87%20Download-macOS-111111?logo=apple&logoColor=white)](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-macos-arm64-app.zip) [![Get for Linux](https://img.shields.io/badge/%E2%AC%87%20Get-Linux-f9bc00?logo=linux&logoColor=black)](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-linux-amd64.deb) **[All downloads →](https://github.com/povly/povlyStream/releases/latest)**

---

## 📥 Install

**System requirements:** Windows 10+ · macOS 12+ (Apple Silicon) · any 64-bit Linux distro with a Vulkan driver (Mesa for AMD/Intel, proprietary driver for NVIDIA).

### 🪟 Windows 10/11

**[Download the installer](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-windows-amd64-setup.exe)** — run it, find povly-stream in the Start menu. Done.

- Don't want to install? Grab the [portable .zip](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-windows-amd64.zip) — unpack and run.
- Works on any 64-bit CPU. Have a newer one (Intel 2013+, any Ryzen)? The faster [-v3 installer](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-windows-amd64-v3-setup.exe) is for you.

### 🍎 macOS 12+ (Apple Silicon)

**[Download for Mac](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-macos-arm64-app.zip)** — unpack, drag **PovlyStream.app** into Applications. Done.

- First launch: right-click the app → **Open** (or `xattr -d com.apple.quarantine povly-stream` in a terminal).
- Prefer the terminal? [Portable tar.gz](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-macos-arm64.tar.gz) — bare binary for manual setups.

### 🐧 Linux

Pick your distro — every package is a ready download, no building required:

- **Ubuntu / Debian / Mint** — connect our apt repository once, then `sudo apt install povly-stream` (updates arrive with `apt upgrade`, like any system package):

  ```bash
  curl -fsSL https://povly.github.io/povlyStream/apt/KEY.gpg | sudo gpg --dearmor -o /usr/share/keyrings/povly-stream.gpg
  curl -fsSL https://povly.github.io/povlyStream/apt/povly-stream.list | sudo tee /etc/apt/sources.list.d/povly-stream.list
  sudo apt update && sudo apt install povly-stream
  ```

  No repo? Grab the [.deb](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-linux-amd64.deb) → `sudo apt install ./povly-stream-linux-amd64.deb`.
- **Fedora / openSUSE** — add our rpm repository once, then `sudo dnf install povly-stream`:

  ```bash
  sudo dnf config-manager addrepo --from-repofile=https://povly.github.io/povlyStream/rpm/povly-stream.repo
  sudo dnf install povly-stream        # openSUSE: sudo zypper ar <тот же .repo> && sudo zypper in povly-stream
  ```

  No repo? Grab the [.rpm](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-linux-amd64.rpm) → `sudo dnf install ./povly-stream-linux-amd64.rpm`.
- **Arch / Manjaro / CachyOS** — from AUR: `paru -S povly-stream-bin`; newer CPUs: `paru -S povly-stream-v3-bin` / `povly-stream-v4-bin`
- **Any distro** — [AppImage](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-linux-amd64.AppImage): one file, `chmod +x` and run · or [Flatpak](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-linux-amd64.flatpak): `flatpak install ./povly-stream-linux-amd64.flatpak`
- **NixOS** — `nix run github:povly/povlyStream`
- **Wanna the fastest build?** [install.sh](https://github.com/povly/povlyStream/releases/latest/download/install.sh) (`curl … | bash`) detects your CPU level and installs the fastest compatible variant; or grab a [portable tar.gz](https://github.com/povly/povlyStream/releases/latest/download/povly-stream-linux-amd64.tar.gz) manually (keep `themes/` next to the binary)

### ❓ Which build for my CPU?

Every release comes in four speeds, like CachyOS packages:

| Suffix | Needs | Typical CPU |
|--------|-------|-------------|
| *(no suffix)* | nothing — works everywhere | any 64-bit Intel/AMD |
| `-v2` | SSE4.2 | Intel ~2009+, AMD Bulldozer+ |
| `-v3` | AVX2 | Intel Haswell 2013+, all AMD Ryzen |
| `-v4` | AVX-512 | Intel Ice Lake+/Xeon, AMD Ryzen 7000+ |

**Not sure — take the base build**, it works everywhere (the speed difference is not critical). `install.sh` and in-app updates always pick the right one for you. deb/rpm are always base.

---

## ✨ What you get

- **Five platforms, one window** — Twitch, YouTube, Kick, VK Video Live, GoodGame; merge them all or filter by platform with the tabs (green/yellow dots show what's connected).
- **Native emotes** — BTTV / 7TV / FFZ and platform emotes right in the text, with a fast two-level cache.
- **OBS overlay** — put your chat on the scene: built-in local server, style editor with live preview, presets and app themes. Browser Source → done.
- **Twitch viewer dossier** — click a nick: profile, recent messages and "suspicious" statuses from EventSub. Bot spam in history collapses into a single line with a ×N counter.
- **Everything reads chats anonymously** — no tokens, no accounts.
- **21 themes**, dark and light, live switching.
- **English and Russian** — toggle in the title bar.
- **Self-updating** — the app checks for new versions and offers a one-click update (verified by sha256).

Details per platform: Twitch (IRC, author colors, badge images, message deletions), YouTube (live chat via innertube, superchats/stickers/memberships), Kick (Centrifugo WS, gifts/rewards/pins), VK Video Live (Centrifugo v2), GoodGame (chat WS v2, guest read-only, native emotes).

## 🔄 Updates

The app checks for new versions on startup. When one is out, an **"⬆ vX.Y.Z"** button appears in the window header: click → settings → "Update to vX.Y.Z" — the update is downloaded, sha256-verified and installed. Settings, themes and tokens are preserved.

On Linux, installs via package managers update through the manager itself (`pacman -Syu`, `apt upgrade`) — the app will tell you.

## 🔑 Tokens

Watching needs **no tokens**. The only optional one is Twitch Helix (viewer card profile and badge images): entered in the app settings, stored locally with 0600 permissions; only a mask ever reaches the logs. Environment variables / secrets are never committed to the repository.

## 📦 All release files

| File | What it is |
|------|------------|
| `povly-stream-windows-amd64-setup.exe` (+ `-v2/-v3/-v4`) | per-user installer: Start-menu shortcut, uninstaller |
| `povly-stream-windows-amd64.zip` (+ variants) | portable, no install |
| `povly-stream-macos-arm64-app.zip` | macOS install: unpack, drag PovlyStream.app into Applications |
| `povly-stream-macos-arm64.tar.gz` | portable binary (Apple Silicon, M1 and newer) |
| `povly-stream-linux-amd64.tar.gz` (+ `-v2/-v3/-v4`) | portable: unpack and run; keep `themes/` next to the binary |
| `povly-stream-linux-amd64.deb` / `.rpm` | installs with an app-menu icon; always base CPU level |
| `povly-stream-linux-amd64.AppImage` / `.flatpak` | single file / installable bundle |
| `povly-stream-linux-amd64-pgo.tar.gz` | Linux build trained with PGO (+5–15% on hot paths) |
| `checksums.txt` / `install.sh` | sha256 of every file / CPU-detecting installer |

Package-manager channels update automatically after every release; the maintainer guide is [docs/packaging.md](docs/packaging.md).

---

## 🛠 Building from source

```bash
cargo build --release
./target/release/povly-stream
```

Requirements: Rust (edition 2024), Vulkan drivers (GPUI). Dev-profile build — `cargo build`; tests — `cargo test` (all offline, on fixtures). Logs — `tracing` via `RUST_LOG` (default `debug`): `RUST_LOG=info ./target/release/povly-stream`.

## ⚙️ What's under the hood

- **Rust** (edition 2024), one process: UI + chat actors in a tokio runtime.
- **gpui-kit / GPUI** — the UI engine of the Zed editor, vendored with patches.
- **Platform adapters**: `twitch-irc` (IRC), YouTube innertube (no token), Kick and VK Video Live over Centrifugo WebSockets, GoodGame chat WS v2 (guest) — each behind a `ChatTransport` port, so adding a platform touches no core code.
- **Emotes**: BTTV / 7TV / FFZ adapters behind an `EmoteProvider` port, a memory + disk cache, and message tokenization done once at arrival.

A deeper tour — [docs/how-it-works.md](docs/how-it-works.md).

## 📚 Documentation

| Document | About |
|----------|-------|
| [docs/app-guide.md](docs/app-guide.md) | user guide: settings, themes, updates, directories |
| [docs/how-it-works.md](docs/how-it-works.md) | running, building, dependencies, configs — with rationale |
| [docs/ui.md](docs/ui.md) | UI internals: how gpui draws and updates |
| [docs/src-reference.md](docs/src-reference.md) | a reference of every `src/` file |
| [docs/integrations.md](docs/integrations.md) | platform and emote APIs, "what's implemented" statuses |
| [docs/emotes.md](docs/emotes.md) | emote architecture, gpui vendor patches |
| [docs/gpui-kit.md](docs/gpui-kit.md) | gpui-kit API reference |
| [docs/releases.md](docs/releases.md) | releases and CI |
| [docs/packaging.md](docs/packaging.md) | package managers for every distro |
| [docs/research/](docs/research/) | research notes on third-party APIs and the VK protocol |

## ❤️ Support / Donate

If povly-stream is useful to you — tell other streamers about it, star the repo, or support the development:

- **Boosty** — [boosty.to/povly0](https://boosty.to/povly0)
- **DonatePay** — [donatepay.ru/don/povly0](https://donatepay.ru/don/povly0) (cards, SBP)
- **MemAlerts** — [memealerts.com/povly](https://memealerts.com/povly) — support via memes
- **Telegram** — [t.me/povly0](https://t.me/povly0) — feedback and questions

## ⚖️ License

The code is [GPL-3.0](LICENSE): a free license — use, modify and distribute in any way, including commercially. The only condition: forks and derivatives must stay open under the same license — transparency is guaranteed by law.

Proprietary licensing for commercial integrations — by separate agreement with the author.