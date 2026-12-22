//! A one-file app on fakes for the app pack's process tests (`build_pack_hit.rs`, `build_pack_fill.rs`): an xcodebuild
//! that makes the app as Xcode 27.2 lays a build out, a simctl of one booted device, a git checkout of the project, and
//! the developer folder the tool reads its Xcode from. macOS only: the product's facts are read by the system's
//! `/usr/bin/plutil` and its learned inputs from a `build.db` the system's `sqlite3` writes.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const UDID: &str = "2661BE54-DC11-4F52-A9AB-1C0BC767A4AE";

/// An xcodebuild that makes a one-file app the static checks pass: the product in the kept tree's products folder, its
/// build description named in `prior-build-descriptions.txt` (appended only when it is not already the last line), a
/// `build.db` written by every build. It logs the kept tree it was given to `xcb-calls`, then waits while `hold` is
/// there, for at most 600 s, which only ends a hang.
const XCODEBUILD: &str = r#"#!/bin/sh
if [ "$1" = -version ]; then echo "Xcode 27.2"; echo "Build version 27B52"; exit 0; fi
D=$(dirname "$0")
dd=""; prev=""
for a in "$@"; do [ "$prev" = "-derivedDataPath" ] && dd=$a; prev=$a; done
echo "$dd" >> "$D/../xcb-calls"
n=0; while [ -e "$D/../hold" ] && [ $n -lt 12000 ]; do sleep 0.05; n=$((n + 1)); done
app="$dd/Build/Products/Debug-iphonesimulator/Probe.app"
data="$dd/Build/Intermediates.noindex/XCBuildData"
mkdir -p "$app" "$data/0ee5fc05fcc0f916bc6bc308766177a2.xcbuilddata"
cp "$D/Info.plist" "$app/Info.plist"
printf '\317\372\355\376\014\000\000\001\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000\000' > "$app/Probe"
printf '{"commands":{"c":{"outputs":["<Touch %s>"]}}}\n' "$app" > "$data/0ee5fc05fcc0f916bc6bc308766177a2.xcbuilddata/manifest.json"
[ "$(tail -n 1 "$data/prior-build-descriptions.txt" 2>/dev/null)" = 0ee5fc05fcc0f916bc6bc308766177a2 ] || echo 0ee5fc05fcc0f916bc6bc308766177a2 >> "$data/prior-build-descriptions.txt"
rm -f "$data/build.db"
echo "create table key_names (id integer primary key, key string unique);" | /usr/bin/sqlite3 "$data/build.db"
echo "** BUILD SUCCEEDED **"
"#;

const INFO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.draftvm.Probe</string>
<key>CFBundleExecutable</key><string>Probe</string>
<key>DTPlatformName</key><string>iphonesimulator</string>
<key>DTXcodeBuild</key><string>27B52</string>
<key>MinimumOSVersion</key><string>17.0</string>
</dict></plist>
"#;

/// A simctl of one booted device: the real tool's listing shape, each call logged to `simctl-calls`, an install that
/// names a new container, a launch whose app runs until the test removes `alive`.
const SIMCTL: &str = r#"#!/bin/sh
D=$(dirname "$0")
echo "$*" >> "$D/../simctl-calls"
[ "$1" = --set ] && shift 2
case $1 in
list) printf '{"devices":{"com.apple.CoreSimulator.SimRuntime.iOS-27-0":[{"udid":"%s","state":"Booted","deviceTypeIdentifier":"com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro"}]}}\n' "$(cat "$D/udid")";;
install) n=$(ls "$D/containers" | wc -l | tr -d ' '); mkdir -p "$D/containers/$n/Probe.app"; echo "$D/containers/$n/Probe.app" > "$D/container";;
get_app_container) [ -s "$D/container" ] || exit 2; cat "$D/container";;
launch) (n=0; while [ -e "$D/alive" ] && [ $n -lt 600 ]; do sleep 0.1; n=$((n + 1)); done) > /dev/null 2>&1 &
  echo "$4: $!";;
esac
"#;

/// The probe's world in a fresh folder `name` under the temp folder, canonical as the build names its kept tree (`/var`
/// is `/private/var`): `bin/xcodebuild` and its `Info.plist`, `sim/simctl` with one booted device whose app is alive,
/// and `ws/`, a git checkout of `App.xcodeproj`. Its root, the developer folder and that Xcode's build, which the fakes
/// say.
pub fn lay(name: &str) -> (PathBuf, String, String) {
    let (developer_dir, xcode_build) = developer();
    let root = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
    // A run before this one may have left it; none is fine.
    let _cleared = fs::remove_dir_all(&root);
    for dir in ["bin", "sim/containers", "ws/App.xcodeproj", "ws/App"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    let root = root.canonicalize().unwrap();
    script(
        &root.join("bin/xcodebuild"),
        &XCODEBUILD.replace("27B52", &xcode_build),
    );
    fs::write(
        root.join("bin/Info.plist"),
        INFO.replace("27B52", &xcode_build),
    )
    .unwrap();
    script(&root.join("sim/simctl"), SIMCTL);
    fs::write(root.join("sim/udid"), UDID).unwrap();
    fs::write(root.join("sim/alive"), "").unwrap();
    fs::write(
        root.join("ws/App.xcodeproj/project.pbxproj"),
        "// project\n",
    )
    .unwrap();
    fs::write(root.join("ws/App/App.swift"), "// app\n").unwrap();
    for args in [
        &["init", "-q"][..],
        &["add", "-A"],
        &["commit", "-qm", "app"],
    ] {
        let ok = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(root.join("ws"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }
    (root, developer_dir, xcode_build)
}

fn script(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The developer folder the build reads its Xcode from (`/usr/bin/git`, which the lookup runs, is Apple's shim and
/// resolves through it), and that Xcode's build: the bundle's, which the tool reads (`xcode_build_of`) and the fakes
/// say, or the fake's 27B52 for a folder that is no bundle's.
fn developer() -> (String, String) {
    let developer_dir = std::env::var("DEVELOPER_DIR").unwrap_or_else(|_| {
        let out = Command::new("/usr/bin/xcode-select")
            .arg("-p")
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    });
    let dir = Path::new(&developer_dir);
    let bundle = match dir.ends_with("Contents/Developer") {
        true => dir.parent().and_then(Path::parent).unwrap(),
        false => dir,
    };
    let xcode_build = Command::new("/usr/bin/plutil")
        .args(["-extract", "ProductBuildVersion", "raw", "-o", "-"])
        .arg(bundle.join("Contents/version.plist"))
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|xb| !xb.is_empty())
        .unwrap_or_else(|| "27B52".into());
    (developer_dir, xcode_build)
}
