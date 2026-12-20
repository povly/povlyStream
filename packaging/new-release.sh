#!/usr/bin/env bash
# new-release.sh — релиз одной командой: бамп версии → commit → push → тег → push тега.
#
# Использование:
#   packaging/new-release.sh 0.1.2          # конкретная версия
#   packaging/new-release.sh                # авто: +0.0.1 к Cargo.toml
#   packaging/new-release.sh --dry-run 0.1.2  # показать план, ничего не делать
#
# Проверяет: чистое дерево, ветка main, совпадение тега и версии, отсутствие
# тега локально и на origin. Остальное (сборки, пакетные каналы) делает CI.

set -euo pipefail
cd "$(dirname "$0")/.."

DRY_RUN="no"
VERSION_ARG=""
while [ $# -gt 0 ]; do
	case "$1" in
		--dry-run) DRY_RUN="yes" ;;
		[0-9]*) VERSION_ARG="$1" ;;
		*) echo "неизвестный аргумент: $1" >&2; exit 1 ;;
	esac
	shift
done

[ "$(git branch --show-current)" = "main" ] || { echo "не на main — переключись" >&2; exit 1; }
[ -z "$(git status --porcelain --untracked-files=no)" ] || { echo "есть незакоммиченные изменения — закоммить/спрячь" >&2; exit 1; }

VERSION_SED='s/^version = "\(.*\)"$/\1/p'
CURRENT="$(sed -n "$VERSION_SED" Cargo.toml | head -1)"
if [ -n "$VERSION_ARG" ]; then
	VERSION="$VERSION_ARG"
else
	MAJOR="${CURRENT%%.*}"
	REST="${CURRENT#*.}"
	MINOR="${REST%%.*}"
	PATCH="${REST#*.}"
	VERSION="$MAJOR.$MINOR.$((PATCH + 1))"
fi
TAG="v$VERSION"

# Формат maj.min.patch и совпадение тега с версией (иначе апдейт-петля).
echo "$VERSION" | grep -qE '^[0-9]+\.[0-9]+\.[0-9]+$' || { echo "версия не maj.min.patch: $VERSION" >&2; exit 1; }
[ "$TAG" = "v$CURRENT" ] && { echo "Cargo.toml уже $CURRENT — подними версию" >&2; exit 1; }
[ -z "$(git tag -l "$TAG")" ] || { echo "тег $TAG уже существует локально" >&2; exit 1; }
git fetch -q origin --tags 2>/dev/null || true
[ -z "$(git tag -l "$TAG")" ] || { echo "тег $TAG уже существует на origin" >&2; exit 1; }

echo "план:
  версия:      $CURRENT → $VERSION
  тег:         $TAG
  изменения:   Cargo.toml, Cargo.lock
  push:        main + $TAG
"
[ "$DRY_RUN" = yes ] && { echo "(dry-run — выходим)"; exit 0; }

read -r -p "публикуем релиз $TAG? [y/N] " ANSWER
[ "$ANSWER" = y ] || { echo "отмена"; exit 0; }

sed -i "0,/^version = \".*\"$/s//version = \"$VERSION\"/" Cargo.toml
sed -i "/name = \"povly-stream\"$/{N;s/version = \"[0-9.]*\"/version = \"$VERSION\"/;}" Cargo.lock
grep -q "version = \"$VERSION\"" Cargo.toml || { echo "бамп Cargo.toml не применился" >&2; exit 1; }
grep -A1 'name = "povly-stream"' Cargo.lock | grep -q "version = \"$VERSION\"" || { echo "бамп Cargo.lock не применился" >&2; exit 1; }

git add Cargo.toml Cargo.lock
git commit -q -m "chore(release): bump version to $VERSION"
git push -q origin main
git tag "$TAG"
git push -q origin "$TAG"
echo "релиз $TAG отправлен — CI собирает, Package managers обновит каналы"