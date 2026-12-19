#!/usr/bin/env bash
# publish_pages.sh — выгрузка каталога в GitHub Pages релизного репо (ветка gh-pages).
# Используется apt/rpm-публикацией (packaging/apt, packaging/rpm).
#
# Токен POVLY_RELEASES_TOKEN обязателен (PAT с push в релизный репо).
#
# Использование: publish_pages.sh --dir КОНТЕНТ --prefix ПОДКАТАЛОГ
#                --message COMMIT [--dry-run] [--keep-temp]
#                [--release-json ФАЙЛ] [--checksums-file ФАЙЛ] (прокидывается release_meta)

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RELEASE_META="$SCRIPT_DIR/release_meta.sh"
REPO_ARG="${REPO:-povly/povly-stream-releases}"
DRY_RUN="no"
KEEP_TEMP="no"

log_info()  { echo "[pages_publish][info] $*" >&2; }
notice()    { echo "::notice::$*"; }
die()       { echo "[pages_publish][error] $*" >&2; exit 1; }

SRC_DIR=""; PREFIX=""; MSG=""; FIXTURE_ARGS=()
while [ $# -gt 0 ]; do
	case "$1" in
		--dir) SRC_DIR="$2"; shift 2 ;;
		--prefix) PREFIX="$2"; shift 2 ;;
		--message) MSG="$2"; shift 2 ;;
		--dry-run) DRY_RUN="yes"; shift ;;
		--keep-temp) KEEP_TEMP="yes"; shift ;;
		--release-json) FIXTURE_ARGS+=(--release-json "$2"); shift 2 ;;
		--checksums-file) FIXTURE_ARGS+=(--checksums-file "$2"); shift 2 ;;
		*) die "неизвестный аргумент: $1" ;;
	esac
done

[ -n "$SRC_DIR" ] && [ -d "$SRC_DIR" ] || die "--dir обязателен (каталог контента)"
[ -n "$PREFIX" ] || PREFIX="."
[ -n "$MSG" ] || die "--message обязателен"

if [ -z "${POVLY_RELEASES_TOKEN:-}" ]; then
	notice "POVLY_RELEASES_TOKEN not set, skipping GitHub Pages update"
	exit 0
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/pages-publish.XXXXXX")"
if [ "$KEEP_TEMP" = yes ]; then
	trap 'echo "[pages_publish][info] временный каталог сохранён: $TMP_DIR" >&2' EXIT
else
	trap 'rm -rf "$TMP_DIR"' EXIT
fi

CLONE="$TMP_DIR/pages"
log_info "клонирование gh-pages $REPO_ARG"
if git clone -q --depth 1 --branch gh-pages "https://x-access-token:${POVLY_RELEASES_TOKEN}@github.com/${REPO_ARG}.git" "$CLONE" 2>/dev/null; then
	log_debug "gh-pages существует"
else
	log_info "gh-pages отсутствует — создаю orphan-ветку"
	mkdir -p "$CLONE" && cd "$CLONE"
	git init -q -b gh-pages .
	git remote add origin "https://x-access-token:${POVLY_RELEASES_TOKEN}@github.com/${REPO_ARG}.git"
	log_debug "orphan gh-pages инициализирован"
fi
cd "$CLONE"

mkdir -p "$PREFIX"
cp -a "$SRC_DIR"/. "$PREFIX"/
git add -A
if git diff --cached --quiet; then
	notice "GitHub Pages: изменений нет"
	exit 0
fi
git config user.name "${PAGES_GIT_NAME:-povly-release-bot}"
git config user.email "${PAGES_GIT_EMAIL:-povly19995@gmail.com}"
git commit -q -m "$MSG"
log_info "коммит создан: $MSG"

if [ "$DRY_RUN" = yes ]; then
	notice "dry-run: push пропущен (изменения готовы в $CLONE)"
	exit 0
fi

git push -q origin gh-pages
notice "GitHub Pages обновлён ($REPO_ARG, prefix=$PREFIX)"
log_info "готово"

