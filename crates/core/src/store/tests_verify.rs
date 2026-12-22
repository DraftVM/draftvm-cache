//! Verifying after start: `open` reads no file; a bad blob found by a read leaves the index at once and `finish`
//! deletes it with its keys; a Save of the right bytes meanwhile is never undone; the sweep hashes the rest; a value
//! naming a blob not held is never served.

use super::tests::{files, scratch};
use super::verify::Swept;
use super::*;
use crate::tests::naming;
use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;

/// A store with a good blob, a bad one (its file torn after it landed) and a key naming each, reopened: `open` lists
/// the blobs without reading them, so the bad one is held until a read or the sweep hashes it.
fn torn_store(name: &str) -> (PathBuf, Store, Id, Id, Vec<u8>) {
    let d = scratch(name);
    let s = Store::open(&d).unwrap().0;
    let good = s.save(b"good blob").unwrap();
    let bad = s.save(b"bad blob").unwrap();
    let names_good = naming(&[good]);
    s.put_value(&[1; 65], &naming(&[bad])).unwrap();
    s.put_value(&[2; 65], &names_good).unwrap();
    drop(s);
    fs::write(d.join("blobs").join(hex(&bad)), b"torn").unwrap();
    let (s, rebuilt) = Store::open(&d).unwrap();
    assert_eq!(rebuilt.dropped, vec![], "open reads no file");
    assert_eq!(
        s.index().blobs.get(&bad),
        Some(&4),
        "the size from the file"
    );
    assert_eq!(s.unverified(), 2);
    (d, s, good, bad, names_good)
}

/// What deleting the bad blob leaves: the key naming it gone first, then the blob; the other key and its blob served.
fn assert_dropped(d: &Path, s: &Store, dropped: &[Dropped], good: Id, bad: Id, names_good: &[u8]) {
    assert_eq!(
        dropped,
        [
            Dropped {
                path: d.join("keys").join(hex(&[1; 65])),
                reason: NAMES_BAD_BLOB
            },
            Dropped {
                path: d.join("blobs").join(hex(&bad)),
                reason: BAD_HASH
            },
        ]
    );
    assert_eq!(files(&d.join("blobs")), vec![hex(&good)]);
    assert_eq!(files(&d.join("keys")), vec![hex(&[2; 65])]);
    assert_eq!(s.load(&bad).unwrap(), None);
    assert_eq!(s.get_value_checked(&[1; 65]).unwrap(), Checked::default());
    assert_eq!(
        s.get_value_checked(&[2; 65]).unwrap().found,
        Some(names_good.to_vec())
    );
}

fn found(b: &[u8]) -> Checked {
    Checked {
        found: Some(b.to_vec()),
        ..Checked::default()
    }
}

fn bad_one(id: Id) -> Checked {
    Checked {
        bad: vec![id],
        ..Checked::default()
    }
}

#[test]
fn a_blob_that_fails_its_hash_leaves_the_index_at_once_and_finish_deletes_it_with_its_keys() {
    let (d, s, good, bad, names_good) = torn_store("corrupt");
    assert_eq!(s.load_checked(&good).unwrap(), found(b"good blob"));
    assert_eq!(s.unverified(), 1, "hashed once, at its first Load");
    assert_eq!(s.load_checked(&bad).unwrap(), bad_one(bad), "never served");
    assert!(!s.has_blob(&bad));
    assert_eq!(
        s.get_value_checked(&[1; 65]).unwrap(),
        Checked::default(),
        "its key misses before the delete"
    );
    assert_eq!(s.unverified(), 0);
    let dropped = s.finish(&BTreeSet::from([bad]), &BTreeSet::new()).unwrap();
    assert_dropped(&d, &s, &dropped, good, bad, &names_good);
    assert_eq!(
        s.finish(&BTreeSet::from([bad]), &BTreeSet::new()).unwrap(),
        vec![],
        "twice ends the same"
    );
}

/// The race `replacing` closes: a Save lands the right bytes after a read found the file bad and before its delete,
/// and the delete keeps them and the keys naming them.
#[test]
fn a_save_of_the_right_bytes_before_the_delete_is_kept_with_its_keys() {
    let (_d, s, _good, bad, _) = torn_store("resave-race");
    assert_eq!(s.load_checked(&bad).unwrap(), bad_one(bad));
    assert_eq!(s.save(b"bad blob").unwrap(), bad);
    assert_eq!(
        s.finish(&BTreeSet::from([bad]), &BTreeSet::new()).unwrap(),
        vec![]
    );
    assert_eq!(s.load(&bad).unwrap(), Some(b"bad blob".to_vec()));
    assert_eq!(
        s.get_value_checked(&[1; 65]).unwrap().found,
        Some(naming(&[bad]))
    );
}

#[test]
fn the_sweep_hashes_what_open_listed_deletes_a_bad_blob_and_twice_is_the_same() {
    let (d, s, good, bad, names_good) = torn_store("sweep");
    let swept = s.sweep();
    assert_eq!(
        (swept.blobs, swept.bytes, swept.failed.len()),
        (1, 9, 0),
        "the good blob, 9 bytes"
    );
    assert_dropped(&d, &s, &swept.dropped, good, bad, &names_good);
    assert_eq!(s.unverified(), 0);
    assert_eq!(s.sweep(), Swept::default());
}

/// After its first hash a blob's file is trusted until the next start: a Load reads it once, never twice.
#[test]
fn a_blob_is_hashed_once_a_start() {
    let d = scratch("once");
    let s = Store::open(&d).unwrap().0;
    let id = s.save(b"blob").unwrap();
    assert_eq!(
        s.unverified(),
        0,
        "landed by this store: hashed as it was saved"
    );
    fs::write(d.join("blobs").join(hex(&id)), b"bolb").unwrap();
    assert_eq!(s.load(&id).unwrap(), Some(b"bolb".to_vec()));
    let s = Store::open(&d).unwrap().0;
    assert_eq!(
        s.load_checked(&id).unwrap(),
        bad_one(id),
        "the next start hashes it again"
    );
}

/// A Save of a blob held but not yet hashed, whose file is bad: the right bytes replace it and the keys naming it stay,
/// since they name the id and the id's bytes are right again.
#[test]
fn a_save_over_an_unverified_bad_blob_lands_the_right_bytes_and_keeps_its_keys() {
    let (_d, s, _good, bad, _) = torn_store("resave");
    assert_eq!(s.save(b"bad blob").unwrap(), bad);
    assert_eq!(s.unverified(), 1);
    assert_eq!(s.load_checked(&bad).unwrap(), found(b"bad blob"));
    assert!(s.get_value_checked(&[1; 65]).unwrap().found.is_some());
}

/// A sweep whose delete is cut (an error on a key it must delete) and run again after a restart: the keys naming that
/// blob must still go, so the bad blob is deleted only after them.
#[test]
fn a_sweep_cut_after_a_bad_blob_still_deletes_its_keys_on_the_next_sweep() {
    let d = scratch("cutsweep");
    let s = Store::open(&d).unwrap().0;
    let bad = s.save(b"bad blob").unwrap();
    s.put_value(&[1; 65], &naming(&[bad])).unwrap();
    drop(s);
    fs::write(d.join("blobs").join(hex(&bad)), b"torn").unwrap();
    let s = Store::open(&d).unwrap().0;
    fs::set_permissions(d.join("keys"), fs::Permissions::from_mode(0o500)).unwrap();
    let swept = s.sweep();
    assert_eq!((swept.failed.len(), swept.dropped.len()), (1, 0));
    assert!(
        swept.failed[0].starts_with("deleting 1 bad blobs: "),
        "{:?}",
        swept.failed
    );
    assert_eq!(s.get_value_checked(&[1; 65]).unwrap(), Checked::default());
    fs::set_permissions(d.join("keys"), fs::Permissions::from_mode(0o700)).unwrap();
    let s = Store::open(&d).unwrap().0;
    assert_eq!(s.sweep().dropped.len(), 2);
    assert!(files(&d.join("blobs")).is_empty());
    assert!(files(&d.join("keys")).is_empty());
}

/// A delete the disk refuses answers its error. The key goes first, then the blob, so what a refused delete leaves the
/// next start lists and finishes: the blob alone, found bad again; or, the key refused, both.
#[test]
fn a_delete_the_disk_refuses_is_an_error_and_the_next_start_finishes_it() {
    let names_bad = |d: &Path| Dropped {
        path: d.join("keys").join(hex(&[1; 65])),
        reason: NAMES_BAD_BLOB,
    };
    for (name, refusing) in [("refuse-blob", "blobs"), ("refuse-keys", "keys")] {
        let (d, s, good, bad, _) = torn_store(name);
        assert_eq!(s.load_checked(&bad).unwrap(), bad_one(bad));
        fs::set_permissions(d.join(refusing), fs::Permissions::from_mode(0o500)).unwrap();
        assert!(
            s.finish(&BTreeSet::from([bad]), &BTreeSet::new()).is_err(),
            "{refusing}: the error is answered"
        );
        fs::set_permissions(d.join(refusing), fs::Permissions::from_mode(0o700)).unwrap();
        let s = Store::open(&d).unwrap().0;
        assert_eq!(s.load_checked(&bad).unwrap(), bad_one(bad));
        let blob = Dropped {
            path: d.join("blobs").join(hex(&bad)),
            reason: BAD_HASH,
        };
        let left = if refusing == "blobs" {
            vec![blob]
        } else {
            vec![names_bad(&d), blob]
        };
        assert_eq!(
            s.finish(&BTreeSet::from([bad]), &BTreeSet::new()).unwrap(),
            left,
            "{refusing}"
        );
        assert_eq!(files(&d.join("blobs")), vec![hex(&good)], "{refusing}");
        assert_eq!(files(&d.join("keys")), vec![hex(&[2; 65])], "{refusing}");
    }
}

/// A hit is never a `Load` that fails: `GetValue` hashes the unverified blobs its value names first, and a value
/// naming a bad one misses, with the blob handed to `finish`.
#[test]
fn a_value_naming_an_unverified_bad_blob_answers_a_miss() {
    let (d, s, good, bad, names_good) = torn_store("getvalue");
    assert_eq!(s.get_value_checked(&[1; 65]).unwrap(), bad_one(bad));
    assert_eq!(s.get_value_checked(&[2; 65]).unwrap(), found(&names_good));
    assert_eq!(s.unverified(), 0, "the good blob hashed on the way");
    let dropped = s.finish(&BTreeSet::from([bad]), &BTreeSet::new()).unwrap();
    assert_dropped(&d, &s, &dropped, good, bad, &names_good);
}

/// A held blob whose file is gone (evicted, or a Save cut between its delete and its link) leaves the index too, so the
/// next Save lands it again instead of answering success over nothing.
#[test]
fn a_blob_gone_from_disk_leaves_the_index_and_the_next_save_lands_it() {
    let (d, s, _good, bad, _) = torn_store("gone");
    fs::remove_file(d.join("blobs").join(hex(&bad))).unwrap();
    assert_eq!(s.load_checked(&bad).unwrap(), Checked::default());
    assert!(!s.has_blob(&bad));
    assert_eq!(s.unverified(), 1);
    assert_eq!(s.save(b"bad blob").unwrap(), bad);
    assert_eq!(s.load(&bad).unwrap(), Some(b"bad blob".to_vec()));
}

/// One unreadable blob does not stop the sweep: the rest are hashed, the file is named in `failed`, and it is tried
/// again at its first `Load`.
#[test]
fn the_sweep_goes_on_past_an_unreadable_blob_and_names_it() {
    let (d, s, good, bad, _) = torn_store("unreadable");
    let path = d.join("blobs").join(hex(&good));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let swept = s.sweep();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(swept.failed.len(), 1);
    assert!(
        swept.failed[0].starts_with(&format!("{}: ", path.display())),
        "{:?}",
        swept.failed
    );
    assert_eq!(swept.dropped.len(), 2, "the bad blob still deleted");
    assert!(!s.has_blob(&bad));
    assert_eq!(s.unverified(), 1, "the unreadable one is left for its Load");
    assert_eq!(s.load(&good).unwrap(), Some(b"good blob".to_vec()));
    assert_eq!(s.unverified(), 0);
}

/// The reaper's eviction takes a blob out of the unverified set too, so the set drains to 0.
#[test]
fn an_evicted_blob_leaves_the_unverified_set() {
    let (_d, s, good, _bad, _) = torn_store("evict");
    s.evict(&BTreeSet::from([good])).unwrap();
    assert_eq!(s.unverified(), 1);
}

/// A value naming a blob the store no longer holds answers a miss, never a hit whose `Load` fails: its blob's file
/// went from disk after the put, and a Load took the blob out of the index. The key stays; a Save of the blob makes it
/// a hit again.
#[test]
fn a_value_naming_a_blob_not_held_answers_a_miss() {
    let d = scratch("notheld");
    let s = Store::open(&d).unwrap().0;
    let id = s.save(b"blob").unwrap();
    s.put_value(&[2; 65], &naming(&[id])).unwrap();
    fs::remove_file(d.join("blobs").join(hex(&id))).unwrap();
    assert_eq!(s.load(&id).unwrap(), None);
    assert!(!s.has_blob(&id));
    assert_eq!(s.get_value_checked(&[2; 65]).unwrap(), Checked::default());
    assert_eq!(s.save(b"blob").unwrap(), id);
    assert_eq!(
        s.get_value_checked(&[2; 65]).unwrap(),
        found(&naming(&[id]))
    );
}

/// Only a new value is refused: one held already, put again after its blob went (a Load found the file gone), answers
/// `Same` and stays, a miss until the blob is saved again.
#[test]
fn a_held_value_put_again_after_its_blob_went_stays() {
    let d = scratch("same-unheld");
    let s = Store::open(&d).unwrap().0;
    let id = s.save(b"blob").unwrap();
    s.put_value(&[2; 65], &naming(&[id])).unwrap();
    fs::remove_file(d.join("blobs").join(hex(&id))).unwrap();
    assert_eq!(s.load(&id).unwrap(), None);
    assert_eq!(s.put_value(&[2; 65], &naming(&[id])).unwrap(), Put::Same);
    assert_eq!(s.get_value(&[2; 65]).unwrap(), Some(naming(&[id])));
}

#[test]
fn a_put_naming_a_blob_not_held_is_refused() {
    let d = scratch("refused-put");
    let s = Store::open(&d).unwrap().0;
    let held = s.save(b"held").unwrap();
    let never = [9; 32];
    let v = naming(&[held, never]);
    assert_eq!(s.put_value(&[3; 65], &v).unwrap(), Put::Refused);
    assert!(s.index().keys.is_empty());
    assert!(files(&d.join("keys")).is_empty());
    let w = naming(&[held]);
    assert_eq!(s.put_value(&[3; 65], &w).unwrap(), Put::New);
    assert_eq!(s.put_value(&[3; 65], &w).unwrap(), Put::Same);
}

#[test]
fn remove_if_present_says_whether_it_deleted() {
    let d = scratch("remove");
    let f = d.join("f");
    fs::write(&f, b"x").unwrap();
    assert!(remove_if_present(&f).unwrap());
    assert!(
        !remove_if_present(&f).unwrap(),
        "gone already is not an error"
    );
    fs::create_dir(&f).unwrap();
    assert!(
        remove_if_present(&f).is_err(),
        "a directory where the file was is"
    );
}
