#!/bin/bash
# build.sh <plain|xcode|ours> <rn|swift> <case> : one build until the app is launched on the simulator; one result line.
set -euo pipefail
DEVELOPER_DIR=$(xcode-select -p); export DEVELOPER_DIR
arm=$1 app=$2 case=$3; cd ~/w/app
now() { perl -MTime::HiRes=time -e 'print time'; }
if [ "$app" = rn ]; then c=(--workspace ios/BareShape.xcworkspace --scheme BareShape); native=ios/BareShape/AppDelegate.swift other=App.tsx
else c=(--project NetNewsWire.xcodeproj --scheme NetNewsWire-iOS); native=iOS/AppDelegate.swift other=README.md; fi
case $case in seed) ;; native) echo '// a native edit' >> "$native" ;; other) echo '// an edit' >> "$other" ;; esac
log=~/build-$arm-$app-$case.log
t0=$(now)
if [ "$arm" = ours ]; then
  x=$(xcodebuild -version | awk '/Build version/ {print $3}')
  (umask 077; mkdir -p ~/.draftvm/cache)
  ~/bin/draftvm-cache cas --root ~/.draftvm/cache --xcode-build "$x" --socket ~/.draftvm/cas-$x.sock > ~/cas.log 2>&1 &
  sleep 1
  ok=0; ~/bin/draftvm-cache build "${c[@]}" --device "$UDID" --json -- -quiet > "$log" 2>&1 || ok=$?
else
  s=(ONLY_ACTIVE_ARCH=YES ARCHS=arm64 COMPILER_INDEX_STORE_ENABLE=NO CODE_SIGNING_ALLOWED=NO DEBUG_INFORMATION_FORMAT=dwarf)
  [ "$arm" = xcode ] && s+=(COMPILATION_CACHE_ENABLE_CACHING=YES COMPILATION_CACHE_CAS_PATH="$HOME/xcode-cas")
  [ "$arm" = xcode ] && s+=(COMPILATION_CACHE_ENABLE_DIAGNOSTIC_REMARKS=YES)
  ok=0
  xcodebuild build "-${c[0]#--}" "${c[1]}" -scheme "${c[3]}" -configuration Debug -destination 'generic/platform=iOS Simulator' \
    -derivedDataPath ~/dd -clonedSourcePackagesDirPath ~/spm -skipMacroValidation -skipPackagePluginValidation -quiet "${s[@]}" > "$log" 2>&1 || ok=$?
  if [ $ok = 0 ]; then
    p=$(ls -d ~/dd/Build/Products/Debug-iphonesimulator/*.app | head -1)
    xcrun simctl install "$UDID" "$p"
    xcrun simctl launch "$UDID" "$(plutil -extract CFBundleIdentifier raw "$p/Info.plist")" > /dev/null || ok=99
  fi
fi
t1=$(now)
echo "RESULT $arm $app $case exit=$ok build=$(perl -e "printf '%.1f', $t1-$t0")s"
grep -E '^(pack|cache|fill):' "$log" | cut -c1-500 || true
[ $ok = 0 ] || { echo "== errors"; grep -E 'error|draftvm:' "$log" | cut -c1-600 | head -20 || true; echo "== log end"; tail -40 "$log" | cut -c1-900; echo "== service"; tail -5 ~/cas.log || true; exit 1; }
if [ "$arm" = ours ] && [ "$case" = seed ]; then
  while pgrep -f 'xcodebuild|--fill' > /dev/null; do sleep 2; done; pkill -TERM -f 'draftvm-cache cas'; sleep 2
fi
du -sh ~/.draftvm/cache/* ~/xcode-cas ~/spm 2> /dev/null || true
