#!/usr/bin/env bash
# publish.sh — автообновление пакетов povly-stream-bin / povly-stream-v3-bin /
# povly-stream-v4-bin в AUR при новом релизе.
#
# Вызывается из .github/workflows/package-managers.yml после Release.
# Секрет AUR_SSH_PRIVATE_KEY обязателен (приватный SSH-ключ аккаунта AUR,
# публичная половина добавлена в профиль aur.archlinux.org).
#
# PATCH(povly-stream): варианты уровней CPU (CachyOS-стиль). Каждый вариант —
# отдельный pkgbase в AUR; для каждого: клон → сравнение pkgver → обновление
# pkgver/pkgrel/sha256sums → .SRCINFO (docker archlinux) → commit → push.
# Идемпотентен: повторный вызов по той же версии — no-op. Вариант, ещё не
# поданный вручную (нет репо/PKGBUILD), — мягкий skip, job не падает.
#
# Использование:
#   publish.sh [--dry-run] [--keep-temp] [--tag vX.Y.Z]
#              [--release-json ФАЙЛ] [--checksums-file ФАЙЛ]
#
# Переменные окружения:
#   AUR_SSH_PRIVATE_KEY — приватный ключ (обязателен; отсутствие = skip)
#   AUR_GIT_NAME/AUR_GIT_EMAIL — автор коммитов в AUR
#   REPO / GITHUB_TOKEN / RELEASE_META_LOG — см. packaging/common/release_meta.sh
#
# Зависимости: git, ssh, curl, jq, docker (для .SRCINFO), release_meta.sh.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RELEASE_META="$SCRIPT_DIR/../common/release_meta.sh"
AUR_HOST="ssh://aur@aur.archlinux.org"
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
		--dry-run) DRY_RUN="yes" ;;
		--keep-temp) KEEP_TEMP="yes" ;;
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
SHA_BASE="$(bash "$RELEASE_META" --artifact povly-stream-linux-amd64.tar.gz --get sha256 "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
SHA_V3="$(bash "$RELEASE_META" --artifact povly-stream-linux-amd64-v3.tar.gz --get sha256 "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
SHA_V4="$(bash "$RELEASE_META" --artifact povly-stream-linux-amd64-v4.tar.gz --get sha256 "${TAG_ARG[@]}" "${FIXTURE_ARGS[@]}")"
for sha in "$SHA_BASE" "$SHA_V3" "$SHA_V4"; do
	[[ "$sha" =~ ^[0-9a-f]{64}$ ]] || die "sha256 не выглядит как hex-64: '$sha'"
done
log_info "релиз v$VERSION, sha256 base=${SHA_BASE:0:12}… v3=${SHA_V3:0:12}… v4=${SHA_V4:0:12}…"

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

# PATCH(povly-stream): один вариант = один pkgbase в AUR. Все ошибки внутри
# варианта — мягкий skip (notice + return), чтобы один недоношенный пакет
# не ронял обновление остальных.
update_variant() {
	local pkg="$1" template="$2" artifact="$3" sha="$4" desc="$5"
	local url="$AUR_HOST/$pkg.git"
	local clone="$TMP_DIR/$pkg"

	log_info "$pkg ← $artifact"
	if ! git clone -q "$url" "$clone" 2>/dev/null; then
		notice "AUR $pkg: клон не удался (пакет ещё не подан вручную?) — skip"
		return 0
	fi

	if [ ! -f "$clone/PKGBUILD" ]; then
		notice "AUR $pkg: нет PKGBUILD — первая подача вручную (packaging/aur/README.md)"
		return 0
	fi

	# Шаблон из репо = источник истины: package()/depends/urls правятся
	# в packaging/aur/ и уезжают в AUR при каждом релизе (фидбек
	# 2026-12-24: пути архива v3/v4 отличались от базового — сборка падала).
	cp "$template" "$clone/PKGBUILD"

	log_info "$pkg: обновление PKGBUILD (pkgver=$VERSION)"

	sed -i "s/^pkgver=.*/pkgver=$VERSION/" "$clone/PKGBUILD"
	sed -i "s/^pkgrel=.*/pkgrel=1/" "$clone/PKGBUILD"
	sed -i "s/^sha256sums=(.*/sha256sums=('$sha')/" "$clone/PKGBUILD"
	sed -i "s/^pkgdesc=.*/pkgdesc=\"$desc\"/" "$clone/PKGBUILD"
	if grep -q "REPLACE_WITH_SHA256" "$clone/PKGBUILD"; then
		notice "AUR $pkg: в PKGBUILD плейсхолдер sha256 — skip (шаблон не инициализирован)"
		return 0
	fi
	log_debug "$pkg PKGBUILD обновлён"

	# .SRCINFO: makepkg в docker-образе archlinux (официальный образ не содержит
	# пользователя builder — создаём в контейнере; makepkg от root отказывается
	# работать). Монтирование rw: клон временный, права внутри не важны.
	if ! ( cd "$clone" && docker run --rm -v "$clone:/work" -w /work archlinux:base bash -c \
		'useradd -m builder && chown -R builder:builder /work && su builder -c "makepkg --printsrcinfo"' \
		> .SRCINFO ); then
		notice "AUR $pkg: makepkg --printsrcinfo упал — skip"
		# Контейнер оставил файлы от root/builder — вернуть владение раннеру,
		# иначе cleanup tmp падает с Permission denied (репорт 2026-12-23).
		docker run --rm -v "$clone:/work" archlinux:base \
			chown -R "$(id -u):$(id -g)" /work >/dev/null 2>&1 || true
		return 0
	fi
	# То же после успешного прогона: builder в контейнере != пользователь раннера.
	docker run --rm -v "$clone:/work" archlinux:base \
		chown -R "$(id -u):$(id -g)" /work >/dev/null 2>&1 || true
	# .SRCINFO лежит в клоне: grep — с явным путём (cwd после субшелла — репо-корень,
	# там .SRCINFO нет: «No such file or directory» → ложный skip, репорт 2026-12-23).
	# .SRCINFO: поля пакета идут с таб-отступом — якорь ^ никогда не
	# совпадал (фидбек 2026-12-24: все варианты skip, пакеты не
	# обновлялись с ручной подачи). Без якорей: строка pkgver = X уникальна.
	if ! grep -q "pkgver = $VERSION" "$clone/.SRCINFO"; then
		notice "AUR $pkg: .SRCINFO без pkgver = $VERSION — skip"
		return 0
	fi
	log_debug "$pkg .SRCINFO регенерирован"

	# no-op по факту: НИЧЕГО не изменилось (pkgver и pkgdesc — фидбек
	# 2026-12-24: русское описание заменялось на английское без смены версии)
	if ( cd "$clone" && git diff --quiet HEAD -- PKGBUILD .SRCINFO ); then
		notice "AUR $pkg: PKGBUILD/.SRCINFO не изменились — no-op"
		return 0
	fi

	if ! ( cd "$clone" \
		&& git config user.name "$AUR_GIT_NAME" \
		&& git config user.email "$AUR_GIT_EMAIL" \
		&& git add PKGBUILD .SRCINFO \
		&& git commit -q -m "povly-stream v$VERSION" \
		&& git push -q origin master ); then
		notice "AUR $pkg: commit/push не удался — skip"
		return 0
	fi
	notice "AUR $pkg обновлён до $VERSION"
}

update_variant povly-stream-bin    packaging/aur/PKGBUILD    povly-stream-linux-amd64.tar.gz     "$SHA_BASE" "Multichat for streamers: Twitch, YouTube, Kick and VK Video Live (prebuilt binary)"
update_variant povly-stream-v3-bin packaging/aur/PKGBUILD-v3 povly-stream-linux-amd64-v3.tar.gz  "$SHA_V3" "Multichat for streamers (x86-64-v3: AVX2, CachyOS-style prebuilt binary)"
update_variant povly-stream-v4-bin packaging/aur/PKGBUILD-v4 povly-stream-linux-amd64-v4.tar.gz  "$SHA_V4" "Multichat for streamers (x86-64-v4: AVX-512, CachyOS-style prebuilt binary)"

notice "AUR: все варианты обработаны"