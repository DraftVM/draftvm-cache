//! The eviction's races, replayed with planted pauses as in `tests_races.rs`: a Load, a Save or a put while the reaper
//! takes blobs out of the index, drops the keys naming them and deletes their files. Each test fails on the code before
//! its fix.

use super::tests::scratch;
use super::tests_races::{files_in, hold, torn_blob};
use super::*;
use crate::tests::naming;
use std::collections::BTreeSet;
use std::sync::Arc;

/// A value torn after it landed (a field outside its map: not a whole `Value`) that names `id`.
fn torn_naming(id: &Id) -> Vec<u8> {
    [&[0x2a, 32][..], id].concat()
}

/// After the eviction scanned the keys, a put replaces a torn value naming the evicted blob with a whole one naming
/// another: the eviction reads the value again before it drops it, and keeps the whole value.
#[test]
fn an_eviction_keeps_a_whole_value_put_over_a_torn_one_after_its_scan() {
    let d = scratch("race-evict-replaced");
    let s = Arc::new(Store::open(&d).unwrap().0);
    let (old, other) = (
        s.save(b"an old module").unwrap(),
        s.save(b"another").unwrap(),
    );
    assert_eq!(s.put_value(&[3; 65], &torn_naming(&old)).unwrap(), Put::New);
    let (reached, go) = hold(&s, pause::EVICT_SCANNED);
    let evicting = {
        let s = s.clone();
        std::thread::spawn(move || s.evict(&BTreeSet::from([old])).unwrap())
    };
    reached.wait();
    assert_eq!(s.put_value(&[3; 65], &naming(&[other])).unwrap(), Put::New);
    go.send(()).unwrap();
    assert_eq!(
        evicting.join().unwrap(),
        Evicted {
            blobs: 1,
            bytes: 13,
            keys: 0
        }
    );
    assert_eq!(s.get_value(&[3; 65]).unwrap(), Some(naming(&[other])));
}

#[test]
fn an_eviction_never_deletes_the_value_of_a_put_after_its_drop() {
    let d = scratch("race-evict-entry");
    let s = Arc::new(Store::open(&d).unwrap().0);
    let (old, other) = (
        s.save(b"an old module").unwrap(),
        s.save(b"another").unwrap(),
    );
    s.put_value(&[4; 65], &naming(&[old])).unwrap();
    let (reached, go) = hold(&s, pause::EVICT_KEY_DROPPED);
    let evicting = {
        let s = s.clone();
        std::thread::spawn(move || s.evict(&BTreeSet::from([old])).unwrap())
    };
    reached.wait();
    assert_eq!(s.put_value(&[4; 65], &naming(&[other])).unwrap(), Put::New);
    go.send(()).unwrap();
    assert_eq!(evicting.join().unwrap().keys, 1);
    assert_eq!(s.get_value(&[4; 65]).unwrap(), Some(naming(&[other])));
}

/// A Load while the reaper evicts the blob, between its leaving the index and its file's delete: not found.
#[test]
fn a_load_during_an_eviction_finds_nothing() {
    let (_d, s, bad) = torn_blob("race-evict");
    let (reached, go) = hold(&s, pause::EVICT_UNINDEXED);
    let evicting = {
        let s = s.clone();
        std::thread::spawn(move || s.evict(&BTreeSet::from([bad])).unwrap())
    };
    reached.wait();
    assert_eq!(s.load_checked(&bad).unwrap(), Checked::default());
    go.send(()).unwrap();
    evicting.join().unwrap();
}

/// The plugin Saves a blob the reaper has just taken out of the index and not deleted yet: the Save finds the file
/// there, keeps it and indexes it, and the eviction then leaves it, rather than deleting a blob the index holds,
/// which a GetValue would serve as a hit whose Load fails.
#[test]
fn a_save_during_an_eviction_keeps_its_blob() {
    let d = scratch("race-evict-save");
    let s = Arc::new(Store::open(&d).unwrap().0);
    let old = s.save(b"an old module").unwrap();
    let (reached, go) = hold(&s, pause::EVICT_UNINDEXED);
    let evicting = {
        let s = s.clone();
        std::thread::spawn(move || s.evict(&BTreeSet::from([old])).unwrap())
    };
    reached.wait();
    assert_eq!(s.save(b"an old module").unwrap(), old);
    go.send(()).unwrap();
    assert_eq!(evicting.join().unwrap().blobs, 0, "nothing evicted");
    assert!(s.has_blob(&old));
    assert_eq!(
        s.load(&old).unwrap(),
        Some(b"an old module".to_vec()),
        "indexed with its file gone"
    );
}

/// The same Save, held after it found the file and before it indexed it, while the eviction goes on to delete: the
/// eviction waits for the index and keeps the blob. A delete in between left the index holding a blob with no file.
#[test]
fn an_eviction_waits_for_a_save_that_found_the_file_to_index_it() {
    let d = scratch("race-evict-save-held");
    let s = Arc::new(Store::open(&d).unwrap().0);
    let old = s.save(b"an old module").unwrap();
    let (evict_reached, evict_go) = hold(&s, pause::EVICT_UNINDEXED);
    let (save_reached, save_go) = hold(&s, pause::SAVE_LANDED);
    let evicting = {
        let s = s.clone();
        std::thread::spawn(move || s.evict(&BTreeSet::from([old])).unwrap())
    };
    evict_reached.wait();
    let saving = {
        let s = s.clone();
        std::thread::spawn(move || s.save(b"an old module").unwrap())
    };
    save_reached.wait();
    // Between finding the file and indexing the blob the Save holds `replacing`, which the eviction's delete takes, so
    // the delete cannot fall in between; unfixed, the lock was free here.
    assert!(
        s.replacing.try_lock().is_err(),
        "the Save let go of `replacing` before indexing the blob"
    );
    evict_go.send(()).unwrap();
    save_go.send(()).unwrap();
    assert_eq!(saving.join().unwrap(), old);
    let e = evicting.join().unwrap();
    assert_eq!(e.blobs, 0, "nothing evicted");
    assert_eq!(s.load(&old).unwrap(), Some(b"an old module".to_vec()));
}

/// An eviction took a blob out of the index, its file then went (a `finish` deleting it as bad), and a Save landed the
/// right bytes as a new file, linked and not indexed yet, when the eviction reaches its delete: the eviction deletes
/// only the file it took out, never the Save's, which the index would then hold with no file behind it.
#[test]
fn an_eviction_never_deletes_a_file_a_save_landed_after_it() {
    let d = scratch("race-evict-new-file");
    let s = Arc::new(Store::open(&d).unwrap().0);
    let old = s.save(b"an old module").unwrap();
    let (evict_reached, evict_go) = hold(&s, pause::EVICT_UNINDEXED);
    let (save_reached, save_go) = hold(&s, pause::SAVE_LANDED);
    let evicting = {
        let s = s.clone();
        std::thread::spawn(move || s.evict(&BTreeSet::from([old])).unwrap())
    };
    evict_reached.wait();
    // Held open, the deleted file keeps its inode, so the Save's new file cannot reuse its number (ext4 would).
    let _taken = fs::File::open(d.join("blobs").join(hex(&old))).unwrap();
    fs::remove_file(d.join("blobs").join(hex(&old))).unwrap();
    let saving = {
        let s = s.clone();
        std::thread::spawn(move || s.save(b"an old module").unwrap())
    };
    save_reached.wait();
    evict_go.send(()).unwrap();
    let e = evicting.join().unwrap();
    save_go.send(()).unwrap();
    assert_eq!(saving.join().unwrap(), old);
    assert_eq!(e.blobs, 0, "the Save's file is not the one taken");
    assert_eq!(s.load(&old).unwrap(), Some(b"an old module".to_vec()));
}

/// An eviction counts only the files it deleted: a blob whose file went before the eviction (the index still held it),
/// one whose file went while the eviction ran, and one it deleted, of 3 bytes.
#[test]
fn an_eviction_counts_only_the_files_it_deletes() {
    let d = scratch("race-evict-count");
    let s = Arc::new(Store::open(&d).unwrap().0);
    let ids = [
        s.save(b"one").unwrap(),
        s.save(b"two").unwrap(),
        s.save(b"333").unwrap(),
    ];
    fs::remove_file(d.join("blobs").join(hex(&ids[0]))).unwrap();
    let (reached, go) = hold(&s, pause::EVICT_UNINDEXED);
    let evicting = {
        let s = s.clone();
        std::thread::spawn(move || s.evict(&BTreeSet::from(ids)).unwrap())
    };
    reached.wait();
    fs::remove_file(d.join("blobs").join(hex(&ids[1]))).unwrap();
    go.send(()).unwrap();
    assert_eq!(
        evicting.join().unwrap(),
        Evicted {
            blobs: 1,
            bytes: 3,
            keys: 0
        }
    );
    assert!(files_in(&d.join("blobs")) == 0 && s.index().blobs.is_empty());
}

fn naming_missing(s: &Store) -> Vec<Vec<u8>> {
    s.index()
        .keys
        .into_iter()
        .filter(|k| {
            s.get_value(k)
                .unwrap()
                .is_some_and(|v| named(&v).iter().any(|id| !s.has_blob(id)))
        })
        .collect()
}

/// A build starts while the reaper runs: the plugin's Save of an old blob was a no-op, since it was held, and its put
/// of a value naming it lands while the eviction runs, before the blob goes. No value is left naming a deleted blob:
/// the blob leaves the index before the scan, and a put whose blobs are not all held is refused.
#[test]
fn a_put_during_an_eviction_never_names_a_deleted_blob() {
    for point in [pause::EVICT_UNINDEXED, pause::EVICT_SCANNED] {
        let d = scratch("race-evict-put");
        let s = Arc::new(Store::open(&d).unwrap().0);
        let old = s.save(b"an old module").unwrap();
        let (reached, go) = hold(&s, point);
        let evicting = {
            let s = s.clone();
            std::thread::spawn(move || s.evict(&BTreeSet::from([old])).unwrap())
        };
        reached.wait();
        s.put_value(&[6; 65], &naming(&[old])).unwrap();
        go.send(()).unwrap();
        evicting.join().unwrap();
        assert_eq!(naming_missing(&s), Vec::<Vec<u8>>::new(), "{point}");
    }
}
