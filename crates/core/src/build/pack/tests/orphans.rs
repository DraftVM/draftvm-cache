//! What a build killed while its tool runs leaves holding: its `simctl`
//! call and its xcodebuild run on in process groups of their own, and each holds the lock its build held for it
//! (`Flight::pass_to`), so the next build waits for them. Each test runs this test binary again as the build to kill
//! and SIGKILLs that one pid, nothing else.

use super::shared::{on_device, other_binary, run_with, script, wrapped_simctl};
use super::*;
use crate::apppack::device::simctl::{Limits, Simctl};
use std::path::PathBuf;

const ORPHAN_CHILD: &str = "DRAFTVM_INSTALL_ORPHAN_CHILD";

/// Row 4: a build SIGKILLed while its `simctl install` runs leaves that call running (its own process group), and the
/// kernel drops the device's lock with the dead build, so the next build's hit takes the device at once. When the
/// orphan finishes after that hit judged the device to hold its product, the device runs the orphan's app while the
/// hit reports its own pack started. Safe: the next build waits for the orphan (it would inherit the lock), or
/// installs.
///
/// The killed build is this test binary run again as a child that calls `Devices::start` (the same call the hit path
/// makes) with a slow install; the parent SIGKILLs that one pid once the install has begun.
// Slow by design: the orphan's 5 s window, which only a next build that does not wait for it would cut short.
#[test]
fn a_killed_builds_install_finishing_during_the_next_hit_never_leaves_another_app_running() {
    if let Some(dirs) = std::env::var_os(ORPHAN_CHILD) {
        // The child: a build putting another product on the device, killed in its install.
        let dirs = PathBuf::from(dirs);
        let devices = crate::apppack::device::Devices {
            simctl: Simctl {
                bin: dirs.join("simctl-orphan"),
                set: None,
                limits: crate::apppack::device::tests::PATIENT,
            },
            dir: dirs.join("apps-devices"),
        };
        let app = dirs.join("orphan-src/Shopper.app");
        let _ = devices.start(
            &UDID.parse().unwrap(),
            Some("orphan-product"),
            "dev.draftvm.Shopper",
            &|_: &Path| Ok(app.clone()),
        );
        return;
    }
    let rig = Rig::new("h4-orphan");
    let d = rig.sim.dir.clone();
    // The orphan's bundle: another app with the same bundle id.
    fs::create_dir_all(d.join("orphan-src/Shopper.app")).unwrap();
    fs::write(d.join("orphan-src/Shopper.app/Shopper"), other_binary()).unwrap();
    // The orphan's install begins, says so, and finishes once the gate opens (at most 5 s later).
    let simctl = wrapped_simctl(
        &rig,
        "simctl-orphan",
        "if [ \"$verb\" = install ] && [ -e \"$D/slow-once\" ]; then rm -f \"$D/slow-once\"; : > \"$D/orphan-began\"; n=0; while [ ! -e \"$D/gate\" ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n + 1)); done; \"$D/simctl\" \"$@\"; : > \"$D/orphan-done\"; exit 0; fi\n\
         if [ \"$verb\" = launch ] && [ -e \"$D/gate-at-launch\" ]; then rm -f \"$D/gate-at-launch\"; : > \"$D/gate\"; n=0; while [ ! -e \"$D/orphan-done\" ] && [ $n -lt 100 ]; do sleep 0.1; n=$((n + 1)); done; fi",
    );
    let (_, plutil) = rig.tools();
    // A first build: the pack stored and installed, the device's record written.
    let first = run_with(&rig, "a", &rig.wanted(), simctl.clone(), &plutil);
    assert_eq!(built(&first).1, &Packed::Stored);
    // The killed build: its install begun, then SIGKILL to that one process.
    fs::write(d.join("slow-once"), "").unwrap();
    std::os::unix::fs::symlink(rig.root.join("apps/devices"), d.join("apps-devices")).unwrap();
    let mut child = crate::one_spawn::spawn(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "build::pack::tests::orphans::a_killed_builds_install_finishing_during_the_next_hit_never_leaves_another_app_running",
                "--nocapture",
            ])
            .env(ORPHAN_CHILD, &d)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    )
    .unwrap();
    let t0 = std::time::Instant::now();
    while !d.join("orphan-began").exists() {
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "the child's install never began"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().unwrap(); // SIGKILL to the child's own pid, nothing else
    child.wait().unwrap();
    // The next build: a hit of the first build's pack; its launch is where the orphan finishes.
    fs::write(d.join("gate-at-launch"), "").unwrap();
    let hit = run_with(&rig, "a", &rig.wanted(), simctl, &plutil);
    // The orphan has finished either way (its gate opened, or 5 s passed): nothing of this test is left running.
    let t0 = std::time::Instant::now();
    while !d.join("orphan-done").exists() && t0.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(hit.ok(), "{:?}", hit.pack);
    assert_eq!(
        on_device(&rig.sim.dir),
        thin(ARM64_LE),
        "the device runs the killed build's app while the hit reported its own pack started: {:?}",
        hit.pack
    );
}

const TREE_ORPHAN: &str = "DRAFTVM_TREE_ORPHAN_CHILD";

/// An xcodebuild that marks the kept tree while it runs; one that finds the mark taken ran beside another. Asked once
/// (`hold-once`), it holds the tree until the gate opens, at most 5 s.
const MARK: &str = r#"#!/bin/sh
D=$(dirname "$0")
mkdir "$D/xcb-in" 2>/dev/null || echo overlap >> "$D/xcb-overlaps"
if [ -e "$D/hold-once" ]; then
  rm -f "$D/hold-once"; : > "$D/orphan-began"
  n=0; while [ ! -e "$D/gate" ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n + 1)); done
fi
"$D/xcodebuild" "$@"; rc=$?
rmdir "$D/xcb-in" 2>/dev/null; : > "$D/orphan-done"
exit $rc
"#;

/// A build SIGKILLed while its xcodebuild runs leaves that xcodebuild running, writing the kept tree; the next build
/// of the tree waits for it (the tree's lock is held by the orphan too), and never runs a second xcodebuild in the
/// tree beside it, which Xcode refuses ("database is locked").
// Slow by design: the orphan's 5 s window, which only a next build that does not wait for it would cut short.
#[test]
fn a_build_killed_during_xcodebuild_leaves_its_kept_tree_held_until_xcodebuild_ends() {
    if let Some(paths) = std::env::var_os(TREE_ORPHAN) {
        // The child: a build of the checkout with no device, through the public path, killed in its xcodebuild.
        let paths: Vec<PathBuf> = std::env::split_paths(&paths).collect();
        let (root, repo, xcodebuild, plutil) = (&paths[0], &paths[1], &paths[2], &paths[3]);
        let cache = rig::cache_at(root, "a");
        let env = cache.env("app", None);
        let tools = Tools {
            xcodebuild,
            plutil,
            simctl: Simctl {
                bin: "/nonexistent".into(),
                set: None,
                limits: Limits::REAL,
            },
        };
        let wanted = Wanted {
            device: None,
            always: false,
            join: Duration::from_secs(60),
            environment: Vec::new(),
            tree_wait: Duration::from_secs(60),
            envfile_wait: Duration::ZERO,
        };
        let req = rig::request_at(repo, "Debug", &[]);
        let _ = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(run_packed(
                &tools, &req, "app", &env, &cache, &wanted, false,
            ));
        return;
    }
    let rig = Rig::new("bp-tree-orphan");
    super::shared::kept_tree(&rig, "a");
    let wrapper = rig.bin.join("xcodebuild-mark");
    script(&wrapper, MARK);
    fs::write(rig.bin.join("hold-once"), "").unwrap();
    let (_, plutil) = rig.tools();
    let paths = std::env::join_paths([&rig.root, &rig.repo.dir, &wrapper, &plutil]).unwrap();
    let mut child = crate::one_spawn::spawn(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "build::pack::tests::orphans::a_build_killed_during_xcodebuild_leaves_its_kept_tree_held_until_xcodebuild_ends",
                "--nocapture",
            ])
            .env(TREE_ORPHAN, paths)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    )
    .unwrap();
    let t0 = std::time::Instant::now();
    while !rig.bin.join("orphan-began").exists() {
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "the child's xcodebuild never began"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().unwrap(); // SIGKILL to the child's own pid, nothing else
    child.wait().unwrap();
    // The next build of the tree, with no device: it must wait for the orphan's xcodebuild.
    let cache = rig.cache("a");
    let env = cache.env("app", None);
    let tools = Tools {
        xcodebuild: &wrapper,
        plutil: &plutil,
        simctl: rig.sim.devices.simctl.clone(),
    };
    let wanted = Wanted {
        device: None,
        ..rig.wanted()
    };
    let next = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(run_packed(
            &tools,
            &rig.request("Debug", &[]),
            "app",
            &env,
            &cache,
            &wanted,
            false,
        ))
        .unwrap();
    assert!(next.ok());
    let t0 = std::time::Instant::now();
    while !rig.bin.join("orphan-done").exists() && t0.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let overlaps = fs::read_to_string(rig.bin.join("xcb-overlaps")).unwrap_or_default();
    assert!(
        overlaps.is_empty(),
        "the next build ran xcodebuild in the tree beside the killed build's"
    );
}
