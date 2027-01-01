//! A checkout's kept hashes: a file read through its links only at the stamp asked, the hashes kept by path and stamp
//! and read back by the next process, bounded in bytes and in lists, and a stamp on a whole second kept once settled.

use super::*;
use crate::tests::scratch;

fn stamp_of(path: &Path) -> Stamp {
    Stamp::read(path).expect("the file")
}

const V1: &str = "3bfc269594ef649228e9a74bab00f042efc91d5acc6fbee31a382e80d42388fe";

/// The store's two folders under `top`.
fn dirs(top: &Path) -> (PathBuf, PathBuf) {
    let (dir, tmp) = (top.join("seen"), top.join("tmp"));
    fs::create_dir_all(&dir).expect("the store's folder");
    fs::create_dir_all(&tmp).expect("the store's tmp");
    (dir, tmp)
}
#[test]
fn a_checkout_s_hashes_are_kept_by_path_and_stamp_and_read_back_by_the_next_process() {
    let top = scratch("content-seen");
    let ((dir, tmp), ws) = (dirs(&top), top.join("ws"));
    fs::create_dir_all(ws.join("Pods")).expect("the checkout");
    fs::write(ws.join("Pods/a.h"), "v1").expect("the file");
    let at = stamp_of(&ws.join("Pods/a.h"));
    let mut seen = Seen::of(&dir, &tmp, &ws);
    assert_eq!(
        seen.hashes(&ws, &[("Pods/a.h", at)]),
        [Some(V1.to_string())]
    );
    seen.save();
    let lists = crate::apppack::testrepo::names(&dir);
    assert_eq!(lists.len(), 1, "{lists:?}");
    // The next process takes the kept hash for that stamp, and reads the file for another.
    let forged = fs::read_to_string(dir.join(&lists[0]))
        .expect("the list")
        .replace(V1, &"0".repeat(64));
    fs::write(dir.join(&lists[0]), forged).expect("the forged list");
    let mut seen = Seen::of(&dir, &tmp, &ws);
    assert_eq!(
        seen.hashes(&ws, &[("Pods/a.h", at)]),
        [Some("0".repeat(64))]
    );
    fs::write(ws.join("Pods/a.h"), "v1").expect("the same bytes again");
    // Linux's clock for files moves in ticks: a write right after another can carry the same stamp.
    let file = fs::File::options().write(true).open(ws.join("Pods/a.h"));
    let before = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    (file.and_then(|file| file.set_modified(before))).expect("another time");
    let again = stamp_of(&ws.join("Pods/a.h"));
    assert_ne!(again, at);
    assert_eq!(
        seen.hashes(&ws, &[("Pods/a.h", again)]),
        [Some(V1.to_string())]
    );
    // A list that does not read is no list.
    fs::write(dir.join(&lists[0]), "no list\n").expect("garbage");
    let mut seen = Seen::of(&dir, &tmp, &ws);
    assert_eq!(
        seen.hashes(&ws, &[("Pods/a.h", again)]),
        [Some(V1.to_string())]
    );
    // Another checkout's list is its own.
    assert_ne!(
        Seen::of(&dir, &tmp, &top.join("ws2")).name,
        Seen::of(&dir, &tmp, &ws).name
    );
}

#[test]
fn a_process_that_hashed_nothing_writes_nothing_and_the_store_keeps_the_newest_lists() {
    let top = scratch("content-prune");
    let ((dir, tmp), ws) = (dirs(&top), top.join("ws"));
    fs::create_dir_all(&ws).expect("the checkout");
    let mut seen = Seen::of(&dir, &tmp, &ws);
    assert_eq!(seen.hashes(&ws, &[]), Vec::<Option<String>>::new());
    assert!(seen.rows.is_none(), "an empty ask reads no list");
    seen.save();
    assert!(crate::apppack::testrepo::names(&dir).is_empty());
    let old = SystemTime::now() - std::time::Duration::from_secs(3600);
    for n in 0..LISTS_MAX + 2 {
        let list = dir.join(format!("list-{n:02}"));
        fs::write(&list, "").expect("a list");
        crate::apppack::testrepo::set_modified(
            &list,
            old + std::time::Duration::from_secs(n as u64),
        );
    }
    prune(&dir);
    let left = crate::apppack::testrepo::names(&dir);
    assert_eq!(left.len(), LISTS_MAX);
    assert_eq!(
        (left[0].as_str(), left[LISTS_MAX - 1].as_str()),
        ("list-02", "list-65")
    );
}

#[test]
fn a_list_past_its_bound_keeps_only_what_this_process_asked_and_one_still_past_it_is_not_written() {
    let top = scratch("seen-bound");
    let ((dir, tmp), ws) = (dirs(&top), top.join("ws"));
    fs::create_dir_all(ws.join("Pods")).expect("the checkout");
    for name in ["a.h", "b.h"] {
        fs::write(ws.join("Pods").join(name), "v1").expect("the file");
    }
    let name = Seen::of(&dir, &tmp, &ws).name;
    let old = format!("2\t1\t1\t1\t1\t-\t{}\tPods/old.h\n", "0".repeat(64));
    fs::write(dir.join(&name), &old).expect("a list of one row");
    let ask = |file: &str, max: usize| {
        let mut seen = Seen::of(&dir, &tmp, &ws);
        let rel = format!("Pods/{file}");
        let at = stamp_of(&ws.join(&rel));
        assert_eq!(seen.hashes(&ws, &[(&rel, at)]), [Some(V1.to_string())]);
        seen.save_within(max);
        fs::read_to_string(dir.join(&name)).expect("the list")
    };
    // Within the bound, the new row with the rest; past it, only what this process asked.
    let kept = ask("a.h", 1000);
    assert_eq!(kept.lines().count(), 2, "{kept}");
    let row_len = kept.len() - old.len();
    let kept = ask("b.h", kept.len() + row_len - 1);
    assert_eq!(kept.lines().count(), 1, "{kept}");
    assert!(kept.ends_with("\tPods/b.h\n"), "{kept}");
    // Still past it with what this process asked: the list stays as it was.
    let before = kept.clone();
    assert_eq!(ask("a.h", row_len - 1), before);
    // Nothing is left in the store's tmp/.
    assert!(crate::apppack::testrepo::names(&tmp).is_empty());
}

/// A stamp on a whole second, as a volume of whole-second times gives, is kept once settled; one with nanoseconds,
/// as APFS gives, at once.
#[test]
fn a_whole_second_stamp_is_kept_only_once_settled() {
    let now = SystemTime::now();
    let secs = now.duration_since(UNIX_EPOCH).expect("a clock").as_secs();
    let whole = |secs| Stamp {
        bytes: 2,
        secs,
        nanos: 0,
        changed_secs: secs,
        changed_nanos: 0,
    };
    assert!(!keepable(whole(secs), now));
    assert!(!keepable(whole(secs - 1), now));
    assert!(keepable(whole(secs - 3), now));
    // Settled is past the two seconds, never on them.
    let on = UNIX_EPOCH + Duration::from_secs(secs);
    assert!(!keepable(whole(secs - 2), on));
    assert!(keepable(whole(secs - 2), on + Duration::from_nanos(1)));
    // The later of the two times decides.
    assert!(!keepable(
        Stamp {
            secs: secs - 10,
            ..whole(secs)
        },
        now
    ));
    assert!(keepable(
        Stamp {
            changed_nanos: 1,
            ..whole(secs)
        },
        now
    ));
    assert!(keepable(
        Stamp {
            nanos: 1,
            ..whole(secs)
        },
        now
    ));
}

#[test]
fn a_file_is_hashed_through_its_links_only_at_the_stamp_asked_and_only_as_a_regular_file() {
    let top = scratch("seen-hash-at");
    fs::create_dir_all(top.join("real")).expect("the folder");
    fs::write(top.join("real/a.h"), "v1").expect("the file");
    std::os::unix::fs::symlink("real", top.join("via")).expect("a folder link");
    std::os::unix::fs::symlink("../real/a.h", top.join("real/b.h")).expect("a file link");
    let at = stamp_of(&top.join("real/a.h"));
    for path in ["real/a.h", "via/a.h", "real/b.h", "via/b.h"] {
        assert_eq!(hash_at(&top.join(path), at).as_deref(), Some(V1), "{path}");
    }
    // Any other stamp: not read.
    let other = Stamp {
        changed_nanos: (at.changed_nanos + 1) % 1_000_000_000,
        ..at
    };
    assert_eq!(hash_at(&top.join("real/a.h"), other), None);
    // A folder, a FIFO, a file gone: none, and nothing blocks.
    let fifo = std::ffi::CString::new(top.join("fifo").to_str().expect("utf-8")).expect("a path");
    // SAFETY: mkfifo(2) reads the NUL-terminated path and touches no other memory.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    for path in ["real", "fifo", "gone.h"] {
        let full = top.join(path);
        let stamp = Stamp::read(&full).unwrap_or(at);
        assert_eq!(hash_at(&full, stamp), None, "{path}");
    }
}
