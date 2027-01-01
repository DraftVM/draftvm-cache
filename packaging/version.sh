#!/bin/sh
# version.sh [Cargo.toml]: prints `cargo=<the workspace's version>` and `version=<the archives' version>`, the lines a
# workflow appends to GITHUB_OUTPUT. On a tag the archives carry the tag's version. A tag is refused unless it is
# `v<cargo>` or `v<cargo>-<pre>` with <pre> of letters, digits, dots and hyphens only: the version is pasted into file
# names and into the formula's Ruby, so nothing a shell or Ruby reads as code may be in it.
set -eu
cargo=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' "${1:-$(dirname "$0")/../Cargo.toml}")
[ -n "$cargo" ] || { echo "version.sh: no version under [workspace.package] in Cargo.toml" >&2; exit 1; }
refuse() { echo "version.sh: the tag is not v$cargo or v$cargo-<letters, digits, dots, hyphens>, Cargo.toml's version" >&2; exit 1; }
version=$cargo
if [ "${GITHUB_REF_TYPE:-}" = tag ]; then
  case "$GITHUB_REF_NAME" in
    "v$cargo") ;;
    "v$cargo"-?*) case "${GITHUB_REF_NAME#"v$cargo-"}" in *[!0-9A-Za-z.-]*) refuse ;; esac ;;
    *) refuse ;;
  esac
  version=${GITHUB_REF_NAME#v}
fi
printf 'cargo=%s\nversion=%s\n' "$cargo" "$version"
