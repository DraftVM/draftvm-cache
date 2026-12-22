//! Where the runner may set a file's time (`touch`): under the checkout only, by its own path or through a link, a
//! file sharing its inode only once it is its own, never writing through a link at the copy's name, its locks' one
//! wait, and in a later whole second; what races it, `races`.

use super::*;
use crate::apppack::testrepo::{file, modified, set_modified, HOUR};
use crate::tests::scratch;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

mod races;

/// Only the checkout's own files get a new time: a file elsewhere, a package store's or another checkout's, which
/// other builds read too, keeps its time and is named, read by its own path or through a link in the checkout (pnpm's
/// layout, CocoaPods' header links), as is a file of the checkout's folder a link leads out of it to.
#[test]
fn a_file_whose_real_path_is_outside_the_checkout_keeps_its_time_and_is_named() {
    let d = scratch("touch-outside").canonicalize().unwrap();
    let (ws, store) = (d.join("ws"), d.join("store"));
    let an_hour_ago = SystemTime::now() - HOUR;
    let own = file(&ws.join("ios/App/Own.h"), "#define OWN 1\n");
    let away = file(&store.join("Away.h"), "#define AWAY 1\n");
    let also = file(&store.join("Also.h"), "#define ALSO 1\n");
    let linked = file(&store.join("pkg/Linked.h"), "#define LINKED 1\n");
    for f in [&own, &away, &linked] {
        set_modified(f, an_hour_ago);
    }
    let link = ws.join("ios/Pods/Headers/Linked.h");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&linked, &link).unwrap();
    let inode = fs::metadata(&own).unwrap().ino();
    let left = touch(
        &[own.clone(), away.clone(), link.clone(), also.clone()],
        Some(&ws),
    );
    assert!(modified(&own) > an_hour_ago + HOUR / 2);
    assert_eq!(
        fs::metadata(&own).unwrap().ino(),
        inode,
        "a file of one link keeps its inode"
    );
    assert_eq!(modified(&away), an_hour_ago);
    assert_eq!(modified(&linked), an_hour_ago);
    assert_eq!(left.outside, [away.clone(), link.clone(), also]);
    let line = format!(
        "the modification time of {} (and 2 more files) was left as it was: each is outside the checkout {} (a \
         package store's, another checkout's or the system's file, which other builds read too): the next run may not \
         compile again what read it",
        away.display(),
        ws.display()
    );
    assert_eq!(left.lines(), [line]);
}

/// A file of the checkout that shares its file with another name, a package store's hard link, is made its own first:
/// cloned beside itself, its mode kept, the clone renamed over it, then its time set, so the store's name keeps its
/// time and nothing is left beside it; when no copy can be made there (its folder not writable), it keeps its time,
/// the store's too, and is named.
#[test]
fn a_file_sharing_its_inode_is_made_its_own_before_its_time_moves_or_is_left_and_named() {
    let d = scratch("touch-shared").canonicalize().unwrap();
    let (ws, store) = (d.join("ws"), d.join("store"));
    let an_hour_ago = SystemTime::now() - HOUR;
    let stored = file(&store.join("Kit.h"), "#define KIT 2\n");
    let held = file(&store.join("Lock.h"), "#define LOCK 2\n");
    fs::set_permissions(&stored, fs::Permissions::from_mode(0o444)).unwrap();
    for f in [&stored, &held] {
        set_modified(f, an_hour_ago);
    }
    let (kit, lock) = (ws.join("node_modules/kit/Kit.h"), ws.join("locked/Lock.h"));
    for (name, of) in [(&kit, &stored), (&lock, &held)] {
        fs::create_dir_all(name.parent().unwrap()).unwrap();
        fs::hard_link(of, name).unwrap();
    }
    let locked = lock.parent().unwrap();
    fs::set_permissions(locked, fs::Permissions::from_mode(0o555)).unwrap();
    let left = touch(&[kit.clone(), lock.clone()], Some(&ws));
    fs::set_permissions(locked, fs::Permissions::from_mode(0o755)).unwrap();
    let (k, s) = (fs::metadata(&kit).unwrap(), fs::metadata(&stored).unwrap());
    assert!(k.modified().unwrap() > an_hour_ago + HOUR / 2);
    assert_eq!((k.nlink(), s.nlink()), (1, 1));
    assert_eq!(k.mode() & 0o777, 0o444);
    assert_eq!(fs::read_to_string(&kit).unwrap(), "#define KIT 2\n");
    assert_eq!(s.modified().unwrap(), an_hour_ago);
    assert_eq!(
        (modified(&lock), modified(&held)),
        (an_hour_ago, an_hour_ago)
    );
    for dir in [kit.parent().unwrap(), locked] {
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1, "{}", dir.display());
    }
    assert_eq!(left.shared, std::slice::from_ref(&lock));
    let line = format!(
        "the modification time of {} was left as it was: each shares its file with another name (a package store's \
         hard link), whose time would move too, and no copy of its own could be made beside it: the next run may not \
         compile again what read it",
        lock.display()
    );
    assert_eq!(left.lines(), [line]);
}

/// A checkout named through a link (a worktree reached by a linked folder) is taken by its real path: its own files
/// get their times, and are not taken for files outside it.
#[test]
fn a_checkout_named_through_a_link_is_taken_by_its_real_path() {
    let d = scratch("touch-linked-checkout").canonicalize().unwrap();
    let ws = d.join("ws");
    let own = file(&ws.join("ios/App/Own.h"), "#define OWN 1\n");
    set_modified(&own, SystemTime::now() - HOUR);
    let named = d.join("linked");
    std::os::unix::fs::symlink(&ws, &named).unwrap();
    let left = touch(std::slice::from_ref(&own), Some(&named));
    assert_eq!(left.lines(), Vec::<String>::new());
    assert!(modified(&own) > SystemTime::now() - HOUR / 2);
}

/// A checkout named through the data volume (`/System/Volumes/Data/...`, which `realpath(3)` keeps and a folder's
/// descriptor reads as `/...`) gets its files' times: the folder's check refuses links, and the Data volume's mount
/// point is none.
#[cfg(target_os = "macos")]
#[test]
fn a_checkout_named_through_the_data_volume_gets_its_files_times() {
    let ws = scratch("touch-data-volume").canonicalize().unwrap();
    let named = Path::new("/System/Volumes/Data").join(ws.strip_prefix("/").unwrap());
    assert!(named.is_dir(), "{} is on the data volume", ws.display());
    let own = file(&ws.join("ios/App/Own.h"), "#define OWN 1\n");
    set_modified(&own, SystemTime::now() - HOUR);
    let left = touch(&[named.join("ios/App/Own.h")], Some(&named));
    assert_eq!(left.lines(), Vec::<String>::new());
    assert!(modified(&own) > SystemTime::now() - HOUR / 2);
}

/// A file in a folder the runner may search but not read (mode 0o311) gets its time, of one name or shared: the
/// folder opens only to search through. Never as root, whom no mode stops.
#[cfg(target_os = "macos")]
#[test]
fn a_file_in_a_search_only_folder_gets_its_time() {
    if crate::tests::uid() == 0 {
        return;
    }
    let d = scratch("touch-search-only").canonicalize().unwrap();
    let ws = d.join("ws");
    let stored = file(&d.join("store/Kit.h"), "#define KIT 2\n");
    let own = file(&ws.join("locked/Own.h"), "#define OWN 1\n");
    let kit = ws.join("locked/Kit.h");
    fs::hard_link(&stored, &kit).unwrap();
    let an_hour_ago = SystemTime::now() - HOUR;
    for f in [&own, &stored] {
        set_modified(f, an_hour_ago);
    }
    let locked = ws.join("locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o311)).unwrap();
    let left = touch(&[own.clone(), kit.clone()], Some(&ws));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(left.lines(), Vec::<String>::new());
    assert!(modified(&own) > an_hour_ago + HOUR / 2);
    assert!(modified(&kit) > an_hour_ago + HOUR / 2);
    assert_eq!(modified(&stored), an_hour_ago);
}

/// A link already at the name the copy takes (a leftover, or planted by the checkout's user) is never written through:
/// the file outside keeps its bytes, and the checkout's file becomes a regular file of its own.
#[test]
fn a_link_at_the_copys_name_is_never_written_through() {
    let d = scratch("touch-own-link").canonicalize().unwrap();
    let (ws, store) = (d.join("ws"), d.join("store"));
    let stored = file(&store.join("Kit.h"), "#define KIT 2\n");
    let away = file(&d.join("away/Other.h"), "#define OTHER 1\n");
    let kit = ws.join("node_modules/kit/Kit.h");
    fs::create_dir_all(kit.parent().unwrap()).unwrap();
    fs::hard_link(&stored, &kit).unwrap();
    let planted = kit.with_file_name(".Kit.h.draftvm-own");
    std::os::unix::fs::symlink(&away, &planted).unwrap();
    let left = touch(std::slice::from_ref(&kit), Some(&ws));
    assert_eq!(left.lines(), Vec::<String>::new());
    assert_eq!(fs::read_to_string(&away).unwrap(), "#define OTHER 1\n");
    let k = fs::symlink_metadata(&kit).unwrap();
    assert!(k.is_file() && k.nlink() == 1);
    assert_eq!(fs::read_to_string(&kit).unwrap(), "#define KIT 2\n");
    assert!(!fs::exists(&planted).unwrap());
}

/// A file another runner holds locked past the touch's wait is left, its time as it was, never set without the lock
/// (the wait itself: `apppack/flight.rs`' `locked_by`).
#[test]
fn a_file_held_past_the_wait_is_left() {
    let d = scratch("touch-lock-held").canonicalize().unwrap();
    let kit = file(&d.join("Kit.h"), "#define KIT 1\n");
    let an_hour_ago = SystemTime::now() - HOUR;
    set_modified(&kit, an_hour_ago);
    let holder = fs::File::open(&kit).unwrap();
    holder.lock().unwrap();
    let soon = Instant::now() + Duration::from_millis(100);
    let held = touch_one(&kit, SystemTime::now(), soon);
    assert!(matches!(held, Err(Untouched::Unset)));
    assert_eq!(modified(&kit), an_hour_ago);
}

/// One wait for other runners' locks serves all of a touch's files: 20 files held past it are each left after one
/// wait, never one each, and that wait begins after the touch's own for the next second. Asked in a second's first
/// tenth, the wait for the next second takes what is left of it and the one wait a second, about 2 s in all: a wait
/// begun first would end with the second's, near 1 s, under the lower bound, and a wait each would take 20 s, over the
/// upper. The lower bound is read from where the test's clock began, so a host that runs it late moves it too.
#[test]
fn one_wait_for_other_runners_locks_serves_all_of_a_touchs_files() {
    let ws = scratch("touch-one-budget").canonicalize().unwrap();
    let files: Vec<PathBuf> = (0..20)
        .map(|n| file(&ws.join(format!("H{n}.h")), "#define X 1\n"))
        .collect();
    let holders: Vec<fs::File> = files.iter().map(|f| fs::File::open(f).unwrap()).collect();
    for h in &holders {
        h.lock().unwrap();
    }
    early_in_a_second(100);
    let t0 = Instant::now();
    let into = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_millis();
    let left = touch_by(&files, Some(&ws), Duration::from_secs(1));
    let took = t0.elapsed();
    assert_eq!(left.unset, files);
    // What was left of t0's second, then the one wait less 50 ms for the clocks' rounding: never less, however late the
    // host ran the test. A host stalled about 850 ms or more before the touch lets a wait begun first pass too; the
    // right code passes either way.
    let floor = Duration::from_millis(u64::from(1_000 - into) + 950);
    assert!(took >= floor, "{took:?} under {floor:?}");
    assert!(took < Duration::from_secs(10), "{took:?}");
}

/// `touch` waits for a lock another runner lets go of within its wait, here held past the touch's wait for the next
/// second, and then sets the file's time.
#[test]
fn a_file_another_runner_lets_go_of_within_the_wait_gets_its_time() {
    let ws = scratch("touch-lock-let-go").canonicalize().unwrap();
    let kit = file(&ws.join("Kit.h"), "#define KIT 1\n");
    let an_hour_ago = SystemTime::now() - HOUR;
    set_modified(&kit, an_hour_ago);
    let holder = fs::File::open(&kit).unwrap();
    holder.lock().unwrap();
    let let_go = thread::spawn(move || {
        thread::sleep(Duration::from_millis(1_500));
        drop(holder);
    });
    let left = touch(std::slice::from_ref(&kit), Some(&ws));
    let_go.join().unwrap();
    assert_eq!(left.count(), 0, "{:?}", left.lines());
    assert!(modified(&kit) > an_hour_ago + HOUR / 2);
}

/// A touch whose files are all outside the checkout waits for no second: with its files left on every build (the mark
/// kept), a wait there would cost each build up to a second for nothing. Asked in a second's first tenth, so a wait
/// would take 900 ms at least, against a bound of 500.
#[test]
fn a_touch_of_files_outside_the_checkout_waits_for_none() {
    let d = scratch("touch-no-wait").canonicalize().unwrap();
    let away = file(&d.join("store/Away.h"), "#define AWAY 1\n");
    early_in_a_second(100);
    let t0 = Instant::now();
    let left = touch(std::slice::from_ref(&away), Some(&d.join("ws")));
    assert_eq!(left.outside, [away]);
    let took = t0.elapsed();
    assert!(took < Duration::from_millis(500), "{took:?}");
}

/// The time set is in a later whole second than the touch was asked in: clang's module cache takes a header by its
/// size and whole second, and a build of under a second can leave the version it read in that second. Asked in a
/// second's first half, so a touch at once would land in it.
#[test]
fn a_time_set_is_in_a_later_whole_second_than_the_touch_was_asked_in() {
    let ws = scratch("touch-next-second").canonicalize().unwrap();
    let own = file(&ws.join("ios/App/Own.h"), "#define OWN 1\n");
    let second = |t: SystemTime| t.duration_since(UNIX_EPOCH).unwrap();
    early_in_a_second(500);
    let asked = SystemTime::now();
    let left = touch(std::slice::from_ref(&own), Some(&ws));
    assert_eq!(left.count(), 0);
    assert!(second(modified(&own)).as_secs() > second(asked).as_secs());
}

/// Waits, when need be, until the wall clock's current second is at most `ms` milliseconds old, so a test asks early in
/// it.
fn early_in_a_second(ms: u32) {
    let into = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_millis();
    if into > ms {
        thread::sleep(Duration::from_millis(u64::from(1_000 - into)));
    }
}
