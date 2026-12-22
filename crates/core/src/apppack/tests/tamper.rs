//! Helpers to tamper with a stored pack, for the tests of what a store changed under it does:
//! a blob's or a record's path, a record rehashed after a hand edit, a FIFO, a lookup from its own thread.

use super::*;
use crate::apppack::store::{BLOBS, KEYS};
use sha2::{Digest, Sha256};
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// The grace the reaper is given in these tests: a record or blob older than it is no write in flight.
pub(super) const GRACE: Duration = Duration::from_secs(600);

pub(super) fn hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The blob holding `body`.
pub(super) fn blob_of(rig: &Rig, body: &str) -> PathBuf {
    rig.packs.dir().join(BLOBS).join(hex(body.as_bytes()))
}

pub(super) fn record_path(rig: &Rig, key: &PackKey) -> PathBuf {
    rig.packs.dir().join(KEYS).join(key.as_str())
}

/// The record's head and body lines, as written.
pub(super) fn lines(path: &Path) -> (String, String) {
    let text = fs::read_to_string(path).expect("the record");
    let mut l = text.lines();
    (
        l.next().expect("head").to_string(),
        l.next().expect("body").to_string(),
    )
}

/// A record file for `head` and `body` with a valid third line: the hash is integrity, not authenticity.
pub(super) fn rehash(head: &str, body: &str) -> Vec<u8> {
    let mut bytes = format!("{head}\n{body}\n").into_bytes();
    bytes.extend(format!("{}\n", hex(&bytes)).into_bytes());
    bytes
}

pub(super) fn names(dir: &Path) -> Vec<String> {
    crate::apppack::testrepo::names(dir)
}

/// Opens and closes `fifo` for writing until `done` answers or `budget` runs out: each open releases one reader
/// blocked in `open(2)`, which then reads EOF.
pub(super) fn unblock<T>(fifo: &Path, done: &mpsc::Receiver<T>, budget: Duration) -> Option<T> {
    let until = std::time::Instant::now() + budget;
    while std::time::Instant::now() < until {
        if let Ok(v) = done.try_recv() {
            return Some(v);
        }
        let c = CString::new(fifo.as_os_str().as_bytes()).expect("a path");
        // O_CLOEXEC keeps the write end out of a child another test starts meanwhile.
        let flags = libc::O_WRONLY | libc::O_NONBLOCK | libc::O_CLOEXEC;
        // SAFETY: open(2)/close(2) on a NUL-terminated path; O_NONBLOCK fails with ENXIO when no reader waits.
        let fd = unsafe { libc::open(c.as_ptr(), flags) };
        if fd >= 0 {
            // SAFETY: fd was just opened by this call.
            unsafe { libc::close(fd) };
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done.try_recv().ok()
}

/// A lookup of the rig's checkout from a thread of its own, on a store opened afresh at `root`.
pub(super) fn lookup_in_thread(rig: &Rig) -> mpsc::Receiver<String> {
    let (root, ns, target, checkout) = (
        rig.root.clone(),
        rig.ns.clone(),
        rig.target.clone(),
        rig.repo.dir.clone(),
    );
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let packs = AppPacks::open(&root).expect("the store");
        let none = |_: &str| -> Option<std::ffi::OsString> { None };
        let req = Request {
            ns: &ns,
            toolchain: "tools",
            target: &target,
            checkout: &checkout,
            always: false,
            env: &none,
        };
        let said = match packs.decide(&req) {
            Decision::Hit { .. } => "hit".to_string(),
            Decision::Miss { miss, .. } => format!("miss {}", miss.as_str()),
            other => format!("{other:?}"),
        };
        let _ = tx.send(said);
    });
    rx
}
