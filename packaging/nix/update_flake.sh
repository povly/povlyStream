#!/usr/bin/env bash
# update_flake.sh — обновление nix/flake.nix в публичном релизном репо
# при новом релизе (version + SRI sha256).
#
# Flake живёт в самом релизном репо (каталог nix/), поэтому скрипт клонирует
# его main-ветку, правит nix/flake.nix и пушит. Токен POVLY_RELEASES_TOKEN
# обязателен; отсутствие — ::notice и skip.
#
# Использование: update_flake.sh [--dry-run] [--tag vX.Y.Z]
#   [--release-json ФАЙЛ] [--checksums-file ФАЙЛ] [--keep-temp]

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RELEASE_META="$SCRIPT_DIR/../common/release_meta.sh"
REPO="${REPO:-povly/povlyStream}"
BRANCH="${RELEASES_BRANCH:-main}"
FLAKE_PATH_IN_REPO="${FLAKE_PATH_IN_REPO:-nix/flake.nix}"
DRY_RUN="no"
KEEP_TEMP="no"
TAG_ARG=()
FIXTURE_ARGS=()

log_info()  { echo "[nix_publish][info] $*" >&2; }
log_debug() { if [ "${RELEASE_META_LOG:-info}" = debug ]; then echo "[nix_publish][debug] $*" >&2; fi; }
notice()    { echo "::notice::$*"; }
die()       { echo "[nix_publish][error] $*" >&2; exit 1; }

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

if [ -z "${POVLY_RELEASES_TOKEN:-}" ]; then
	notice "POVLY_RELEASES_TOKEN not set, skipping nix flake update"
	exit 0
fi

command -v python3 >/dev/null 2>&1 || die "python3 не найден (конвертация hex→SRI)"

VERSION="$(bash "$RELEASE_META" --get version "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
HEX_SHA="$(bash "$RELEASE_META" --artifact povly-stream-linux-amd64.tar.gz --get sha256 "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
[[ "$HEX_SHA" =~ ^[0-9a-f]{64}$ ]] || die "sha256 не hex-64: '$HEX_SHA'"
SRI="sha256-$(python3 -c 'import base64,sys; print(base64.b64encode(bytes.fromhex(sys.argv[1])).decode())' "$HEX_SHA")"
log_info "релиз v$VERSION, SRI=${SRI:0:24}…"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/nix-publish.XXXXXX")"
if [ "$KEEP_TEMP" = yes ]; then
	trap 'echo "[nix_publish][info] временный каталог сохранён: $TMP_DIR" >&2' EXIT
else
	trap 'rm -rf "$TMP_DIR"' EXIT
fi

CLONE="$TMP_DIR/releases"
log_info "клонирование main $REPO"
git clone -q --depth 1 --branch "$BRANCH" \
	"https://x-access-token:${POVLY_RELEASES_TOKEN}@github.com/${REPO}.git" "$CLONE" 2>/dev/null
cd "$CLONE"

FLAKE="$FLAKE_PATH_IN_REPO"
[ -f "$FLAKE" ] || die "$FLAKE не найден в релизном репо — первый flake не добавлен (см. packaging/nix/README.md)"

CURRENT_VERSION="$(sed -n 's/^      version = "\(.*\)";$/\1/p' "$FLAKE")"
if [ "$CURRENT_VERSION" = "$VERSION" ]; then
	notice "nix flake уже на версии $VERSION — обновление не требуется"
	exit 0
fi
log_info "version: $CURRENT_VERSION -> $VERSION"

sed -i "s|^      version = \".*\";|      version = \"$VERSION\";|" "$FLAKE"
# Строка целиком, с хвостовым комментарием: иначе подпись с версией
# остаётся от старого релиза (фидбек 2026-12-24: «v0.2.0» при sha от 0.3.0).
sed -i "s|^      sha256 = \".*$|      sha256 = \"$SRI\"; # SRI от povly-stream-linux-amd64.tar.gz v$VERSION|" "$FLAKE"
grep -q 'REPLACE_VERSION\|REPLACE_SHA256' "$FLAKE" && die "в flake остались плейсхолдеры"
grep -q "^      sha256 = \"sha256-" "$FLAKE" || die "SRI-хеш не записан"
log_debug "flake обновлён"

git config user.name "${NIX_GIT_NAME:-povly-release-bot}"
git config user.email "${NIX_GIT_EMAIL:-povly19995@gmail.com}"
git add "$FLAKE"
git commit -q -m "nix: povly-stream v$VERSION"
log_info "коммит создан: nix povly-stream v$VERSION"

if [ "$DRY_RUN" = yes ]; then
	notice "dry-run: push пропущен (изменения готовы в $CLONE)"
	exit 0
fi

git push -q origin "$BRANCH"
notice "nix flake обновлён до $VERSION"
log_info "готово"