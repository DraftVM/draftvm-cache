//! The flight's lock between threads (each `enter` opens the file anew, so two threads contend as two processes do)
//! and between two processes: this test binary run again as the holder.
use super::*;
use crate::tests::scratch;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};

/// A wait no test's verdict hangs on: it only bounds a test that would otherwise never end.
const LONG: Duration = Duration::from_secs(60);
/// A wait that must run out: the holder keeps the lock for the whole of it, by construction.
const SHORT: Duration = Duration::from_millis(60);
const KEY: &str = "5f2a";

/// `apps/locks` in a fresh folder, as `AppPacks::open` leaves it.
fn locks(name: &str) -> PathBuf {
    let locks = scratch(name).join("apps/locks");
    fs::create_dir_all(&locks).unwrap();
    locks
}

#[test]
fn a_key_in_flight_is_entered_by_one_build_at_a_time() {
    let locks = locks("flight-one");
    let first = enter(&locks, KEY, SHORT)
        .unwrap()
        .expect("nothing holds it");
    assert!(locks.join("5f2a.lock").is_file());
    assert!(enter(&locks, KEY, SHORT).unwrap().is_none(), "held");
    assert!(
        enter(&locks, KEY, Duration::ZERO).unwrap().is_none(),
        "held, no wait"
    );
    // Another key's flight is its own.
    assert!(enter(&locks, "77", Duration::ZERO).unwrap().is_some());
    drop(first);
    assert!(
        !locks.join("5f2a.lock").exists(),
        "a flight that ends leaves no file"
    );
    assert!(enter(&locks, KEY, Duration::ZERO).unwrap().is_some());
}

/// The waiter gets the flight when the holder ends, and not before: `released` is set before the drop.
#[test]
fn a_waiting_build_enters_when_the_first_ends() {
    let locks = locks("flight-wait");
    let first = enter(&locks, KEY, SHORT).unwrap().unwrap();
    let released = Arc::new(AtomicBool::new(false));
    let (trying, tried) = std::sync::mpsc::channel();
    let waiter = {
        let (locks, released) = (locks.clone(), released.clone());
        thread::spawn(move || {
            trying.send(()).unwrap();
            let got = enter(&locks, KEY, LONG).unwrap();
            (got.is_some(), released.load(Ordering::SeqCst))
        })
    };
    tried.recv().unwrap();
    released.store(true, Ordering::SeqCst);
    drop(first);
    assert_eq!(waiter.join().unwrap(), (true, true));
}

/// The build takes a while, so a lock that excluded nobody would let a second one start inside it.
#[test]
fn a_burst_builds_once() {
    const LANES: usize = 8;
    let root = scratch("flight-burst");
    let (locks, pack) = (root.clone(), root.join("pack"));
    let builds = Arc::new(AtomicUsize::new(0));
    let missed = Arc::new(Barrier::new(LANES));
    let lanes: Vec<_> = (0..LANES)
        .map(|_| {
            let (locks, pack, builds, missed) =
                (locks.clone(), pack.clone(), builds.clone(), missed.clone());
            thread::spawn(move || {
                assert!(!pack.exists());
                missed.wait();
                let flight = enter(&locks, KEY, LONG)
                    .unwrap()
                    .expect("the wait is longer than every build");
                if !pack.exists() {
                    builds.fetch_add(1, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(100));
                    fs::write(&pack, b"product").unwrap();
                }
                drop(flight);
                pack.exists()
            })
        })
        .collect();
    for lane in lanes {
        assert!(lane.join().unwrap(), "every lane ends with the pack");
    }
    assert_eq!(builds.load(Ordering::SeqCst), 1);
}

/// Past the wait each build goes on without the lock, and the holder's flight is untouched by it.
#[test]
fn a_build_that_outlasts_the_wait_is_not_waited_for() {
    let locks = locks("flight-timeout");
    let slow = enter(&locks, KEY, SHORT).unwrap().unwrap();
    let t0 = Instant::now();
    assert!(enter(&locks, KEY, SHORT).unwrap().is_none());
    assert!(t0.elapsed() >= SHORT, "it waited the whole wait first");
    assert!(locks.join("5f2a.lock").is_file(), "the holder's file stays");
    drop(slow);
}

/// A waiter can lock the file a holder has just removed. That lock excludes nobody, so it is no flight: the next
/// build to open the path locks another file.
#[test]
fn a_lock_on_a_file_its_holder_removed_is_no_flight() {
    let path = locks("flight-removed").join("5f2a.lock");
    let open = || File::create(&path).unwrap();
    // The waiter opened the file; the holder removed it and left; the waiter's lock then succeeds.
    let waiters = open();
    fs::remove_file(&path).unwrap();
    waiters.try_lock().unwrap();
    assert!(held(waiters, &path).is_none(), "removed");
    // The same, and a third build has made the path's file anew: its lock is the path's.
    let waiters = open();
    fs::remove_file(&path).unwrap();
    let third = open();
    waiters.try_lock().unwrap();
    assert!(held(waiters, &path).is_none(), "replaced");
    third.try_lock().unwrap();
    let flight = held(third, &path).expect("the path names it");
    assert!(
        lock(&path, SHORT).unwrap().is_none(),
        "and it holds the path"
    );
    drop(flight);
    assert!(!path.exists());
}

#[test]
fn a_path_names_its_file_until_it_is_removed_or_replaced() {
    let path = scratch("flight-same").join("k.lock");
    let file = File::create(&path).unwrap();
    assert!(same_file(&file, &path));
    fs::remove_file(&path).unwrap();
    assert!(!same_file(&file, &path), "removed");
    // A new file at the path while the old one is still open cannot reuse its inode.
    File::create(&path).unwrap();
    assert!(!same_file(&file, &path), "replaced");
}

/// A lock that cannot be made is an error, never a flight.
#[test]
fn a_lock_that_cannot_be_made_is_an_error() {
    let root = scratch("flight-error");
    fs::write(root.join("file"), b"").unwrap();
    assert!(
        enter(&root.join("file"), KEY, Duration::ZERO).is_err(),
        "the folder is a file"
    );
    assert!(
        enter(&root.join("none"), KEY, Duration::ZERO).is_err(),
        "no folder"
    );
}

/// The variable that makes this binary the holder: the locks folder, then the holder's way out, `kill` or `release`.
const HOLD: &str = "DRAFTVM_TEST_FLIGHT_HOLD";

/// The holder's process: enters `KEY`, says so with the file `held`, and keeps the flight until the file `go` appears
/// (it then ends its flight and exits) or it is killed. True in the holder, whose test then returns.
fn holding() -> bool {
    let Some(locks) = std::env::var_os(HOLD) else {
        return false;
    };
    let locks = PathBuf::from(locks);
    let flight = enter(&locks, KEY, Duration::ZERO)
        .unwrap()
        .expect("the holder is first");
    fs::write(locks.join("held"), b"").unwrap();
    let until = Instant::now() + LONG;
    while !locks.join("go").exists() && Instant::now() < until {
        thread::sleep(Duration::from_millis(5));
    }
    drop(flight);
    true
}

/// This binary again, running only the test `name`, as the holder of `KEY` under `locks`; returns once it holds.
fn holder(name: &str, locks: &Path) -> std::process::Child {
    let child = crate::one_spawn::spawn(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name])
            .env(HOLD, locks)
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .unwrap();
    let until = Instant::now() + LONG;
    while !locks.join("held").exists() {
        assert!(Instant::now() < until, "the holder never entered");
        thread::sleep(Duration::from_millis(5));
    }
    child
}

/// Two processes: the second waits for the first's build and enters when it ends.
#[test]
fn another_processs_flight_is_waited_for_until_it_ends() {
    if holding() {
        return;
    }
    let locks = locks("flight-process");
    let mut first = holder(
        "apppack::flight::tests::another_processs_flight_is_waited_for_until_it_ends",
        &locks,
    );
    assert!(
        enter(&locks, KEY, SHORT).unwrap().is_none(),
        "another process holds it"
    );
    fs::write(locks.join("go"), b"").unwrap();
    assert!(enter(&locks, KEY, LONG).unwrap().is_some());
    assert!(first.wait().unwrap().success());
}

/// Two processes: a holder killed mid-build leaves no lock. Its file stays, empty and unlocked, and goes with the
/// next flight.
#[test]
fn a_killed_holders_lock_dies_with_it() {
    if holding() {
        return;
    }
    let locks = locks("flight-killed");
    let mut first = holder(
        "apppack::flight::tests::a_killed_holders_lock_dies_with_it",
        &locks,
    );
    assert!(
        enter(&locks, KEY, SHORT).unwrap().is_none(),
        "another process holds it"
    );
    first.kill().unwrap();
    first.wait().unwrap();
    assert!(
        locks.join("5f2a.lock").is_file(),
        "the dead holder removed nothing"
    );
    let next = enter(&locks, KEY, LONG)
        .unwrap()
        .expect("the kernel dropped the dead holder's lock");
    drop(next);
    assert!(!locks.join("5f2a.lock").exists());
}

/// A lock on an open file another descriptor holds is not taken by the deadline, and is once the other lets go,
/// waited for, as a child another test forks holds a copy of the descriptor until it execs; where no lock can be
/// taken, a FIFO's on macOS (`flock` says `ENOTSUP` there), it counts as taken, where a refusal read as held would
/// leave every file there for good. On Linux `flock` takes a FIFO's lock, so that half passes either way there and
/// only a Mac's run tells.
#[test]
fn a_held_lock_is_not_taken_by_the_deadline_and_a_refused_one_counts_as_taken() {
    use std::os::unix::fs::OpenOptionsExt;
    let d = scratch("flight-locked-by");
    let path = d.join("Kit.h");
    fs::write(&path, "#define KIT 1\n").unwrap();
    let holder = File::open(&path).unwrap();
    holder.lock().unwrap();
    let waiter = File::open(&path).unwrap();
    assert!(!locked_by(
        &waiter,
        Instant::now() + Duration::from_millis(100)
    ));
    drop(holder);
    assert!(locked_by(&waiter, Instant::now() + Duration::from_secs(10)));
    let fifo = d.join("fifo");
    crate::tests::sys::mkfifo(&fifo);
    let reader = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    assert!(locked_by(&reader, Instant::now()));
}

/// `try_lock_existing` never creates a missing lock file, skips held locks and hostile symlinks/FIFOs/directories
/// without blocking, and takes and removes an unlocked regular leftover (`leftovers::sweep`).
#[test]
fn try_lock_existing_never_creates_a_missing_file_and_takes_only_a_free_leftover() {
    use std::os::unix::fs::symlink;
    let locks = locks("flight-existing");
    let path = locks.join("dead.lock");
    assert!(try_lock_existing(&path).unwrap().is_none());
    assert!(!path.exists(), "missing lock file was created");
    let held = lock(&path, Duration::ZERO).unwrap().expect("held");
    assert!(try_lock_existing(&path).unwrap().is_none(), "held");
    assert!(path.exists());
    drop(held);
    assert!(!path.exists());
    assert!(try_lock_existing(&path).unwrap().is_none());
    assert!(!path.exists(), "removed lock file was recreated");
    let target = locks.join("outside.txt");
    fs::write(&target, "keep").unwrap();
    let link = locks.join("link.lock");
    symlink(&target, &link).unwrap();
    assert!(try_lock_existing(&link).unwrap().is_none(), "symlink");
    assert!(target.exists() && fs::symlink_metadata(&link).is_ok());
    let fifo = locks.join("fifo.lock");
    crate::tests::sys::mkfifo(&fifo);
    assert!(try_lock_existing(&fifo).unwrap().is_none(), "fifo");
    let dir = locks.join("dir.lock");
    fs::create_dir(&dir).unwrap();
    assert!(try_lock_existing(&dir).unwrap().is_none(), "dir");
    fs::write(&path, "").unwrap();
    assert!(try_lock_existing(&path).unwrap().is_some(), "dead leftover");
    assert!(!path.exists(), "leftover lock was removed on drop");
}
