#!/usr/bin/env bash
# release_meta.sh — метаданные релиза povly-stream из публичного релизного репо.
#
# Единая точка получения версии/URL/sha256 для publish-скриптов каналов
# (AUR, winget, Homebrew, Scoop, apt, rpm, nix). Источник: GitHub API репо
# $REPO + checksums.txt из релиза. sha256 НЕ пересчитывается — берётся из
# checksums.txt (см. packaging/README.md).
#
# Использование:
#   release_meta.sh --get version                    # последний релиз
#   release_meta.sh --tag vX.Y.Z --get version,base_url
#   release_meta.sh --tag vX.Y.Z --artifact povly-stream-linux-amd64.tar.gz --get url,sha256
#   release_meta.sh --tag vX.Y.Z --exists            # exit 0, если релиз существует
#
# Поля --get: version, tag, base_url, url, sha256, published_at
#   url и sha256 требуют --artifact <имя файла>.
#   Несколько полей — через запятую; каждое печатается на своей строке.
#
# Переменные окружения:
#   REPO             — owner/name релизного репо (по умолчанию povly/povly-stream-releases)
#   GITHUB_TOKEN     — необязательный токен GitHub API (в вывод не попадает)
#   RELEASE_META_LOG — debug|info (по умолчанию info)
#
# Опции для офлайн-тестов:
#   --release-json ФАЙЛ     — фикстура вместо запроса API
#   --checksums-file ФАЙЛ   — фикстура вместо скачивания checksums.txt
#
# Зависимости: curl, jq, sha256sum, awk, mktemp.

set -euo pipefail

REPO="${REPO:-povly/povly-stream-releases}"
API_BASE="https://api.github.com"
LOG_LEVEL="${RELEASE_META_LOG:-info}"
RELEASE_JSON=""
CHECKSUMS_FILE=""
ARTIFACT=""
TAG=""
FIELDS=""
MODE="get"

log_info()  { echo "[release_meta][info] $*" >&2; }
log_debug() { if [ "$LOG_LEVEL" = debug ]; then echo "[release_meta][debug] $*" >&2; fi; }
die()       { echo "[release_meta][error] $*" >&2; exit 1; }

usage() {
	grep '^#' "$0" | sed 's/^#\{0,1\} \{0,1\}//' >&2
	exit 2
}

while [ $# -gt 0 ]; do
	case "$1" in
		--repo) REPO="$2"; shift 2 ;;
		--tag) TAG="$2"; shift 2 ;;
		--artifact) ARTIFACT="$2"; shift 2 ;;
		--get) FIELDS="$2"; shift 2 ;;
		--release-json) RELEASE_JSON="$2"; shift 2 ;;
		--checksums-file) CHECKSUMS_FILE="$2"; shift 2 ;;
		--exists) MODE="exists"; shift ;;
		--help|-h) usage ;;
		*) die "неизвестный аргумент: $1 (см. --help)" ;;
	esac
done

for cmd in curl jq awk sha256sum mktemp; do
	command -v "$cmd" >/dev/null 2>&1 || die "не найдена зависимость: $cmd"
done

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/release_meta.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT

# GET с кодом ответа; токен не логируется и не попадает в вывод.
api_curl() {
	local url="$1" out="$2" http_code auth_args=()
	if [ -n "${GITHUB_TOKEN:-}" ]; then auth_args=(-H "Authorization: Bearer $GITHUB_TOKEN"); fi
	log_debug "GET $url"
	http_code="$(curl -sL --max-time 30 "${auth_args[@]}" -o "$out" -w '%{http_code}' "$url")" \
		|| die "сеть недоступна: $url"
	case "$http_code" in
		200) ;;
		404) die "404: $url (репо '$REPO' не существует, приватный или релиза нет)" ;;
		*)   die "HTTP $http_code: $url" ;;
	esac
}

fetch_release_json() {
	if [ -n "$RELEASE_JSON" ]; then
		[ -r "$RELEASE_JSON" ] || die "фикстура недоступна: $RELEASE_JSON"
		log_debug "использую фикстуру release-json: $RELEASE_JSON"
		cp "$RELEASE_JSON" "$TMP_DIR/release.json"
	elif [ -n "$TAG" ]; then
		api_curl "$API_BASE/repos/$REPO/releases/tags/$TAG" "$TMP_DIR/release.json"
	else
		log_debug "тег не задан — беру последний релиз"
		api_curl "$API_BASE/repos/$REPO/releases/latest" "$TMP_DIR/release.json"
	fi
	jq -e 'type == "object" and has("tag_name")' "$TMP_DIR/release.json" >/dev/null \
		|| die "неожиданный ответ API: нет tag_name"
}

require_artifact() {
	[ -n "$ARTIFACT" ] || die "поле '$1' требует --artifact <имя файла>"
}

checksums_path() {
	if [ -n "$CHECKSUMS_FILE" ]; then
		[ -r "$CHECKSUMS_FILE" ] || die "фикстура checksums недоступна: $CHECKSUMS_FILE"
		printf '%s' "$CHECKSUMS_FILE"
	else
		api_curl "$BASE_URL/checksums.txt" "$TMP_DIR/checksums.txt"
		printf '%s' "$TMP_DIR/checksums.txt"
	fi
}

fetch_release_json
TAG_RESOLVED="$(jq -r '.tag_name' "$TMP_DIR/release.json")"
VERSION="${TAG_RESOLVED#v}"
BASE_URL="https://github.com/$REPO/releases/download/v$VERSION"
log_info "репо=$REPO тег=$TAG_RESOLVED версия=$VERSION"

if [ "$MODE" = exists ]; then
	echo "$TAG_RESOLVED"
	log_info "релиз существует: $TAG_RESOLVED"
	exit 0
fi

[ -n "$FIELDS" ] || die "не задано --get <поля> (см. --help)"

get_sha256() {
	require_artifact sha256
	local sums
	sums="$(checksums_path)"
	awk -v a="$ARTIFACT" '$2 == a { print $1; found = 1 } END { exit !found }' "$sums" \
		|| die "артефакт '$ARTIFACT' не найден в checksums.txt"
}

IFS=',' read -r -a FIELD_ARR <<< "$FIELDS"
for f in "${FIELD_ARR[@]}"; do
	case "$f" in
		version)      echo "$VERSION" ;;
		tag)          echo "$TAG_RESOLVED" ;;
		base_url)     echo "$BASE_URL" ;;
		published_at) jq -r '.published_at' "$TMP_DIR/release.json" ;;
		url)          require_artifact url; echo "$BASE_URL/$ARTIFACT" ;;
		sha256)       get_sha256 ;;
		*)            die "неизвестное поле: '$f' (version|tag|base_url|url|sha256|published_at)" ;;
	esac
done

log_info "готово"