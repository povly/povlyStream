#!/usr/bin/env bash
# build_srpm.sh — сборка povly-stream-<ver>-1.src.rpm из spec (docker fedora).
# Готовый SRPM загружается вручную в COPR (см. packaging/rpm/README.md,
# раздел COPR). OPTIONAL: канал заводится по желанию владельца.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RELEASE_META="$SCRIPT_DIR/../common/release_meta.sh"
SRC_DIR="$(mktemp -d "${TMPDIR:-/tmp}/srpm-src.XXXXXX")"
trap 'rm -rf "$SRC_DIR"' EXIT

log_info() { echo "[srpm_build][info] $*" >&2; }
die()      { echo "[srpm_build][error] $*" >&2; exit 1; }

command -v docker >/dev/null 2>&1 || die "docker недоступен"

VERSION="$(bash "$RELEASE_META" --get version)"
# Source0 SRPM скачивает сам rpmbuild; для сборки SRPM артефакт не нужен,
# но проверим доступность URL заранее (release_meta заодно отдаёт url).
URL="$(bash "$RELEASE_META" --artifact povly-stream-linux-amd64.tar.gz --get url)"
log_info "релиз v$VERSION, Source0=$URL"

mkdir -p "$SRC_DIR/SOURCES"
cp "$SCRIPT_DIR/povly-stream.spec" "$SRC_DIR/"
sed -i "s/^Version:.*/Version:        $VERSION/" "$SRC_DIR/povly-stream.spec"
# rpmbuild -bs считает чексуммы источников: Source0 должен лежать в SOURCES.
log_info "скачивание артефакта в SOURCES"
TAR_URL="$(bash "$RELEASE_META" --artifact povly-stream-linux-amd64.tar.gz --get url)"
EXP_SHA="$(bash "$RELEASE_META" --artifact povly-stream-linux-amd64.tar.gz --get sha256)"
curl -sfL --retry 3 -o "$SRC_DIR/SOURCES/povly-stream-linux-amd64.tar.gz" "$TAR_URL" \
	|| die "скачивание tar.gz не удалось (релизный репо доступен?)"
ACT_SHA="$(sha256sum "$SRC_DIR/SOURCES/povly-stream-linux-amd64.tar.gz" | cut -d' ' -f1)"
[ "$ACT_SHA" = "$EXP_SHA" ] || die "sha256 tar.gz не совпал"

log_info "rpmbuild -bs в docker fedora"
docker run --rm -v "$SRC_DIR:/work" fedora:latest bash -c '
	set -e
	dnf install -y -q rpm-build >/dev/null
	mkdir -p /work/rpmbuild/{SPECS,SOURCES,RPMS,SRPMS}
	cp /work/povly-stream.spec /work/rpmbuild/SPECS/
	cp /work/SOURCES/* /work/rpmbuild/SOURCES/
	rpmbuild -bs --define "_topdir /work/rpmbuild" /work/rpmbuild/SPECS/povly-stream.spec
	chown -R $(stat -c %u /work):$(stat -c %g /work) /work/rpmbuild/SRPMS
' || die "rpmbuild -bs не удался"
SRPM_FILE="$(find "$SRC_DIR/rpmbuild/SRPMS" -name '*.src.rpm' 2>/dev/null | head -1 || true)"
if [ -n "$SRPM_FILE" ]; then
	log_info "SRPM готов: $SRPM_FILE"
else
	die "SRPM не найден после сборки"
fi
log_info "SRPM собран — заберите файл из контейнера: пересоберите с сохранённым контейнером или используйте --save"
log_info "готово (подробности COPR в packaging/rpm/README.md)"