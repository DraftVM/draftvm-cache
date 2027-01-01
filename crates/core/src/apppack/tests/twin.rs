//! A second checkout of the same commit with the same installed files: a copy made with `cp -Rp`, as the series'
//! second checkout is made with `cp -c -Rp` on APFS, keeps every file's bytes and modification time and gives each a
//! new inode, so a new change time. The pack its twin recorded is served there when every installed file the build
//! read holds the recorded bytes, read through its links as the compiler read it, and is a miss naming the file when
//! one does not.

use super::*;
use crate::apppack::testrepo::Repo;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What the build reads: a pod's source, a header through the link CocoaPods makes for it, a package's source.
const READ: [&str; 3] = [
    "ios/Pods/Foo/Foo.m",
    "ios/Pods/Headers/Public/Foo/Foo.h",
    "node_modules/bar/ios/Bar.m",
];

/// The rig's checkout with its pods installed and ignored, as a React Native app's are, and a build that read `READ`.
fn installed(name: &str) -> Rig {
    let rig = Rig::new(name);
    rig.repo
        .write(".gitignore", "local.cfg\nnode_modules/\nios/Pods/\n");
    rig.repo.write("ios/Podfile.lock", "L1");
    rig.repo.write("ios/Pods/Manifest.lock", "L1");
    rig.repo.write("ios/Pods/Foo/Foo.m", "pod v1");
    rig.repo.write("ios/Pods/Foo/Foo.h", "header v1");
    rig.repo.write("ios/Pods/Other/Foo.h", "header v2");
    rig.repo.write("ios/Pods/Same/Foo.h", "header v1");
    fs::create_dir_all(rig.repo.dir.join("ios/Pods/Headers/Public/Foo")).expect("the folder");
    rig.repo
        .symlink("../../../Foo/Foo.h", "ios/Pods/Headers/Public/Foo/Foo.h");
    rig.repo.write("node_modules/bar/ios/Bar.m", "bar v1");
    rig.repo.commit();
    let nodes: Vec<String> = READ.iter().map(|rel| rig.node(rel)).collect();
    build_db(&rig.derived, &nodes);
    rig
}

/// The twin of the rig's checkout, beside it, and git's index refreshed there as the series' clone refreshes it.
fn twin(rig: &Rig) -> PathBuf {
    let twin = rig.root.parent().expect("the rig's folder").join("ws2");
    let copied =
        crate::one_spawn::status(Command::new("cp").arg("-Rp").arg(&rig.repo.dir).arg(&twin))
            .expect("cp runs");
    assert!(copied.success());
    Repo { dir: twin.clone() }.git(&["update-index", "-q", "--refresh"]);
    twin
}

fn decide_in(rig: &Rig, checkout: &Path) -> Decision {
    rig.packs.decide(&Request {
        checkout,
        ..rig.req()
    })
}

/// The installed files a lookup in `checkout` names as changed.
fn changed_in(rig: &Rig, checkout: &Path) -> Vec<String> {
    match decide_in(rig, checkout) {
        Decision::Miss {
            miss: Miss::LearnedChanged { changed, .. },
            ..
        } => changed.names,
        other => panic!("not a learned change: {other:?}"),
    }
}

fn hit_in(rig: &Rig, checkout: &Path) -> PackKey {
    match decide_in(rig, checkout) {
        Decision::Hit { pack } => pack.key,
        other => panic!("not a hit: {other:?}"),
    }
}

/// Other bytes of the same length at `path`, its modification time put back: only its change time moves.
fn same_length_other_bytes(path: &Path) {
    let was = fs::metadata(path)
        .expect("the file")
        .modified()
        .expect("a time");
    let mut bytes = fs::read(path).expect("the bytes");
    bytes[0] ^= 1;
    fs::write(path, bytes).expect("written");
    set_modified(path, was);
}

#[test]
fn a_twin_with_the_same_installed_bytes_is_served_the_pack_and_the_first_checkout_still_is() {
    let rig = installed("tw-hit");
    let key = rig.build();
    let twin = twin(&rig);
    let (here, there) = (
        fs::metadata(rig.repo.dir.join(READ[0])).expect("the file"),
        fs::metadata(twin.join(READ[0])).expect("its copy"),
    );
    assert_eq!(here.modified().ok(), there.modified().ok());
    assert_ne!(here.ino(), there.ino());
    assert_eq!(hit_in(&rig, &twin), key);
    assert_eq!(rig.hit().key, key);
    assert_eq!(hit_in(&rig, &twin), key);
}

#[test]
fn a_twin_whose_installed_file_holds_other_bytes_is_a_miss_naming_it() {
    for (n, rel) in READ.iter().enumerate() {
        let rig = installed(&format!("tw-bytes-{n}"));
        rig.build();
        let twin = twin(&rig);
        // The header is written through its link, as an edit of the pod's header reaches it.
        same_length_other_bytes(&twin.join(rel));
        assert_eq!(changed_in(&rig, &twin), [rel.to_string()], "{rel}");
        assert!(rig.is_hit(), "{rel}: the first checkout is as it was");
    }
}

#[test]
fn a_twin_whose_installed_file_has_another_length_or_is_gone_is_a_miss_naming_it() {
    let rig = installed("tw-gone");
    rig.build();
    let twin = twin(&rig);
    fs::write(twin.join(READ[2]), "bar v2, longer").expect("written");
    fs::remove_file(twin.join(READ[0])).expect("gone");
    assert_eq!(changed_in(&rig, &twin), [READ[0], READ[2]]);
    // A file of another length is a change without a read: the twin's list holds the header it read, not Bar.m.
    let seen = rig.packs.dir().join("seen");
    let lists: Vec<String> = crate::apppack::testrepo::names(&seen)
        .iter()
        .map(|name| fs::read_to_string(seen.join(name)).expect("a list"))
        .collect();
    let twins: Vec<&String> = lists
        .iter()
        .filter(|l| !l.contains(&format!("\t{}\n", READ[0])))
        .collect();
    assert_eq!(twins.len(), 1, "{lists:?}");
    assert!(twins[0].contains(&format!("\t{}\n", READ[1])), "{lists:?}");
    assert!(!twins[0].contains(&format!("\t{}\n", READ[2])), "{lists:?}");
}

#[test]
fn a_twin_whose_link_leads_to_other_bytes_is_a_miss_and_to_the_same_bytes_a_hit() {
    let rig = installed("tw-link");
    let key = rig.build();
    let twin = twin(&rig);
    let link = twin.join(READ[1]);
    // Linux's clock for files moves in ticks of milliseconds, so the two headers, written and copied in one, would carry
    // one stamp, and the second be taken for the first. APFS keeps nanoseconds.
    let same = twin.join("ios/Pods/Same/Foo.h");
    set_modified(
        &same,
        std::time::SystemTime::now() - std::time::Duration::from_secs(60),
    );
    let retarget = |to: &str| {
        fs::remove_file(&link).expect("the link goes");
        std::os::unix::fs::symlink(to, &link).expect("retargeted");
    };
    retarget("../../../Other/Foo.h");
    assert_eq!(changed_in(&rig, &twin), [READ[1]]);
    // The compiler reads the bytes behind the link, and these are the bytes the build read.
    retarget("../../../Same/Foo.h");
    assert_eq!(hit_in(&rig, &twin), key);
}

#[test]
fn a_twin_hashes_its_installed_files_once_and_trusts_a_hash_only_for_the_stamp_it_was_taken_at() {
    let rig = installed("tw-seen");
    let key = rig.build();
    let twin = twin(&rig);
    assert_eq!(hit_in(&rig, &twin), key);
    // The twin's hashes are kept in the store by its path: one list for it, one for the first checkout.
    let seen = rig.packs.dir().join("seen");
    let lists = crate::apppack::testrepo::names(&seen);
    assert_eq!(lists.len(), 2, "{lists:?}");
    // A list that says another hash for Bar.m at the stamp it has now is believed: the file is not read again.
    let real = crate::apppack::store::hash_file(&twin.join(READ[2]))
        .expect("hashed")
        .0;
    let mut forged = 0;
    for name in &lists {
        let list = seen.join(name);
        let text = fs::read_to_string(&list).expect("the list");
        let line = format!("\t{real}\t{}\n", READ[2]);
        let other = text.replace(&line, &format!("\t{}\t{}\n", "0".repeat(64), READ[2]));
        forged += usize::from(other != text);
        fs::write(&list, other).expect("the forged list");
    }
    assert_eq!(forged, 2, "both checkouts' lists name Bar.m with its hash");
    assert_eq!(changed_in(&rig, &twin), [READ[2]]);
    // Once its stamp moves, the file is read again, and its bytes are the build's.
    let path = twin.join(READ[2]);
    let was = fs::metadata(&path)
        .expect("the file")
        .modified()
        .expect("a time");
    fs::write(&path, "bar v1").expect("the same bytes again");
    set_modified(&path, was);
    assert_eq!(hit_in(&rig, &twin), key);
}

/// A twin made as the series makes it, an APFS clone (`cp -c -Rp`): each installed file holds the stream its
/// counterpart in the recording checkout holds.
#[cfg(target_os = "macos")]
fn clone_twin(rig: &Rig) -> PathBuf {
    let twin = rig.root.parent().expect("the rig's folder").join("ws2");
    let copied = crate::one_spawn::status(
        Command::new("cp")
            .args(["-c", "-Rp"])
            .arg(&rig.repo.dir)
            .arg(&twin),
    )
    .expect("cp runs");
    assert!(copied.success());
    Repo { dir: twin.clone() }.git(&["update-index", "-q", "--refresh"]);
    twin
}

#[cfg(target_os = "macos")]
fn unreadable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o000)).expect("chmod");
}

/// A clone's installed files hold the recorded streams while the recording checkout's files still do: served with
/// none of them read, which a file no one can read shows.
#[cfg(target_os = "macos")]
#[test]
fn a_clone_twin_is_served_on_its_files_streams_with_none_of_them_read() {
    let rig = installed("tw-clone");
    let key = rig.build();
    let twin = clone_twin(&rig);
    unreadable(&twin.join(READ[2]));
    assert_eq!(hit_in(&rig, &twin), key);
    // Read, it would have been a change: the same twin with the anchor gone, below.
}

/// Once the recording checkout's file changed, its stream is no anchor: the clone's file is read, and one that cannot
/// be read is a change.
#[cfg(target_os = "macos")]
#[test]
fn a_clone_twin_whose_recording_file_changed_is_read() {
    let rig = installed("tw-clone-moved");
    rig.build();
    let twin = clone_twin(&rig);
    same_length_other_bytes(&rig.repo.dir.join(READ[0]));
    unreadable(&twin.join(READ[0]));
    assert_eq!(changed_in(&rig, &twin), [READ[0]]);
}

/// The only holder of a stream keeps its id when written in place: the recording checkout's file so written after the
/// record and then cloned gives a twin the recorded id and other bytes. The anchor's stamp check refuses it, and its
/// bytes are read: a miss naming it.
#[cfg(target_os = "macos")]
#[test]
fn a_file_written_in_place_after_the_record_then_cloned_is_read_and_a_miss() {
    use std::io::{Seek, SeekFrom, Write};
    let rig = installed("tw-clone-solo");
    rig.build();
    let path = rig.repo.dir.join(READ[2]);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("open");
    file.seek(SeekFrom::Start(0)).expect("seek");
    file.write_all(b"B").expect("written in place");
    drop(file);
    let twin = clone_twin(&rig);
    assert_eq!(fs::read(twin.join(READ[2])).expect("bytes"), b"Bar v1");
    assert_eq!(changed_in(&rig, &twin), [READ[2]]);
}

/// The lists in the store's `seen/`, each read.
fn lists(rig: &Rig) -> Vec<String> {
    let seen = rig.packs.dir().join("seen");
    crate::apppack::testrepo::names(&seen)
        .iter()
        .map(|name| fs::read_to_string(seen.join(name)).expect("a list"))
        .collect()
}

/// A record after an edit in the same checkout takes each installed file's hash from that checkout's list, for the
/// stamp it was read at, and reads none again: a forged one is what it records, which a twin then reads as changed.
#[test]
fn a_record_takes_its_checkout_s_kept_hashes_and_reads_no_installed_file_again() {
    let rig = installed("tw-record-kept");
    rig.build();
    let seen = rig.packs.dir().join("seen");
    let names = crate::apppack::testrepo::names(&seen);
    assert_eq!(names.len(), 1, "{names:?}");
    let real = crate::apppack::store::hash_file(&rig.repo.dir.join(READ[2]))
        .expect("hashed")
        .0;
    let text = fs::read_to_string(seen.join(&names[0])).expect("the list");
    let forged = text.replace(
        &format!("\t{real}\t{}\n", READ[2]),
        &format!("\t{}\t{}\n", "0".repeat(64), READ[2]),
    );
    assert_ne!(forged, text);
    fs::write(seen.join(&names[0]), forged).expect("the forged list");
    rig.repo.write("ios/Podfile", "pod 2");
    rig.build();
    let twin = twin(&rig);
    assert_eq!(changed_in(&rig, &twin), [READ[2]]);
}

/// A hit in the checkout that recorded the pack asks nothing of its installed files: no list is read or written.
#[test]
fn a_hit_in_the_recording_checkout_writes_no_list() {
    let rig = installed("tw-hit-no-list");
    let key = rig.build();
    let seen = rig.packs.dir().join("seen");
    for name in crate::apppack::testrepo::names(&seen) {
        fs::remove_file(seen.join(name)).expect("the list goes");
    }
    assert_eq!(rig.hit().key, key);
    assert!(lists(&rig).is_empty());
}

/// A twin's build of a key another checkout holds is held, and what its check read is kept for its next lookup.
#[test]
fn a_twin_s_record_of_a_held_key_keeps_the_hashes_its_check_read() {
    let rig = installed("tw-held");
    let key = rig.build();
    let twin = twin(&rig);
    let recorded = rig
        .packs
        .record(
            &Request {
                checkout: &twin,
                ..rig.req()
            },
            &key,
            &rig.app,
            &rig.built(),
        )
        .expect("recorded");
    assert_eq!(recorded, Recorded::Held);
    assert_eq!(lists(&rig).len(), 2);
}

/// The recording file stored into through a shared mapping and synced with no `msync` leaves the recorded stream while
/// its times have not moved; the clone's file, then that stream's only holder, written in place keeps the recorded id
/// with other bytes. The anchor asks the recording file for its stream too, and refuses it: a miss naming the file.
#[cfg(target_os = "macos")]
#[test]
fn a_recording_file_that_left_the_recorded_stream_anchors_no_clone() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::FileExt;
    let rig = installed("tw-clone-left");
    rig.build();
    let twin = clone_twin(&rig);
    let path = rig.repo.dir.join(READ[2]);
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .expect("open");
    let len = usize::try_from(file.metadata().expect("its length").len()).expect("a length");
    // SAFETY: a shared, writable mapping of the open file's first `len` bytes, which this test alone maps and unmaps
    // below; the pointer is used only between the two.
    let at = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    assert_ne!(at, libc::MAP_FAILED);
    let before = fs::metadata(&path).expect("its times");
    // SAFETY: `at` maps `len` bytes, at least one, writable.
    unsafe { *at.cast::<u8>() = b'X' };
    file.sync_all().expect("fsync");
    // The premise: the recording file's times stay while the mapping is held, so only its stream refuses below.
    let after = fs::metadata(&path).expect("its times");
    assert_eq!(
        (before.modified().ok(), before.ctime(), before.ctime_nsec()),
        (after.modified().ok(), after.ctime(), after.ctime_nsec())
    );
    fs::OpenOptions::new()
        .write(true)
        .open(twin.join(READ[2]))
        .expect("open")
        .write_at(b"Y", 0)
        .expect("written in place");
    // Looked up before the unmap: once the mapping goes, the recording file's change time moves and its stamp refuses.
    let changed = changed_in(&rig, &twin);
    // SAFETY: the mapping made above, unmapped once.
    assert_eq!(unsafe { libc::munmap(at, len) }, 0);
    assert_eq!(changed, [READ[2]]);
}
