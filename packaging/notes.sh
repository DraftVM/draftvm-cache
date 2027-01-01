#!/bin/sh
# notes.sh <cargo version>: prints CHANGELOG.md's section for that version, the release's notes. No section is
# refused, so a version is never released without saying what is in it.
set -eu
out=$(awk -v h="## [$1]" 'index($0, h) == 1 { on = 1; next } on && /^## \[/ { exit } on' "$(dirname "$0")/../CHANGELOG.md")
[ -n "$(printf '%s' "$out" | tr -d '[:space:]')" ] || { echo "notes.sh: CHANGELOG.md has no section '## [$1]'" >&2; exit 1; }
printf '%s\n' "$out"
