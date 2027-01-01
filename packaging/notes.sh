#!/bin/sh
# notes.sh <cargo version> [CHANGELOG.md]: prints the changelog's section for that version, the release's notes. No
# section, or one with nothing in it, is refused, so a version is never released without saying what is in it.
set -eu
out=$(awk -v h="## [$1]" 'index($0, h) == 1 { on = 1; next } on && /^## \[/ { exit } on' "${2:-$(dirname "$0")/../CHANGELOG.md}")
[ -n "$(printf '%s' "$out" | tr -d '[:space:]')" ] || { echo "notes.sh: the changelog has no text under '## [$1]'" >&2; exit 1; }
printf '%s\n' "$out"
