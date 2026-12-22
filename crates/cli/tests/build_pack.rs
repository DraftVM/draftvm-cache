//! The `build` verb as a process, with a fake xcodebuild: what it prints last, in order: the `--json` line carrying
//! `pack`, the `pack:` line, then the `cache:` line; and the build's read of its user's `OverridingXCConfigPath`
//! default, through a fake `defaults`, refusing the build.

#[path = "common/record_wait.rs"]
mod record_wait;

use record_wait::{RECORD_MS, TEN_MINUTES};
use std::process::Command;

const BIN: &str = env!(concat!("CARGO_BIN_EXE_", env!("CARGO_PKG_NAME")));

/// A `cas` service, stopped (SIGTERM, as launchd does) when dropped.
struct Cas(std::process::Child);

impl Drop for Cas {
    fn drop(&mut self) {
        // SAFETY: kill(2) on a child pid this struct owns.
        unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
        let _ = self.0.wait();
    }
}

const FAKE: &str = r#"#!/bin/sh
if [ "$1" = -version ]; then echo "Xcode 27.2"; echo "Build version 27B52"; exit 0; fi
echo "** BUILD SUCCEEDED **"
"#;

#[test]
fn a_build_with_no_device_prints_the_json_the_pack_line_and_the_cache_line_last() {
    let root = std::env::temp_dir().join(format!("dvw-pack-{}", std::process::id()));
    // A run before this one may have left it; none is fine.
    let _cleared = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("bin")).unwrap();
    let fake = root.join("bin/xcodebuild");
    std::fs::write(&fake, FAKE).unwrap();
    std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    // A `defaults` that says the default names a file. On `PATH` it is never run, since one planted there would hide a
    // set default: this first build passes. Named by `DRAFTVM_TEST_DEFAULTS`, which only a debug build reads, it is
    // run, and refuses the last build below.
    let defaults = root.join("bin/defaults");
    std::fs::write(&defaults, "#!/bin/sh\necho /x/ov.xcconfig\n").unwrap();
    std::fs::set_permissions(
        &defaults,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let build = || {
        let mut build = Command::new(BIN);
        build
            .args(["build", "--project"])
            .arg(root.join("App.xcodeproj"))
            .args(["--scheme", "App", "--lane", "t", "--cache", "off", "--json"])
            .arg("--root")
            .arg(root.join("cache"))
            .arg("--socket")
            .arg(root.join("cas.sock"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", root.join("bin").display()),
            )
            .env("HOME", &root)
            .env("DEVELOPER_DIR", "/nonexistent")
            .env(RECORD_MS, TEN_MINUTES);
        build
    };
    // A live service on the build's socket, so the build's record of what it did is counted.
    let socket = root.join("cas.sock");
    let _cas = Cas(Command::new(BIN)
        .args(["cas", "--root"])
        .arg(root.join("cache"))
        .args(["--xcode-build", "27B52", "--socket"])
        .arg(&socket)
        .spawn()
        .unwrap());
    let stats = || {
        let out = Command::new(BIN)
            .args(["cas-stats", "--json", "--socket"])
            .arg(&socket)
            .output()
            .unwrap();
        serde_json::from_slice::<serde_json::Value>(&out.stdout).ok()
    };
    let t0 = std::time::Instant::now();
    while stats().is_none() {
        assert!(t0.elapsed().as_secs() < 10, "the service never answered");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let out = build().output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = said.lines().collect();
    let [.., json, pack, cache] = lines.as_slice() else {
        panic!("fewer than three lines: {said}");
    };
    let json: serde_json::Value = serde_json::from_str(json).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["status"], "off (cache_off_requested)");
    assert_eq!(
        json["pack"].to_string(),
        r#"{"installed":false,"key":"","reason":"no_device","status":"off"}"#
    );
    assert_eq!(
        *pack,
        "pack: off (no_device), no --device was given; built below, not packed"
    );
    assert!(
        cache.starts_with("cache: off (cache_off_requested), 0 of 0, ")
            && cache.ends_with("; keep DerivedData"),
        "{cache}"
    );
    let told = stats().unwrap();
    assert_eq!(told["builds"], serde_json::json!({"off": 1}), "{told}");
    assert_eq!(
        told["packs"],
        serde_json::json!({"off:no_device": 1}),
        "{told}"
    );
    // A flag of the pack's without a device is refused before anything runs.
    let refused = Command::new(BIN)
        .args([
            "build",
            "--project",
            "p",
            "--scheme",
            "S",
            "--build",
            "always",
        ])
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr)
        .contains("--build always and --device-set go with --device"));
    // The same build with the fake named: the default refuses it before xcodebuild builds, as the runner refuses it
    // (core's `build::tests::xcconfig`), with the `defaults delete` of the place it was read from.
    let set = build()
        .env("DRAFTVM_TEST_DEFAULTS", &defaults)
        .output()
        .unwrap();
    assert_eq!(set.status.code(), Some(1), "{set:?}");
    let said = String::from_utf8(set.stdout).unwrap();
    assert!(
        !said.contains("BUILD SUCCEEDED"),
        "xcodebuild built: {said}"
    );
    assert!(
        said.lines().any(|l| l.starts_with(
            "draftvm: the OverridingXCConfigPath user default names \"/x/ov.xcconfig\""
        ) && l
            .contains("`defaults delete com.apple.dt.xcodebuild OverridingXCConfigPath`")),
        "{said}"
    );
    let json = said.lines().find(|l| l.starts_with('{')).unwrap_or("{}");
    let json: serde_json::Value = serde_json::from_str(json).unwrap();
    assert_eq!(json["ok"], false, "{said}");
    assert_eq!(json["status"], "off (xcconfig_refused)", "{said}");
    std::fs::remove_dir_all(&root).unwrap();
}
