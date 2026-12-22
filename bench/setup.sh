#!/bin/bash
# setup.sh <rn|swift>: the app at ~/w/app with its packages installed, a booted simulator. Not timed: the same in every arm.
set -euo pipefail
app=$1; mkdir -p ~/w
if [ "$app" = rn ]; then
  tar -xf rn-app.tar -C ~/w
  (cd ~/w/app && npm ci --no-audit --no-fund > /dev/null && cd ios && pod install > /tmp/pod.log) || { tail -40 /tmp/pod.log; exit 1; }
else
  git init -q ~/w/app; cd ~/w/app
  git remote add origin https://github.com/Ranchero-Software/NetNewsWire.git
  git fetch -q --depth 1 origin b29077014fbf81f9941495d49d03e9f02cd5c8f9; git checkout -q FETCH_HEAD
  git submodule update -q --init --depth 1
  # generated once per run: it holds a random salt, which would make every job a changed app
  cp "$GITHUB_WORKSPACE/SecretKey.swift" Modules/Secrets/Sources/Secrets/
fi
udid=$(xcrun simctl create bench "iPhone 17 Pro" com.apple.CoreSimulator.SimRuntime.iOS-26-5)
xcrun simctl bootstatus "$udid" -b > /dev/null
echo "UDID=$udid" >> "$GITHUB_ENV"
