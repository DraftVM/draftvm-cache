//! The record's questions: every file is read before any is asked its times.

use crate::apppack::learned::tests::{learn, roots, CanonicalOrMake};
use crate::apppack::testrepo::build_db;
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::SystemTime;

#[test]
fn every_file_is_read_before_any_is_asked_its_times() {
    // Asked first, an edit between the ask and the read would be hashed as the build's input under times from
    // before it; and a folder is asked once, for the first file under it. The order shows on two files written
    // after the start, the second of which cannot be read: the read's refusal comes before the first one's times.
    let top = crate::tests::temp("learned-order").canonicalize_or_make();
    let (ws, derived, cache) = (top.join("ws"), top.join("cache/derived"), top.join("cache"));
    let (first, second) = (ws.join("assets/a.bin"), ws.join("assets/b.bin"));
    fs::create_dir_all(ws.join("assets")).expect("the folder");
    for file in [&first, &second] {
        fs::write(file, "x").expect("the file");
    }
    fs::set_permissions(&second, fs::Permissions::from_mode(0o000)).expect("chmod");
    let nodes = [&first, &second].map(|f| format!("N{}", f.display()));
    build_db(&derived, &nodes);
    let roots = roots(&ws, &cache, &derived);
    let refused =
        learn(&roots, &BTreeSet::new(), SystemTime::UNIX_EPOCH, None).expect_err("unreadable");
    fs::set_permissions(&second, fs::Permissions::from_mode(0o644)).expect("chmod");
    assert!(
        refused.starts_with(&format!("{}: ", second.display())),
        "{refused}"
    );
    // Readable, the first is the one named: it changed after the start.
    assert_eq!(
        learn(&roots, &BTreeSet::new(), SystemTime::UNIX_EPOCH, None),
        Err("assets/a.bin changed after the build started".to_string())
    );
}

/// Only an installed file is listed as moved (the list is what the next build compares by bytes): a file of the
/// checkout whose own times moved is refused and never listed.
#[test]
fn a_checkout_file_whose_times_moved_is_refused_and_not_listed_as_moved() {
    use crate::apppack::learned::{Rewritten, Since, Written};
    let top = crate::tests::temp("asked-checkout").canonicalize_or_make();
    let file = top.join("a.txt");
    fs::write(&file, "x").expect("the file");
    let hour = std::time::Duration::from_secs(3600);
    let late = fs::File::options()
        .write(true)
        .open(&file)
        .expect("the file");
    late.set_modified(SystemTime::now() + hour * 2)
        .expect("its time");
    let mut since = Since::with(&top, SystemTime::now() + hour, None);
    let read = [(file, "a.txt".to_string(), false)];
    let asked = super::ask(&mut since, &read, &Rewritten::default(), &top);
    assert_eq!(asked.refused, Some(Written::Itself.why("a.txt")));
    assert!(asked.moved.is_empty(), "{:?}", asked.moved);
}

/// A file kept by its hash adds its own bytes to the hashed ones, against the cap on them.
#[test]
fn a_file_kept_by_its_hash_adds_its_bytes_to_the_hashed_ones() {
    use crate::apppack::learned::{Caps, Installed, Learnt, Stamp};
    let learnt = || Learnt {
        hashed: Vec::new(),
        installed: vec![Installed {
            path: "node_modules/a.h".into(),
            stamp: Stamp {
                bytes: 7,
                secs: 0,
                nanos: 0,
                changed_secs: 0,
                changed_nanos: 0,
            },
            clone: None,
            sha256: "0".repeat(64),
        }],
    };
    let same = || vec![("node_modules/a.h".to_string(), "0".repeat(64))];
    let caps = |bytes| Caps {
        hashed: 1,
        bytes,
        installed: 0,
    };
    let mut kept = learnt();
    assert_eq!(super::keep_by_hash(&mut kept, 3, same(), &caps(10)), Ok(()));
    assert_eq!((kept.hashed.len(), kept.installed.len()), (1, 0));
    assert!(super::keep_by_hash(&mut learnt(), 3, same(), &caps(9)).is_err());
}
