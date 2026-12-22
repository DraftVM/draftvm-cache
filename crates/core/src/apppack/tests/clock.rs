//! Time and space: an input dated in the future is never stored; a
//! clock stepped back during the build is a known limit; a full disk lands nothing half.

use super::tamper::*;
use super::*;
use crate::apppack::store::{Store, BLOBS, KEYS};
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::time::Duration;

/// Row 10: an input whose times are in the future (a tarball from a Mac with a fast clock, `tar x` keeping the
/// modification time) is "changed since the start" for every build until the clock passes it: never stored, never a
/// wrong pack. The cost: no pack for that checkout until then, and the reason names the file.
#[test]
fn an_input_dated_in_the_future_is_never_stored_and_says_why() {
    let rig = Rig::new("h10-future");
    let key = rig.miss();
    set_modified(
        &rig.repo.dir.join("ios/Podfile"),
        SystemTime::now() + Duration::from_secs(86_400),
    );
    match rig.record(&key) {
        Recorded::Skipped { why } => assert!(why.contains("ios/Podfile"), "{why}"),
        other => panic!("{other:?}"),
    }
}

/// Row 10: a wall clock stepped back during the build (here: the build's start read an hour ahead of the clock that
/// stamps the files the build then read) hides an edit to a file the build read outside the key: the pack is stored
/// with the edited file's hash but was built from the bytes before it. A later lookup of the edited checkout is then a
/// hit on a product of the other bytes. This pins that known limit.
#[test]
#[ignore = "a known limit: a clock-free \"changed during the build\" is not built"]
fn a_clock_stepped_back_during_the_build_never_stores_a_pack_for_bytes_it_was_not_built_from() {
    let rig = Rig::new("h10-clock-back");
    build_db(&rig.derived, &[rig.node("config/build.yml")]);
    let key = rig.miss();
    // The build starts (its clock an hour ahead), reads config/build.yml as "flags: 1", and the file is edited before
    // it ends: the edit's times are an hour behind the start.
    let started = SystemTime::now() + Duration::from_secs(3600);
    rig.repo.write("config/build.yml", "flags: 2\n");
    let recorded = rig.record_at(&key, started);
    assert!(
        !matches!(recorded, Recorded::Stored),
        "a pack built from flags: 1 was stored as the pack of flags: 2"
    );
}

/// Row 7, by hand: `RVH_SMALL_DISK=<mount point of a nearly empty small volume>`. Each write of the store hits ENOSPC
/// in turn: nothing half is left visible (no blob, no record, no temporary file), and once space is back the same
/// writes land. Without the variable this test does nothing.
#[test]
fn a_full_disk_lands_nothing_half_and_the_next_write_converges() {
    let Some(mount) = std::env::var_os("RVH_SMALL_DISK") else {
        return;
    };
    let mount = PathBuf::from(mount);
    let store = Store::open(mount.join("apps")).expect("the store");
    let free = || {
        let c = CString::new(mount.as_os_str().as_bytes()).expect("a path");
        // SAFETY: statvfs(3) writes into the zeroed struct we own.
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: as above: `c` is NUL-terminated and `st` is ours to write.
        let read = unsafe { libc::statvfs(c.as_ptr(), &mut st) };
        assert_eq!(read, 0);
        // `f_bavail` is u32 on macOS and u64 on Linux: `as` widens or is the identity, where `u64::from` is a
        // useless conversion to clippy on Linux.
        st.f_frsize * st.f_bavail as u64
    };
    // A product file bigger than the volume's free space.
    let big = mount.join("big-src");
    let size = free() + (1 << 20);
    let src = std::env::temp_dir().join("rvh-big-src");
    fs::write(&src, vec![7u8; size as usize]).expect("the source off the small disk");
    let landed = store.land_file(&src);
    assert!(landed.is_err(), "{landed:?}");
    assert!(
        names(&store.dir.join("tmp")).is_empty(),
        "a temporary file left"
    );
    assert!(names(&store.dir.join(BLOBS)).is_empty(), "a blob landed");
    // The disk full to the last block, then a record: an error and nothing under keys/.
    let filler = mount.join("filler");
    let _ = fs::write(&filler, vec![0u8; free() as usize]);
    while free() > 0 {
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&filler)
            .expect("filler");
        if std::io::Write::write_all(&mut f, &[0u8; 4096]).is_err() {
            break;
        }
    }
    let blob = store.land_bytes(&[1u8; 64 << 10]);
    assert!(blob.is_err(), "{blob:?}");
    assert!(
        names(&store.dir.join("tmp")).is_empty(),
        "a temporary file left"
    );
    assert!(names(&store.dir.join(KEYS)).is_empty());
    // Space back: the same writes land.
    fs::remove_file(&filler).expect("rm filler");
    let _ = fs::remove_file(&big);
    let id = store.land_bytes(&[1u8; 64 << 10]).expect("landed");
    assert!(store.blob_whole(&id, 64 << 10));
    let _ = fs::remove_file(&src);
}
