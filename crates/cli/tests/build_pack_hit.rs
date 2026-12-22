//! The `build` verb with `--device` as a process, end to end on fakes: a first build misses, builds, packs its app and
//! starts it; the second is a hit that runs no xcodebuild, prints the JSON with no key of the cache's and the `pack:`
//! line last, and only relaunches the app the device holds. macOS only: the product's facts are read by the system's
//! `/usr/bin/plutil` and its learned inputs from a `build.db` the system's `sqlite3` writes.
#![cfg(target_os = "macos")]

#[cfg(test)]
#[path = "common/probe.rs"]
mod probe;

use probe::UDID;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const BIN: &str = env!(concat!("CARGO_BIN_EXE_", env!("CARGO_PKG_NAME")));

#[test]
fn a_second_build_onto_the_device_is_a_hit_that_runs_no_xcodebuild_and_only_relaunches() {
    let (root, developer_dir, _) = probe::lay("dvw-hit");
    let build = |root: &Path| -> Output {
        Command::new(BIN)
            .args(["build", "--project"])
            .arg(root.join("ws/App.xcodeproj"))
            .args(["--scheme", "App", "--lane", "t", "--cache", "off", "--json"])
            .args(["--device", UDID])
            .arg("--root")
            .arg(root.join("cache"))
            .arg("--socket")
            .arg(root.join("cas.sock"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", root.join("bin").display()),
            )
            .env("HOME", root)
            .env("DEVELOPER_DIR", &developer_dir)
            .env("DRAFTVM_TEST_SIMCTL", root.join("sim/simctl"))
            .output()
            .unwrap()
    };
    let lines = |out: &Output| -> Vec<String> {
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::to_string)
            .collect()
    };

    let first = lines(&build(&root));
    let [.., pack, cache] = first.as_slice() else {
        panic!("fewer than two lines: {first:?}");
    };
    assert!(
        pack.starts_with("pack: miss, no build of these native inputs is held; built below and packed for the next run; installed "),
        "{pack}"
    );
    assert!(
        cache.starts_with("cache: off (cache_off_requested)"),
        "{cache}"
    );

    let second = lines(&build(&root));
    let [.., json, pack] = second.as_slice() else {
        panic!("fewer than two lines: {second:?}");
    };
    let json: serde_json::Value = serde_json::from_str(json).unwrap();
    let keys: Vec<&String> = json.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        ["ok", "pack", "seconds"],
        "no key of the cache's after a hit"
    );
    assert_eq!(json["pack"]["status"], "hit");
    assert_eq!(
        json["pack"]["installed"], false,
        "relaunched: no install ran"
    );
    assert!(
        pack.starts_with("pack: hit, native inputs unchanged since lane t's build ")
            && pack.contains("relaunched in ")
            && pack.ends_with("no xcodebuild ran; a native change builds; --build always rebuilds"),
        "{pack}"
    );
    let builds = fs::read_to_string(root.join("xcb-calls")).unwrap();
    assert_eq!(builds.lines().count(), 1, "the hit ran xcodebuild");
    let calls = fs::read_to_string(root.join("simctl-calls")).unwrap();
    let verbs: Vec<&str> = calls.lines().filter_map(|l| l.split(' ').next()).collect();
    // The miss records its install inside the launch's watch, so its `get_app_container` follows the launch; the hit
    // asks the container before its relaunch.
    assert_eq!(
        verbs,
        [
            "list",
            "install",
            "launch",
            "get_app_container",
            "list",
            "get_app_container",
            "launch"
        ]
    );
    fs::remove_file(root.join("sim/alive")).unwrap();
    fs::remove_dir_all(&root).unwrap();
}
