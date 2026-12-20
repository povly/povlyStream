#!/usr/bin/env bash
# publish.sh — автообновление пакета povly-stream-bin в AUR при новом релизе.
#
# Вызывается из .github/workflows/package-managers.yml после Release.
# Секрет AUR_SSH_PRIVATE_KEY обязателен (приватный SSH-ключ аккаунта AUR,
# публичная половина добавлена в профиль aur.archlinux.org).
#
# Что делает: клонирует git-репозиторий пакета в AUR, сравнивает pkgver
# с версией релиза, обновляет pkgver/pkgrel/sha256sums, регенерирует
# .SRCINFO (makepkg в docker-образе archlinux), коммитит и пушит.
# Идемпотентен: повторный вызов по той же версии — no-op.
#
# Использование:
#   publish.sh [--dry-run] [--keep-temp] [--tag vX.Y.Z]
#              [--release-json ФАЙЛ] [--checksums-file ФАЙЛ]
#
# Переменные окружения:
#   AUR_SSH_PRIVATE_KEY  — приватный ключ (обязателен; отсутствие = skip)
#   AUR_GIT_URL          — по умолчанию ssh://aur@aur.archlinux.org/povly-stream-bin.git
#   REPO / GITHUB_TOKEN / RELEASE_META_LOG — см. packaging/common/release_meta.sh
#
# Зависимости: git, ssh, curl, jq, docker (для .SRCINFO), release_meta.sh.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RELEASE_META="$SCRIPT_DIR/../common/release_meta.sh"
AUR_GIT_URL="${AUR_GIT_URL:-ssh://aur@aur.archlinux.org/povly-stream-bin.git}"
AUR_GIT_NAME="${AUR_GIT_NAME:-povly-release-bot}"
AUR_GIT_EMAIL="${AUR_GIT_EMAIL:-povly19995@gmail.com}"
DRY_RUN="no"
KEEP_TEMP="no"
TAG_ARG=()
FIXTURE_ARGS=()

log_info()  { echo "[aur_publish][info] $*" >&2; }
log_debug() { if [ "${RELEASE_META_LOG:-info}" = debug ]; then echo "[aur_publish][debug] $*" >&2; fi; }
notice()    { echo "::notice::$*"; }
die()       { echo "[aur_publish][error] $*" >&2; exit 1; }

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

# Guard: без ключа тихо пропускаем (job в CI не падает).
if [ -z "${AUR_SSH_PRIVATE_KEY:-}" ]; then
	notice "AUR_SSH_PRIVATE_KEY not set, skipping AUR update"
	exit 0
fi

VERSION="$(bash "$RELEASE_META" --get version "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
SHA256="$(bash "$RELEASE_META" --artifact povly-stream-linux-amd64.tar.gz --get sha256 "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
log_info "релиз v$VERSION, sha256=${SHA256:0:12}…"

# Валидация входа: sha256 должен быть hex-64.
[[ "$SHA256" =~ ^[0-9a-f]{64}$ ]] || die "sha256 не выглядит как hex-64: '$SHA256'"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/aur-publish.XXXXXX")"
if [ "$KEEP_TEMP" = yes ]; then
	trap 'echo "[aur_publish][info] временный каталог сохранён: $TMP_DIR" >&2' EXIT
else
	trap 'rm -rf "$TMP_DIR"' EXIT
fi

# SSH: ключ во временный файл, строгий known_hosts.
KEY_FILE="$TMP_DIR/aur_key"
printf '%s\n' "$AUR_SSH_PRIVATE_KEY" > "$KEY_FILE"
chmod 600 "$KEY_FILE"
export GIT_SSH_COMMAND="ssh -i $KEY_FILE -o IdentitiesOnly=yes -o StrictHostKeyChecking=accept-new"
log_debug "GIT_SSH_COMMAND подготовлен (ключ не логируется)"

CLONE="$TMP_DIR/povly-stream-bin"
log_info "клонирование $AUR_GIT_URL"
git clone -q "$AUR_GIT_URL" "$CLONE" 2>/dev/null || git clone -q "$AUR_GIT_URL" "$CLONE"

cd "$CLONE"

if [ ! -f PKGBUILD ]; then
	die "в репозитории AUR нет PKGBUILD — сначала выполните первую подачу вручную (packaging/aur/README.md)"
fi

CURRENT_PKGVER="$(sed -n 's/^pkgver=\(.*\)$/\1/p' PKGBUILD)"
if [ "$CURRENT_PKGVER" = "$VERSION" ]; then
	notice "AUR povly-stream-bin уже на версии $VERSION — обновление не требуется"
	exit 0
fi
log_info "pkgver: $CURRENT_PKGVER -> $VERSION"

sed -i "s/^pkgver=.*/pkgver=$VERSION/" PKGBUILD
sed -i "s/^pkgrel=.*/pkgrel=1/" PKGBUILD
sed -i "s/^sha256sums=(.*/sha256sums=('$SHA256')/" PKGBUILD
if grep -q 'REPLACE_WITH_SHA256' PKGBUILD; then
	die "в PKGBUILD остался плейсхолдер sha256 — шаблон не инициализирован"
fi
log_debug "PKGBUILD обновлён"

# .SRCINFO: makepkg в docker-образе archlinux (только чтение монтируем,
# вывод принимаем на хосте, чтобы не портить права файлов клона).
command -v docker >/dev/null 2>&1 \
	|| die "docker недоступен — сгенерируйте .SRCINFO вручную: makepkg --printsrcinfo"
log_info "генерация .SRCINFO (docker archlinux)"
# В официальном archlinux:base пользователя builder нет — создаём в
# контейнере (makepkg отказывается работать от root). Монтирование rw:
# клон временный, права внутри не важны.
docker run --rm -v "$CLONE:/work" -w /work archlinux:base bash -c \
	'useradd -m builder && chown -R builder:builder /work && su builder -c "makepkg --printsrcinfo"' \
	> .SRCINFO \
	|| die "makepkg --printsrcinfo завершился с ошибкой (docker archlinux:base)"
grep -q "^pkgver = $VERSION$" .SRCINFO || die ".SRCINFO не содержит pkgver = $VERSION"
log_debug ".SRCINFO регенерирован"

git config user.name "$AUR_GIT_NAME"
git config user.email "$AUR_GIT_EMAIL"
git add PKGBUILD .SRCINFO
git commit -q -m "povly-stream v$VERSION"
log_info "коммит создан: povly-stream v$VERSION"

if [ "$DRY_RUN" = yes ]; then
	notice "dry-run: push пропущен (изменения готовы в $CLONE)"
	exit 0
fi

git push -q origin master
notice "AUR povly-stream-bin обновлён до $VERSION"
log_info "готово"