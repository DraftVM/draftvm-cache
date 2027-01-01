//! A miss's record after its launch: the app is on the device before the pack is recorded, and nothing a later hit
//! depends on is skipped or raced. Another build of the key that starts between the launch and the record waits for
//! the key's flight and is served the pack; a build killed there leaves no pack, and the next build records it and
//! only relaunches what the device holds; a product that crashes at launch is never recorded; another build of the
//! kept tree waits for the record. A `simctl` whose `launch` waits at a gate, or a pause planted after the launch
//! (`pause.rs`), holds the build between the two.

use super::super::pause;
use super::shared::{kept_tree, run_with, script, wrapped_simctl};
use super::*;
use crate::apppack::device::simctl::Simctl;
use crate::apppack::device::tests::PATIENT;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const KILLED_CHILD: &str = "DRAFTVM_KILLED_AT_LAUNCH_CHILD";

/// A launch that, once asked (`hold-launch`), says it began (`launching`) and waits for `go`. The hold ends by itself
/// after 60 s, so a test that panics before its `go` leaves no fake behind for long; every test writes `go` well
/// before that (each of its own waits ends at 60 s too, failing).
pub(super) const HOLD: &str = "if [ \"$verb\" = launch ] && [ -e \"$D/hold-launch\" ]; then rm -f \"$D/hold-launch\"; : > \"$D/launching\"; n=0; while [ ! -e \"$D/go\" ] && [ $n -lt 600 ]; do sleep 0.1; n=$((n + 1)); done; fi";

pub(super) fn wait_for(path: &Path, what: &str) {
    let t0 = Instant::now();
    while !path.exists() {
        assert!(t0.elapsed() < Duration::from_secs(60), "{what} never came");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// While the first build sits in its launch nothing is stored yet; another lane's build of the key, begun then, runs
/// no xcodebuild: it waits for the first build's flight and is served the pack the first stored after its launch, the
/// same product.
#[test]
fn a_build_of_the_key_begun_between_anothers_launch_and_its_record_is_served_the_pack() {
    let rig = Rig::new("bp-after-launch-hit");
    let simctl = wrapped_simctl(&rig, "simctl-hold", HOLD);
    let (_, plutil) = rig.tools();
    let d = rig.sim.dir.clone();
    fs::write(d.join("hold-launch"), "").unwrap();
    // Lane b takes its kept tree only after its lookup missed, and then the key's flight (the lock order, `tree.rs`).
    let b_tree = crate::build::tree::lock_path(&rig.cache("b").env("app", None).derived_data);
    let first = std::thread::scope(|s| {
        let first = s.spawn(|| run_with(&rig, "a", &rig.wanted(), simctl.clone(), &plutil));
        wait_for(&d.join("launching"), "the first build's launch");
        assert_eq!(rig.keys(), 0, "the pack was recorded before the launch");
        let second = s.spawn(|| run_with(&rig, "b", &rig.wanted(), simctl.clone(), &plutil));
        // Lane b's lookup has missed once it holds its tree, however slowly a loaded Mac brings it there; the next
        // thing it does is wait for the key's flight, which the first build holds. Then the first goes on.
        wait_for(&b_tree, "lane b's kept tree, after its lookup missed");
        std::thread::sleep(Duration::from_millis(200));
        fs::write(d.join("go"), "").unwrap();
        let (first, second) = (first.join().unwrap(), second.join().unwrap());
        served(&second);
        let (PackReport::Built { key, .. }, PackReport::Served { key: hit, .. }) =
            (&first.pack, &second.pack)
        else {
            panic!("a build, then a hit: {:?}", second.pack);
        };
        assert_eq!(key, hit);
        first
    });
    assert_eq!(built(&first).1, &Packed::Stored);
    assert_eq!((rig.xcodebuilds(), rig.keys()), (1, 1));
}

/// A build SIGKILLed between its launch and its record leaves the app on the device and no pack; the next build of
/// the same key misses, builds, records the pack and relaunches what the device holds with no install; the build
/// after is a hit. The killed build is this test binary run again as a child; the parent kills that one pid.
#[test]
fn a_build_killed_between_its_launch_and_its_record_leaves_no_pack_and_the_next_records_it() {
    if let Some(paths) = std::env::var_os(KILLED_CHILD) {
        let paths: Vec<PathBuf> = std::env::split_paths(&paths).collect();
        let (top, simctl) = (&paths[0], &paths[1]);
        let cache = rig::cache_at(&top.join("cache"), "a");
        let env = cache.env("app", None);
        let (xcodebuild, plutil) = (top.join("bin/xcodebuild"), top.join("bin/plutil"));
        let tools = Tools {
            xcodebuild: &xcodebuild,
            plutil: &plutil,
            simctl: Simctl {
                bin: simctl.clone(),
                set: None,
                limits: PATIENT,
            },
        };
        // `Rig::wanted`'s request: the environment is in the key, the waits are not.
        let wanted = Wanted {
            device: Some(UDID.parse().unwrap()),
            always: false,
            join: Duration::from_secs(60),
            environment: vec![("PATH".into(), "/usr/bin".into())],
            tree_wait: Duration::from_secs(60),
            envfile_wait: Duration::ZERO,
        };
        let req = rig::request_at(&top.join("ws"), "Debug", &[]);
        let _ = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(run_packed(
                &tools, &req, "app", &env, &cache, &wanted, false,
            ));
        return;
    }
    let rig = Rig::new("bp-after-launch-kill");
    let simctl = wrapped_simctl(&rig, "simctl-hold", HOLD);
    let d = rig.sim.dir.clone();
    let env = rig.cache("a").env("app", None);
    fs::create_dir_all(&env.derived_data).unwrap();
    build_db(&env.derived_data, &[]);
    fs::write(d.join("hold-launch"), "").unwrap();
    let top = rig.root.parent().unwrap().to_path_buf();
    let paths = std::env::join_paths([&top, &simctl.bin]).unwrap();
    let mut child = crate::one_spawn::spawn(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "build::pack::tests::after_launch::a_build_killed_between_its_launch_and_its_record_leaves_no_pack_and_the_next_records_it",
                "--nocapture",
            ])
            .env(KILLED_CHILD, paths)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    )
    .unwrap();
    wait_for(&d.join("launching"), "the killed build's launch");
    child.kill().unwrap(); // SIGKILL to the child's own pid, nothing else
    child.wait().unwrap();
    // The launch it began goes on in its own process group and lets the device go when it ends (invariant I6). The
    // fake's app is that launch's child and holds the device's lock with it, where the real app is launchd_sim's and
    // holds nothing: it is ended, the lock taken and let go once, and the fake app's file put back for the next build.
    fs::write(d.join("go"), "").unwrap();
    fs::remove_file(d.join("alive")).unwrap();
    let device_lock = rig.root.join(format!("apps/devices/{UDID}.lock"));
    let free = crate::apppack::flight::lock(&device_lock, Duration::from_secs(60)).unwrap();
    assert!(
        free.is_some(),
        "the killed build's launch never let the device go"
    );
    drop(free);
    fs::write(d.join("alive"), "").unwrap();
    assert_eq!(rig.keys(), 0, "a pack was recorded before the launch");
    assert_eq!(rig.installs(), "1");
    // The key's flight the killed build held: its file stays until the key's next holder drops it (`flight.rs`).
    let held: Vec<String> = fs::read_dir(rig.root.join("apps/locks"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    let (_, plutil) = rig.tools();
    let next = run_with(&rig, "a", &rig.wanted(), simctl, &plutil);
    let (why, packed, device) = built(&next);
    assert_eq!(why, &Why::Missed(Miss::NoPack));
    assert_eq!(packed, &Packed::Stored);
    let PackReport::Built { key, .. } = &next.pack else {
        panic!("a build");
    };
    assert_eq!(
        held,
        [format!("{key}.lock")],
        "the killed build was of another key"
    );
    // The device's record is written in the launch's watch, so the killed build left none: the next installs once
    // more, as a missing record costs.
    assert!(
        matches!(device, Some(Ok(started)) if started.installed.is_some()),
        "{device:?}"
    );
    assert_eq!(
        (rig.xcodebuilds(), rig.installs(), rig.keys()),
        (2, "2".into(), 1)
    );
    // Where the time went, in the log alone: before xcodebuild; after it to the app started, how much of that before
    // the install, then the record after the launch, and the record's reads, reaper and sweep beside the launch.
    let log = rig.log("a");
    let timed = log
        .lines()
        .find(|l| l.starts_with("draftvm: after xcodebuild: "));
    let timed = timed.unwrap_or_else(|| panic!("{log}"));
    assert!(
        timed.contains(" s to the app started (")
            && timed.contains(" s of it before the install), then ")
            && timed.contains(" s for the pack's record after the launch; beside the launch from when the device held the app")
            && timed.contains(" s for the record's reads and ")
            && timed.contains(" s for the reaper and the sweep"),
        "{timed}"
    );
    let before = "draftvm: before xcodebuild: ";
    assert!(log.lines().any(|l| l.starts_with(before)), "{log}");
    served(&rig.build("a"));
    assert_eq!(rig.xcodebuilds(), 2);
}

/// A build's own product that crashes at launch is never recorded: not while it launches, and not after its watch
/// either, when another process's first lookup, which takes no flight, could be served it before a delete. Nothing
/// but its own files landed (no input or installed list, which only a record lands), and the next run builds again.
#[test]
fn a_product_that_crashes_at_launch_is_never_recorded() {
    let rig = Rig::new("bp-after-launch-crash");
    let simctl = wrapped_simctl(&rig, "simctl-hold", HOLD);
    let (_, plutil) = rig.tools();
    let d = rig.sim.dir.clone();
    fs::write(d.join("launch"), "crashes\n").unwrap();
    fs::write(d.join("hold-launch"), "").unwrap();
    let run = std::thread::scope(|s| {
        let run = s.spawn(|| run_with(&rig, "a", &rig.wanted(), simctl.clone(), &plutil));
        wait_for(&d.join("launching"), "the build's launch");
        assert_eq!(
            rig.keys(),
            0,
            "the crashing product was in the store while it launched"
        );
        fs::write(d.join("go"), "").unwrap();
        run.join().unwrap()
    });
    let (_, packed, device) = built(&run);
    assert_eq!(
        packed,
        &Packed::Not("its app crashed at launch, so the next run builds again".into())
    );
    assert!(matches!(device, Some(Err(_))), "{device:?}");
    assert_eq!(rig.keys(), 0);
    let PackReport::Built { key, .. } = &run.pack else {
        panic!("a build");
    };
    let log = rig.log("a");
    assert!(
        log.contains(&format!(
            "draftvm: the app pack {key} was not stored: its app crashed at launch"
        )) && !log.contains("was deleted"),
        "{log}"
    );
    // Where the time went says the start failed, not that the app started.
    assert!(
        log.contains(" s to its start failed (launch_crashed) ("),
        "{log}"
    );
    let env = rig.cache("a").env("app", None);
    let product = env
        .derived_data
        .join("Build/Products/Debug-iphonesimulator/Shopper.app");
    let files = fs::read_dir(&product).unwrap().count();
    let blobs = fs::read_dir(rig.root.join("apps/v1/blobs"))
        .unwrap()
        .count();
    assert_eq!(blobs, files, "a record landed its lists");
}

/// `rig.run` of a plain Debug build with another `xcodebuild`.
fn run_xcodebuild(rig: &Rig, lane: &str, wanted: &Wanted, xcodebuild: &Path) -> Outcome {
    let cache = rig.cache(lane);
    let env = cache.env("app", None);
    let (_, plutil) = rig.tools();
    let tools = Tools {
        xcodebuild,
        plutil: &plutil,
        simctl: rig.sim.devices.simctl.clone(),
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(run_packed(
            &tools,
            &rig.request("Debug", &[]),
            "app",
            &env,
            &cache,
            wanted,
            false,
        ))
        .unwrap()
}

/// The kept tree stays held through the record, whose reads take the tree's `build.db` and write its rewritten list
/// beside the launch, and whose write follows it: another build of the tree begun after the launch (another request, so
/// another key and no flight to wait on) runs its xcodebuild only once the first build's pack is stored, never between.
/// Each xcodebuild notes as it starts how many packs the store holds.
// Slow by design: the second build's 2 s chance at the tree, which only a build that does not wait would cut short.
#[test]
fn a_build_of_the_kept_tree_begun_between_anothers_launch_and_its_record_waits_for_the_record() {
    let rig = Rig::new("bp-after-launch-tree");
    kept_tree(&rig, "a");
    let (xcodebuild, _) = rig.tools();
    let (noting, starts) = (
        rig.bin.join("xcodebuild-noting"),
        rig.bin.join("keys-at-start"),
    );
    let keys = rig.root.join("apps/v1/keys");
    script(
        &noting,
        &format!(
            "#!/bin/sh\nls '{}' 2>/dev/null | wc -l | tr -d ' ' >> '{}'\nexec '{}' \"$@\"\n",
            keys.display(),
            starts.display(),
            xcodebuild.display()
        ),
    );
    let read = || fs::read_to_string(&starts).unwrap_or_default();
    let (paused, go) = (mpsc::channel(), mpsc::channel::<()>());
    let (said, waiting) = (paused.0, go.1);
    let tree = rig.cache("a").env("app", None).derived_data;
    let hook = move || {
        let _ = said.send(());
        let _ = waiting.recv_timeout(Duration::from_secs(60));
    };
    pause::plant(pause::LAUNCHED, &tree, Box::new(hook));
    let other = Wanted {
        environment: vec![
            ("PATH".into(), "/usr/bin".into()),
            ("DRAFTVM_TEST_OTHER_REQUEST".into(), "1".into()),
        ],
        ..rig.wanted()
    };
    std::thread::scope(|s| {
        let first = s.spawn(|| run_xcodebuild(&rig, "a", &rig.wanted(), &noting));
        paused
            .1
            .recv_timeout(Duration::from_secs(60))
            .expect("the first build's launch");
        assert_eq!(rig.keys(), 0);
        let second = s.spawn(|| run_xcodebuild(&rig, "a", &other, &noting));
        // The second build's chance at the tree: until its xcodebuild starts, or two seconds; then the first goes on.
        let t0 = Instant::now();
        while read().lines().count() < 2 && t0.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(20));
        }
        go.0.send(()).unwrap();
        assert_eq!(built(&first.join().unwrap()).1, &Packed::Stored);
        assert_eq!(built(&second.join().unwrap()).1, &Packed::Stored);
    });
    assert_eq!(
        read(),
        "0\n1\n",
        "the second xcodebuild ran before the first build's record"
    );
}
