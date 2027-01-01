#!/bin/sh
# The packaging scripts' own checks: each refusal seen to refuse, and each part of the formula seen to name its own
# archive.
set -eu
cd "$(dirname "$0")/.."
here=$PWD/packaging
cargo=$("$here/version.sh" | sed -n 's/^cargo=//p')
fail() { echo "FAIL: $1" >&2; exit 1; }
refused() { if "$@" >/dev/null 2>&1; then return 1; fi; }
t=$(mktemp -d) && trap 'rm -rf "$t"' EXIT

# version.sh
tag() { GITHUB_REF_TYPE=tag GITHUB_REF_NAME=$1 "$here/version.sh"; }
[ "$(tag "v$cargo" | sed -n 's/^version=//p')" = "$cargo" ] || fail "the tag v$cargo"
[ "$(tag "v$cargo-rc.1" | sed -n 's/^version=//p')" = "$cargo-rc.1" ] || fail "a prerelease tag"
# shellcheck disable=SC2016  # the tags are literal: text a shell or Ruby would run if it reached them
for bad in v9.9.9 "v${cargo}1" "v$cargo-" "$cargo" "v$cargo-\$(touch\${IFS}$t/ran)" "v$cargo-a\";system(%q(id));\"" "v$cargo-#{\`id\`}" "v$cargo-a b" "v$cargo-a/b"; do
  refused tag "$bad" || fail "the tag $bad was accepted"
done
[ ! -e "$t/ran" ] || fail "a tag's text was run"
printf '[workspace.package]\nedition = "2021"\n' > "$t/Cargo.toml"
refused "$here/version.sh" "$t/Cargo.toml" || fail "a Cargo.toml with no version"

# notes.sh
printf '# Changelog\n\n## [0.2.0] - a day\n\nsecond\n\n## [0.1.5] - a day\n\n \n## [0.1.0] - a day\n\nfirst\n' > "$t/CHANGELOG.md"
[ "$("$here/notes.sh" 0.2.0 "$t/CHANGELOG.md" | tr -d '\n')" = second ] || fail "a section's notes run into the next section"
[ "$("$here/notes.sh" 0.1.0 "$t/CHANGELOG.md" | tr -d '\n')" = first ] || fail "the last section's notes"
refused "$here/notes.sh" 0.1.5 "$t/CHANGELOG.md" || fail "notes for a section with nothing in it"
refused "$here/notes.sh" 9.9.9 "$t/CHANGELOG.md" || fail "notes for a version the changelog lacks"
"$here/notes.sh" "$cargo" | grep -q . || fail "no notes for $cargo in CHANGELOG.md"

# formula.sh: every block names its own archive and checksum
n=0
for target in aarch64-apple-darwin aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu; do
  n=$((n + 1))
  printf '%064d  draftvm-cache-1.2.3-%s.tar.gz\n' "$n" "$target" >> "$t/sums"
done
"$here/formula.sh" 1.2.3 "$t/sums" https://example.com/d > "$t/draftvm-cache.rb"
ruby -c "$t/draftvm-cache.rb" >/dev/null || fail "the formula is not Ruby"
names() { # names <system> <processor> <target> <n>: that processor's block under that system names this archive only
  awk -v o="on_$1 do" -v b="on_$2 do" 'index($0, o) { sys = 1 } sys && index($0, b) { on = 1; next } on && /^ *end$/ { exit } on' "$t/draftvm-cache.rb" > "$t/block"
  [ "$(grep -cE '^ *(url|sha256) ' "$t/block")" = 2 ] &&
    grep -q "url \"https://example.com/d/draftvm-cache-1.2.3-$3.tar.gz\"" "$t/block" &&
    grep -q "sha256 \"$(printf '%064d' "$4")\"" "$t/block"
}
names macos arm aarch64-apple-darwin 1 || fail "the Mac block names another archive or checksum, or two"
sed -n '/on_macos do/,/on_linux do/p' "$t/draftvm-cache.rb" | grep -q 'depends_on arch: :arm64' || fail "the Mac block takes an Intel Mac"
names linux arm aarch64-unknown-linux-gnu 2 || fail "the Linux arm64 block names another archive or checksum, or two"
names linux intel x86_64-unknown-linux-gnu 3 || fail "the Linux x86-64 block names another archive or checksum, or two"
for target in apple-darwin aarch64-unknown-linux x86_64; do
  grep -v "$target" "$t/sums" > "$t/less"
  refused "$here/formula.sh" 1.2.3 "$t/less" https://example.com/d || fail "a formula without its $target archive"
done

# pack.sh: an archive whose binary names another version is refused and not left behind
mkdir -p "$t/w/target/x/release" && cp LICENSE README.md "$t/w/" && echo notices > "$t/notices"
printf '#!/bin/sh\necho "draftvm-cache 1.2.3"\n' > "$t/w/target/x/release/draftvm-cache" && chmod +x "$t/w/target/x/release/draftvm-cache"
(cd "$t/w" && "$here/pack.sh" 1.2.3-rc.1 1.2.3 x "$t/notices" >/dev/null) || fail "a right archive was refused"
tar -C "$t" -xzf "$t/w/dist/draftvm-cache-1.2.3-rc.1-x.tar.gz"
cmp -s "$t/notices" "$t/draftvm-cache-1.2.3-rc.1-x/LICENSE-THIRD-PARTY" || fail "the archive's notices are not the ones given"
cmp -s LICENSE "$t/draftvm-cache-1.2.3-rc.1-x/LICENSE" || fail "the archive's licence is not the repository's"
(cd "$t/w" && refused "$here/pack.sh" 1.2.4 1.2.4 x "$t/notices") || fail "an archive whose binary says another version"
[ ! -e "$t/w/dist/draftvm-cache-1.2.4-x.tar.gz" ] || fail "a refused archive was left in dist"

# sums.sh
(cd "$t/w" && "$here/sums.sh" dist | grep -q '  draftvm-cache-1.2.3-rc.1-x.tar.gz$') || fail "SHA256SUMS names a folder or lacks the archive"

# licenses.py: what is linked gets its notice's text, and a crate with no notice or an unread licence is refused
mkdir -p "$t/c/root" "$t/c/with" "$t/c/none" && echo MIT > "$t/c/with/LICENSE"
meta() { # meta <licence of the crate without a file> <its repository>
  lib='"targets": [{"kind": ["lib"]}]'
  cat <<JSON
{"packages": [
  {"id": "r", "name": "draftvm-cache", "version": "1", "source": null, "manifest_path": "$t/c/root/Cargo.toml", "license": "Apache-2.0", $lib},
  {"id": "a", "name": "with", "version": "1", "source": "s", "manifest_path": "$t/c/with/Cargo.toml", "license": "MIT", "repository": "https://example.com/one", $lib},
  {"id": "b", "name": "none", "version": "1", "source": "s", "manifest_path": "$t/c/none/Cargo.toml", "license": $1, "repository": "$2", $lib},
  {"id": "c", "name": "build-only", "version": "1", "source": "s", "manifest_path": "$t/c/none/Cargo.toml", "license": null, $lib},
  {"id": "m", "name": "a-macro", "version": "1", "source": "s", "manifest_path": "$t/c/none/Cargo.toml", "license": null, "targets": [{"kind": ["proc-macro"]}]},
  {"id": "d", "name": "macro-only", "version": "1", "source": "s", "manifest_path": "$t/c/none/Cargo.toml", "license": null, $lib}],
 "resolve": {"nodes": [
  {"id": "r", "deps": [{"pkg": "a", "dep_kinds": [{"kind": null}]}, {"pkg": "b", "dep_kinds": [{"kind": null}]},
                       {"pkg": "c", "dep_kinds": [{"kind": "build"}]}, {"pkg": "m", "dep_kinds": [{"kind": null}]}]},
  {"id": "a", "deps": []}, {"id": "b", "deps": []}, {"id": "c", "deps": []},
  {"id": "m", "deps": [{"pkg": "d", "dep_kinds": [{"kind": null}]}]}, {"id": "d", "deps": []}]}}
JSON
}
notices() { meta "$1" "$2" > "$t/meta.json" && python3 -I "$here/licenses.py" x "$t/meta.json" > "$t/out"; }
notices '"MIT"' https://example.com/one || fail "a crate that takes its repository's notice was refused"
grep -q '^none 1: MIT$' "$t/out" || fail "the notices lack a linked crate"
[ "$(grep -cx MIT "$t/out")" = 2 ] || fail "the notices lack a licence file's text"
if grep -qE 'build-only|a-macro|macro-only' "$t/out"; then fail "the notices name a crate that is not linked"; fi
refused notices '"MIT"' https://example.com/other || fail "a linked crate with no notice"
refused notices '"Apache-2.0"' https://example.com/one || fail "a crate given the notice of another licence"
echo terms > "$t/c/none/COPYING" # a file of its own, so only the list of licences read can refuse it
notices '"MIT"' https://example.com/other || fail "a crate with its own notice was refused"
refused notices '"GPL-3.0-only"' https://example.com/other || fail "a linked crate under a licence nobody has read"
refused notices null https://example.com/other || fail "a linked crate that names no licence"
echo "packaging: ok"
