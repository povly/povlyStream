#!/usr/bin/env python3
"""update_metainfo.py — регенерация блока <releases> в metainfo из git-тегов.

Теги вида v<ver> (X.Y.Z). Дата — дата коммита тега (git log %as).
Логирование: [metainfo][info|debug] на stderr. Ошибки — exit != 0.

Использование:
  update_metainfo.py                     # корень текущего git-репо
  update_metainfo.py --repo ПУТЬ         # произвольный репо
  update_metainfo.py --check             # только валидация (не писать)
"""
import argparse
import pathlib
import re
import subprocess
import sys

LOG_DEBUG = False
META_PATH = pathlib.Path(__file__).resolve().parent / "io.github.PovlyStream.PovlyStream.metainfo.xml"
BEGIN = "  <releases>"
END = "  </releases>"


def log_info(msg: str) -> None:
    print(f"[metainfo][info] {msg}", file=sys.stderr)


def log_debug(msg: str) -> None:
    if LOG_DEBUG:
        print(f"[metainfo][debug] {msg}", file=sys.stderr)


def die(msg: str) -> None:
    print(f"[metainfo][error] {msg}", file=sys.stderr)
    sys.exit(1)


def run(args: list, cwd: pathlib.Path) -> str:
    out = subprocess.run(args, cwd=cwd, capture_output=True, text=True)
    if out.returncode != 0:
        die(f"git {' '.join(args)} не удался: {out.stderr.strip()}")
    return out.stdout


def main() -> int:
    ap = argparse.ArgumentParser(description="regenerate <releases> from git tags")
    ap.add_argument("--repo", default=".")
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--debug", action="store_true")
    args = ap.parse_args()
    global LOG_DEBUG
    LOG_DEBUG = args.debug
    repo = pathlib.Path(args.repo).resolve()

    if not META_PATH.is_file():
        die(f"metainfo не найден: {META_PATH}")
    tags = [t for t in run(["git", "tag", "-l", "v*", "--sort=-v:refname"], repo).splitlines()
            if re.match(r"^v\d+(\.\d+){1,3}$", t)]
    if not tags:
        die("теги v* не найдены — блок <releases> не обновлён")
    entries = []
    for tag in tags[:30]:
        date = run(["git", "show", "-s", "--format=%as", tag], repo).strip()
        ver = tag[1:]
        entries.append(f'    <release version="{ver}" date="{date}"/>')
        log_debug(f"release {ver} @ {date}")
    block = "\n".join([BEGIN, "    <!-- generated: update_metainfo.py -->"] + entries + [END])

    text = META_PATH.read_text(encoding="utf-8")
    m = re.search(r"^\s*<releases>.*?</releases>", text, re.S | re.M)
    if not m:
        die("блок <releases> не найден в metainfo")
    if text[m.start():m.end()] == block:
        log_info("блок <releases> уже актуален")
        return 0
    new_text = text[:m.start()] + block + text[m.end():]
    if args.check:
        log_info("check: блок отличается от текущего (запись не выполнялась)")
        return 1
    META_PATH.write_text(new_text, encoding="utf-8")
    log_info(f"записано {len(entries)} release-записей: {', '.join(t[1:] for t in tags[:30])}")
    return 0


if __name__ == "__main__":
    sys.exit(main())