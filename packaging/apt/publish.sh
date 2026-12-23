#!/usr/bin/env bash
# publish.sh — APT-репозиторий на GitHub Pages релизного репо.
#
# reprepro добавляет deb релиза в dists/stable и подписывает Release
# GPG-ключом (секреты GPG_PRIVATE_KEY base64 + GPG_PASSPHRASE).
# Результат публикуется в gh-pages: /apt/
#
# Использование: publish.sh [--dry-run] [--tag vX.Y.Z]
#   [--release-json ФАЙЛ] [--checksums-file ФАЙЛ] [--keep-temp]
#   [--deb ФАЙЛ]  — готовый deb вместо скачивания (для тестов)

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RELEASE_META="$SCRIPT_DIR/../common/release_meta.sh"
PAGES_PUBLISH="$SCRIPT_DIR/../common/publish_pages.sh"
APT_PREFIX="${APT_PREFIX:-apt}"
DRY_RUN="no"
KEEP_TEMP="no"
LOCAL_DEB=""
TAG_ARG=()
FIXTURE_ARGS=()

log_info()  { echo "[apt_publish][info] $*" >&2; }
log_debug() { if [ "${RELEASE_META_LOG:-info}" = debug ]; then echo "[apt_publish][debug] $*" >&2; fi; }
notice()    { echo "::notice::$*"; }
die()       { echo "[apt_publish][error] $*" >&2; exit 1; }

while [ $# -gt 0 ]; do
	case "$1" in
		--dry-run) DRY_RUN="yes"; shift ;;
		--keep-temp) KEEP_TEMP="yes"; shift ;;
		--tag) TAG_ARG=(--tag "$2"); shift 2 ;;
		--release-json) FIXTURE_ARGS+=(--release-json "$2"); shift 2 ;;
		--checksums-file) FIXTURE_ARGS+=(--checksums-file "$2"); shift 2 ;;
		--deb) LOCAL_DEB="$2"; shift 2 ;;
		*) die "неизвестный аргумент: $1" ;;
	esac
done

if [ -z "${GPG_PRIVATE_KEY:-}" ]; then
	notice "GPG_PRIVATE_KEY not set, skipping APT repository update"
	exit 0
fi

command -v reprepro >/dev/null 2>&1 || die "reprepro не найден (CI: sudo apt-get install -y reprepro; локально — docker)"
command -v gpg >/dev/null 2>&1 || die "gpg не найден"

VERSION="$(bash "$RELEASE_META" --get version "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
log_info "релиз v$VERSION"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/apt-publish.XXXXXX")"
if [ "$KEEP_TEMP" = yes ]; then
	trap 'echo "[apt_publish][info] временный каталог сохранён: $TMP_DIR" >&2' EXIT
else
	trap 'rm -rf "$TMP_DIR"' EXIT
fi

# deb: локальный (тесты) или из релиза с проверкой sha256.
if [ -n "$LOCAL_DEB" ]; then
	DEB="$LOCAL_DEB"
	log_debug "использую локальный deb: $DEB"
else
	DEB="$TMP_DIR/povly-stream-linux-amd64.deb"
	URL="$(bash "$RELEASE_META" --artifact povly-stream-linux-amd64.deb --get url "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
	EXP_SHA="$(bash "$RELEASE_META" --artifact povly-stream-linux-amd64.deb --get sha256 "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
	log_info "скачивание $URL"
	curl -sfL --retry 3 -o "$DEB" "$URL" || die "скачивание deb не удалось"
	ACT_SHA="$(sha256sum "$DEB" | cut -d' ' -f1)"
	[ "$ACT_SHA" = "$EXP_SHA" ] || die "sha256 deb не совпал ($ACT_SHA != $EXP_SHA)"
	log_debug "sha256 deb проверен"
fi

# GPG: приватный ключ в отдельный GNUPGHOME; passphrase через loopback.
GNUPGHOME="$TMP_DIR/gnupg"; mkdir -p "$GNUPGHOME"; chmod 700 "$GNUPGHOME"
printf '%s\n' "$GPG_PRIVATE_KEY" | base64 -d | gpg --homedir "$GNUPGHOME" --batch --import
GPG_KEYID="$(gpg --homedir "$GNUPGHOME" --batch --list-secret-keys --with-colons | awk -F: '/^sec/{print $5; exit}')"
[ -n "$GPG_KEYID" ] || die "секретный ключ не импортирован"
PINENTRY_ARGS=()
if [ -n "${GPG_PASSPHRASE:-}" ]; then
	PINENTRY_ARGS=(--pinentry-mode loopback --passphrase "$GPG_PASSPHRASE")
fi
echo test | gpg --homedir "$GNUPGHOME" --batch "${PINENTRY_ARGS[@]}" --clearsign >/dev/null 2>&1 || die "тестовая подпись не прошла (проверьте GPG_PASSPHRASE)"
log_debug "gpg-ключ $GPG_KEYID готов"

# Репозиторий: reprepro копирует conf/ из проекта.
APT="$TMP_DIR/repo"; mkdir -p "$APT"
cp -a "$SCRIPT_DIR/conf" "$APT/conf"
GNUPGHOME="$GNUPGHOME" reprepro -b "$APT" includedeb stable "$DEB"
GNUPGHOME="$GNUPGHOME" reprepro -b "$APT" export stable
[ -f "$APT/dists/stable/InRelease" ] || die "InRelease не создан"
# Публичный ключ для подключения репозитория юзером (KEY.gpg в README/сайте).
gpg --homedir "$GNUPGHOME" --batch --export --armor > "$APT/KEY.gpg"
[ -f "$APT/KEY.gpg" ] || die "KEY.gpg не создан"
# Готовый sources.list — юзеру не нужно собирать echo-строку руками:
# curl …/povly-stream.list | sudo tee /etc/apt/sources.list.d/povly-stream.list
printf 'deb [signed-by=/usr/share/keyrings/povly-stream.gpg] https://povly.github.io/povlyStream/apt stable main\n' > "$APT/povly-stream.list"
log_info "dists/stable готов: $(find "$APT/pool/main/p/povly-stream" -name '*.deb' 2>/dev/null | head -1)"

DRY_RUN_ARGS=()
if [ "$DRY_RUN" = yes ]; then DRY_RUN_ARGS=(--dry-run); fi

bash "$PAGES_PUBLISH" --dir "$APT" --prefix "$APT_PREFIX" \
	--message "apt: povly-stream v$VERSION" \
	"${DRY_RUN_ARGS[@]}" "${FIXTURE_ARGS[@]}"
exit 0

