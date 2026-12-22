//! The memory's hour, to the millisecond: `crash_memory.rs` drives the rest through the runner.

use super::*;

/// A crash holds for an hour from when it was kept and not a millisecond longer.
#[test]
fn a_crash_holds_until_an_hour_has_passed_and_not_at_the_hour() {
    let tree = crate::tests::scratch("crashed-hour").join("derived/a/app/27B52");
    fs::create_dir_all(&tree).unwrap();
    let kept = UNIX_EPOCH + Duration::from_secs(1_794_816_602);
    keep(&tree, "d", "swift-frontend", kept).unwrap();
    let hour = Duration::from_secs(3600);
    let before = recent(&tree, "d", kept + hour - Duration::from_millis(1));
    assert_eq!(before.map(|r| r.age), Some(hour - Duration::from_millis(1)));
    assert!(recent(&tree, "d", kept + hour).is_none());
    assert!(recent(&tree, "another", kept).is_none());
}

/// A crash dated after now (a clock set back, a hand-written file) is no memory, however far ahead: it would else
/// hold until then and an hour more.
#[test]
fn a_crash_dated_after_now_is_no_memory() {
    let tree = crate::tests::scratch("crashed-future").join("derived/a/app/27B52");
    fs::create_dir_all(&tree).unwrap();
    let now = UNIX_EPOCH + Duration::from_secs(1_794_816_602);
    keep(
        &tree,
        "d",
        "swift-frontend",
        now + Duration::from_secs(30 * 86_400),
    )
    .unwrap();
    assert!(recent(&tree, "d", now).is_none());
    let far = format!(
        "{{\"atUnixMs\":{},\"digest\":\"d\",\"program\":\"swift-frontend\"}}",
        u64::MAX
    );
    fs::write(path(&tree), far).unwrap();
    assert!(recent(&tree, "d", now).is_none());
}

/// A FIFO at the memory's path is no memory and never hangs the build (the store's read protocol).
#[test]
fn a_fifo_at_the_memorys_path_is_no_memory_and_never_hangs() {
    let tree = crate::tests::scratch("crashed-fifo").join("derived/a/app/27B52");
    fs::create_dir_all(&tree).unwrap();
    let fifo = path(&tree);
    let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: mkfifo(2) reads a NUL-terminated path that lives through the call.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let (tx, rx) = std::sync::mpsc::channel();
    let looked = tree.clone();
    std::thread::spawn(move || {
        let _ = tx.send(recent(&looked, "d", SystemTime::now()).is_none());
    });
    let answered = rx.recv_timeout(Duration::from_secs(10));
    if answered.is_err() {
        // A writer frees the blocked open, so nothing of this test is left behind.
        let _ = fs::OpenOptions::new().write(true).open(&fifo);
    }
    assert_eq!(
        answered.ok(),
        Some(true),
        "the read of the memory blocked on a FIFO"
    );
}

#[test]
fn two_checkouts_in_one_lane_ask_one_memory() {
    let env = |maps: &str| Env {
        settings: vec![("CLANG_OTHER_PREFIX_MAPPINGS".into(), maps.into())],
        derived_data: crate::tests::scratch("crashed-checkouts").join("derived/a/app/27B52"),
        socket: Some(PathBuf::from("/s.sock")),
        args: Vec::new(),
        vars: Vec::new(),
        off: None,
        notes: Vec::new(),
    };
    let req = BuildRequest {
        container: super::super::Container::Project("/Users/a/one/P.xcodeproj".into()),
        scheme: "P".into(),
        configuration: "Debug".into(),
        destination: "generic/platform=iOS Simulator".into(),
        app: None,
        cache: crate::buildcache::CacheWanted::On,
        agent_args: Vec::new(),
        env_xcconfig: None,
        default_xcconfig: None,
    };
    let one = ask(&env("/Users/a=/^home /Users/a/one=/^checkout"), &req, None).0;
    let two = ask(
        &env("/Users/a=/^home /Volumes/w/two=/^checkout"),
        &req,
        None,
    )
    .0;
    assert!(one.is_some());
    assert_eq!(one, two);
    assert_ne!(ask(&env("/Users/a=/^home"), &req, None).0, one);
}
