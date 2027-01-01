#!/bin/sh
# The packaging scripts' own checks: each gate seen to refuse, and the formula seen to be Ruby.
set -eu
cd "$(dirname "$0")/.."
cargo=$(packaging/version.sh | sed -n 's/^cargo=//p')
fail() { echo "FAIL: $1" >&2; exit 1; }

[ "$(GITHUB_REF_TYPE=tag GITHUB_REF_NAME=v$cargo packaging/version.sh | sed -n 's/^version=//p')" = "$cargo" ] || fail "the tag v$cargo"
[ "$(GITHUB_REF_TYPE=tag GITHUB_REF_NAME=v$cargo-rc.1 packaging/version.sh | sed -n 's/^version=//p')" = "$cargo-rc.1" ] || fail "a prerelease tag"
for bad in v9.9.9 "v${cargo}1" "v$cargo-" "$cargo"; do
  if GITHUB_REF_TYPE=tag GITHUB_REF_NAME=$bad packaging/version.sh >/dev/null 2>&1; then fail "the tag $bad was accepted"; fi
done

packaging/notes.sh "$cargo" | grep -q . || fail "no notes for $cargo"
if packaging/notes.sh 9.9.9 >/dev/null 2>&1; then fail "notes for a version the changelog lacks"; fi

t=$(mktemp -d) && trap 'rm -rf "$t"' EXIT
for target in aarch64-apple-darwin aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu; do
  printf '%064d  draftvm-cache-1.2.3-%s.tar.gz\n' 0 "$target" >> "$t/sums"
done
packaging/formula.sh 1.2.3 "$t/sums" https://example.com/d > "$t/draftvm-cache.rb"
ruby -c "$t/draftvm-cache.rb" >/dev/null || fail "the formula is not Ruby"
[ "$(grep -c 'https://example.com/d/draftvm-cache-1.2.3-' "$t/draftvm-cache.rb")" = 3 ] || fail "the formula's three urls"
for target in apple-darwin aarch64-unknown-linux x86_64; do
  grep -v "$target" "$t/sums" > "$t/less"
  if packaging/formula.sh 1.2.3 "$t/less" https://example.com/d >/dev/null 2>&1; then fail "a formula without its $target archive"; fi
done
echo "packaging: ok"
