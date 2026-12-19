#!/usr/bin/env bash
# publish.sh — обновление манифеста povly-stream в собственном Scoop bucket
# povly/scoop-bucket при новом релизе.
#
# Токен BUCKET_TOKEN (PAT с правом push в povly/scoop-bucket) обязателен;
# отсутствие — ::notice и skip.
#
# Использование: publish.sh [--dry-run] [--tag vX.Y.Z]
#   [--release-json ФАЙЛ] [--checksums-file ФАЙЛ] [--keep-temp]

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RELEASE_META="$SCRIPT_DIR/../common/release_meta.sh"
BUCKET_REPO="${BUCKET_REPO:-povly/scoop-bucket}"
BUCKET_BRANCH="${BUCKET_BRANCH:-main}"
MANIFEST_PATH_IN_BUCKET="${MANIFEST_PATH_IN_BUCKET:-bucket/povly-stream.json}"
DRY_RUN="no"
KEEP_TEMP="no"
TAG_ARG=()
FIXTURE_ARGS=()

log_info()  { echo "[scoop_publish][info] $*" >&2; }
log_debug() { if [ "${RELEASE_META_LOG:-info}" = debug ]; then echo "[scoop_publish][debug] $*" >&2; fi; }
notice()    { echo "::notice::$*"; }
die()       { echo "[scoop_publish][error] $*" >&2; exit 1; }

while [ $# -gt 0 ]; do
	case "$1" in
		--dry-run) DRY_RUN="yes"; shift ;;
		--keep-temp) KEEP_TEMP="yes"; shift ;;
		--tag) TAG_ARG=(--tag "$2"); shift 2 ;;
		--release-json) FIXTURE_ARGS+=(--release-json "$2"); shift 2 ;;
		--checksums-file) FIXTURE_ARGS+=(--checksums-file "$2"); shift 2 ;;
		*) die "неизвестный аргумент: $1" ;;
	esac
done

command -v jq >/dev/null 2>&1 || die "jq не найден"

if [ -z "${BUCKET_TOKEN:-}" ]; then
	notice "BUCKET_TOKEN not set, skipping Scoop bucket update"
	exit 0
fi

VERSION="$(bash "$RELEASE_META" --get version "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
SHA256="$(bash "$RELEASE_META" --artifact povly-stream-windows-amd64.zip --get sha256 "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
[[ "$SHA256" =~ ^[0-9a-f]{64}$ ]] || die "sha256 не hex-64: '$SHA256'"
log_info "релиз v$VERSION, sha256=${SHA256:0:12}…"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/scoop-publish.XXXXXX")"
if [ "$KEEP_TEMP" = yes ]; then
	trap 'echo "[scoop_publish][info] временный каталог сохранён: $TMP_DIR" >&2' EXIT
else
	trap 'rm -rf "$TMP_DIR"' EXIT
fi

CLONE="$TMP_DIR/scoop-bucket"
log_info "клонирование $BUCKET_REPO"
git clone -q --depth 1 "https://x-access-token:${BUCKET_TOKEN}@github.com/${BUCKET_REPO}.git" "$CLONE" 2>/dev/null
cd "$CLONE"

MANIFEST="$MANIFEST_PATH_IN_BUCKET"
[ -f "$MANIFEST" ] || die "$MANIFEST не найден в bucket — первый манифест не создан (см. packaging/scoop/README.md)"
jq empty "$MANIFEST" || die "манифест не валидный JSON"

CURRENT_VERSION="$(jq -r '.version' "$MANIFEST")"
if [ "$CURRENT_VERSION" = "$VERSION" ]; then
	notice "bucket povly-stream уже на версии $VERSION — обновление не требуется"
	exit 0
fi
log_info "version: $CURRENT_VERSION -> $VERSION"

jq --arg v "$VERSION" --arg h "$SHA256" '
	.version = $v
	| .architecture["64bit"].url |= sub("REPLACE_VERSION"; $v)
	| .architecture["64bit"].hash = $h
' "$MANIFEST" > "$MANIFEST.tmp" && mv "$MANIFEST.tmp" "$MANIFEST"
grep -q 'REPLACE_VERSION\|REPLACE_SHA256' "$MANIFEST" && die "в манифесте остались плейсхолдеры"
jq -e --arg v "$VERSION" --arg h "$SHA256" '
	.version == $v and
	.architecture["64bit"].hash == $h and
	(.architecture["64bit"].url | contains("v" + $v))
' "$MANIFEST" >/dev/null || die "манифест после обновления не прошёл проверку"
log_debug "манифест обновлён и валидирован"

git config user.name "${BUCKET_GIT_NAME:-povly-release-bot}"
git config user.email "${BUCKET_GIT_EMAIL:-povly19995@gmail.com}"
git add "$MANIFEST"
git commit -q -m "povly-stream v$VERSION"
log_info "коммит создан: povly-stream v$VERSION"

if [ "$DRY_RUN" = yes ]; then
	notice "dry-run: push пропущен (изменения готовы в $CLONE)"
	exit 0
fi

git push -q origin "$BUCKET_BRANCH"
notice "Scoop bucket povly-stream обновлён до $VERSION"
log_info "готово"

