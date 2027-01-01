//! The store's invariants: absent or complete and verified, nothing overwritten, first writer wins, the index rebuilt
//! from the directory, every step run twice ends the same.

use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

/// A fresh directory under the system temp dir, removed first so a rerun starts empty.
pub(crate) fn scratch(name: &str) -> PathBuf {
    let d = crate::tests::temp(&format!("store-{name}"));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

pub(crate) fn files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

pub(super) fn sha(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}

pub(super) const KEY: [u8; 65] = [7; 65];

/// A value as the service stores it: a `Value` with one entry named `value`, encoded.
pub(super) fn value(entry: &[u8]) -> Vec<u8> {
    use prost::Message;
    crate::rpc::kv::Value {
        entries: [("value".to_string(), entry.to_vec())].into(),
    }
    .encode_to_vec()
}

#[test]
fn a_saved_blob_is_named_by_its_sha256_and_loads_back() {
    let d = scratch("save");
    let s = Store::open(&d).unwrap().0;
    let blob = b"hello blob".to_vec();
    let id = s.save(&blob).unwrap();
    assert_eq!(id, sha(&blob));
    // The name is the 64 lowercase hex digits of the SHA-256, computed here independently.
    let expected: String = sha(&blob).iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(files(&d.join("blobs")), vec![expected]);
    assert_eq!(s.load(&id).unwrap(), Some(blob));
    assert_eq!(s.load(&[1; 32]).unwrap(), None);
    assert!(files(&d.join("tmp")).is_empty());
}

#[test]
fn a_held_blob_is_not_written_again() {
    let d = scratch("noop");
    let s = Store::open(&d).unwrap().0;
    let id = s.save(b"same").unwrap();
    let path = d.join("blobs").join(hex(&id));
    let before = fs::metadata(&path).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(s.save(b"same").unwrap(), id);
    let after = fs::metadata(&path).unwrap();
    assert_eq!(
        (before.mtime(), before.mtime_nsec(), before.ino()),
        (after.mtime(), after.mtime_nsec(), after.ino())
    );
}

/// A file at a blob's name that this store's index does not hold (another writer's, or torn on disk after the start):
/// a `Save` of that blob must not answer its id over other bytes, or every `Load` serves them.
#[test]
fn a_save_over_a_wrong_file_at_its_name_lands_the_right_bytes() {
    let d = scratch("wrongfile");
    let s = Store::open(&d).unwrap().0;
    fs::write(d.join("blobs").join(hex(&sha(b"blob"))), b"evil").unwrap();
    assert_eq!(s.save(b"blob").unwrap(), sha(b"blob"));
    assert_eq!(s.load(&sha(b"blob")).unwrap(), Some(b"blob".to_vec()));
    assert!(files(&d.join("tmp")).is_empty());
    // A right file there (a concurrent save's) is kept, never replaced: nothing is overwritten. The file's change time
    // is the proof: a replacement gets a new one (an inode compare alone let Linux reuse the number).
    let right = d.join("blobs").join(hex(&sha(b"other")));
    fs::write(&right, b"other").unwrap();
    let before = fs::metadata(&right).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(s.save(b"other").unwrap(), sha(b"other"));
    let after = fs::metadata(&right).unwrap();
    assert_eq!(
        (before.ino(), before.ctime(), before.ctime_nsec()),
        (after.ino(), after.ctime(), after.ctime_nsec())
    );
}

#[test]
fn a_blobs_directory_that_refuses_the_link_answers_that_error() {
    // Only AlreadyExists means "another writer landed it"; any other link error is the caller's, kind intact.
    let d = scratch("refused");
    let s = Store::open(&d).unwrap().0;
    let blobs = d.join("blobs");
    fs::set_permissions(&blobs, fs::Permissions::from_mode(0o555)).unwrap();
    let err = s.save(b"blob").unwrap_err();
    fs::set_permissions(&blobs, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
    assert!(files(&blobs).is_empty() && files(&d.join("tmp")).is_empty());
}

#[test]
fn a_save_cut_mid_write_leaves_no_blob_and_the_next_start_sweeps_it() {
    let d = scratch("cut");
    let s = Store::open(&d).unwrap().0;
    s.fail_next_write(Fault::Crash { after: 3 });
    assert!(s.save(b"a blob of some length").is_err());
    assert!(files(&d.join("blobs")).is_empty());
    assert_eq!(
        files(&d.join("tmp")).len(),
        1,
        "the crash leaves its temp file"
    );
    drop(s);
    let (s, rebuilt) = Store::open(&d).unwrap();
    assert!(files(&d.join("tmp")).is_empty());
    assert_eq!(rebuilt.swept_tmp, 1);
    assert_eq!(s.index(), Index::default());
}

#[test]
fn a_put_that_crashes_before_the_rename_leaves_no_key() {
    let d = scratch("putcrash");
    let s = Store::open(&d).unwrap().0;
    s.fail_next_write(Fault::Crash { after: usize::MAX });
    assert!(s.put_value(&KEY, b"value").is_err());
    assert!(files(&d.join("keys")).is_empty());
    drop(s);
    let s = Store::open(&d).unwrap().0;
    assert_eq!(s.get_value(&KEY).unwrap(), None);
    assert!(files(&d.join("tmp")).is_empty());
}

#[test]
fn a_full_disk_deletes_the_temp_file_and_the_next_save_succeeds() {
    let d = scratch("enospc");
    let s = Store::open(&d).unwrap().0;
    s.fail_next_write(Fault::NoSpace { after: 2 });
    let e = s.save(b"blob").unwrap_err();
    assert_eq!(e.raw_os_error(), Some(libc::ENOSPC));
    assert!(files(&d.join("tmp")).is_empty());
    assert!(files(&d.join("blobs")).is_empty());
    assert_eq!(s.load(&sha(b"blob")).unwrap(), None);
    assert_eq!(s.save(b"blob").unwrap(), sha(b"blob"));
    assert_eq!(s.load(&sha(b"blob")).unwrap(), Some(b"blob".to_vec()));
}

/// A value file torn by a power loss (the link reached the disk, the bytes did not; nothing is fsynced): empty, or cut
/// inside its one entry. Kept, it is served forever, since first writer wins and the plugin's correct value is dropped.
#[test]
fn a_torn_value_is_dropped_at_its_first_read_and_a_put_over_it_lands() {
    let d = scratch("tornkey");
    let s = Store::open(&d).unwrap().0;
    let value = value(&[0x42; 390]);
    let (empty, cut) = ([1; 65], [2; 65]);
    s.put_value(&empty, &value).unwrap();
    s.put_value(&cut, &value).unwrap();
    drop(s);
    fs::write(d.join("keys").join(hex(&empty)), b"").unwrap();
    fs::write(d.join("keys").join(hex(&cut)), &value[..200]).unwrap();
    let (s, rebuilt) = Store::open(&d).unwrap();
    assert_eq!(rebuilt.dropped, vec![], "open reads no value");
    assert_eq!(
        s.get_value_checked(&empty).unwrap(),
        Checked {
            torn: vec![empty.to_vec()],
            ..Checked::default()
        }
    );
    assert_eq!(
        s.finish(&BTreeSet::new(), &BTreeSet::from([empty.to_vec()]))
            .unwrap(),
        [Dropped {
            path: d.join("keys").join(hex(&empty)),
            reason: TORN
        }]
    );
    assert!(!d.join("keys").join(hex(&empty)).exists());
    assert_eq!(s.get_value_checked(&empty).unwrap(), Checked::default());
    // A put over a torn value nobody read yet replaces it, as the start once deleted it first.
    assert_eq!(s.put_value(&cut, &value).unwrap(), Put::New);
    assert_eq!(s.get_value_checked(&cut).unwrap().found, Some(value));
}

#[test]
fn a_file_with_a_name_the_store_never_writes_is_deleted() {
    let d = scratch("names");
    drop(Store::open(&d).unwrap());
    fs::write(d.join("blobs").join("not-hex"), b"x").unwrap();
    fs::write(d.join("keys").join("zz"), b"x").unwrap();
    let s = Store::open(&d).unwrap().0;
    assert!(files(&d.join("blobs")).is_empty());
    assert!(files(&d.join("keys")).is_empty());
    assert_eq!(s.index(), Index::default());
}

#[test]
fn the_index_is_rebuilt_from_the_directory_and_twice_is_the_same() {
    let d = scratch("rebuild");
    let s = Store::open(&d).unwrap().0;
    let a = s.save(b"aa").unwrap();
    let b = s.save(b"bbb").unwrap();
    s.put_value(&KEY, &value(b"v")).unwrap();
    let live = s.index();
    drop(s);
    let first = Store::open(&d).unwrap().0.index();
    let second = Store::open(&d).unwrap().0.index();
    assert_eq!(first, live);
    assert_eq!(first, second);
    assert_eq!(first.blobs.get(&a), Some(&2));
    assert_eq!(first.blobs.get(&b), Some(&3));
    assert_eq!(first.blobs.len(), 2);
    assert_eq!(first.keys.iter().collect::<Vec<_>>(), vec![&KEY.to_vec()]);
    for sub in ["blobs", "keys", "tmp"] {
        assert!(d.join(sub).is_dir(), "{sub}");
    }
}

#[test]
fn hex_is_lowercase_two_digits_a_byte_and_reads_back() {
    assert_eq!(hex(&[0x00, 0x0f, 0xa0, 0xff]), "000fa0ff");
    assert_eq!(files::unhex("000fa0ff"), Some(vec![0x00, 0x0f, 0xa0, 0xff]));
    assert_eq!(
        files::unhex("000FA0FF"),
        None,
        "the store writes lowercase only"
    );
    assert_eq!(files::unhex("abc"), None);
    assert_eq!(files::unhex("zz"), None);
    assert_eq!(files::unhex("+f"), None, "a sign is no digit");
    assert_eq!(files::unhex(""), None);
}

#[test]
fn a_planted_crash_says_so() {
    let d = scratch("crashmsg");
    let s = Store::open(&d).unwrap().0;
    s.fail_next_write(Fault::Crash { after: 0 });
    assert_eq!(s.save(b"x").unwrap_err().to_string(), "planted crash");
}

#[test]
fn a_store_whose_directory_vanished_answers_an_error_not_a_save() {
    let d = scratch("vanished");
    let s = Store::open(&d).unwrap().0;
    fs::remove_dir_all(d.join("blobs")).unwrap();
    assert_eq!(s.save(b"blob").unwrap_err().kind(), io::ErrorKind::NotFound);
    assert_eq!(s.index(), Index::default());
}

#[test]
fn a_held_file_gone_from_disk_is_absent_and_an_unreadable_one_is_an_error() {
    let d = scratch("gone");
    let s = Store::open(&d).unwrap().0;
    let id = s.save(b"blob").unwrap();
    s.put_value(&KEY, b"v").unwrap();
    fs::remove_file(d.join("blobs").join(hex(&id))).unwrap();
    assert_eq!(s.load(&id).unwrap(), None);
    fs::remove_file(d.join("keys").join(hex(&KEY))).unwrap();
    fs::create_dir(d.join("keys").join(hex(&KEY))).unwrap();
    assert!(
        s.get_value(&KEY).is_err(),
        "a directory where the value was"
    );
}

/// A held blob saved again counts once.
#[test]
fn held_counts_the_index() {
    let d = scratch("held");
    let (s, _) = Store::open(&d).unwrap();
    assert_eq!(
        s.held(),
        Held {
            blobs: 0,
            blob_bytes: 0,
            keys: 0,
        }
    );
    for blob in [&b"a"[..], b"bb", b"ccc", b"ccc"] {
        s.save(blob).unwrap();
    }
    for k in 1..=3u8 {
        s.put_value(&[k; 65], &value(&[k])).unwrap();
    }
    assert_eq!(
        s.held(),
        Held {
            blobs: 3,
            blob_bytes: 6,
            keys: 3,
        }
    );
}
