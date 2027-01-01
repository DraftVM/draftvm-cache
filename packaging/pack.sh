#!/bin/sh
# pack.sh <archive version> <cargo version> <target> <licences file>: packs target/<target>/release/draftvm-cache with
# the licence, the linked crates' notices and the README into dist/draftvm-cache-<version>-<target>.tar.gz, one folder
# at its top, then unpacks the archive and runs the binary from it, so what is published is what was run.
set -eu
version=$1 cargo=$2 target=$3 licences=$4
name=draftvm-cache-$version-$target
rm -rf "dist/$name" && mkdir -p "dist/$name"
cp "target/$target/release/draftvm-cache" LICENSE README.md "dist/$name/"
cp "$licences" "dist/$name/THIRD-PARTY-LICENSES"
tar -C dist -czf "dist/$name.tar.gz" "$name" && rm -rf "dist/$name"
t=$(mktemp -d) && trap 'rm -rf "$t"' EXIT
tar -C "$t" -xzf "dist/$name.tar.gz"
got=$("$t/$name/draftvm-cache" --version)
[ "$got" = "draftvm-cache $cargo" ] || { rm -f "dist/$name.tar.gz"; echo "pack.sh: the packed binary says '$got', not 'draftvm-cache $cargo'" >&2; exit 1; }
echo "dist/$name.tar.gz"
