#!/usr/bin/env bash
# publish.sh — RPM-репозиторий на GitHub Pages релизного репо.
#
# createrepo_c строит repodata поверх rpm/ в gh-pages; repomd.xml
# подписывается GPG (--detach-sign --armor), публичный ключ выгружается
# рядом как KEY.gpg. Секреты: GPG_PRIVATE_KEY (base64), GPG_PASSPHRASE
# (опционально, ключ может быть без passphrase — защита уровнем CI-секрета).
#
# Использование: publish.sh [--dry-run] [--tag vX.Y.Z]
#   [--release-json ФАЙЛ] [--checksums-file ФАЙЛ] [--keep-temp]
#   [--rpm ФАЙЛ]  — готовый rpm вместо скачивания (для тестов)

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RELEASE_META="$SCRIPT_DIR/../common/release_meta.sh"
PAGES_PUBLISH="$SCRIPT_DIR/../common/publish_pages.sh"
RPM_PREFIX="${RPM_PREFIX:-rpm}"
DRY_RUN="no"
KEEP_TEMP="no"
LOCAL_RPM=""
TAG_ARG=()
FIXTURE_ARGS=()

log_info()  { echo "[rpm_publish][info] $*" >&2; }
log_debug() { if [ "${RELEASE_META_LOG:-info}" = debug ]; then echo "[rpm_publish][debug] $*" >&2; fi; }
notice()    { echo "::notice::$*"; }
die()       { echo "[rpm_publish][error] $*" >&2; exit 1; }

while [ $# -gt 0 ]; do
	case "$1" in
		--dry-run) DRY_RUN="yes"; shift ;;
		--keep-temp) KEEP_TEMP="yes"; shift ;;
		--tag) TAG_ARG=(--tag "$2"); shift 2 ;;
		--release-json) FIXTURE_ARGS+=(--release-json "$2"); shift 2 ;;
		--checksums-file) FIXTURE_ARGS+=(--checksums-file "$2"); shift 2 ;;
		--rpm) LOCAL_RPM="$2"; shift 2 ;;
		*) die "неизвестный аргумент: $1" ;;
	esac
done

if [ -z "${GPG_PRIVATE_KEY:-}" ]; then
	notice "GPG_PRIVATE_KEY not set, skipping RPM repository update"
	exit 0
fi

command -v createrepo_c >/dev/null 2>&1 || die "createrepo_c не найден (CI: sudo apt-get install -y createrepo_c; локально — docker)"
command -v gpg >/dev/null 2>&1 || die "gpg не найден"

VERSION="$(bash "$RELEASE_META" --get version "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
log_info "релиз v$VERSION"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/rpm-publish.XXXXXX")"
if [ "$KEEP_TEMP" = yes ]; then
	trap 'echo "[rpm_publish][info] временный каталог сохранён: $TMP_DIR" >&2' EXIT
else
	trap 'rm -rf "$TMP_DIR"' EXIT
fi

# rpm: локальный (тесты) или из релиза с проверкой sha256.
if [ -n "$LOCAL_RPM" ]; then
	RPM_FILE="$LOCAL_RPM"
	log_debug "использую локальный rpm: $RPM_FILE"
else
	RPM_FILE="$TMP_DIR/povly-stream-linux-amd64.rpm"
	URL="$(bash "$RELEASE_META" --artifact povly-stream-linux-amd64.rpm --get url "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
	EXP_SHA="$(bash "$RELEASE_META" --artifact povly-stream-linux-amd64.rpm --get sha256 "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
	log_info "скачивание $URL"
	curl -sfL --retry 3 -o "$RPM_FILE" "$URL" || die "скачивание rpm не удалось"
	ACT_SHA="$(sha256sum "$RPM_FILE" | cut -d' ' -f1)"
	[ "$ACT_SHA" = "$EXP_SHA" ] || die "sha256 rpm не совпал ($ACT_SHA != $EXP_SHA)"
	log_debug "sha256 rpm проверен"
fi

# GPG: отдельный GNUPGHOME.
GNUPGHOME="$TMP_DIR/gnupg"; mkdir -p "$GNUPGHOME"; chmod 700 "$GNUPGHOME"
printf '%s\n' "$GPG_PRIVATE_KEY" | base64 -d | gpg --homedir "$GNUPGHOME" --batch --import
PINENTRY_ARGS=()
if [ -n "${GPG_PASSPHRASE:-}" ]; then
	PINENTRY_ARGS=(--pinentry-mode loopback --passphrase "$GPG_PASSPHRASE")
fi
echo test | gpg --homedir "$GNUPGHOME" --batch "${PINENTRY_ARGS[@]}" --clearsign >/dev/null 2>&1 || die "тестовая подпись не прошла"
log_debug "gpg-ключ готов"

# Репозиторий.
RPM_REPO="$TMP_DIR/rpmrepo"; mkdir -p "$RPM_REPO"
cp "$RPM_FILE" "$RPM_REPO/"
log_info "createrepo_c"
createrepo_c "$RPM_REPO" >/dev/null
[ -f "$RPM_REPO/repodata/repomd.xml" ] || die "repodata/repomd.xml не создан"
gpg --homedir "$GNUPGHOME" --batch "${PINENTRY_ARGS[@]}" --detach-sign --armor "$RPM_REPO/repodata/repomd.xml"
[ -f "$RPM_REPO/repodata/repomd.xml.asc" ] || die "repomd.xml.asc не создан"
# Публичный ключ — рядом с репозиторием для gpgcheck/gpgkey.
gpg --homedir "$GNUPGHOME" --batch --export --armor > "$RPM_REPO/KEY.gpg"
# .repo-файл для dnf/zypper — ссылка на него в README и на сайте
cp "$SCRIPT_DIR/povly-stream.repo" "$RPM_REPO/povly-stream.repo"
log_debug "repomd подписан, KEY.gpg выгружен"

gpg --homedir "$GNUPGHOME" --verify "$RPM_REPO/repodata/repomd.xml.asc" "$RPM_REPO/repodata/repomd.xml" >/dev/null 2>&1 \
	|| die "self-verify подписи repomd.xml не прошёл"
log_info "repodata подписан и проверен"

DRY_RUN_ARGS=()
if [ "$DRY_RUN" = yes ]; then DRY_RUN_ARGS=(--dry-run); fi

bash "$PAGES_PUBLISH" --dir "$RPM_REPO" --prefix "$RPM_PREFIX" \
	--message "rpm: povly-stream v$VERSION" \
	"${DRY_RUN_ARGS[@]}" "${FIXTURE_ARGS[@]}"
exit 0