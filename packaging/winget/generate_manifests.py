#!/usr/bin/env python3
"""Генератор манифестов winget для релиза povly-stream.

По checksums.txt релиза создаёт три манифеста для первого PR в
microsoft/winget-pkgs (далее обновляет vedantmgoyal9/winget-releaser
автоматически). Структура имен и полей — по официальной схеме
manifest 1.6.0: <id>.yaml (version), <id>.installer.yaml, <id>.locale.yaml.

Использование:
  generate_manifests.py --version 0.2.0 --out DIR [--repo OWNER/NAME] [--layout flat|pkgs]
  generate_manifests.py --validate DIR

sha256 берётся из checksums.txt (--checksums ФАЙЛ) артефакта
povly-stream-windows-amd64-setup.exe; без файла — скачивается из релиза.
Логирование: [winget_gen][info|debug] на stderr; ошибки — exit != 0.
"""
import argparse
import pathlib
import re
import sys

LOG_DEBUG = False

def log_info(msg: str) -> None:
    print(f"[winget_gen][info] {msg}", file=sys.stderr)

def log_debug(msg: str) -> None:
    if LOG_DEBUG:
        print(f"[winget_gen][debug] {msg}", file=sys.stderr)

def die(msg: str) -> None:
    print(f"[winget_gen][error] {msg}", file=sys.stderr)
    sys.exit(1)

VERSION_RE = re.compile(r'^\d+(\.\d+){1,3}$')
SHA256_RE = re.compile(r'^[0-9a-f]{64}$')
ARTIFACT = 'povly-stream-windows-amd64-setup.exe'
TEMPLATES_DIR = pathlib.Path(__file__).resolve().parent / 'templates'


def sha256_from_checksums(path: pathlib.Path, artifact: str) -> str:
    log_debug(f'checksums: {path}')
    for line in path.read_text(encoding='utf-8').splitlines():
        parts = line.split()
        if len(parts) == 2 and parts[1] == artifact:
            if not SHA256_RE.match(parts[0]):
                die(f'sha256 для {artifact} не hex-64: {parts[0]}')
            return parts[0]
    die(f'артефакт {artifact} не найден в {path}')


def fields(args) -> dict:
    version = args.version.lstrip('v')
    if not VERSION_RE.match(version):
        die(f'версия не похожа на X.Y.Z: {version}')
    repo = args.repo
    base = f'https://github.com/{repo}/releases/download/v{version}'
    sums = pathlib.Path(args.checksums) if args.checksums else None
    if sums is not None:
        if not sums.is_file():
            die(f'checksums не найден: {sums}')
        sha = sha256_from_checksums(sums, ARTIFACT)
    else:
        die('--checksums обязателен в оффлайн-режиме (автоскачивание не реализовано)')
    log_debug(f'sha256( {ARTIFACT} ) = {sha}')
    return {
        'version': version,
        'installer_url': f'{base}/{ARTIFACT}',
        'installer_sha256': sha,
        'package_url': f'https://github.com/{repo}',
    }


def generate(args) -> int:
    ctx = fields(args)
    out = pathlib.Path(args.out)
    root = out / 'manifests' / 'p' / 'PovlyStream' / 'PovlyStream' / ctx['version'] if args.layout == 'pkgs' else out
    root.mkdir(parents=True, exist_ok=True)
    written = []
    for name, tpl in (('installer', 'installer.yaml.tpl'), ('locale', 'locale.yaml.tpl'), ('version', 'version.yaml.tpl')):
        body = (TEMPLATES_DIR / tpl).read_text(encoding='utf-8').format(**ctx)
        target = root / f'PovlyStream.PovlyStream.{name}.yaml' if name != 'version' else root / 'PovlyStream.PovlyStream.yaml'
        target.write_text(body, encoding='utf-8')
        log_info(f'создан {target}')
        written.append(target)
    ok = all(validate_file(p) for p in written)
    if not ok:
        die('валидация сгенерированных манифестов не прошла')
    log_info(f'готово: версия {ctx["version"]}, файлов {len(written)}')
    return 0


def parse_simple(path: pathlib.Path) -> list:
    """Минимальный разбор YAML верхнего уровня: список (key, indent). Без дублей."""
    keys = []
    for raw in path.read_text(encoding='utf-8').splitlines():
        line = raw.rstrip()
        if not line or line.lstrip().startswith('#'):
            continue
        m = re.match(r'^(\s*)([A-Za-z][A-Za-z0-9]*):', line)
        if not m:
            continue
        indent, key = len(m.group(1)), m.group(2)
        if indent == 0:
            keys.append(key)
    dupes = {k for k in keys if keys.count(k) > 1}
    if dupes:
        die(f'{path}: дублирующиеся ключи верхнего уровня: {sorted(dupes)}')
    return keys


REQUIRED = {
    'version': {'PackageIdentifier', 'PackageVersion', 'DefaultLocale', 'ManifestType', 'ManifestVersion'},
    'installer': {'PackageIdentifier', 'PackageVersion', 'Installers', 'ManifestType', 'ManifestVersion'},
    'defaultLocale': {'PackageIdentifier', 'PackageVersion', 'PackageLocale', 'Publisher', 'ManifestType', 'ManifestVersion'},
}


def validate_file(path: pathlib.Path) -> bool:
    text = path.read_text(encoding='utf-8')
    keys = parse_simple(path)
    mtype = None
    for line in text.splitlines():
        m = re.match(r'^ManifestType:\s*(\S+)', line)
        if m:
            mtype = m.group(1)
    if mtype not in REQUIRED:
        die(f'{path}: неизвестный ManifestType: {mtype}')
    missing = REQUIRED[mtype] - set(keys)
    if missing:
        die(f'{path}: отсутствуют ключи: {sorted(missing)}')
    m = re.search(r'^\s*PackageVersion:\s*(\S+)', text, re.M)
    if m and not VERSION_RE.match(m.group(1)):
        die(f'{path}: PackageVersion некорректна: {m.group(1)}')
    m = re.search(r'^\s*InstallerSha256:\s*(\S+)', text, re.M)
    if m and not SHA256_RE.match(m.group(1)):
        die(f'{path}: InstallerSha256 некорректен: {m.group(1)}')
    m = re.search(r'^\s*InstallerUrl:\s*(\S+)', text, re.M)
    if m and not m.group(1).startswith('https://'):
        die(f'{path}: InstallerUrl должен быть https')
    log_debug(f'валиден: {path} ({mtype})')
    return True


def validate_dir(args) -> int:
    root = pathlib.Path(args.validate)
    names = ['PovlyStream.PovlyStream.yaml', 'PovlyStream.PovlyStream.installer.yaml', 'PovlyStream.PovlyStream.locale.yaml']
    targets = [root / n for n in names]
    for t in targets:
        if not t.is_file():
            die(f'не найден {t}')
    ok = all(validate_file(t) for t in targets)
    log_info(f'валидация DIR={root}: {"OK" if ok else "FAIL"}')
    return 0 if ok else 1


def main() -> int:
    ap = argparse.ArgumentParser(description='winget manifests generator')
    ap.add_argument('--version')
    ap.add_argument('--repo', default='povly/povly-stream-releases')
    ap.add_argument('--checksums')
    ap.add_argument('--out', default='.')
    ap.add_argument('--layout', choices=['flat', 'pkgs'], default='flat')
    ap.add_argument('--validate')
    ap.add_argument('--debug', action='store_true')
    args = ap.parse_args()
    global LOG_DEBUG
    LOG_DEBUG = args.debug
    if args.validate:
        return validate_dir(args)
    if not args.version:
        die('укажите --version или --validate DIR')
    return generate(args)


if __name__ == '__main__':
    sys.exit(main())
