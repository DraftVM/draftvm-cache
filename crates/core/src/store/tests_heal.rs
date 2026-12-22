//! A held value whose blobs are not all held is replaced by the next put of its key, as a torn one is: alone, by an
//! import, and against the races `put.rs`' module doc names, each replayed with a planted pause as in
//! `tests_races.rs`. Each test fails on the code before it, where first writer wins kept such a value for good.

use super::tests::scratch;
use super::tests_races::hold;
use super::*;
use crate::tests::naming;
use std::collections::BTreeSet;
use std::sync::Arc;

const KEY: [u8; 65] = [3; 65];

/// Answers the store, the gone blob and another blob held.
fn gone_blob(name: &str) -> (PathBuf, Arc<Store>, Id, Id) {
    let d = scratch(name);
    let s = Store::open(&d).unwrap().0;
    let gone = s.save(b"the first build's artifact").unwrap();
    assert_eq!(s.put_value(&KEY, &naming(&[gone])).unwrap(), Put::New);
    drop(s);
    fs::remove_file(d.join(BLOBS).join(hex(&gone))).unwrap();
    let s = Arc::new(Store::open(&d).unwrap().0);
    assert!(!s.has_blob(&gone) && s.index().keys.contains(KEY.as_slice()));
    let other = s.save(b"a later build's artifact").unwrap();
    (d, s, gone, other)
}

#[test]
fn a_put_replaces_a_held_value_whose_blob_is_gone() {
    let (_d, s, gone, other) = gone_blob("heal-put");
    assert_eq!(s.get_value_checked(&KEY).unwrap().found, None, "a miss");
    assert_eq!(s.put_value(&KEY, &naming(&[other])).unwrap(), Put::New);
    assert_eq!(
        s.get_value_checked(&KEY).unwrap().found,
        Some(naming(&[other])),
        "a hit again"
    );
    assert_eq!(
        s.put_value(&KEY, &naming(&[gone])).unwrap(),
        Put::Dropped,
        "the new value's blobs are held: first writer wins again"
    );
}

/// A put found the held value naming a blob not held, and a Save brings that blob back before the put takes
/// `replacing`: the put reads the value again under it and keeps it, a hit again, rather than overwriting a value whose
/// blobs are all held.
#[test]
fn a_put_keeps_a_held_value_whose_blob_a_save_brought_back_before_its_lock() {
    let (_d, s, gone, other) = gone_blob("heal-save-back");
    let (reached, go) = hold(&s, pause::PUT_REPLACING);
    let putting = {
        let s = s.clone();
        std::thread::spawn(move || s.put_value(&KEY, &naming(&[other])).unwrap())
    };
    reached.wait();
    assert_eq!(s.save(b"the first build's artifact").unwrap(), gone);
    go.send(()).unwrap();
    assert_eq!(putting.join().unwrap(), Put::Dropped);
    assert_eq!(
        s.get_value_checked(&KEY).unwrap().found,
        Some(naming(&[gone]))
    );
}

/// After the eviction took a blob out of the index and scanned the keys naming it, a put replaces the value naming it,
/// whole, with one naming another blob: the eviction reads the value again before it drops it, and keeps the put's
/// value. The reaper's pass is this eviction (`service::reap`).
#[test]
fn an_eviction_keeps_a_value_put_over_one_naming_its_blob() {
    let d = scratch("heal-evict");
    let s = Arc::new(Store::open(&d).unwrap().0);
    let (old, other) = (
        s.save(b"an old module").unwrap(),
        s.save(b"another").unwrap(),
    );
    assert_eq!(s.put_value(&KEY, &naming(&[old])).unwrap(), Put::New);
    let (reached, go) = hold(&s, pause::EVICT_SCANNED);
    let evicting = {
        let s = s.clone();
        std::thread::spawn(move || s.evict(&BTreeSet::from([old])).unwrap())
    };
    reached.wait();
    assert_eq!(s.put_value(&KEY, &naming(&[other])).unwrap(), Put::New);
    go.send(()).unwrap();
    assert_eq!(
        evicting.join().unwrap(),
        Evicted {
            blobs: 1,
            bytes: 13,
            keys: 0
        }
    );
    assert_eq!(
        s.get_value_checked(&KEY).unwrap().found,
        Some(naming(&[other]))
    );
}

/// A put lands a new value naming a blob not held and, before it refuses it, a second put replaces that value, whole
/// but naming a blob not held, with one whose blobs are: the refusal deletes only its own bytes, so the second put's
/// value stays.
#[test]
fn a_refusal_never_deletes_the_value_a_put_landed_over_its_own() {
    let d = scratch("heal-refused");
    let s = Arc::new(Store::open(&d).unwrap().0);
    let held = s.save(b"held").unwrap();
    let (reached, go) = hold(&s, pause::PUT_UNHELD);
    let first = {
        let s = s.clone();
        std::thread::spawn(move || s.put_value(&KEY, &naming(&[[9; 32]])).unwrap())
    };
    reached.wait();
    assert_eq!(s.put_value(&KEY, &naming(&[held])).unwrap(), Put::New);
    go.send(()).unwrap();
    assert_eq!(first.join().unwrap(), Put::Refused);
    assert_eq!(
        s.get_value_checked(&KEY).unwrap().found,
        Some(naming(&[held]))
    );
}

/// A put found its key new and has not landed its value; a second put of the key, naming a blob not held, lands, is
/// refused and deletes its value; the first then lands.
#[test]
fn a_refused_put_beside_a_new_keys_put_leaves_it_its_value() {
    let d = scratch("heal-refused-beside");
    let s = Arc::new(Store::open(&d).unwrap().0);
    let held = s.save(b"held").unwrap();
    let (reached, go) = hold(&s, pause::PUT_NEW);
    let first = {
        let s = s.clone();
        std::thread::spawn(move || s.put_value(&KEY, &naming(&[held])).unwrap())
    };
    reached.wait();
    assert_eq!(
        s.put_value(&KEY, &naming(&[[9; 32]])).unwrap(),
        Put::Refused
    );
    go.send(()).unwrap();
    assert_eq!(first.join().unwrap(), Put::New);
    assert_eq!(
        s.get_value_checked(&KEY).unwrap().found,
        Some(naming(&[held]))
    );
}

/// Two puts over a value whose blob is gone: the first read it again under `replacing` and has not replaced it; the
/// second waits for the lock, then finds the first's value, which stays, and drops its own, rather than removing the
/// first's and landing over it (first writer wins). Absence for 300 ms can only pass early on a slow host.
#[test]
fn a_second_replacing_put_waits_for_the_first_and_drops_its_value() {
    let (_d, s, _, first) = gone_blob("heal-replace-lock");
    let second = s.save(b"a third build's artifact").unwrap();
    let (reached, go) = hold(&s, pause::PUT_REPLACE_LOCKED);
    let replacing = {
        let s = s.clone();
        std::thread::spawn(move || s.put_value(&KEY, &naming(&[first])).unwrap())
    };
    reached.wait();
    let waiting = {
        let s = s.clone();
        std::thread::spawn(move || s.put_value(&KEY, &naming(&[second])).unwrap())
    };
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        !waiting.is_finished(),
        "the second put did not wait for the first's replace"
    );
    go.send(()).unwrap();
    assert_eq!(replacing.join().unwrap(), Put::New);
    assert_eq!(waiting.join().unwrap(), Put::Dropped);
    assert_eq!(
        s.get_value_checked(&KEY).unwrap().found,
        Some(naming(&[first]))
    );
}
