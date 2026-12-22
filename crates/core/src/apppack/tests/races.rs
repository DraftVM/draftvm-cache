//! Writers and readers of one store at once, and a kill at each write: a hit makes its own bytes or nothing while its key is replaced and reaped; two reapers; eight writers;
//! what a SIGKILL leaves at each step of a record; a bundle that is a copy, never the blob; the blobs folder gone
//! during a hit.

use super::tamper::*;
use super::*;
use crate::apppack::store::{Entry, Record, BLOBS, KEYS};
use std::os::unix::fs::MetadataExt;

/// Row 12: a hit clones (or copies) each blob, never links it, so an edit to the made bundle never reaches the store.
#[test]
fn editing_a_materialised_bundle_never_reaches_the_store() {
    let rig = Rig::new("h12-clone");
    rig.build();
    let into = rig.root.join("out");
    fs::create_dir_all(&into).expect("the folder");
    let bundle = rig
        .packs
        .materialize(&rig.hit(), &into)
        .expect("materialised");
    let blob = blob_of(&rig, "binary 1");
    assert_ne!(
        fs::metadata(bundle.join("App")).expect("App").ino(),
        fs::metadata(&blob).expect("blob").ino(),
        "the bundle's file is the blob itself"
    );
    fs::write(bundle.join("App"), "tampered").expect("an edit in the bundle");
    assert_eq!(fs::read(&blob).expect("the blob"), b"binary 1");
    assert!(rig.is_hit());
}

/// Row 7: the blobs folder deleted between the lookup and the materialise: an error and no partial bundle; the next
/// open makes the folder again and the next record converges.
#[test]
fn the_blobs_folder_deleted_during_a_hit_materialises_nothing() {
    let rig = Rig::new("h7-blobs-gone");
    let key = rig.build();
    let pack = rig.hit();
    fs::remove_dir_all(rig.packs.dir().join(BLOBS)).expect("rm blobs");
    let into = rig.root.join("out");
    fs::create_dir_all(&into).expect("the folder");
    assert!(rig.packs.materialize(&pack, &into).is_err());
    assert!(!into.join("App.app").exists(), "a partial bundle was left");
    let packs = AppPacks::open(&rig.root).expect("opened again");
    drop(packs);
    // The record names blobs that are gone: a miss that drops it, then a record that lands it all again.
    assert_eq!(rig.missed().1.as_str(), "pack_corrupt");
    assert_eq!(rig.build(), key);
    assert_eq!(rig.served()["App"], "file 755 binary 1");
}

/// Row 2: a hit holds its pack's entries, and blobs are named by their bytes: while another build replaces the key
/// (`--build always`) the hit still makes exactly its own product, and once the reaper took those blobs it makes
/// nothing at all, never a mix.
#[test]
fn a_hit_makes_its_own_bytes_or_nothing_while_the_key_is_replaced_and_reaped() {
    let rig = Rig::new("h2-replace");
    let key = rig.build();
    let pack = rig.hit();
    let first = tree(&rig.app);
    // Another build of the same key replaces the pack.
    rig.product("binary 2");
    let always = Request {
        always: true,
        ..rig.req()
    };
    let replaced = rig
        .packs
        .record(&always, &key, &rig.app, &rig.built())
        .expect("recorded");
    assert!(matches!(replaced, Recorded::Stored), "{replaced:?}");
    let into = rig.root.join("out1");
    fs::create_dir_all(&into).expect("the folder");
    let made = rig.packs.materialize(&pack, &into).expect("materialised");
    assert_eq!(tree(&made), first);
    // The reaper takes the blobs no record names (the old App's), as a reaper past the grace would.
    let later = SystemTime::now() + 2 * GRACE;
    let new_record = record_path(&rig, &key);
    set_modified(&new_record, later);
    rig.packs
        .store
        .reap(u64::MAX, later, GRACE)
        .expect("reaped");
    let into = rig.root.join("out2");
    fs::create_dir_all(&into).expect("the folder");
    assert!(rig.packs.materialize(&pack, &into).is_err());
    assert!(!into.join("App.app").exists());
}

/// Row 2: two reapers at once over the same store, each with a small bound and a clock past the grace: both finish
/// without an error, and no record left names a blob that is gone.
#[test]
fn two_reapers_at_once_both_finish_and_leave_no_record_naming_a_gone_blob() {
    let rig = Rig::new("h2-reapers");
    let key = rig.build();
    let base = Record::parse(
        &fs::read(record_path(&rig, &key)).expect("record"),
        key.as_str(),
    )
    .expect("whole");
    let store = &rig.packs.store;
    for n in 0..40 {
        let body = format!("blob {n}");
        let blob = store.land_bytes(body.as_bytes()).expect("a blob");
        let mut r = base.clone();
        r.head.key = hex(format!("key {n}").as_bytes());
        r.entries = vec![Entry::File {
            path: "App".into(),
            sha256: blob,
            bytes: body.len() as u64,
            exec: true,
        }];
        store.put(&r).expect("put");
    }
    let later = SystemTime::now() + 2 * GRACE;
    let results: Vec<_> = std::thread::scope(|s| {
        let a = s.spawn(|| store.reap(200, later, GRACE));
        let b = s.spawn(|| store.reap(200, later, GRACE));
        vec![a.join().expect("a"), b.join().expect("b")]
    });
    assert!(results.iter().all(Result::is_ok), "{results:?}");
    for path in crate::store::entries(&rig.packs.dir().join(KEYS)).expect("keys") {
        let name = path.file_name().and_then(|n| n.to_str()).expect("a name");
        let r = Record::parse(&fs::read(&path).expect("read"), name).expect("whole");
        for (id, _) in r.blobs() {
            assert!(store.blob(id).exists(), "{name} names {id}, which is gone");
        }
    }
}

/// Row 2: records of different keys written at once by eight writers, sharing some blobs: each reads back whole and
/// every blob it names is whole.
#[test]
fn records_of_different_keys_at_once_each_read_back_whole() {
    let rig = Rig::new("h2-many-keys");
    let key = rig.build();
    let base = Record::parse(
        &fs::read(record_path(&rig, &key)).expect("record"),
        key.as_str(),
    )
    .expect("whole");
    let store = &rig.packs.store;
    let go = std::sync::Barrier::new(8);
    std::thread::scope(|s| {
        for n in 0..8 {
            let (base, go) = (&base, &go);
            s.spawn(move || {
                go.wait();
                let own = format!("own {n}");
                let mut r = base.clone();
                r.head.key = hex(format!("key {n}").as_bytes());
                r.entries = vec![
                    Entry::File {
                        path: "App".into(),
                        sha256: store.land_bytes(own.as_bytes()).expect("own"),
                        bytes: own.len() as u64,
                        exec: true,
                    },
                    Entry::File {
                        path: "Shared".into(),
                        sha256: store.land_bytes(b"shared").expect("shared"),
                        bytes: 6,
                        exec: false,
                    },
                ];
                assert_eq!(
                    store.put(&r).expect("put"),
                    crate::apppack::store::Landed::New
                );
            });
        }
    });
    for n in 0..8 {
        let name = hex(format!("key {n}").as_bytes());
        let r = Record::parse(&fs::read(store.key(&name)).expect("read"), &name).expect("whole");
        for e in &r.entries {
            if let Entry::File { sha256, bytes, .. } = e {
                assert!(store.blob_whole(sha256, *bytes), "key {n}: {sha256}");
            }
        }
    }
}

/// Row 4: `record`'s writes in order are: each product file cloned to `tmp/<pid>-<n>`, hashed and linked under
/// `blobs/`, then its temporary name removed; the input list and the installed list the same way; the record written
/// to `tmp/` and linked under `keys/` last. A kill between any two leaves temporary files (whole or cut), blobs no
/// record names, or a whole record whose blobs are all linked. For each state: the lookup is never a hit on anything
/// but the whole pack, the next record stores, and the reaper past the grace leaves only what a record names.
#[test]
fn what_a_kill_leaves_at_each_step_of_a_record_is_never_a_half_pack() {
    let dead = "99999"; // above macOS's pid range: no live process names it
    for step in 0..6 {
        let rig = Rig::new(&format!("h4-step{step}"));
        let old_key = rig.build();
        rig.repo.write("ios/Podfile", "pod 2");
        rig.product("binary 2");
        let key = rig.miss();
        let dir = rig.packs.dir().to_path_buf();
        let tmp = |n: u32| dir.join("tmp").join(format!("{dead}-{n}"));
        let new_blob = dir.join(BLOBS).join(hex(b"binary 2"));
        if step >= 1 {
            // Killed while cloning the product's binary: a cut temporary file.
            fs::write(tmp(0), "bina").expect("a cut temporary file");
        }
        if step >= 2 {
            // Killed between the link and the removal of the temporary name.
            fs::remove_file(tmp(0)).expect("rm");
            fs::write(tmp(0), "binary 2").expect("the clone");
            fs::set_permissions(tmp(0), fs::Permissions::from_mode(0o444)).expect("chmod");
            fs::hard_link(tmp(0), &new_blob).expect("the link");
        }
        if step >= 3 {
            // The lists landed too, every blob of the pack linked, and the record written to tmp/ and not linked.
            let record = Record::parse(
                &fs::read(record_path(&rig, &old_key)).expect("old record"),
                old_key.as_str(),
            )
            .expect("whole");
            let mut whole = record.clone();
            whole.head.key = key.as_str().to_string();
            for e in whole.entries.iter_mut() {
                if let Entry::File {
                    path,
                    sha256,
                    bytes,
                    ..
                } = e
                {
                    if path == "App" {
                        *sha256 = hex(b"binary 2");
                        *bytes = 8;
                    }
                }
            }
            fs::write(tmp(1), whole.to_bytes()).expect("the record in tmp/");
            if step >= 4 {
                // Killed after the link of the record and before the removal of its temporary name.
                fs::hard_link(tmp(1), record_path(&rig, &key)).expect("linked");
            }
            if step >= 5 {
                fs::remove_file(tmp(1)).expect("rm");
            }
        }
        let decided = rig.packs.decide(&rig.req());
        match (&decided, step >= 4) {
            (Decision::Hit { pack }, true) => {
                let into = rig.root.join("out");
                fs::create_dir_all(&into).expect("folder");
                let made = rig.packs.materialize(pack, &into).expect("made");
                assert_eq!(
                    fs::read(made.join("App")).expect("App"),
                    b"binary 2",
                    "step {step}"
                );
            }
            (Decision::Miss { .. }, false) => {
                let stored = rig.record(&key);
                assert!(
                    matches!(stored, Recorded::Stored),
                    "step {step}: {stored:?}"
                );
                assert_eq!(rig.served()["App"], "file 755 binary 2", "step {step}");
            }
            other => panic!("step {step}: {other:?}"),
        }
        // Past the grace, with room for every record: what is left is what a record names.
        let later = SystemTime::now() + 2 * GRACE;
        rig.packs
            .store
            .reap(u64::MAX, later, GRACE)
            .expect("reaped");
        assert!(
            names(&dir.join("tmp")).is_empty(),
            "step {step}: {:?}",
            names(&dir.join("tmp"))
        );
        let named: std::collections::BTreeSet<String> = [&key, &old_key]
            .iter()
            .filter_map(|k| {
                let p = record_path(&rig, k);
                Record::parse(&fs::read(&p).ok()?, k.as_str())
            })
            .flat_map(|r| {
                r.blobs()
                    .into_iter()
                    .map(|(id, _)| id.to_string())
                    .collect::<Vec<_>>()
            })
            .collect();
        let held: std::collections::BTreeSet<String> =
            names(&dir.join(BLOBS)).into_iter().collect();
        assert_eq!(held, named, "step {step}: blobs no record names stayed");
    }
}
