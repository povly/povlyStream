#!/usr/bin/env bash
# publish.sh — обновление cask povly-stream в собственном Homebrew tap
# povly/homebrew-tap при новом релизе.
#
# Вызывается из package-managers.yml. Токен TAP_TOKEN (PAT с правом push
# в povly/homebrew-tap) обязателен; отсутствие — ::notice и skip.
#
# Использование: publish.sh [--dry-run] [--tag vX.Y.Z]
#   [--release-json ФАЙЛ] [--checksums-file ФАЙЛ] [--keep-temp]
#
# Зависимости: git, curl, jq (для валидации), release_meta.sh.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RELEASE_META="$SCRIPT_DIR/../common/release_meta.sh"
TAP_REPO="${TAP_REPO:-povly/homebrew-tap}"
TAP_BRANCH="${TAP_BRANCH:-main}"
CASK_PATH_IN_TAP="${CASK_PATH_IN_TAP:-Casks/povly-stream.rb}"
DRY_RUN="no"
KEEP_TEMP="no"
TAG_ARG=()
FIXTURE_ARGS=()

log_info()  { echo "[brew_publish][info] $*" >&2; }
notice()    { echo "::notice::$*"; }
die()       { echo "[brew_publish][error] $*" >&2; exit 1; }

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

if [ -z "${TAP_TOKEN:-}" ]; then
	notice "TAP_TOKEN not set, skipping Homebrew tap update"
	exit 0
fi

VERSION="$(bash "$RELEASE_META" --get version "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
SHA256="$(bash "$RELEASE_META" --artifact povly-stream-macos-arm64.tar.gz --get sha256 "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
[[ "$SHA256" =~ ^[0-9a-f]{64}$ ]] || die "sha256 не hex-64: '$SHA256'"
log_info "релиз v$VERSION, sha256=${SHA256:0:12}…"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/brew-publish.XXXXXX")"
if [ "$KEEP_TEMP" = yes ]; then
	trap 'echo "[brew_publish][info] временный каталог сохранён: $TMP_DIR" >&2' EXIT
else
	trap 'rm -rf "$TMP_DIR"' EXIT
fi

# Клонируем tap по https с токеном (токен не попадает в вывод/логи).
CLONE="$TMP_DIR/homebrew-tap"
log_info "клонирование $TAP_REPO"
git clone -q --depth 1 "https://x-access-token:${TAP_TOKEN}@github.com/${TAP_REPO}.git" "$CLONE" 2>/dev/null
cd "$CLONE"

CASK="$CASK_PATH_IN_TAP"
[ -f "$CASK" ] || die "$CASK не найден в tap — первый cask не создан (см. packaging/homebrew/README.md)"

CURRENT_VERSION="$(sed -n 's/^  version "\(.*\)"/\1/p' "$CASK")"
if [ "$CURRENT_VERSION" = "$VERSION" ]; then
	notice "tap povly-stream уже на версии $VERSION — обновление не требуется"
	exit 0
fi
log_info "version: $CURRENT_VERSION -> $VERSION"
sed -i "s/^  version \".*\"/  version \"$VERSION\"/" "$CASK"
sed -i "s/^  sha256 \".*\"/  sha256 \"$SHA256\"/" "$CASK"
grep -q 'REPLACE_VERSION\|REPLACE_SHA256' "$CASK" && die "в cask остались плейсхолдеры"

git config user.name "${TAP_GIT_NAME:-povly-release-bot}"
git config user.email "${TAP_GIT_EMAIL:-povly19995@gmail.com}"
git add "$CASK"
git commit -q -m "povly-stream v$VERSION"
log_info "коммит создан: povly-stream v$VERSION"

if [ "$DRY_RUN" = yes ]; then
	notice "dry-run: push пропущен (изменения готовы в $CLONE)"
	exit 0
fi

git push -q origin "$TAP_BRANCH"
notice "Homebrew tap povly-stream обновлён до $VERSION"
log_info "готово"

