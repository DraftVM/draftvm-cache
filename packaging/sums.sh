#!/bin/sh
# sums.sh <dir>: writes <dir>/SHA256SUMS over the archives in it, names without a folder, and prints it.
set -eu
cd "$1"
shasum -a 256 draftvm-cache-*.tar.gz > SHA256SUMS
cat SHA256SUMS
