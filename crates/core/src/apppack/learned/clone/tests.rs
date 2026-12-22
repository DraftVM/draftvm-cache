//! What APFS's clone identity says and does not, on the volume the tests run on: the facts `content.rs` relies on.

use super::*;
use crate::tests::scratch;
use std::fs;
use std::path::Path;
use std::process::Command;

fn cp_clone(from: &Path, to: &Path) {
    let ok = crate::one_spawn::status(Command::new("cp").arg("-c").arg(from).arg(to));
    assert!(ok.expect("cp runs").success());
}

#[cfg(target_os = "macos")]
#[test]
fn clones_share_a_stream_a_writer_leaves_it_and_a_copy_has_its_own() {
    let top = scratch("clone-id");
    let (src, twin, copy) = (top.join("src"), top.join("twin"), top.join("copy"));
    fs::write(&src, "hello world\n").expect("the file");
    cp_clone(&src, &twin);
    fs::write(&copy, fs::read(&src).expect("bytes")).expect("a copy of the bytes");
    let id = clone_id(&src).expect("the volume tracks clones");
    assert_eq!(clone_id(&twin), Some(id));
    assert_ne!(clone_id(&copy), Some(id));
    // Through a link, the file it leads to.
    std::os::unix::fs::symlink("src", top.join("link")).expect("a link");
    assert_eq!(clone_id(&top.join("link")), Some(id));
    // A write to a shared stream: the writer gets a stream of its own, the others keep theirs.
    fs::write(&twin, "hellO world\n").expect("written");
    assert_ne!(clone_id(&twin), Some(id));
    assert_eq!(clone_id(&src), Some(id));
    assert_eq!(clone_id(&top.join("gone")), None);
}

/// The ceiling the anchor in `content.rs` exists for: the only holder of a stream, written in place, keeps its id.
#[cfg(target_os = "macos")]
#[test]
fn the_only_holder_of_a_stream_written_in_place_keeps_its_id() {
    use std::io::{Seek, SeekFrom, Write};
    let top = scratch("clone-id-solo");
    let solo = top.join("solo");
    fs::write(&solo, "hello world\n").expect("the file");
    let id = clone_id(&solo).expect("the volume tracks clones");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .open(&solo)
        .expect("open");
    file.seek(SeekFrom::Start(0)).expect("seek");
    file.write_all(b"HELLO").expect("written in place");
    drop(file);
    assert_eq!(fs::read(&solo).expect("bytes"), b"HELLO world\n");
    assert_eq!(clone_id(&solo), Some(id));
}

#[cfg(not(target_os = "macos"))]
#[test]
fn off_macos_no_file_has_a_clone_identity() {
    let top = scratch("clone-id-none");
    fs::write(top.join("f"), "x").expect("the file");
    assert_eq!(clone_id(&top.join("f")), None);
    let _ = cp_clone;
}

/// A store through a shared mapping into one of two clones, synced with no `msync`: the writer leaves the shared
/// stream while its times stay as they were (the mapping held); the other clone, then the stream's only holder, keeps
/// its id when written in place. The facts `content.rs`'s stream check on the recording file stands on.
#[cfg(target_os = "macos")]
#[test]
fn a_mapped_store_synced_moves_its_writer_off_the_stream_with_no_time_moved() {
    use crate::apppack::learned::Stamp;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::FileExt;
    let top = scratch("clone-id-mapped");
    let (writer, other) = (top.join("writer"), top.join("other"));
    fs::write(&writer, "hello world\n").expect("the file");
    cp_clone(&writer, &other);
    let id = clone_id(&writer).expect("the volume tracks clones");
    let before = Stamp::read(&writer).expect("its stamp");
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&writer)
        .expect("open");
    // SAFETY: a shared, writable mapping of the open file's 12 bytes, which this test alone maps and unmaps below; the
    // pointer is used only between the two.
    let at = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            12,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    assert_ne!(at, libc::MAP_FAILED);
    // SAFETY: `at` maps 12 writable bytes.
    unsafe { *at.cast::<u8>() = b'H' };
    file.sync_all().expect("fsync");
    let (moved, stamp) = (clone_id(&writer), Stamp::read(&writer).expect("its stamp"));
    fs::OpenOptions::new()
        .write(true)
        .open(&other)
        .expect("open")
        .write_at(b"J", 0)
        .expect("written in place");
    let kept = clone_id(&other);
    // SAFETY: the mapping made above, unmapped once.
    assert_eq!(unsafe { libc::munmap(at, 12) }, 0);
    assert_ne!(moved, Some(id), "the writer left the stream");
    assert_eq!(stamp, before, "its times stayed while mapped");
    assert_eq!(kept, Some(id), "the only holder keeps its id");
    assert_eq!(fs::read(&other).expect("bytes"), b"Jello world\n");
}
