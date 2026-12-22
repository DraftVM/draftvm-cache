//! What a build landed before its install is there for its record and for its `--build always` replace: the reaper's
//! ages are wall clock, so a Mac asleep through an install outlasts its grace; another build's reaper may take a blob
//! in between, and this build's own runs only after its replace. The launch held at a gate (`after_launch.rs`'
//! `HOLD`) is where the clock jumps.

use super::after_launch::{wait_for, HOLD};
use super::shared::{on_device, run_with, wrapped_simctl};
use super::*;
use std::time::{Duration, SystemTime};

/// Every file and folder in `dir` dated back past the reaper's grace, as a Mac asleep through an install leaves them.
fn age(dir: &Path) {
    let then = SystemTime::now() - Duration::from_secs(1_800);
    for entry in fs::read_dir(dir).unwrap() {
        fs::File::open(entry.unwrap().path())
            .unwrap()
            .set_modified(then)
            .unwrap();
    }
}

/// `--build always` over a held pack of another product, on a Mac whose clock passes the reaper's grace during the
/// launch: the replace runs before this build's reaper, so the copy and the blobs it names are there for it, and the
/// next plain build is a hit of this product, the one the device holds.
#[test]
fn a_build_always_whose_landed_files_age_past_the_grace_during_its_launch_still_replaces_the_pack()
{
    let rig = Rig::new("bp-after-launch-aged");
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
    let replaced = [thin(ARM64_LE), b"-replaced".to_vec()].concat();
    fs::write(rig.bin.join("product-binary"), &replaced).unwrap();
    let simctl = wrapped_simctl(&rig, "simctl-hold", HOLD);
    let (_, plutil) = rig.tools();
    let d = rig.sim.dir.clone();
    fs::write(d.join("hold-launch"), "").unwrap();
    let always = Wanted {
        always: true,
        ..rig.wanted()
    };
    let run = std::thread::scope(|s| {
        let run = s.spawn(|| run_with(&rig, "a", &always, simctl.clone(), &plutil));
        wait_for(&d.join("launching"), "the build's launch");
        age(&rig.root.join("apps/v1/blobs"));
        age(&rig.root.join("apps/v1/tmp"));
        fs::write(d.join("go"), "").unwrap();
        run.join().unwrap()
    });
    assert_eq!(
        built(&run).1,
        &Packed::Stored,
        "{}",
        pack_line(&run.pack, 0)
    );
    served(&rig.build("a"));
    assert_eq!(on_device(&d), replaced);
}

/// A blob another build's reaper takes between this build's landing and its record (its grace is wall clock) is
/// landed again from the product's copy before the record names it, so the pack is whole: the next build is a hit,
/// not a lost blob and a third xcodebuild.
#[test]
fn a_blob_reaped_between_the_landing_and_the_record_is_landed_again() {
    let rig = Rig::new("bp-after-launch-reaped");
    let simctl = wrapped_simctl(&rig, "simctl-hold", HOLD);
    let (_, plutil) = rig.tools();
    let d = rig.sim.dir.clone();
    fs::write(d.join("hold-launch"), "").unwrap();
    let run = std::thread::scope(|s| {
        let run = s.spawn(|| run_with(&rig, "a", &rig.wanted(), simctl.clone(), &plutil));
        wait_for(&d.join("launching"), "the build's launch");
        for blob in fs::read_dir(rig.root.join("apps/v1/blobs")).unwrap() {
            fs::remove_file(blob.unwrap().path()).unwrap();
        }
        fs::write(d.join("go"), "").unwrap();
        run.join().unwrap()
    });
    assert_eq!(
        built(&run).1,
        &Packed::Stored,
        "{}",
        pack_line(&run.pack, 0)
    );
    served(&rig.build("a"));
    assert_eq!(rig.xcodebuilds(), 1);
}

/// `--build always` over a held pack whose own record is then refused: here every blob is gone before the record and
/// the product's copy holds other bytes, so nothing can be landed again. The held pack went before the refusal, so
/// the key holds none, and both the result and the build's log say the pack was deleted: a key left with no pack is
/// never silent, and the next build builds.
#[test]
fn a_replace_refused_after_the_held_pack_went_says_the_pack_was_deleted() {
    let rig = Rig::new("bp-replace-refused");
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
    let replaced = [thin(ARM64_LE), b"-replaced".to_vec()].concat();
    fs::write(rig.bin.join("product-binary"), &replaced).unwrap();
    let simctl = wrapped_simctl(&rig, "simctl-hold", HOLD);
    let (_, plutil) = rig.tools();
    let d = rig.sim.dir.clone();
    fs::write(d.join("hold-launch"), "").unwrap();
    let always = Wanted {
        always: true,
        ..rig.wanted()
    };
    let store = rig.root.join("apps/v1");
    // The held pack's own blobs stay, so it is still one this checkout is served: only `--build always` makes it go.
    let held = crate::store::entries(&store.join("blobs")).unwrap();
    let run = std::thread::scope(|s| {
        let run = s.spawn(|| run_with(&rig, "a", &always, simctl.clone(), &plutil));
        wait_for(&d.join("launching"), "the build's launch");
        for blob in crate::store::entries(&store.join("blobs")).unwrap() {
            if !held.contains(&blob) {
                fs::remove_file(blob).unwrap();
            }
        }
        for snap in fs::read_dir(store.join("tmp")).unwrap() {
            let binary = snap.unwrap().path().join("Shopper.app/Shopper");
            if binary.exists() {
                fs::write(&binary, b"other bytes").unwrap();
            }
        }
        fs::write(d.join("go"), "").unwrap();
        run.join().unwrap()
    });
    let line = pack_line(&run.pack, 0);
    let Packed::Not(why) = built(&run).1 else {
        panic!("{line}");
    };
    assert!(
        why.contains("holds other bytes than when it landed"),
        "{line}"
    );
    assert!(
        why.contains("the app pack held under the key was deleted"),
        "{line}"
    );
    assert_eq!(rig.keys(), 0, "{line}");
    let log = rig.log("a");
    let said = log
        .lines()
        .any(|l| l.contains("was not stored: ") && l.contains("was deleted"));
    assert!(said, "{log}");
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
}

/// The same refusal with no pack held under the key says nothing of a deleted pack: none was.
#[test]
fn a_record_refused_with_no_pack_held_names_no_deleted_pack() {
    let rig = Rig::new("bp-refused-none-held");
    let simctl = wrapped_simctl(&rig, "simctl-hold", HOLD);
    let (_, plutil) = rig.tools();
    let d = rig.sim.dir.clone();
    fs::write(d.join("hold-launch"), "").unwrap();
    let always = Wanted {
        always: true,
        ..rig.wanted()
    };
    let store = rig.root.join("apps/v1");
    let run = std::thread::scope(|s| {
        let run = s.spawn(|| run_with(&rig, "a", &always, simctl.clone(), &plutil));
        wait_for(&d.join("launching"), "the build's launch");
        for blob in fs::read_dir(store.join("blobs")).unwrap() {
            fs::remove_file(blob.unwrap().path()).unwrap();
        }
        for snap in fs::read_dir(store.join("tmp")).unwrap() {
            let binary = snap.unwrap().path().join("Shopper.app/Shopper");
            if binary.exists() {
                fs::write(&binary, b"other bytes").unwrap();
            }
        }
        fs::write(d.join("go"), "").unwrap();
        run.join().unwrap()
    });
    let line = pack_line(&run.pack, 0);
    let Packed::Not(why) = built(&run).1 else {
        panic!("{line}");
    };
    assert!(
        why.contains("holds other bytes than when it landed"),
        "{line}"
    );
    assert!(
        !why.contains("deleted") && !rig.log("a").contains("was deleted"),
        "{line}"
    );
}
