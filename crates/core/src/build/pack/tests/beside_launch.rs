//! The record's reads beside the launch: they begin once the device holds the app, never beside the install, run
//! while the app launches, nothing is stored before the launch returns, and a native input edited once they are done
//! is in no product. The install and the launch each wait at a gate.

use super::after_launch::{wait_for, HOLD};
use super::shared::{run_with, wrapped_simctl};
use super::*;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// An install that, once asked (`hold-install`), says it began (`installing`) and waits for `go`, as `HOLD` does the
/// launch; it ends by itself after 60 s.
const HOLD_INSTALL: &str = "if [ \"$verb\" = install ] && [ -e \"$D/hold-install\" ]; then rm -f \"$D/hold-install\"; : > \"$D/installing\"; n=0; while [ ! -e \"$D/go\" ] && [ $n -lt 600 ]; do sleep 0.1; n=$((n + 1)); done; fi";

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

/// The record's reads wait for the install: on a host whose endpoint agent answers every open in turn they would hold
/// it up, and the app with it. With the install held at its gate, nothing is hashed; once it has returned the reads
/// run and the pack is stored.
// Slow by design: the held install's one second, in which reads that did not wait would show.
#[test]
fn the_records_reads_wait_for_the_install() {
    let rig = Rig::new("bp-reads-after-install");
    read_installed(&rig);
    let simctl = wrapped_simctl(&rig, "simctl-hold-install", HOLD_INSTALL);
    let (_, plutil) = rig.tools();
    let d = rig.sim.dir.clone();
    fs::write(d.join("hold-install"), "").unwrap();
    let run = std::thread::scope(|s| {
        let run = s.spawn(|| run_with(&rig, "a", &rig.wanted(), simctl.clone(), &plutil));
        wait_for(&d.join("installing"), "the install");
        // The reads here take milliseconds: a second is a hundred times that, on a loaded host too.
        std::thread::sleep(Duration::from_secs(1));
        let during = listed(&rig);
        fs::write(d.join("go"), "").unwrap();
        assert_eq!(
            during, 0,
            "the installed file was hashed while the app installed"
        );
        run.join().unwrap()
    });
    assert_eq!(built(&run).1, &Packed::Stored);
    assert!(listed(&rig) > 0);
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

/// `listed` once it is above 0, or when `limit` has passed.
fn listed_within(rig: &Rig, limit: Duration) -> usize {
    let t0 = Instant::now();
    while listed(rig) == 0 && t0.elapsed() < limit {
        std::thread::sleep(Duration::from_millis(20));
    }
    listed(rig)
}
