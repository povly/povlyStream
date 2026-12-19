#!/usr/bin/env python3
"""make_latest.py — генерирует latest.json для сайта из параметров релиза.

latest.json публикуется как ассет релиза и копируется на Pages
(package-managers.yml). Сайт читает его статически: без GitHub API,
без лимитов и без токена.

Использование:
  make_latest.py REPO TAG BASE_URL PUBLISHED_AT   # stdout = JSON

REPO         owner/name релизного репо
TAG          тег релиза (vX.Y.Z)
BASE_URL     https://github.com/<repo>/releases/download/<tag>
PUBLISHED_AT UTC-метка публикации (ISO 8601)
"""
import json
import re
import sys


def die(msg: str) -> None:
    print(f"[make_latest][error] {msg}", file=sys.stderr)
    sys.exit(1)


def main() -> int:
    if len(sys.argv) != 5:
        die("использование: make_latest.py REPO TAG BASE_URL PUBLISHED_AT")
    repo, tag, base, published = sys.argv[1:5]
    if not re.match(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$", repo):
        die(f"REPO подозрительный: {repo!r}")
    if not re.match(r"^v\d+(\.\d+){1,3}$", tag):
        die(f"TAG должен быть vX.Y.Z: {tag!r}")
    if not (base.startswith("https://") and tag in base):
        die(f"BASE_URL должен быть https и содержать тег: {base!r}")

    def a(name: str) -> str:
        return f"{base}/{name}"

    latest_dl = f"https://github.com/{repo}/releases/latest/download"
    data = {
        "name": "povly-stream",
        "version": tag.lstrip("v"),
        "tag": tag,
        "published_at": published,
        "release_url": f"https://github.com/{repo}/releases/tag/{tag}",
        "download": {
            "linux": {
                "install_sh": f"{latest_dl}/install.sh",
                "portable": a("povly-stream-linux-amd64.tar.gz"),
                "deb": a("povly-stream-linux-amd64.deb"),
                "rpm": a("povly-stream-linux-amd64.rpm"),
                "appimage": a("povly-stream-linux-amd64.AppImage"),
                "flatpak": a("povly-stream-linux-amd64.flatpak"),
                "v3": a("povly-stream-linux-amd64-v3.tar.gz"),
                "v4": a("povly-stream-linux-amd64-v4.tar.gz"),
            },
            "windows": {
                "setup": a("povly-stream-windows-amd64-setup.exe"),
                "zip": a("povly-stream-windows-amd64.zip"),
                "v3_setup": a("povly-stream-windows-amd64-v3-setup.exe"),
            },
            "macos": {
                "portable": a("povly-stream-macos-arm64.tar.gz"),
            },
        },
        "channels": {
            "aur": "povly-stream-bin",
            "winget": "PovlyStream.PovlyStream",
            "brew": "povly/tap povly-stream",
            "scoop": "povly povly-stream",
            "nix": f"github:{repo}",
        },
        "checksums": a("checksums.txt"),
    }
    json.dump(data, sys.stdout, ensure_ascii=False, indent=2)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())