#!/usr/bin/env bash
# Установка/обновление povly-stream из релизов с АВТО-определением
# уровня x86-64 (v1/v2/v3/v4) — тот же принцип, что у установщика
# CachyOS: скрипт сам определяет возможности CPU и ставит подходящий
# вариант артефакта.
#
# Запуск:
#   curl -fsSL <URL install.sh из релиза> | bash
#   ./install.sh                  # последняя версия, в ~/.local
#   ./install.sh --system         # в /usr (нужен sudo)
#   ./install.sh v0.2.0           # конкретная версия
#   ./install.sh --update         # = установка последней версии
#   ./install.sh --uninstall      # удалить (настройки/темы не трогаются)
#
# POVLY_RELEASES_REPO («owner/name») — переменная окружения; по
# умолчанию берётся константа ниже (замените <owner> после настройки
# релизного репозитория, см. docs/releases.md).

set -euo pipefail

REPO="${POVLY_RELEASES_REPO:-<owner>/povly-stream-releases}"

BIN_USER="$HOME/.local/bin/povly-stream"
THEMES_USER="${XDG_DATA_HOME:-$HOME/.local/share}/povly-stream/themes"
DESKTOP_USER="${XDG_DATA_HOME:-$HOME/.local/share}/applications/povly-stream.desktop"
ICONS_USER="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor"
BIN_SYS="/usr/bin/povly-stream"
THEMES_SYS="/usr/share/povly-stream/themes"
DESKTOP_SYS="/usr/share/applications/povly-stream.desktop"
ICONS_SYS="/usr/share/icons/hicolor"

log()  { printf '[povly-stream] %s\n' "$*"; }
warn() { printf '[povly-stream] ВНИМАНИЕ: %s\n' "$*" >&2; }
die()  { printf '[povly-stream] ОШИБКА: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

fetch() { # url -> файл
	if have curl; then curl -fSL --retry 3 -o "$2" "$1"
	elif have wget; then wget -qO "$2" "$1"
	else die "нужен curl или wget"
	fi
}

# Уровень x86-64: свежий glibc сам перечисляет поддерживаемые
# ISA-уровни; запасной путь — флаги CPU (грубая оценка).
detect_level() {
	local loader="/lib64/ld-linux-x86-64.so.2"
	[ -x "$loader" ] || loader="$(command -v ld-linux-x86-64.so.2 2>/dev/null || true)"
	if [ -n "$loader" ] && [ -x "$loader" ]; then
		local help
		help="$("$loader" --help 2>/dev/null || true)"
		case "$help" in
			*"x86-64-v4 (supported"*) echo v4; return ;;
			*"x86-64-v3 (supported"*) echo v3; return ;;
			*"x86-64-v2 (supported"*) echo v2; return ;;
		esac
	fi
	local flags=""
	[ -r /proc/cpuinfo ] && flags="$(grep -m1 '^flags' /proc/cpuinfo || true)"
	case "$flags" in
		*avx512f*) echo v4 ;;
		*avx2*)    echo v3 ;;
		*sse4_2*)  echo v2 ;;
		*)         echo v1 ;;
	esac
}

uninstall() {
	if [ "$1" = "--system" ]; then
		sudo rm -f "$BIN_SYS"
		sudo rm -rf "$THEMES_SYS"
		sudo rm -f "$DESKTOP_SYS"
		sudo rm -f "$ICONS_SYS/256x256/apps/povly-stream.png" "$ICONS_SYS/128x128/apps/povly-stream.png"
	else
		rm -f "$BIN_USER"
		rm -rf "$THEMES_USER"
		rm -f "$DESKTOP_USER"
		rm -f "$ICONS_USER/256x256/apps/povly-stream.png" "$ICONS_USER/128x128/apps/povly-stream.png"
	fi
	log "удалено (настройки и свои темы в каталоге конфига не тронуты)"
}

ACTION="install"; SYSTEM=0; VERSION="latest/download"
for arg in "$@"; do
	case "$arg" in
		--system) SYSTEM=1 ;;
		--update) ACTION=install ;;
		--uninstall) ACTION=uninstall ;;
		*) VERSION="download/v${arg#v}" ;;
	esac
done

# Не воевать с пакетным менеджером за один и тот же путь (/usr/bin):
# если povly-stream установлен через deb/rpm, install.sh --system
# отступает — обновляйте/удаляйте пакетным менеджером. Это правило
# действует и на установку, и на удаление.
if [ "$SYSTEM" = 1 ] && have dpkg && dpkg -s povly-stream >/dev/null 2>&1; then
	die "обнаружен пакет povly-stream (dpkg): обновляйте/удаляйте через apt —
либо сначала удалите пакет (sudo apt remove povly-stream), тогда
install.sh --system будет работать"
fi
if [ "$SYSTEM" = 1 ] && have rpm && rpm -q povly-stream >/dev/null 2>&1; then
	die "обнаружен пакет povly-stream (rpm): обновляйте/удаляйте через dnf/zypper —
либо сначала удалите пакет"
fi

if [ "$ACTION" = "uninstall" ]; then
	if [ "$SYSTEM" = 1 ]; then uninstall --system; else uninstall --user; fi
	exit 0
fi

have tar || die "нужен tar"

LEVEL="$(detect_level)"
if [ "$LEVEL" = "v1" ]; then SUFFIX=""; else SUFFIX="-$LEVEL"; fi
STAGING="povly-stream-linux-amd64$SUFFIX"
BASE="https://github.com/$REPO/releases/$VERSION"

log "уровень CPU: $LEVEL → артефакт $STAGING.tar.gz"
log "репозиторий: $REPO ($VERSION)"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
fetch "$BASE/$STAGING.tar.gz" "$TMP/app.tar.gz"

# Проверка целостности по checksums.txt (если он есть в релизе)
if fetch "$BASE/checksums.txt" "$TMP/checksums.txt" 2>/dev/null; then
	( cd "$TMP" && grep -E "  $STAGING.tar.gz\$" checksums.txt | sha256sum -c - ) \
		|| die "контрольная сумма не совпала"
	log "sha256 проверен"
fi

tar -xzf "$TMP/app.tar.gz" -C "$TMP"
[ -d "$TMP/$STAGING" ] || die "в архиве нет каталога $STAGING"

if [ "$SYSTEM" = 1 ]; then
	sudo install -m755 "$TMP/$STAGING/povly-stream" "$BIN_SYS"
	sudo mkdir -p "$THEMES_SYS"
	sudo install -m644 "$TMP/$STAGING"/themes/*.json "$THEMES_SYS/"
	sudo install -m644 "$TMP/$STAGING/povly-stream.desktop" "$DESKTOP_SYS"
	sudo install -Dm644 "$TMP/$STAGING/povly-stream-256.png" "$ICONS_SYS/256x256/apps/povly-stream.png"
	sudo install -Dm644 "$TMP/$STAGING/povly-stream-128.png" "$ICONS_SYS/128x128/apps/povly-stream.png"
	log "установлено в /usr (обновление: повторный запуск скрипта)"
else
	mkdir -p "$HOME/.local/bin" "$THEMES_USER" "${DESKTOP_USER%/*}" \
		"$ICONS_USER/256x256/apps" "$ICONS_USER/128x128/apps"
	install -m755 "$TMP/$STAGING/povly-stream" "$BIN_USER"
	# Стандартные наборы — в data-каталог (поставка): обновляются при
	# переустановке. Пользовательские правки живут в каталоге конфига
	# (~/.config/povly-stream/themes) и не затрагиваются.
	install -m644 "$TMP/$STAGING"/themes/*.json "$THEMES_USER/"
	# .desktop: Exec — абсолютный путь (запуск из меню приложений).
	sed "s|^Exec=.*|Exec=$BIN_USER|" "$TMP/$STAGING/povly-stream.desktop" > "$DESKTOP_USER"
	install -m644 "$TMP/$STAGING/povly-stream-256.png" "$ICONS_USER/256x256/apps/povly-stream.png"
	install -m644 "$TMP/$STAGING/povly-stream-128.png" "$ICONS_USER/128x128/apps/povly-stream.png"
	log "установлено в ~/.local (обновление: повторный запуск скрипта)"
	case ":$PATH:" in
		*":$HOME/.local/bin:"*) ;;
		*) warn "~/.local/bin не в PATH — запускайте $BIN_USER" ;;
	esac
fi

# Кеши меню/иконок (утилит может не быть — не фатально)
if [ "$SYSTEM" = 1 ]; then
	have update-desktop-database && sudo update-desktop-database /usr/share/applications || true
	have gtk-update-icon-cache && sudo gtk-update-icon-cache -f /usr/share/icons/hicolor 2>/dev/null || true
else
	have update-desktop-database && update-desktop-database "${DESKTOP_USER%/*}" || true
	have gtk-update-icon-cache && gtk-update-icon-cache -f "${ICONS_USER%hicolor}hicolor" 2>/dev/null || true
fi

log "готово: povly-stream установлен (уровень $LEVEL)"