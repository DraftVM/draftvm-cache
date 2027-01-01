//! The record's reads, the reaper and the sweep beside the launch: they begin once the device holds the app, never
//! beside the install, run while the app launches, nothing is stored before the launch returns, and a native input
//! edited once the reads are done is in no product. The install and the launch each wait at a gate.

use super::after_launch::{wait_for, HOLD};
use super::shared::{run_with, wrapped_simctl};
use super::*;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

/// An install that, once asked (`hold-install`), says it began (`installing`) and waits for `go`, as `HOLD` does the
/// launch; it ends by itself after 60 s.
pub(super) const HOLD_INSTALL: &str = "if [ \"$verb\" = install ] && [ -e \"$D/hold-install\" ]; then rm -f \"$D/hold-install\"; : > \"$D/installing\"; n=0; while [ ! -e \"$D/go\" ] && [ $n -lt 600 ]; do sleep 0.1; n=$((n + 1)); done; fi";

/// The record's reads run while the app launches: with the launch held at its gate, the installed file the build read
/// is already hashed into the checkout's list, and nothing is stored until the launch has returned.
#[test]
fn the_records_reads_run_while_the_app_launches_and_it_is_stored_only_after() {
    let rig = Rig::new("bp-reads-beside-launch");
    read_installed(&rig);
    let simctl = wrapped_simctl(&rig, "simctl-hold", HOLD);
    let (_, plutil) = rig.tools();
    let d = rig.sim.dir.clone();
    fs::write(d.join("hold-launch"), "").unwrap();
    let first = std::thread::scope(|s| {
        let first = s.spawn(|| run_with(&rig, "a", &rig.wanted(), simctl.clone(), &plutil));
        wait_for(&d.join("launching"), "the launch");
        // 20 s, under rule 16's 60: the held launch ends by itself at 60 s, after which the old order (the reads after
        // the launch) would pass too; the reads here take milliseconds (the test about 2.5 s in all).
        let during = listed_within(&rig, Duration::from_secs(20));
        let keys = rig.keys();
        fs::write(d.join("go"), "").unwrap();
        assert!(
            during > 0,
            "the installed file was not hashed while the app launched"
        );
        assert_eq!(keys, 0, "the pack was stored before the launch returned");
        first.join().unwrap()
    });
    assert_eq!(built(&first).1, &Packed::Stored);
    assert_eq!(rig.keys(), 1);
}

/// The record's reads, the reaper and the sweep wait for the install: on a host whose endpoint agent answers every
/// open in turn they would hold it up, and the app with it. With the install held at its gate, nothing is hashed and
/// no stale leftover is touched; once it has returned all three run and the pack is stored.
// Slow by design: the held install's one second, in which reads or clean-up that did not wait would show.
#[test]
fn the_records_reads_wait_for_the_install() {
    let rig = Rig::new("bp-reads-after-install");
    read_installed(&rig);
    let stale = plant_leftovers(&rig);
    let simctl = wrapped_simctl(&rig, "simctl-hold-install", HOLD_INSTALL);
    let (_, plutil) = rig.tools();
    let d = rig.sim.dir.clone();
    fs::write(d.join("hold-install"), "").unwrap();
    let run = std::thread::scope(|s| {
        let run = s.spawn(|| run_with(&rig, "a", &rig.wanted(), simctl.clone(), &plutil));
        wait_for(&d.join("installing"), "the install");
        // The reads and clean-up here take milliseconds: a second is a hundred times that, on a loaded host too.
        std::thread::sleep(Duration::from_secs(1));
        let during = listed(&rig);
        let leftovers_still_there = stale.iter().all(|p| p.exists());
        fs::write(d.join("go"), "").unwrap();
        assert_eq!(
            during, 0,
            "the installed file was hashed while the app installed"
        );
        assert!(
            leftovers_still_there,
            "the reaper or sweep ran while the app installed"
        );
        run.join().unwrap()
    });
    assert_eq!(built(&run).1, &Packed::Stored);
    assert!(listed(&rig) > 0);
    assert!(
        stale.iter().all(|p| !p.exists()),
        "stale entries stayed after the build"
    );
}

/// The record reads the checkout beside the launch, so a native input edited once those reads are done, while the app
/// launches, is edited after xcodebuild's exit and is in no product: the pack is stored under the key the build was
/// made for, and the next build, of the new inputs, misses and records them. An edit during xcodebuild still stores
/// nothing (`apppack::tests::recording::an_edit_during_the_build_stores_nothing`).
#[test]
fn a_native_input_edited_while_the_app_launches_after_the_records_reads_is_in_no_product_and_the_pack_is_stored(
) {
    let rig = Rig::new("bp-after-launch-edit");
    let header = read_installed(&rig);
    let simctl = wrapped_simctl(&rig, "simctl-hold", HOLD);
    let (_, plutil) = rig.tools();
    let d = rig.sim.dir.clone();
    fs::write(d.join("hold-launch"), "").unwrap();
    let run = std::thread::scope(|s| {
        let run = s.spawn(|| run_with(&rig, "a", &rig.wanted(), simctl.clone(), &plutil));
        wait_for(&d.join("launching"), "the build's launch");
        // The record's reads are done once the installed file the build read is in the checkout's list.
        let listed = listed_within(&rig, Duration::from_secs(50));
        if listed == 0 {
            fs::write(d.join("go"), "").unwrap();
            panic!("{} was never hashed", header.display());
        }
        rig.repo.write("ios/Podfile", "pod 'Edited'");
        fs::write(d.join("go"), "").unwrap();
        run.join().unwrap()
    });
    assert_eq!(built(&run).1, &Packed::Stored);
    assert_eq!(rig.keys(), 1);
    let next = rig.build("a");
    assert!(
        matches!(built(&next).0, Why::Missed(Miss::InputsChanged { .. })),
        "{}",
        pack_line(&next.pack, 0)
    );
    assert_eq!(built(&next).1, &Packed::Stored);
    assert_eq!((rig.xcodebuilds(), rig.keys()), (2, 2));
}

/// An installed file (under `node_modules/`) the lane's next build reads, by the build database planted in its kept
/// tree: a record hashes it into the checkout's list of hashes.
fn read_installed(rig: &Rig) -> PathBuf {
    let header = rig.repo.dir.join("node_modules/maps/ios/Maps.h");
    fs::create_dir_all(header.parent().unwrap()).unwrap();
    fs::write(&header, "#define MAPS 1\n").unwrap();
    let env = rig.cache("a").env("app", None);
    fs::create_dir_all(&env.derived_data).unwrap();
    build_db(&env.derived_data, &[format!("N{}", header.display())]);
    header
}

/// How many checkouts' lists of hashes the store holds.
fn listed(rig: &Rig) -> usize {
    fs::read_dir(rig.root.join("apps/v1/seen")).map_or(0, |dir| dir.count())
}

fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let t0 = Instant::now();
    while !done() && t0.elapsed() < limit {
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

/// `listed` once it is above 0, or when `limit` has passed.
fn listed_within(rig: &Rig, limit: Duration) -> usize {
    wait_until(limit, || listed(rig) > 0);
    listed(rig)
}

/// Plants an aged orphan blob, an aged stale snapshot folder, a dead key lock and a dead device staging folder under
/// `rig.root/apps/`, using `AppPacks::open` so every folder keeps its trusted 0700 mode on Linux and macOS.
fn plant_leftovers(rig: &Rig) -> [PathBuf; 4] {
    crate::apppack::AppPacks::open(&rig.root).unwrap();
    let then = SystemTime::now() - Duration::from_secs(1_800);
    let blob = rig.root.join("apps/v1/blobs").join("0".repeat(64));
    fs::write(&blob, b"stale orphan").unwrap();
    fs::File::open(&blob).unwrap().set_modified(then).unwrap();
    let snap = rig.root.join("apps/v1/tmp/snap-stale-1");
    fs::create_dir_all(&snap).unwrap();
    fs::File::open(&snap).unwrap().set_modified(then).unwrap();
    let lock = rig.root.join("apps/locks/deadbeef.lock");
    fs::write(&lock, "").unwrap();
    let staging = rig
        .root
        .join("apps/devices/11111111-2222-3333-4444-555555555555.staging");
    fs::create_dir_all(&staging).unwrap();
    [blob, snap, lock, staging]
}

fn all_gone_within(paths: &[PathBuf], limit: Duration) -> bool {
    wait_until(limit, || paths.iter().all(|p| !p.exists()))
}

/// The reaper and the sweep run while the app launches: with the launch held at its gate, stale store blobs,
/// stale snapshots and dead lock/staging leftovers are gone before the launch returns, while this build's own snapshot
/// and landed blobs stay and nothing is stored under the key yet.
#[test]
fn the_reaper_and_the_sweep_run_while_the_app_launches_and_spare_this_builds_files() {
    let rig = Rig::new("bp-cleanup-beside-launch");
    let stale = plant_leftovers(&rig);
    let simctl = wrapped_simctl(&rig, "simctl-hold", HOLD);
    let (_, plutil) = rig.tools();
    let d = rig.sim.dir.clone();
    fs::write(d.join("hold-launch"), "").unwrap();
    let run = std::thread::scope(|s| {
        let run = s.spawn(|| run_with(&rig, "a", &rig.wanted(), simctl.clone(), &plutil));
        wait_for(&d.join("launching"), "the launch");
        let gone = all_gone_within(&stale, Duration::from_secs(20));
        let keys = rig.keys();
        let own_snaps = fs::read_dir(rig.root.join("apps/v1/tmp"))
            .unwrap()
            .flatten()
            .count();
        let own_blobs = fs::read_dir(rig.root.join("apps/v1/blobs"))
            .unwrap()
            .flatten()
            .count();
        fs::write(d.join("go"), "").unwrap();
        assert!(
            gone,
            "stale entries were not cleaned while the app launched"
        );
        assert_eq!(keys, 0, "the pack was stored before the launch returned");
        assert_eq!(own_snaps, 1, "this build's own snapshot was reaped");
        assert!(own_blobs > 0, "this build's own landed blobs were reaped");
        run.join().unwrap()
    });
    assert_eq!(built(&run).1, &Packed::Stored);
    assert_eq!(rig.keys(), 1);
    let log = rig.log("a");
    assert!(
        log.contains("draftvm: removed 2 things killed builds left in "),
        "{log}"
    );
    assert!(log.contains(" s for the reaper and the sweep"), "{log}");
}

/// A refused build (`unpinned`, where `ready_record` does not run) still runs the reaper and the sweep beside its
/// launch, and its timing line names the clean-up without the skipped reads.
#[test]
fn the_reaper_and_the_sweep_run_beside_launch_even_when_the_build_is_refused() {
    let rig = Rig::new("bp-cleanup-refused");
    let stale = plant_leftovers(&rig);
    let swiftpm = rig
        .repo
        .dir
        .join("ios/App.xcodeproj/project.xcworkspace/xcshareddata/swiftpm");
    fs::create_dir_all(&swiftpm).unwrap();
    fs::write(
        rig.bin.join("xcb-plant"),
        swiftpm.join("Package.resolved").display().to_string(),
    )
    .unwrap();
    let simctl = wrapped_simctl(&rig, "simctl-hold", HOLD);
    let (_, plutil) = rig.tools();
    let d = rig.sim.dir.clone();
    fs::write(d.join("hold-launch"), "").unwrap();
    let run = std::thread::scope(|s| {
        let run = s.spawn(|| run_with(&rig, "a", &rig.wanted(), simctl.clone(), &plutil));
        wait_for(&d.join("launching"), "the launch");
        let gone = all_gone_within(&stale, Duration::from_secs(20));
        fs::write(d.join("go"), "").unwrap();
        assert!(gone, "refused build did not run clean-up beside launch");
        run.join().unwrap()
    });
    assert!(matches!(built(&run).1, Packed::Not(why) if why.contains("Package.resolved")));
    let log = rig.log("a");
    let timed = log
        .lines()
        .find(|l| l.starts_with("draftvm: after xcodebuild: "))
        .unwrap_or_else(|| panic!("{log}"));
    assert!(
        timed.contains(" s for the reaper and the sweep")
            && !timed.contains("for the record's reads"),
        "{timed}"
    );
}
