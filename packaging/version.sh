#!/bin/sh
# Prints `cargo=<the workspace's version>` and `version=<the archives' version>`, the lines a workflow appends to
# GITHUB_OUTPUT. On a tag the archives carry the tag's version, and a tag that is not `v<cargo>` or `v<cargo>-<pre>`
# is refused, so a release can never carry a binary that names another version.
set -eu
cargo=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' "$(dirname "$0")/../Cargo.toml")
[ -n "$cargo" ] || { echo "version.sh: no version under [workspace.package] in Cargo.toml" >&2; exit 1; }
version=$cargo
if [ "${GITHUB_REF_TYPE:-}" = tag ]; then
  case "$GITHUB_REF_NAME" in
    "v$cargo" | "v$cargo"-?*) version=${GITHUB_REF_NAME#v} ;;
    *) echo "version.sh: the tag $GITHUB_REF_NAME is not v$cargo or v$cargo-<pre>, Cargo.toml's version" >&2; exit 1 ;;
  esac
fi
printf 'cargo=%s\nversion=%s\n' "$cargo" "$version"
