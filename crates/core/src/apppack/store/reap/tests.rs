//! The reaper on stores whose files carry set times: what it keeps, what it evicts and in which order, and what it
//! never takes.

use crate::apppack::store::tests::{age, file, names, record, store};
use crate::apppack::store::{Store, BLOBS, KEYS, TMP};
use crate::apppack::Reaped;
use std::fs;
use std::time::{Duration, SystemTime};

/// A store with records `a` (hit 4 h ago), `b` (3 h), `c` (2 h), each naming its own 10-byte blob and one they share.
fn three(name: &str, now: SystemTime) -> (Store, Vec<String>) {
    let s = store(name);
    let shared = s.land_bytes(b"shared----").expect("a blob");
    let mut own = Vec::new();
    for (key, hours) in [("a", 4), ("b", 3), ("c", 2)] {
        let blob = s
            .land_bytes(format!("blob of {key}-").as_bytes())
            .expect("a blob");
        s.put(&record(
            key,
            "1",
            0,
            vec![file("App", &blob, 10), file("Shared", &shared, 10)],
        ))
        .expect("put");
        age(&s.dir.join(KEYS).join(key.repeat(64)), now, hours * 3600);
        own.push(blob);
    }
    for blob in names(&s.dir.join(BLOBS)) {
        age(&s.blob(&blob), now, 5 * 3600);
    }
    (s, own)
}

const GRACE: Duration = Duration::from_secs(600);

#[test]
fn the_reaper_keeps_a_store_within_its_bound_untouched() {
    let now = SystemTime::now();
    let (s, _) = three("st-reap-within", now);
    // 4 blobs of 10 bytes and the input list no record here holds: 40 is exactly within.
    assert_eq!(s.reap(40, now, GRACE).expect("reaped"), Reaped::default());
    assert_eq!(
        (
            names(&s.dir.join(KEYS)).len(),
            names(&s.dir.join(BLOBS)).len()
        ),
        (3, 4)
    );
}

#[test]
fn the_reaper_evicts_by_last_hit_oldest_first_then_the_blobs_no_record_names() {
    let now = SystemTime::now();
    let (s, own) = three("st-reap-evict", now);
    // 30 bytes hold c (20) and b's own blob (10), the shared one counted once; a, the oldest hit, goes.
    assert_eq!(
        s.reap(30, now, GRACE).expect("reaped"),
        Reaped {
            keys: 1,
            blobs: 1,
            bytes: 10,
            skipped: 0
        }
    );
    assert_eq!(names(&s.dir.join(KEYS)), ["b".repeat(64), "c".repeat(64)]);
    assert!(!s.blob(&own[0]).exists() && s.blob(&own[1]).exists() && s.blob(&own[2]).exists());
    assert_eq!(
        s.reap(30, now, GRACE).expect("reaped again"),
        Reaped::default()
    );
    // A hit on b makes c the oldest.
    s.touch(&"b".repeat(64));
    assert_eq!(
        s.reap(20, now, GRACE).expect("reaped"),
        Reaped {
            keys: 1,
            blobs: 1,
            bytes: 10,
            skipped: 0
        }
    );
    assert_eq!(names(&s.dir.join(KEYS)), ["b".repeat(64)]);
    assert_eq!(s.reap(0, now, GRACE).expect("reaped"), Reaped::default()); // b is young
}

#[test]
fn the_reaper_never_takes_what_a_record_or_a_hit_in_flight_holds() {
    let now = SystemTime::now();
    let (s, own) = three("st-reap-young", now);
    // A record on its way: its blob landed (young, named by no record yet) and a file still in tmp/.
    let landing = s.land_bytes(b"landing").expect("a blob");
    fs::write(s.dir.join(TMP).join("9-9"), "half").expect("a temporary file");
    // A hit on its way: the oldest record was just touched.
    s.touch(&"a".repeat(64));
    assert_eq!(
        s.reap(0, now, GRACE).expect("reaped"),
        Reaped {
            keys: 2,
            blobs: 2,
            bytes: 20,
            skipped: 0
        }
    );
    assert_eq!(names(&s.dir.join(KEYS)), ["a".repeat(64)]);
    assert!(
        s.blob(&landing).exists()
            && s.blob(&own[0]).exists()
            && s.dir.join(TMP).join("9-9").exists()
    );
    // Exactly the grace later, both leftovers are old: the blob no record names and the temporary file go.
    let later = SystemTime::now() + GRACE;
    age(&s.dir.join(KEYS).join("a".repeat(64)), later, 0);
    let swept = s.reap(u64::MAX, later, GRACE).expect("reaped");
    assert_eq!(
        swept,
        Reaped {
            keys: 0,
            blobs: 1,
            bytes: 7,
            skipped: 0
        }
    );
    assert!(!s.blob(&landing).exists() && !s.dir.join(TMP).join("9-9").exists());
}

#[test]
fn the_reaper_deletes_an_old_torn_record_and_leaves_a_young_one() {
    let now = SystemTime::now();
    let s = store("st-reap-torn");
    for name in ["old", "young"] {
        fs::write(s.dir.join(KEYS).join(name), "torn").expect("a torn file");
    }
    age(&s.dir.join(KEYS).join("old"), now, 600);
    age(&s.dir.join(KEYS).join("young"), now, 599);
    assert_eq!(
        s.reap(u64::MAX, now, GRACE).expect("reaped"),
        Reaped {
            keys: 1,
            blobs: 0,
            bytes: 0,
            skipped: 0
        }
    );
    assert_eq!(names(&s.dir.join(KEYS)), ["young"]);
}

#[test]
fn the_reaper_counts_a_record_s_input_list_and_keeps_at_most_512_records() {
    let now = SystemTime::now();
    let s = store("st-reap-count");
    let inputs = s.land_bytes(&[b'i'; 100]).expect("the input list");
    age(&s.blob(&inputs), now, 7200);
    let mut with_inputs = record("a", "1", 0, vec![]);
    with_inputs.head.inputs = inputs.clone();
    s.put(&with_inputs).expect("put");
    age(&s.dir.join(KEYS).join("a".repeat(64)), now, 3600);
    assert_eq!(s.reap(100, now, GRACE).expect("reaped"), Reaped::default());
    assert_eq!(
        s.reap(99, now, GRACE).expect("reaped"),
        Reaped {
            keys: 1,
            blobs: 1,
            bytes: 100,
            skipped: 0
        }
    );
    // 513 records with no blobs: the bound on bytes holds them all, the bound on their count drops the oldest hit.
    for n in 0..513u64 {
        let key = format!("{n:064x}");
        let mut r = record("a", "1", 0, vec![]);
        r.head.key = key.clone();
        s.put(&r).expect("put");
        age(&s.dir.join(KEYS).join(&key), now, 3600 + n);
    }
    assert_eq!(
        s.reap(u64::MAX, now, GRACE).expect("reaped"),
        Reaped {
            keys: 1,
            blobs: 0,
            bytes: 0,
            skipped: 0
        }
    );
    assert!(!s.dir.join(KEYS).join(format!("{:064x}", 512)).exists());
    assert_eq!(names(&s.dir.join(KEYS)).len(), 512);
}

/// Nothing at the path is no deletion and no error; a path that cannot be asked what it is is an error.
#[test]
fn removing_nothing_is_no_deletion_and_a_path_that_cannot_be_asked_is_an_error() {
    use super::remove;
    let top = crate::tests::scratch("st-reap-remove");
    assert_eq!(remove(&top.join("none")).ok(), Some(false));
    fs::write(top.join("file"), "").expect("a file");
    assert!(remove(&top.join("file/under")).is_err());
    assert_eq!(remove(&top.join("file")).ok(), Some(true));
}

/// A blob that cannot be deleted is counted as skipped, and the pass ends well.
#[test]
fn an_entry_that_cannot_be_deleted_is_counted_and_passed_over() {
    use std::os::unix::fs::PermissionsExt;
    let now = SystemTime::now();
    let s = store("st-reap-skipped");
    let blob = s.land_bytes(b"no record names it").expect("a blob");
    age(&s.blob(&blob), now, 3600);
    let blobs = s.dir.join(BLOBS);
    fs::set_permissions(&blobs, fs::Permissions::from_mode(0o500)).expect("read-only");
    let reaped = s.reap(u64::MAX, now, GRACE);
    fs::set_permissions(&blobs, fs::Permissions::from_mode(0o700)).expect("writable");
    let reaped = reaped.expect("a pass");
    assert_eq!((reaped.skipped, reaped.blobs), (1, 0));
    assert!(s.blob(&blob).exists());
}

/// `reap_sparing` leaves this build's own aged snapshot, held key (with its blobs) and landed blobs
/// alone even at `max_bytes = 0`, while still reaping older unspared entries in every folder; it spares a torn regular
/// file under the build's key while reaping other aged torn records and any hostile directory planted at that key.
#[test]
fn the_reaper_spares_the_named_snapshot_key_and_blobs_while_reaping_older_entries() {
    use super::Spare;
    use std::collections::BTreeSet;
    use std::ffi::OsStr;

    let now = SystemTime::now();
    let (s, own) = three("st-reap-spare", now);
    let key_a = "a".repeat(64);
    let (snap_ours, snap_stale) = (
        s.dir.join(TMP).join("snap-ours"),
        s.dir.join(TMP).join("snap-stale"),
    );
    for dir in [&snap_ours, &snap_stale] {
        fs::create_dir_all(dir).expect("a snapshot folder");
        age(dir, now, 3600);
    }
    let landed_ours = s.land_bytes(b"ours").expect("our blob");
    let orphan_stale = s.land_bytes(b"orphan").expect("stale blob");
    age(&s.blob(&landed_ours), now, 3600);
    age(&s.blob(&orphan_stale), now, 3600);
    let spare = Spare {
        tmp: Some(OsStr::new("snap-ours")),
        key: Some(&key_a),
        blobs: BTreeSet::from([landed_ours.as_str()]),
    };
    assert_eq!(
        s.reap_sparing(0, now, GRACE, &spare).expect("reaped"),
        Reaped {
            keys: 2,
            blobs: 3,
            bytes: 26,
            skipped: 0,
        }
    );
    assert!(snap_ours.is_dir() && !snap_stale.exists());
    assert_eq!(names(&s.dir.join(KEYS)), std::slice::from_ref(&key_a));
    assert!(s.blob(&own[0]).exists() && !s.blob(&own[1]).exists() && !s.blob(&own[2]).exists());
    assert!(s.blob(&landed_ours).exists() && !s.blob(&orphan_stale).exists());

    let s2 = store("st-reap-spare-torn");
    for name in ["spared", "stale"] {
        let p = s2.dir.join(KEYS).join(name);
        fs::write(&p, "torn").expect("torn");
        age(&p, now, 3600);
    }
    let spare_torn = Spare {
        key: Some("spared"),
        ..Spare::default()
    };
    assert_eq!(
        s2.reap_sparing(u64::MAX, now, GRACE, &spare_torn)
            .expect("reaped"),
        Reaped {
            keys: 1,
            blobs: 0,
            bytes: 0,
            skipped: 0,
        }
    );
    assert_eq!(names(&s2.dir.join(KEYS)), ["spared"]);

    let s3 = store("st-reap-spare-hostile-dir");
    let hostile_dir = s3.dir.join(KEYS).join("hostile-dir");
    fs::create_dir(&hostile_dir).expect("hostile dir");
    age(&hostile_dir, now, 3600);
    let spare_dir = Spare {
        key: Some("hostile-dir"),
        ..Spare::default()
    };
    assert_eq!(
        s3.reap_sparing(u64::MAX, now, GRACE, &spare_dir)
            .expect("reaped"),
        Reaped {
            keys: 1,
            blobs: 0,
            bytes: 0,
            skipped: 0,
        }
    );
    assert!(!hostile_dir.exists());
}
