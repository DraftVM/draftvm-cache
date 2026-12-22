#!/bin/sh
# Prints what a bug report about draftvm-cache needs. Reads only. Usage: diagnose.sh [--root <cache root>]
root="$HOME/.draftvm/cache"
[ "$1" = --root ] && [ -n "$2" ] && root=$2
bin=${DRAFTVM_CACHE_BIN:-draftvm-cache}
tidy() { sed "s#$HOME#~#g"; }

echo "== versions"
command -v "$bin" | tidy || echo "$bin is not on PATH (set DRAFTVM_CACHE_BIN)"
uname -srm
[ "$(uname)" = Darwin ] && { sw_vers -productVersion; xcodebuild -version 2>&1; echo "DEVELOPER_DIR=${DEVELOPER_DIR:-unset}"; }

echo "== services"
# pgrep cannot print how long a process has run.
# shellcheck disable=SC2009
running=$(ps -axo pid,etime,command | grep -E '^ *[0-9]+ +[^ ]+ +[^ ]*draftvm-cache cas ')
echo "${running:-none running}" | tidy
echo "$running" | sed -n 's/.* --socket \([^ ]*\).*/\1/p' | sort -u | while read -r s; do
  echo "-- $s" | tidy
  "$bin" cas-stats --socket "$s" 2>&1 | tr ' ' '\n' | grep -v '=0$\|=0\.000$' | tr '\n' ' '
  echo
done

echo "== disk"
df -h "$root" 2>&1 | tail -1
for d in store derived plugin modules apps spm; do [ -d "$root/$d" ] && du -sh "$root/$d" 2>/dev/null; done | tidy

echo "== newest build logs"
find "$root/derived" -name draftvm-build.log -exec ls -t {} + 2>/dev/null | head -3 | while read -r f; do
  echo "-- $f" | tidy
  grep -m1 'error:' "$f" | tidy
  grep '^draftvm:' "$f" | tail -5 | tidy
done
[ -e /private/tmp/envfile ] && ls -l /private/tmp/envfile
exit 0
