//! No `xcodebuild`, no Simulator: the product is a folder the test makes, as a build would leave it.

mod clock;
mod compile_records;
mod corrupt;
mod doubt;
mod env;
mod faults;
mod generated;
mod hidden;
mod hostile;
mod identity;
mod ignored;
mod links;
mod moved;
mod probe;
mod races;
mod recording;
mod rewritten;
pub(super) mod rig;
mod tamper;
mod twin;
mod unsure;

use super::testrepo::{build_db, build_start, set_modified, tree, LOCK};
use super::*;
use rig::Rig;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::UNIX_EPOCH;

#[test]
fn a_build_s_product_is_a_hit_for_the_same_native_inputs_and_materialises_file_for_file() {
    let rig = Rig::new("ap-hit");
    let (key, miss, dropped) = rig.missed();
    assert_eq!((miss, dropped), (Miss::NoPack, vec![]));
    assert_eq!(rig.record(&key), Recorded::Stored);
    let product = rig
        .packs
        .land(&rig.app)
        .expect("landed")
        .expect("a bundle")
        .product;
    let pack = rig.hit();
    assert_eq!(
        (&pack.key, pack.app.as_str(), &pack.product, pack.bytes),
        (&key, "App.app", &product, 14)
    );
    assert_eq!(
        (pack.from.lane.as_str(), pack.facts.as_str()),
        ("lane-1", "{\"bundleId\":\"com.x\"}")
    );
    let age = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("a clock")
        .as_millis() as u64
        - pack.from.at_unix_ms;
    assert!(age < 3_600_000, "{age}");
    let into = rig.root.join("workspace");
    fs::create_dir_all(&into).expect("the folder");
    let bundle = rig.packs.materialize(&pack, &into).expect("materialised");
    assert_eq!(bundle, into.join("App.app"));
    assert_eq!(tree(&bundle), tree(&rig.app));
    assert_eq!(tree(&bundle).len(), 5);
    // The lookup again is the same hit; the same build recorded again is held, the same product.
    assert_eq!(rig.hit(), pack);
    let again = rig.record(&key);
    assert_eq!(again, Recorded::Held);
    assert_eq!(rig.keys(), [key.to_string()]);
}

#[test]
fn a_javascript_edit_still_hits_and_a_native_edit_misses_naming_the_file() {
    let rig = Rig::new("ap-edit");
    let key = rig.build();
    rig.repo.write("src/App.tsx", "app 2");
    assert_eq!(rig.hit().key, key);
    rig.repo.write("ios/Podfile", "pod 2");
    rig.repo.write("ios/New.swift", "s");
    fs::remove_file(rig.repo.dir.join("ios/App.xcodeproj/project.pbxproj")).expect("delete");
    let (moved, miss, dropped) = rig.missed();
    assert_ne!(moved, key);
    let Miss::InputsChanged { changed, since } = miss else {
        panic!("not a change of inputs: {miss:?}");
    };
    assert_eq!(
        changed.names,
        [
            "ios/App.xcodeproj/project.pbxproj",
            "ios/New.swift",
            "ios/Podfile"
        ]
    );
    assert_eq!(
        (changed.more, since.lane.as_str(), dropped),
        (0, "lane-1", vec![])
    );
    // The revert is the first tree again: its pack is still there (A, B, A).
    rig.repo.git(&["checkout", "-q", "--", "ios"]);
    fs::remove_file(rig.repo.dir.join("ios/New.swift")).expect("delete");
    assert_eq!(rig.hit().key, key);
}

#[test]
fn a_miss_names_at_most_twenty_changed_inputs_and_counts_the_rest() {
    let rig = Rig::new("ap-many");
    rig.build();
    for n in 0..25 {
        rig.repo.write(&format!("ios/Gen{n:02}.swift"), "s");
    }
    let (_, changed) = rig.changed();
    assert_eq!((changed.names.len(), changed.more), (20, 5));
    assert_eq!(
        (changed.names[0].as_str(), changed.names[19].as_str()),
        ("ios/Gen00.swift", "ios/Gen19.swift")
    );
    // Exactly twenty are all named.
    for n in 20..25 {
        fs::remove_file(rig.repo.dir.join(format!("ios/Gen{n}.swift"))).expect("delete");
    }
    let (_, changed) = rig.changed();
    assert_eq!((changed.names.len(), changed.more), (20, 0));
}

#[test]
fn an_unhashed_file_does_not_move_the_key() {
    // `--build always` is the agent's exit; the test below finds it.
    let rig = Rig::new("ap-unhashed");
    let key = rig.build();
    rig.repo
        .write("local.cfg", "read by a script phase nobody declared");
    assert_eq!(rig.hit().key, key);
}

#[test]
fn another_device_type_is_another_key() {
    let mut rig = Rig::new("ap-device");
    let key = rig.build();
    rig.target.destination = Destination::Simulator {
        device_type: "iPad-Pro".into(),
        runtime: "iOS-27-2".into(),
    };
    // Another target: no pack of it yet, so nothing to measure a change against.
    let (other, miss, _) = rig.missed();
    assert_eq!(miss, Miss::NoPack);
    assert_ne!(other, key);
    rig.target.destination = Destination::Simulator {
        device_type: "iPhone-17".into(),
        runtime: "iOS-26-4".into(),
    };
    assert_ne!(rig.miss(), key);
}

#[test]
fn a_device_destination_is_off_with_no_key() {
    let mut rig = Rig::new("ap-off-device");
    rig.build();
    rig.target.destination = Destination::Device;
    let (reason, detail) = rig.off();
    assert_eq!((reason, reason.as_str()), (PackOff::Device, "device"));
    assert!(!detail.is_empty());
}

#[test]
fn build_always_looks_nothing_up_and_still_gives_the_key_to_record_under() {
    let rig = Rig::new("ap-always");
    let key = rig.miss();
    let always = Request {
        always: true,
        ..rig.req()
    };
    assert_eq!(
        rig.packs.decide(&always),
        Decision::Always { key: key.clone() }
    );
    let recorded = rig
        .packs
        .record(&always, &key, &rig.app, &rig.built())
        .expect("recorded");
    assert!(matches!(recorded, Recorded::Stored));
    // Held or not, `always` never answers the pack.
    assert_eq!(
        rig.packs.decide(&always),
        Decision::Always { key: key.clone() }
    );
    assert_eq!(rig.hit().key, key);
}

#[test]
fn a_folder_that_is_no_checkout_and_a_recipe_s_refusal_are_off_with_their_reason() {
    let rig = Rig::new("ap-off");
    let outside = rig.root.join("not-a-checkout");
    fs::create_dir_all(&outside).expect("the folder");
    let Decision::Off { reason, detail } = rig.packs.decide(&Request {
        checkout: &outside,
        ..rig.req()
    }) else {
        panic!("not off");
    };
    assert_eq!(
        (reason, reason.as_str()),
        (PackOff::NoManifest, "no_manifest")
    );
    assert!(detail.starts_with("git rev-parse: "), "{detail}");
    rig.repo.write(
        "react-native.config.js",
        "module.exports = {project: {ios: {sourceDir: '../native/ios'}}};",
    );
    let detail = "project.ios.sourceDir ../native/ios is outside the workspace".to_string();
    assert_eq!(
        rig.packs.decide(&rig.req()),
        Decision::Off {
            reason: PackOff::NoRecipe,
            detail
        }
    );
    assert_eq!(PackOff::NoRecipe.as_str(), "no_recipe");
}

#[test]
fn the_reasons_of_a_miss_are_spelled_as_the_result_carries_them() {
    let since = Provenance {
        lane: "l".into(),
        at_unix_ms: 1,
    };
    let changed = Changed {
        names: vec![],
        more: 0,
    };
    let spelled = [
        Miss::NoPack,
        Miss::InputsChanged {
            changed: changed.clone(),
            since: since.clone(),
        },
        Miss::LearnedChanged {
            changed,
            since: since.clone(),
        },
        Miss::PackCorrupt {
            blob: String::new(),
            since,
        },
    ]
    .map(|m| m.as_str());
    assert_eq!(
        spelled,
        [
            "no_pack",
            "inputs_changed",
            "learned_changed",
            "pack_corrupt"
        ]
    );
}

#[test]
fn a_pack_forgotten_is_a_miss_and_the_next_build_records_a_fresh_one() {
    let rig = Rig::new("ap-forget");
    let key = rig.build();
    rig.packs.forget(&key).expect("forgotten");
    rig.packs.forget(&key).expect("forgotten twice");
    assert_eq!(rig.miss(), key);
    rig.product("binary 2");
    let fresh = rig.build();
    assert_eq!(fresh, key);
    assert_eq!(rig.served()["App"], "file 755 binary 2");
}

#[test]
fn the_store_is_made_under_the_cache_root_and_the_reaper_keeps_a_fresh_pack_and_takes_an_old_one() {
    let rig = Rig::new("ap-dir");
    assert_eq!(rig.packs.dir(), rig.root.join("apps/v1"));
    let key = rig.build();
    // Whatever the bound, nothing younger than the grace goes: a record and a hit in flight are safe.
    assert_eq!(rig.packs.reap(0).expect("reaped"), Reaped::default());
    assert_eq!(rig.hit().key, key);
    // Two hours on, with nobody using it, a bound of nothing takes the pack and every blob of it.
    let held = faults::blobs(&rig).len();
    for folder in ["keys", "blobs"] {
        for file in crate::store::entries(&rig.packs.dir().join(folder)).expect("the folder") {
            let old = SystemTime::now() - std::time::Duration::from_secs(7200);
            set_modified(&file, old);
        }
    }
    let reaped = rig.packs.reap(0).expect("reaped");
    assert_eq!((reaped.keys, reaped.blobs), (1, held));
    assert!(matches!(rig.missed().1, Miss::NoPack));
}
