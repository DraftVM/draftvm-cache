//! One kept tree and one store shared by builds at once: the same
//! build started many times, builds of one key onto many devices, a build beside in the kept tree, the lock order.
//! Every worktree of a repo shares one kept tree (the lane is the user, the app the remote's hash).

use super::*;
use crate::apppack::device::simctl::Simctl;
use crate::apppack::device::tests::{fake, LISTING};
// Every wrapper here, in `join.rs` and in `orphans.rs` is written through a child `sh`.
pub(super) use crate::tests::script;
use std::path::PathBuf;
use std::sync::Barrier;

/// What the device holds now: the bytes of the installed app's executable.
pub(super) fn on_device(sim_dir: &Path) -> Vec<u8> {
    let container = fs::read_to_string(sim_dir.join("container")).unwrap();
    fs::read(Path::new(container.trim()).join("Shopper")).unwrap()
}

/// The lane's kept tree and its build database, made once before builds run at once in it.
pub(super) fn kept_tree(rig: &Rig, lane: &str) {
    let env = rig.cache(lane).env("app", None);
    fs::create_dir_all(&env.derived_data).unwrap();
    build_db(&env.derived_data, &[]);
}

/// `rig.run` with another `simctl` and `plutil`.
pub(super) fn run_with(
    rig: &Rig,
    lane: &str,
    wanted: &Wanted,
    simctl: Simctl,
    plutil: &Path,
) -> Outcome {
    let cache = rig.cache(lane);
    let env = cache.env("app", None);
    fs::create_dir_all(&env.derived_data).unwrap();
    if !env.derived_data.join("Build").exists() {
        build_db(&env.derived_data, &[]);
    }
    let (xcodebuild, _) = rig.tools();
    let tools = Tools {
        xcodebuild: &xcodebuild,
        plutil,
        simctl,
    };
    let req = rig.request("Debug", &[]);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(run_packed(&tools, &req, "app", &env, &cache, wanted, false))
        .unwrap()
}

/// Row 1: the same command (same lane, checkout, device, store) started 2, 8 and 32 times at once and 50 ms apart:
/// one xcodebuild, every run passes, one pack, the device holds the product, and no lock file or staging folder is
/// left.
// Slow by design: 84 builds of one key onto one device, each a run of the fake `simctl` under the device's lock in
// turn, beside six 0.3 s xcodebuilds; 7.6 s at the shards' 4 threads with the watch's one look.
#[test]
fn the_same_build_started_2_8_and_32_times_builds_once_and_leaves_nothing() {
    for (copies, apart) in [(2, 0), (8, 0), (32, 0), (2, 50), (8, 50), (32, 50)] {
        let rig = Rig::new(&format!("h1-same-{copies}-{apart}"));
        rig.flag("xcb-slow");
        kept_tree(&rig, "a");
        let go = Barrier::new(copies);
        let outcomes: Vec<Outcome> = std::thread::scope(|s| {
            let runs: Vec<_> = (0..copies)
                .map(|n| {
                    let (rig, go) = (&rig, &go);
                    s.spawn(move || {
                        go.wait();
                        std::thread::sleep(Duration::from_millis(apart * n as u64));
                        rig.build("a")
                    })
                })
                .collect();
            runs.into_iter().map(|r| r.join().unwrap()).collect()
        });
        let ctx = format!("{copies} copies {apart} ms apart");
        assert_eq!(rig.xcodebuilds(), 1, "{ctx}");
        assert!(outcomes.iter().all(Outcome::ok), "{ctx}");
        assert_eq!(rig.keys(), 1, "{ctx}");
        assert_eq!(on_device(&rig.sim.dir), thin(ARM64_LE), "{ctx}");
        let apps = rig.root.join("apps");
        let left: Vec<_> = ["locks", "devices"]
            .iter()
            .flat_map(|d| fs::read_dir(apps.join(d)).unwrap().flatten())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".lock") || n.contains(".staging") || n.ends_with(".tmp"))
            .collect();
        assert!(left.is_empty(), "{ctx}: left {left:?}");
    }
}

/// Row 3: N builds of one key on N devices sharing one store and one kept tree: one xcodebuild, and each device gets
/// the pack's own bytes.
#[test]
fn n_devices_sharing_one_store_each_get_the_packs_bytes() {
    let rig = Rig::new("h3-n-devices");
    rig.flag("xcb-slow");
    kept_tree(&rig, "a");
    let devices: Vec<(String, crate::apppack::device::tests::Fake)> = (0..4)
        .map(|n| {
            let udid = format!("0000000{n}-0000-4000-8000-000000000000");
            let f = fake(&format!("h3-dev-{n}"));
            fs::write(
                f.dir.join("listing"),
                LISTING.replace(UDID, &udid).replace(
                    "66AB0754-587C-4FEF-9A9B-0EA6F651748D",
                    "11111111-1111-4111-8111-111111111111",
                ),
            )
            .unwrap();
            fs::write(f.dir.join("udids"), format!("{udid}\n")).unwrap();
            (udid, f)
        })
        .collect();
    let (_, plutil) = rig.tools();
    let go = Barrier::new(devices.len());
    let outcomes: Vec<Outcome> = std::thread::scope(|s| {
        let runs: Vec<_> = devices
            .iter()
            .map(|(udid, f)| {
                let (rig, go, plutil) = (&rig, &go, &plutil);
                let wanted = Wanted {
                    device: Some(udid.parse().unwrap()),
                    ..rig.wanted()
                };
                let simctl = f.devices.simctl.clone();
                s.spawn(move || {
                    go.wait();
                    run_with(rig, "a", &wanted, simctl, plutil)
                })
            })
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    assert!(outcomes.iter().all(Outcome::ok));
    assert_eq!((rig.xcodebuilds(), rig.keys()), (1, 1));
    for (udid, f) in &devices {
        assert_eq!(on_device(&f.dir), thin(ARM64_LE), "device {udid}");
    }
}

pub(super) fn other_binary() -> Vec<u8> {
    [thin(ARM64_LE), b"-another-checkout's-build".to_vec()].concat()
}

/// The rig's fake `simctl` behind a wrapper at `name` that runs `hook` (sh, with `$D` the fake's folder, `$verb` and
/// `$app`, the last argument) before the fake.
pub(super) fn wrapped_simctl(rig: &Rig, name: &str, hook: &str) -> Simctl {
    let wrapper = rig.sim.dir.join(name);
    script(
        &wrapper,
        &format!(
            "#!/bin/sh\nD=$(dirname \"$0\")\nverb=$1; [ \"$1\" = --set ] && verb=$3\nfor a in \"$@\"; do app=$a; done\n{hook}\nexec \"$D/simctl\" \"$@\"\n"
        ),
    );
    Simctl {
        bin: wrapper,
        ..rig.sim.devices.simctl.clone()
    }
}

/// Where the lane's kept tree holds the product, as another build of the tree would write it.
fn kept_app(rig: &Rig, lane: &str) -> PathBuf {
    let env = rig.cache(lane).env("app", None);
    env.derived_data
        .join("Build/Products/Debug-iphonesimulator/Shopper.app")
}

/// The lock order (the kept tree, the key's flight, the device): four builds at once over two kept trees (lanes a and
/// b) and two keys (two requests), each holding one tree while it waits on a key another tree's build holds, all end:
/// each key built once and the others served, every wait well within its bound (below).
#[test]
fn builds_over_two_kept_trees_and_two_keys_at_once_end_with_each_key_built_once() {
    let rig = Rig::new("bp-lock-order");
    rig.flag("xcb-slow");
    for lane in ["a", "b"] {
        kept_tree(&rig, lane);
    }
    // Ten minutes each, an order of magnitude over a hold that now spans an install, a launch and its watch too; a
    // deadlock spends them and then fails a build or builds a key twice, and nothing here reads how long a wait took.
    let bounded = Wanted {
        join: Duration::from_secs(600),
        tree_wait: Duration::from_secs(600),
        envfile_wait: Duration::ZERO,
        ..rig.wanted()
    };
    let go = Barrier::new(4);
    let outcomes: Vec<Outcome> = std::thread::scope(|s| {
        let runs: Vec<_> = [("a", "K1"), ("b", "K2"), ("a", "K2"), ("b", "K1")]
            .into_iter()
            .map(|(lane, key)| {
                let (rig, go, bounded) = (&rig, &go, &bounded);
                s.spawn(move || {
                    let req = rig.request("Debug", &[&format!("DRAFTVM_TEST_KEY={key}")]);
                    go.wait();
                    rig.run(lane, &req, bounded)
                })
            })
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    assert!(outcomes.iter().all(Outcome::ok));
    assert_eq!((rig.xcodebuilds(), rig.keys()), (2, 2));
    assert_eq!(outcomes.iter().filter(|o| o.build.is_none()).count(), 2);
}

/// A build whose kept tree another build holds past its wait runs no xcodebuild and fails with the reason, never a
/// second xcodebuild in the tree; once the tree is let go the build runs.
#[test]
fn a_build_waits_for_its_kept_tree_and_past_the_wait_runs_nothing() {
    let rig = Rig::new("bp-tree-wait");
    kept_tree(&rig, "a");
    let env = rig.cache("a").env("app", None);
    let held = crate::apppack::flight::lock(
        &crate::build::tree::lock_path(&env.derived_data),
        Duration::ZERO,
    )
    .unwrap()
    .expect("the tree's lock");
    let impatient = Wanted {
        tree_wait: Duration::from_millis(300),
        envfile_wait: Duration::ZERO,
        ..rig.wanted()
    };
    let cache = rig.cache("a");
    let (xcodebuild, plutil) = rig.tools();
    let tools = Tools {
        xcodebuild: &xcodebuild,
        plutil: &plutil,
        simctl: rig.sim.devices.simctl.clone(),
    };
    let refused = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(run_packed(
            &tools,
            &rig.request("Debug", &[]),
            "app",
            &env,
            &cache,
            &impatient,
            false,
        ))
        .err()
        .expect("no build while another holds the tree");
    assert_eq!(refused.kind(), std::io::ErrorKind::TimedOut);
    assert!(
        refused
            .to_string()
            .starts_with("another build held the kept tree "),
        "{refused}"
    );
    assert_eq!(rig.xcodebuilds(), 0);
    drop(held);
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
}

/// The kept tree is `derived/<lane>/<app>/<xb>`, the lane `$USER` and the app the remote's hash, so
/// every worktree of a repo shares one, and nothing holds it between xcodebuild's exit and this build's install.
/// Another worktree's build writing its product there in that window (here: right before `simctl install` reads the
/// bundle) puts that build's app on the device under this pack's product id, and every later hit of this key trusts
/// the device's record and only relaunches it. The hook writes the kept tree's product, as that other build would:
/// the build installs the copy it made of its product while it held the tree.
#[test]
fn a_build_beside_in_the_shared_kept_tree_never_leaves_its_app_on_the_device_as_this_pack() {
    let rig = Rig::new("h3-beside-install");
    fs::write(rig.sim.dir.join("other-binary"), other_binary()).unwrap();
    let simctl = wrapped_simctl(
        &rig,
        "simctl-beside",
        "if [ \"$verb\" = install ] && [ -e \"$D/beside\" ]; then rm -f \"$D/beside\"; cp \"$D/other-binary\" \"$(cat \"$D/kept-app\")/Shopper\"; fi",
    );
    let (_, plutil) = rig.tools();
    fs::write(
        rig.sim.dir.join("kept-app"),
        kept_app(&rig, "a").display().to_string(),
    )
    .unwrap();
    fs::write(rig.sim.dir.join("beside"), "").unwrap();
    let first = run_with(&rig, "a", &rig.wanted(), simctl.clone(), &plutil);
    assert_eq!(built(&first).1, &Packed::Stored);
    let hit = run_with(&rig, "a", &rig.wanted(), simctl, &plutil);
    assert!(hit.build.is_none(), "{:?}", hit.pack);
    assert_eq!(
        on_device(&rig.sim.dir),
        thin(ARM64_LE),
        "a hit relaunched another checkout's build as this key's pack (installed: {:?})",
        served(&hit).installed
    );
}

/// Row 3: the same window before `record` reads the product (here: during the product's checks, after `find`): the
/// other worktree's app is stored under this checkout's key, and served from the store to every later build of it.
/// The hook writes the kept tree's product: the build checks and records its copy.
#[test]
fn a_build_beside_in_the_shared_kept_tree_never_packs_its_app_under_this_key() {
    let rig = Rig::new("h3-beside-record");
    fs::write(rig.bin.join("other-binary"), other_binary()).unwrap();
    let plutil = rig.bin.join("plutil-beside");
    script(
        &plutil,
        "#!/bin/sh\nD=$(dirname \"$0\")\nif [ -e \"$D/beside\" ]; then rm -f \"$D/beside\"; cp \"$D/other-binary\" \"$(cat \"$D/kept-app\")/Shopper\"; fi\nexec \"$D/plutil\" \"$@\"\n",
    );
    fs::write(
        rig.bin.join("kept-app"),
        kept_app(&rig, "a").display().to_string(),
    )
    .unwrap();
    fs::write(rig.bin.join("beside"), "").unwrap();
    let simctl = rig.sim.devices.simctl.clone();
    let first = run_with(&rig, "a", &rig.wanted(), simctl.clone(), &plutil);
    let stored = built(&first).1.clone();
    rig.erase_device();
    let hit = run_with(&rig, "a", &rig.wanted(), simctl, &plutil);
    if hit.build.is_some() {
        return; // not served: safe
    }
    assert_eq!(
        on_device(&rig.sim.dir),
        thin(ARM64_LE),
        "the store served another checkout's build under this key (first run: {stored:?})"
    );
}

/// Row 3: an agent retrying while its first build still runs, after an edit (another key, so no flight joins them):
/// both builds share the one kept tree, and the second runs xcodebuild in it while the first's runs. On a real Mac
/// Xcode refuses the second ("database is locked ... two concurrent builds running in the same filesystem location"),
/// so the retry fails; and between the first's exit and its install the second writes the product the first then
/// records and installs (the two tests above). Safe: one build at a time per kept tree, the second waiting its turn.
#[test]
fn a_retry_while_the_first_build_runs_never_runs_a_second_xcodebuild_in_the_same_kept_tree() {
    let rig = Rig::new("h3-retry");
    kept_tree(&rig, "a");
    let wrapper = rig.bin.join("xcodebuild-mutex");
    // The first xcodebuild holds the tree until a second arrives (or 10 s pass, the window a retry without the tree's
    // lock has to show itself); a second that finds it held says so. Only the first holds: the retry's own
    // xcodebuild, which runs once the first's has ended, has no third to wait for, and held 10 s more for nothing.
    script(
        &wrapper,
        "#!/bin/sh\nD=$(dirname \"$0\")\nif mkdir \"$D/xcb-in\" 2>/dev/null; then if mkdir \"$D/xcb-first\" 2>/dev/null; then n=0; while [ ! -e \"$D/gate\" ] && [ $n -lt 100 ]; do sleep 0.1; n=$((n + 1)); done; fi; \"$D/xcodebuild\" \"$@\"; rc=$?; rmdir \"$D/xcb-in\"; exit $rc; fi\necho overlap >> \"$D/xcb-overlaps\"; : > \"$D/gate\"\nexec \"$D/xcodebuild\" \"$@\"\n",
    );
    let run = |rig: &Rig| {
        let cache = rig.cache("a");
        let env = cache.env("app", None);
        let (_, plutil) = rig.tools();
        let tools = Tools {
            xcodebuild: &wrapper,
            plutil: &plutil,
            simctl: rig.sim.devices.simctl.clone(),
        };
        let req = rig.request("Debug", &[]);
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(run_packed(
                &tools,
                &req,
                "app",
                &env,
                &cache,
                &rig.wanted(),
                false,
            ))
            .unwrap()
    };
    std::thread::scope(|s| {
        let first = s.spawn(|| run(&rig));
        let t0 = std::time::Instant::now();
        while !rig.bin.join("xcb-in").exists() {
            assert!(
                t0.elapsed() < Duration::from_secs(60),
                "the first build never started"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        rig.repo.write("ios/Podfile", "pod 'Retry'"); // the agent's edit, then its retry
        let second = s.spawn(|| run(&rig));
        let _ = (first.join().unwrap(), second.join().unwrap());
    });
    let overlaps = fs::read_to_string(rig.bin.join("xcb-overlaps")).unwrap_or_default();
    assert!(
        overlaps.is_empty(),
        "a second xcodebuild ran in the kept tree while the first's ran ({} time(s))",
        overlaps.lines().count()
    );
}
