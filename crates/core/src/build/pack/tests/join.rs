//! A miss's wait for another build of its key (`flight::enter`, `Wanted::join`), said in the build's log: a build
//! that waited out the bound and built beside is told from one that never waited. The night of 2026-11-15 read two
//! waits of 120 s each, which said nothing, as no wait at all.

use super::*;
use crate::apppack::flight;
use std::time::Duration;

/// The key of the plain Debug build in `lane`, from a build that fails, so nothing is stored under it.
fn key_of_a_failed_build(rig: &Rig, lane: &str) -> String {
    rig.flag("xcb-fails");
    let failed = rig.build(lane);
    fs::remove_file(rig.bin.join("xcb-fails")).unwrap();
    assert_eq!(rig.keys(), 0);
    match failed.pack {
        PackReport::Built { key, .. } => key,
        served => panic!("no build ran: {served:?}"),
    }
}

/// Another lane's build holds the key past the wait: this build runs beside it, stores its pack, and its log says it
/// waited and why it built.
#[test]
fn a_build_that_waits_out_another_build_of_its_key_says_so_in_its_log_and_builds_beside() {
    let rig = Rig::new("bp-join-out");
    let key = key_of_a_failed_build(&rig, "a");
    let held = flight::enter(&rig.root.join("apps/locks"), &key, Duration::ZERO)
        .unwrap()
        .expect("the key's flight");
    let impatient = Wanted {
        join: Duration::from_millis(300),
        ..rig.wanted()
    };
    let beside = rig.run("b", &rig.request("Debug", &[]), &impatient);
    assert_eq!(built(&beside).1, &Packed::Stored);
    let log = rig.log("b");
    let said = format!(
        " s for another build of the key {key}, the most a miss waits; it still ran, so this build"
    );
    let line = log.lines().find(|l| l.contains(&said)).expect(&log);
    // The whole wait, read back from the line: a load that stretches it may round it up, never down.
    let secs: f64 = line
        .split("waited ")
        .nth(1)
        .and_then(|r| r.split(' ').next())
        .unwrap()
        .parse()
        .unwrap();
    assert!(secs >= 0.3, "{line}");
    drop(held);
}

/// Another build of the key ends during the wait and leaves no pack: this build runs, and its log says it waited
/// and that nothing was left to serve.
#[test]
fn a_build_whose_wait_ends_without_a_pack_says_it_waited_and_builds() {
    let rig = Rig::new("bp-join-ended");
    let key = key_of_a_failed_build(&rig, "a");
    let held = flight::enter(&rig.root.join("apps/locks"), &key, Duration::ZERO)
        .unwrap()
        .expect("the key's flight");
    // Let go only once the build holds its kept tree, the lock it takes just before the key's flight, so the build
    // is waiting however slowly a loaded Mac brings it there.
    let tree = crate::build::tree::lock_path(&rig.cache("b").env("app", None).derived_data);
    let release = std::thread::spawn(move || {
        let until = std::time::Instant::now() + Duration::from_secs(60);
        while !tree.exists() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(200));
        drop(held);
    });
    let after = rig.run("b", &rig.request("Debug", &[]), &rig.wanted());
    release.join().unwrap();
    assert_eq!(built(&after).1, &Packed::Stored);
    let log = rig.log("b");
    assert!(
        log.contains(&format!("for another build of the key {key}")),
        "{log}"
    );
    assert!(log.contains("it left no pack to serve"), "{log}");
}

/// A build of a key no other build holds waits for nothing and says nothing of a wait.
#[test]
fn a_build_of_a_key_no_one_holds_says_nothing_of_a_wait() {
    let rig = Rig::new("bp-join-free");
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
    assert!(!rig.log("a").contains("for another build of the key"));
}

/// A file the build reads under `node_modules/`: checked by its size and times, which every clone of a checkout has
/// its own of, and when those moved by its data stream or its bytes.
const INSTALLED: &str = "node_modules/dep/ios/Dep.h";

/// A clone of the rig's checkout at `dir`, as `cp -c` and a refreshed index make one: the same bytes and key, other
/// change times.
fn clone_checkout(rig: &Rig, dir: &Path) {
    let cp = crate::one_spawn::status(
        std::process::Command::new("cp")
            .arg("-Rp")
            .arg(&rig.repo.dir)
            .arg(dir),
    );
    assert!(cp.unwrap().success());
    // A refresh that reports modified files exits 1; the index is refreshed either way.
    let _ = crate::one_spawn::status(std::process::Command::new("git").arg("-C").arg(dir).args([
        "update-index",
        "-q",
        "--refresh",
    ]));
}

/// One build of the checkout at `checkout` in `lane` with `xcodebuild`, the lane's build database naming the
/// checkout's installed file, as its own process would run it.
fn build_in(rig: &Rig, lane: &str, checkout: &Path, xcodebuild: &Path) -> Outcome {
    let cache = rig.cache(lane);
    let env = cache.env("app", None);
    let (_, plutil) = rig.tools();
    let tools = Tools {
        xcodebuild,
        plutil: &plutil,
        simctl: rig.sim.devices.simctl.clone(),
    };
    let req = super::rig::request_at(checkout, "Debug", &[]);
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
}

/// A lane on a clone of the checkout, its installed file the same bytes under another change time, is served the pack
/// the first lane recorded and runs no xcodebuild.
#[test]
fn a_lane_on_a_clone_with_the_same_installed_bytes_is_served_the_pack() {
    let rig = Rig::new("bp-clone-served");
    rig.repo.write(INSTALLED, "#define DEP 1\n");
    let clone = rig.repo.dir.with_file_name("ws-b");
    clone_checkout(&rig, &clone);
    for (lane, checkout) in [("a", &rig.repo.dir), ("b", &clone)] {
        let env = rig.cache(lane).env("app", None);
        fs::create_dir_all(&env.derived_data).unwrap();
        build_db(
            &env.derived_data,
            &[format!("N{}", checkout.join(INSTALLED).display())],
        );
    }
    let (xcodebuild, _) = rig.tools();
    assert_eq!(
        built(&build_in(&rig, "a", &rig.repo.dir, &xcodebuild)).1,
        &Packed::Stored
    );
    let served = build_in(&rig, "b", &clone, &xcodebuild);
    assert!(served.build.is_none(), "{:?}", served.pack);
    assert!(
        matches!(served.pack, PackReport::Served { .. }),
        "{:?}",
        served.pack
    );
}

/// N lanes on N clones of one checkout, each clone's installed file its own bytes, a pack held from another clone:
/// each lane's lookup misses on the installed file, which no build that ends can cure, so the lanes build at once,
/// not one after another holding the key.
#[test]
fn lanes_on_clones_whose_held_pack_cannot_be_served_build_at_once() {
    let rig = Rig::new("bp-join-clones");
    rig.repo.write(INSTALLED, "#define DEP a\n");
    let lanes = ["b", "c", "d", "e"];
    let mut checkouts = vec![("a", rig.repo.dir.clone())];
    for lane in lanes {
        let dir = rig.repo.dir.with_file_name(format!("ws-{lane}"));
        clone_checkout(&rig, &dir);
        fs::write(dir.join(INSTALLED), format!("#define DEP {lane}\n")).unwrap();
        checkouts.push((lane, dir));
    }
    for (lane, checkout) in &checkouts {
        let env = rig.cache(lane).env("app", None);
        fs::create_dir_all(&env.derived_data).unwrap();
        build_db(
            &env.derived_data,
            &[format!("N{}", checkout.join(INSTALLED).display())],
        );
    }
    let (xcodebuild, _) = rig.tools();
    assert_eq!(
        built(&build_in(&rig, "a", &rig.repo.dir, &xcodebuild)).1,
        &Packed::Stored
    );
    // Each xcodebuild waits up to 5 s for another to run beside it and says how many ran then.
    let wrapper = rig.bin.join("xcodebuild-together");
    super::shared::script(
        &wrapper,
        "#!/bin/sh\nD=$(dirname \"$0\")\nmkdir \"$D/running.$$\"\nn=0\nwhile [ \"$(ls -d \"$D\"/running.* | wc -l)\" -lt 2 ] && [ $n -lt 100 ]; do sleep 0.05; n=$((n + 1)); done\nls -d \"$D\"/running.* | wc -l >> \"$D/together\"\n\"$D/xcodebuild\" \"$@\"; rc=$?\nrmdir \"$D/running.$$\"\nexit $rc\n",
    );
    let go = std::sync::Barrier::new(lanes.len());
    let outcomes: Vec<Outcome> = std::thread::scope(|s| {
        let runs: Vec<_> = checkouts[1..]
            .iter()
            .map(|(lane, checkout)| {
                let (rig, go, wrapper) = (&rig, &go, &wrapper);
                s.spawn(move || {
                    go.wait();
                    build_in(rig, lane, checkout, wrapper)
                })
            })
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    // Each built: no clone's pack can be served in another.
    assert!(outcomes.iter().all(|o| o.ok() && o.build.is_some()));
    let together = fs::read_to_string(rig.bin.join("together")).unwrap();
    let most = together
        .lines()
        .filter_map(|l| l.trim().parse::<u32>().ok())
        .max();
    assert!(
        most >= Some(2),
        "the lanes built one after another: {together:?}"
    );
}

/// A build of the same kept tree behind a build waiting for its key still builds: the tree's wait outlasts the key's
/// (`Wanted`; the `build` verb's `PACK_WAIT` against `TREE_WAIT`).
#[test]
fn a_build_of_the_same_tree_behind_a_waiting_build_still_builds() {
    let rig = Rig::new("bp-join-tree");
    let key = key_of_a_failed_build(&rig, "a");
    let held = flight::enter(&rig.root.join("apps/locks"), &key, Duration::ZERO)
        .unwrap()
        .expect("the key's flight");
    let waits = Wanted {
        join: Duration::from_millis(300),
        tree_wait: Duration::from_secs(60),
        envfile_wait: Duration::ZERO,
        ..rig.wanted()
    };
    let tree = crate::build::tree::lock_path(&rig.cache("a").env("app", None).derived_data);
    let outcomes: Vec<Outcome> = std::thread::scope(|s| {
        let waiting = s.spawn(|| rig.run("a", &rig.request("Debug", &[]), &waits));
        let until = std::time::Instant::now() + Duration::from_secs(60);
        while !tree.exists() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        let behind = s.spawn(|| rig.run("a", &rig.request("Debug", &[]), &waits));
        vec![waiting.join().unwrap(), behind.join().unwrap()]
    });
    drop(held);
    // The one behind would have panicked here with "another build held the kept tree ... no build ran".
    assert!(outcomes.iter().all(Outcome::ok));
}
