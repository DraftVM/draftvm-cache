//! The build with its app pack, on fakes only: a real git checkout of a React Native app, a fake `xcodebuild` that
//! leaves a product, the fake `simctl` of `apppack/device/tests/fake.rs` and the fake `plutil` of the checks' tests
//! (`rig.rs`).

mod after_launch;
mod behind;
mod beside_launch;
mod crash;
mod devices;
mod edges;
mod elsewhere;
mod environment;
mod fill;
mod join;
mod landed;
mod orphans;
mod outcomes;
mod quote;
mod rewritten;
mod rig;
mod serve;
mod shared;
mod xcode;

use super::*;
use crate::apppack::checks::tests::{thin, ARM64_LE, INFO};
use crate::apppack::device::tests::UDID;
use crate::apppack::testrepo::build_db;
use crate::apppack::{Miss, Recorded};
use rig::{built, installed, served, Rig};
use std::fs;

/// The first build of a checkout misses, builds, stores its product and starts it; the build after it, from any
/// lane, runs no xcodebuild, and on the device that holds the product installs nothing.
#[test]
fn a_hit_runs_no_xcodebuild_and_a_device_that_holds_the_product_is_only_relaunched() {
    let rig = Rig::new("bp-hit");
    let first = rig.build("a");
    let (why, packed, _) = built(&first);
    assert_eq!((why, packed), (&Why::Missed(Miss::NoPack), &Packed::Stored));
    assert!(installed(&first));
    assert!(first.ok() && first.build.as_ref().unwrap().ok);
    assert_eq!((rig.xcodebuilds(), rig.keys()), (1, 1));
    rig.sim.calls();
    let hit = rig.build("b");
    assert_eq!(served(&hit).installed, None);
    assert_eq!(rig.xcodebuilds(), 1, "no xcodebuild ran for the hit");
    assert_eq!(rig.sim.calls(), ["list", "get_app_container", "launch"]);
    assert_eq!(rig.installs(), "1");
    let (PackReport::Served { key, since, .. }, PackReport::Built { key: stored, .. }) =
        (&hit.pack, &first.pack)
    else {
        panic!("a hit after a build");
    };
    assert_eq!((key, since.lane.as_str()), (stored, "a"));
    assert_eq!(key.len(), 64);
    // A JavaScript edit is no native input: still the hit.
    rig.repo.write("src/App.tsx", "app 2");
    served(&rig.build("a"));
    assert_eq!(rig.xcodebuilds(), 1);
}

/// A hit on a device that does not hold the product (erased since, or another device's first) installs the pack's
/// bundle, made in the device's staging folder, and launches it.
#[test]
fn a_hit_on_an_erased_device_installs_the_packs_bundle_and_launches_it() {
    let rig = Rig::new("bp-erased");
    rig.build("a");
    rig.erase_device();
    rig.sim.calls();
    let hit = rig.build("a");
    assert!(served(&hit).installed.is_some());
    assert!(served(&hit).pid > 0);
    assert_eq!(rig.xcodebuilds(), 1);
    // The record names a container the device no longer does: asked, then installed.
    assert_eq!(
        rig.sim.calls(),
        [
            "list",
            "get_app_container",
            "install",
            "launch",
            "get_app_container"
        ]
    );
    let staged = format!("apps/devices/{UDID}.staging");
    let from = fs::read_to_string(rig.sim.dir.join("app")).unwrap();
    assert!(
        from.trim().ends_with(&format!("{staged}/Shopper.app")),
        "{from}"
    );
    assert!(!rig.root.join(staged).exists());
    assert_eq!(rig.installs(), "2");
}

/// An edit to a native input misses naming it, builds once and stores the new product, which then hits.
#[test]
fn an_edit_to_a_native_input_misses_builds_once_and_stores() {
    let rig = Rig::new("bp-edit");
    rig.build("a");
    rig.repo.write("ios/Podfile", "pod 2");
    let other = [thin(ARM64_LE), vec![2]].concat();
    fs::write(rig.bin.join("product-binary"), other).unwrap();
    let second = rig.build("a");
    let (why, packed, _) = built(&second);
    let Why::Missed(Miss::InputsChanged { changed, since }) = why else {
        panic!("not a miss by inputs: {why:?}");
    };
    assert_eq!(changed.names, ["ios/Podfile"]);
    assert_eq!(since.lane, "a");
    assert_eq!(packed, &Packed::Stored);
    assert!(installed(&second));
    assert_eq!((rig.xcodebuilds(), rig.keys()), (2, 2));
    assert_eq!(rig.installs(), "2");
    assert_eq!(served(&rig.build("a")).installed, None);
    assert_eq!(rig.xcodebuilds(), 2);
    // Back to the first inputs: the first pack, whose product the device no longer holds.
    rig.repo.write("ios/Podfile", "pod");
    assert!(served(&rig.build("a")).installed.is_some());
    assert_eq!(rig.xcodebuilds(), 2);
}

/// The build after one that was killed starts without the kept tree and says so; the one after that keeps it.
#[test]
fn the_build_after_a_killed_one_starts_without_its_tree() {
    let rig = Rig::new("bp-cut");
    rig.build("a");
    let tree = rig.cache("a").env("app", None).derived_data;
    let old = tree.join("half-written");
    let mark = std::path::PathBuf::from(format!("{}.building", tree.display()));
    for cut in [true, false] {
        fs::write(&old, "").unwrap();
        if cut {
            fs::write(&mark, "").unwrap();
        }
        rig.repo
            .write("ios/Podfile", if cut { "pod 2" } else { "pod 3" });
        let ran = rig.xcodebuilds();
        built(&rig.build("a"));
        assert_eq!(rig.xcodebuilds(), ran + 1);
        assert_eq!((old.exists(), mark.exists()), (!cut, false));
        assert_eq!(rig.log("a").contains("the last build here was killed"), cut);
    }
    // A build the runner refuses runs nothing, so the last product stays.
    fs::write(&mark, "").unwrap();
    let ran = rig.xcodebuilds();
    rig.run("a", &rig.request("Debug", &["-unknownFlag"]), &rig.wanted());
    assert_eq!((rig.xcodebuilds(), old.exists()), (ran, true));
}

/// Each build takes 0.3 s, so without the flight every lane is past its lookup before the first product is stored;
/// with it the count is one however the lanes are scheduled.
#[test]
fn eight_builds_of_one_key_at_once_build_once() {
    let rig = Rig::new("bp-burst");
    rig.flag("xcb-slow");
    let go = std::sync::Barrier::new(8);
    let outcomes: Vec<Outcome> = std::thread::scope(|s| {
        let lanes: Vec<_> = (0..8)
            .map(|n| {
                let (rig, go) = (&rig, &go);
                s.spawn(move || {
                    go.wait();
                    rig.build(&format!("l{n}"))
                })
            })
            .collect();
        lanes.into_iter().map(|l| l.join().unwrap()).collect()
    });
    assert_eq!(rig.xcodebuilds(), 1);
    assert!(outcomes.iter().all(Outcome::ok));
    let builds = outcomes.iter().filter(|o| o.build.is_some()).count();
    assert_eq!(builds, 1);
    assert_eq!(rig.keys(), 1);
    // The flight's lock file is gone with its holder.
    assert_eq!(
        fs::read_dir(rig.root.join("apps/locks")).unwrap().count(),
        0
    );
}

/// `--build always`: no lookup, a build, and its product in place of the held pack, served from then on.
#[test]
fn build_always_skips_the_lookup_and_replaces_the_held_pack() {
    let rig = Rig::new("bp-always");
    rig.build("a");
    let other = [thin(ARM64_LE), vec![7]].concat();
    fs::write(rig.bin.join("product-binary"), other).unwrap();
    let always = Wanted {
        always: true,
        ..rig.wanted()
    };
    let again = rig.run("a", &rig.request("Debug", &[]), &always);
    let (why, packed, _) = built(&again);
    assert_eq!(
        why,
        &Why::Off {
            reason: "requested".into(),
            detail: "--build always".into()
        }
    );
    assert_eq!(packed, &Packed::Stored);
    assert!(installed(&again));
    assert_eq!((rig.xcodebuilds(), rig.keys()), (2, 1));
    assert_eq!(rig.installs(), "2");
    // The plain lookup now serves the new product, which the device holds.
    assert_eq!(served(&rig.build("a")).installed, None);
    assert_eq!(rig.xcodebuilds(), 2);
    assert_eq!(rig.installs(), "2");
}

/// No `--device`: no lookup, no record, no `simctl`, and the build runs as before.
#[test]
fn without_a_device_there_is_no_lookup_and_the_build_runs_as_before() {
    let rig = Rig::new("bp-no-device");
    let wanted = Wanted {
        device: None,
        ..rig.wanted()
    };
    for n in 1..=2 {
        let outcome = rig.run("a", &rig.request("Debug", &[]), &wanted);
        assert_eq!(
            outcome.pack,
            PackReport::Built {
                why: Why::Off {
                    reason: "no_device".into(),
                    detail: "no --device was given".into()
                },
                key: String::new(),
                packed: Packed::Unkeyed,
                device: None,
            }
        );
        assert!(outcome.ok());
        assert_eq!(rig.xcodebuilds(), n);
    }
    assert!(rig.sim.calls().is_empty());
    assert!(!rig.root.join("apps").exists());
}

/// A failed build stores nothing and starts nothing; the build after it is the same miss, and stores.
#[test]
fn a_failed_build_stores_nothing() {
    let rig = Rig::new("bp-failed");
    rig.flag("xcb-fails");
    let failed = rig.build("a");
    assert!(!failed.ok());
    assert_eq!(
        built(&failed),
        (&Why::Missed(Miss::NoPack), &Packed::Failed, &None)
    );
    assert_eq!(rig.keys(), 0);
    assert_eq!(rig.sim.calls(), ["list"]);
    assert!(
        rig.log("a")
            .lines()
            .any(|l| l.starts_with("draftvm: before xcodebuild: ")),
        "{}",
        rig.log("a")
    );
    fs::remove_file(rig.bin.join("xcb-fails")).unwrap();
    let passed = rig.build("a");
    let (why, packed, _) = built(&passed);
    assert_eq!((why, packed), (&Why::Missed(Miss::NoPack), &Packed::Stored));
    assert_eq!((rig.xcodebuilds(), rig.keys()), (2, 1));
}

/// A hit says what a native change costs in this lane: the seconds of the lane's last incremental build that compiled
/// something, kept beside its tree. The lane's last build alone (a whole one, as its first and a fill are) gives no
/// time, nor does a lane that never built.
#[test]
fn a_hit_names_the_lanes_last_incremental_build_and_never_a_whole_one() {
    let rig = Rig::new("bp-hit-next-edit");
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
    let derived = rig.cache("a").env("app", None).derived_data;
    let none = "no xcodebuild ran; a native change builds; --build always rebuilds";
    super::times::keep_last_build(&derived, 41.03);
    let whole = pack_line(&rig.build("a").pack, 0);
    assert!(whole.ends_with(none), "{whole}");
    super::times::keep_last_edit(&derived, 10.69);
    let line = pack_line(&rig.build("a").pack, 0);
    let named = "; a native change builds, about 11 s (this lane's last incremental build); --build always \
                 rebuilds";
    assert!(line.ends_with(named), "{line}");
    let other = pack_line(&rig.build("b").pack, 0);
    assert!(other.ends_with(none), "{other}");
}

#[test]
fn only_an_incremental_cached_build_that_compiled_something_is_quoted() {
    use crate::buildcache::{CacheReport, Reason, Status};
    let result = |status, hits, misses| BuildResult {
        ok: true,
        ran: true,
        seconds: 10.69,
        cache: CacheReport {
            status,
            hits,
            misses,
        },
        overridden: vec![],
        log: "/d/draftvm-build.log".into(),
        log_from: 0,
        remarks: None,
        retried: None,
        restored: None,
        envfile_read: false,
        unpinned: false,
        boundary: std::time::SystemTime::UNIX_EPOCH,
    };
    assert!(times::quotes(&result(Status::Miss, 0, 3)));
    assert!(times::quotes(&result(Status::Partial, 2, 1)));
    assert!(
        times::quotes(&result(Status::Hit, 3, 0)),
        "an undo, all hits"
    );
    assert!(
        !times::quotes(&result(Status::Hit, 0, 0)),
        "compiled nothing"
    );
    let off = Status::Off {
        reason: Reason::CacheOffRequested,
    };
    assert!(!times::quotes(&result(off, 0, 3)), "uncached");
    let failed = BuildResult {
        ok: false,
        ..result(Status::Miss, 0, 3)
    };
    assert!(!times::quotes(&failed));
    let retried = BuildResult {
        retried: Some("/c/Gen.h".into()),
        ..result(Status::Miss, 0, 3)
    };
    assert!(!times::quotes(&retried), "two runs' time");
}
