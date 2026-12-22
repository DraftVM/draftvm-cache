use super::*;
use crate::apppack::testrepo::{build_db, file, modified, set_modified, HOUR};
use crate::tests::scratch;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Duration;

/// A kept tree whose last build began at `started`, kept in its mark, and read the checkout's files.
struct KeptTree {
    ws: PathBuf,
    cache: PathBuf,
    derived: PathBuf,
    xcode: PathBuf,
    started: SystemTime,
}

impl KeptTree {
    /// The checkout's `files` made, then the last build's start marked, then its database naming them: none changed
    /// since. Change times cannot be set, so the order is real.
    fn new(name: &str, files: &[&str]) -> KeptTree {
        let d = scratch(name).canonicalize().unwrap();
        let ws = d.join("ws");
        let keys: Vec<String> = files
            .iter()
            .map(|f| format!("N{}", file(&ws.join(f), "#define K 1\n").display()))
            .collect();
        std::thread::sleep(Duration::from_millis(50));
        let cache = d.join("cache");
        let t = KeptTree {
            derived: cache.join("dd"),
            xcode: d.join("Xcode.app"),
            ws,
            cache,
            started: SystemTime::now(),
        };
        fs::create_dir_all(&t.derived).unwrap();
        fs::write(t.mark(), b"").unwrap();
        set_modified(&t.mark(), t.started);
        build_db(&t.derived, &keys);
        std::thread::sleep(Duration::from_millis(50));
        t
    }

    fn roots(&self) -> Roots<'_> {
        Roots {
            workspace: &self.ws,
            cache_root: &self.cache,
            derived_data: &self.derived,
            developer_dir: &self.xcode,
        }
    }

    fn mark(&self) -> PathBuf {
        self.derived.join(STARTED)
    }

    /// The checkout's `file` put back with other bytes and a time an hour before `before`; returns the time just
    /// before.
    fn put_back(&self, file: &str, before: SystemTime) -> SystemTime {
        let at = SystemTime::now();
        crate::apppack::testrepo::put_back(&self.ws.join(file), "#define K 2\n", before - HOUR);
        at
    }
}

/// A runner stopped after the question and before the touch (a ^C, an agent's timeout, a kill) leaves the last build's
/// mark, so the next build names the restored file again and sets its time: a mark moved first lost the restore for
/// good, the file then older than every later build's boundary.
#[test]
fn a_runner_stopped_before_the_touch_leaves_the_restore_to_the_next_build() {
    let w = KeptTree::new("restore-stopped", &["Kit.h"]);
    w.put_back("Kit.h", w.started);
    let stopped = catch_unwind(AssertUnwindSafe(|| {
        restored(&w.roots(), || panic!("stopped before the touch"))
    }));
    assert!(stopped.is_err());
    assert_eq!(modified(&w.mark()), w.started);
    let next = restored(&w.roots(), || Some(w.ws.clone()));
    assert_eq!(next.counts.map(|c| (c.files, c.left)), Some((1, 0)));
    assert!(modified(&w.ws.join("Kit.h")) > w.started);
    assert_eq!(modified(&w.mark()), next.at);
}

/// The boundary is taken before the question reads anything: a file put back as it starts, here just before it reads
/// the database, changed after this build's boundary, so the pack, which judges changes from the same boundary, takes
/// it as changed during this build. A boundary taken after the question lost a file put back while it ran: the next
/// build did not name it, and the pack stored the product of the bytes before it.
#[test]
fn the_boundary_is_taken_before_the_question_reads_anything() {
    let w = KeptTree::new("restore-during", &["Kit.h", "Other.h"]);
    w.put_back("Kit.h", w.started);
    let mut asking = None;
    let this = restored_by(
        &w.roots(),
        || Some(w.ws.clone()),
        || asking = Some(w.put_back("Other.h", w.started)),
    );
    let asking = asking.unwrap();
    assert!(this.at <= asking, "{:?} after {asking:?}", this.at);
    assert_eq!(this.counts.map(|c| (c.files, c.left)), Some((2, 0)));
    assert_eq!(modified(&w.mark()), this.at);
}

/// A restored file the touch leaves, here outside the checkout named, keeps the last build's mark, so the next build
/// names it again, and the one after it gets its time moves the mark (the pack's half: `pack/tests/rewritten.rs`).
#[test]
fn a_file_left_keeps_the_mark_so_the_next_build_names_it_again() {
    let w = KeptTree::new("restore-left", &["Kit.h"]);
    w.put_back("Kit.h", w.started);
    let elsewhere = || Some(w.cache.clone());
    for _ in 0..2 {
        let this = restored(&w.roots(), elsewhere);
        assert_eq!(this.counts.map(|c| (c.files, c.left)), Some((1, 1)));
        assert_eq!(modified(&w.mark()), w.started);
    }
    let set = restored(&w.roots(), || Some(w.ws.clone()));
    assert_eq!(set.counts.map(|c| (c.files, c.left)), Some((1, 0)));
    assert_eq!(modified(&w.mark()), set.at);
}
