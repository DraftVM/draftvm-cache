//! Each test fails on the code before its fix. The eviction's races are in `tests_evict.rs`.

use super::tests::scratch;
use super::*;
use crate::tests::naming;
use std::collections::BTreeSet;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Plants a pause at `point`: `Reached::wait` returns once it is reached, the sender lets it go on.
pub(crate) fn hold(s: &Store, point: &'static str) -> (Reached, Sender<()>) {
    let (reached, heard) = channel();
    let (go, wait) = channel::<()>();
    s.plant_pause(
        point,
        Box::new(move || {
            let _ = reached.send(());
            let _ = wait.recv(); // ends too when the test drops its sender, failing or not
        }),
    );
    (Reached(heard, point), go)
}

/// A planted pause's signal and its point's name.
pub(crate) struct Reached(Receiver<()>, &'static str);

impl Reached {
    /// Returns once the pause is reached; a pause never reached fails the test within ten seconds, naming its point,
    /// rather than hanging it.
    pub(crate) fn wait(&self) {
        self.0
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("the pause at {:?} was never reached", self.1));
    }
}

/// A store holding a blob whose file was torn after it landed, and a key naming it, reopened: listed unverified.
pub(super) fn torn_blob(name: &str) -> (PathBuf, Arc<Store>, Id) {
    let d = scratch(name);
    let s = Store::open(&d).unwrap().0;
    let bad = s.save(b"bad blob").unwrap();
    s.put_value(&[1; 65], &naming(&[bad])).unwrap();
    drop(s);
    fs::write(d.join("blobs").join(hex(&bad)), b"torn").unwrap();
    (d.clone(), Arc::new(Store::open(&d).unwrap().0), bad)
}

/// Two Loads of one bad blob right after a start (clang processes asking for one PCH): the second forgets it while the
/// first holds its view of the index; the first must still hash, never serve the bytes unchecked.
#[test]
fn two_loads_of_one_bad_blob_never_serve_its_bytes() {
    let (_d, s, bad) = torn_blob("race-two-loads");
    let (reached, go) = hold(&s, pause::LOAD_CHECKED);
    let first = {
        let s = s.clone();
        std::thread::spawn(move || s.load_checked(&bad).unwrap())
    };
    reached.wait();
    assert_eq!(s.load_checked(&bad).unwrap().bad, vec![bad]);
    go.send(()).unwrap();
    assert_eq!(first.join().unwrap().found, None, "unverified bytes served");
}

/// A Load whose hash failed while a Save was landing the blob's right bytes: it looks again under `replacing` and
/// serves them, rather than taking a good blob out of the index.
#[test]
fn a_load_that_failed_as_a_save_landed_the_right_bytes_serves_them() {
    let (_d, s, bad) = torn_blob("race-load-save");
    let (reached, go) = hold(&s, pause::LOAD_FAILED);
    let loading = {
        let s = s.clone();
        std::thread::spawn(move || s.load_checked(&bad).unwrap())
    };
    reached.wait();
    assert_eq!(s.save(b"bad blob").unwrap(), bad);
    go.send(()).unwrap();
    assert_eq!(loading.join().unwrap().found, Some(b"bad blob".to_vec()));
    assert!(s.has_blob(&bad), "the good blob stays in the index");
}

/// A Load finds the blob's file gone (deleted while the index held it), and a Save lands the right bytes, a new file
/// without `replacing`, between the Load's second read and its taking the id out of the index. The blob the Save
/// landed stays indexed, rather than staying on disk unserved until the next Save of it, out of the reaper's sight.
#[test]
fn a_load_that_found_its_blob_gone_keeps_one_a_save_landed_since() {
    let d = scratch("race-load-gone");
    let s = Store::open(&d).unwrap().0;
    let id = s.save(b"blob").unwrap();
    drop(s);
    let s = Arc::new(Store::open(&d).unwrap().0);
    fs::remove_file(d.join("blobs").join(hex(&id))).unwrap();
    let (reached, go) = hold(&s, pause::LOAD_GONE);
    let loading = {
        let s = s.clone();
        std::thread::spawn(move || s.load_checked(&id).unwrap())
    };
    reached.wait();
    assert_eq!(s.save(b"blob").unwrap(), id);
    go.send(()).unwrap();
    assert_eq!(loading.join().unwrap(), Checked::default(), "it found none");
    assert!(s.has_blob(&id), "the Save's blob left the index");
    assert_eq!(s.load(&id).unwrap(), Some(b"blob".to_vec()));
    assert_eq!(s.blob_bytes(), 4);
}

/// A put whose blob was out of the index at its check (an eviction had taken it), and a Save brings the blob back
/// before the put deletes its value, while a second lane's put of the same bytes answers Same: the first put keeps the
/// value and answers New, rather than deleting a value whose blobs are all held and that the second was told is stored.
#[test]
fn a_put_refused_while_a_save_brings_its_blob_back_keeps_its_value() {
    let d = scratch("race-refuse-save");
    let s = Arc::new(Store::open(&d).unwrap().0);
    let b = s.save(b"a module").unwrap();
    s.evict(&BTreeSet::from([b])).unwrap();
    let (reached, go) = hold(&s, pause::PUT_UNHELD);
    let putting = {
        let s = s.clone();
        std::thread::spawn(move || s.put_value(&[7; 65], &naming(&[b])).unwrap())
    };
    reached.wait();
    assert_eq!(s.save(b"a module").unwrap(), b);
    assert_eq!(s.put_value(&[7; 65], &naming(&[b])).unwrap(), Put::Same);
    go.send(()).unwrap();
    assert_eq!(putting.join().unwrap(), Put::New);
    assert_eq!(
        s.get_value_checked(&[7; 65]).unwrap().found,
        Some(naming(&[b]))
    );
}

/// A refused put's second check found its blob still not held, and a Save then lands the blob as a new file, outside
/// `replacing`, before the refusal drops the value: the put tries once more and lands it, so a
/// put whose blobs arrived is never lost.
#[test]
fn a_put_whose_blob_lands_during_its_refusal_lands_once_more() {
    let d = scratch("race-refuse-retry");
    let s = Arc::new(Store::open(&d).unwrap().0);
    let b = s.save(b"a module").unwrap();
    s.evict(&BTreeSet::from([b])).unwrap();
    let (reached, go) = hold(&s, pause::PUT_REFUSING);
    let putting = {
        let s = s.clone();
        std::thread::spawn(move || s.put_value(&[7; 65], &naming(&[b])).unwrap())
    };
    reached.wait();
    assert_eq!(
        s.save(b"a module").unwrap(),
        b,
        "a new file: no `replacing`"
    );
    go.send(()).unwrap();
    assert_eq!(putting.join().unwrap(), Put::New);
    assert_eq!(
        s.get_value_checked(&[7; 65]).unwrap().found,
        Some(naming(&[b]))
    );
}

/// A put whose value names a blob not held, and which is torn (a field outside the value's map: not a whole `Value`),
/// while a second put of the key replaces it with a whole value before the first refuses: the refusal leaves the whole
/// value, deleting only its own bytes.
#[test]
fn a_refusal_never_deletes_a_whole_value_another_put_landed_over_its_own() {
    let d = scratch("race-refuse-replaced");
    let s = Arc::new(Store::open(&d).unwrap().0);
    let held = s.save(b"held").unwrap();
    let torn: Vec<u8> = [&[0x2a, 32][..], &[9; 32]].concat(); // field 5, 32 bytes: named, never decoded as an entry
    let (reached, go) = hold(&s, pause::PUT_UNHELD);
    let first = {
        let s = s.clone();
        let torn = torn.clone();
        std::thread::spawn(move || s.put_value(&[8; 65], &torn).unwrap())
    };
    reached.wait();
    assert_eq!(s.put_value(&[8; 65], &naming(&[held])).unwrap(), Put::New);
    go.send(()).unwrap();
    assert_eq!(first.join().unwrap(), Put::Refused);
    assert_eq!(s.get_value(&[8; 65]).unwrap(), Some(naming(&[held])));
}

/// Two puts of one key, the first about to land its value while the second lands, then the first's value
/// cannot land (a full disk): the second's value stays.
#[test]
fn a_put_that_cannot_land_leaves_another_puts_value() {
    let d = scratch("race-nospace-shared");
    let s = Arc::new(Store::open(&d).unwrap().0);
    let (reached, go) = hold(&s, pause::PUT_NEW);
    let first = {
        let s = s.clone();
        std::thread::spawn(move || s.put_value(&[9; 65], &naming(&[])).map_err(|e| e.kind()))
    };
    reached.wait();
    let whole = crate::tests::naming(&[s.save(b"held").unwrap()]);
    assert_eq!(s.put_value(&[9; 65], &whole).unwrap(), Put::New);
    s.fail_next_write(Fault::NoSpace { after: 1 });
    go.send(()).unwrap();
    assert!(
        first.join().unwrap().is_err(),
        "the first put's write failed"
    );
    assert_eq!(s.get_value(&[9; 65]).unwrap(), Some(whole));
}

/// The plugin rebuilds a job whose blob was bad and Saves its right bytes while `finish` scans the keys: the Save lands
/// at once, never behind the scan, and `finish` then keeps the blob and the key naming it.
#[test]
fn a_save_during_finish_lands_at_once_and_is_kept() {
    let (_d, s, bad) = torn_blob("race-finish");
    assert_eq!(s.load_checked(&bad).unwrap().bad, vec![bad]);
    let (reached, go) = hold(&s, pause::FINISH_SCANNED);
    let finishing = {
        let s = s.clone();
        std::thread::spawn(move || s.finish(&BTreeSet::from([bad]), &BTreeSet::new()).unwrap())
    };
    reached.wait();
    let t0 = Instant::now();
    assert_eq!(s.save(b"bad blob").unwrap(), bad);
    assert!(
        t0.elapsed() < Duration::from_millis(500),
        "the Save waited {:?}",
        t0.elapsed()
    );
    go.send(()).unwrap();
    assert_eq!(
        finishing.join().unwrap(),
        vec![],
        "the right bytes and their key kept"
    );
    assert_eq!(s.load(&bad).unwrap(), Some(b"bad blob".to_vec()));
    assert_eq!(
        s.get_value_checked(&[1; 65]).unwrap().found,
        Some(naming(&[bad]))
    );
}

/// After `finish` scanned the keys naming a bad blob, a put replaces a torn value naming it with a whole one naming
/// another: `finish` reads the value again before it drops it, and keeps the whole value.
#[test]
fn finish_keeps_a_whole_value_put_over_a_torn_one_after_its_scan() {
    let d = scratch("race-finish-replaced");
    let s = Store::open(&d).unwrap().0;
    let bad = s.save(b"bad blob").unwrap();
    let other = s.save(b"another").unwrap();
    s.put_value(&[6; 65], &[&[0x2a, 32][..], &bad].concat())
        .unwrap();
    drop(s);
    fs::write(d.join("blobs").join(hex(&bad)), b"torn").unwrap();
    let s = Arc::new(Store::open(&d).unwrap().0);
    assert_eq!(s.load_checked(&bad).unwrap().bad, vec![bad]);
    let (reached, go) = hold(&s, pause::FINISH_SCANNED);
    let finishing = {
        let s = s.clone();
        std::thread::spawn(move || s.finish(&BTreeSet::from([bad]), &BTreeSet::new()).unwrap())
    };
    reached.wait();
    assert_eq!(s.put_value(&[6; 65], &naming(&[other])).unwrap(), Put::New);
    go.send(()).unwrap();
    let dropped = finishing.join().unwrap();
    assert_eq!(dropped.len(), 1, "the bad blob alone: {dropped:?}");
    assert_eq!(s.get_value(&[6; 65]).unwrap(), Some(naming(&[other])));
}

/// Two puts over one torn value: the second replaces it while the first holds the torn bytes it read; the first must
/// not overwrite the second's whole value (first writer wins).
#[test]
fn two_puts_over_a_torn_value_keep_the_first_whole_one() {
    let d = scratch("race-torn-puts");
    let s = Store::open(&d).unwrap().0;
    let (a, b) = (s.save(b"a").unwrap(), s.save(b"b").unwrap());
    s.put_value(&[4; 65], &naming(&[a])).unwrap();
    drop(s);
    fs::write(d.join("keys").join(hex(&[4; 65])), b"").unwrap();
    let s = Arc::new(Store::open(&d).unwrap().0);
    let (reached, go) = hold(&s, pause::PUT_HELD);
    let first = {
        let s = s.clone();
        std::thread::spawn(move || s.put_value(&[4; 65], &naming(&[a])).unwrap())
    };
    reached.wait();
    assert_eq!(s.put_value(&[4; 65], &naming(&[b])).unwrap(), Put::New);
    go.send(()).unwrap();
    assert_eq!(first.join().unwrap(), Put::Dropped);
    assert_eq!(s.get_value(&[4; 65]).unwrap(), Some(naming(&[b])));
}

/// A GetValue reads a torn value, a put replaces it with a whole one, then `finish` runs: the whole value is kept.
#[test]
fn a_torn_value_replaced_before_its_finish_is_kept() {
    let d = scratch("race-torn-get");
    let s = Store::open(&d).unwrap().0;
    let a = s.save(b"a").unwrap();
    s.put_value(&[5; 65], &naming(&[a])).unwrap();
    drop(s);
    fs::write(d.join("keys").join(hex(&[5; 65])), b"").unwrap();
    let s = Store::open(&d).unwrap().0;
    assert_eq!(
        s.get_value_checked(&[5; 65]).unwrap().torn,
        vec![[5; 65].to_vec()]
    );
    assert_eq!(s.put_value(&[5; 65], &naming(&[a])).unwrap(), Put::New);
    assert_eq!(
        s.finish(&BTreeSet::new(), &BTreeSet::from([[5; 65].to_vec()]))
            .unwrap(),
        vec![]
    );
    assert_eq!(
        s.get_value_checked(&[5; 65]).unwrap().found,
        Some(naming(&[a]))
    );
}

pub(super) fn files_in(dir: &Path) -> usize {
    fs::read_dir(dir).map(|r| r.count()).unwrap_or(0)
}
