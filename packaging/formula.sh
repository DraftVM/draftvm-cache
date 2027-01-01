#!/bin/sh
# formula.sh <version> <SHA256SUMS> <base url>: prints the Homebrew formula for the archives named in SHA256SUMS,
# found under <base url>. A missing archive is refused: a formula with an empty checksum would install nothing.
set -eu
version=$1 sums=$2 base=$3
sum() {
  s=$(awk -v f="draftvm-cache-$version-$1.tar.gz" '$2 == f || $2 == "*" f { print $1 }' "$sums")
  [ -n "$s" ] || { echo "formula.sh: $sums names no draftvm-cache-$version-$1.tar.gz" >&2; exit 1; }
  printf '%s' "$s"
}
# One assignment a line: a line of several keeps only the last one's status, and set -e would miss the others.
mac=$(sum aarch64-apple-darwin)
arm=$(sum aarch64-unknown-linux-gnu)
intel=$(sum x86_64-unknown-linux-gnu)
cat <<RUBY
class DraftvmCache < Formula
  desc "Local build cache for Xcode and Gradle"
  homepage "https://github.com/DraftVM/draftvm-cache"
  version "$version"
  license "Apache-2.0"

  on_macos do
    depends_on arch: :arm64
    on_arm do
      url "$base/draftvm-cache-$version-aarch64-apple-darwin.tar.gz"
      sha256 "$mac"
    end
  end

  on_linux do
    on_arm do
      url "$base/draftvm-cache-$version-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "$arm"
    end
    on_intel do
      url "$base/draftvm-cache-$version-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "$intel"
    end
  end

  def install
    bin.install "draftvm-cache"
  end

  test do
    assert_match(/^draftvm-cache \d+\.\d+\.\d+$/, shell_output("#{bin}/draftvm-cache --version"))
  end
end
RUBY
