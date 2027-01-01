//! The clone and the byte copy (`clone_at`, `copied_at`): never through a name that exists, nothing left by a copy
//! that fails, and into a folder held open whatever its path leads to since.

use super::*;
use std::fs;

/// `p` as the C string the calls take.
fn path(p: &Path) -> CString {
    c_path(p).unwrap()
}

/// The clone makes only a new file: a name that exists, a file or a link to one, fails it and keeps its bytes, the
/// link's target too, and a link to nothing makes nothing where it leads, as the runner's touch relies on when
/// another runner holds the name (`Place::own`, in `build/changed/touch/place.rs`); std's `fs::copy` writes through
/// both. By path here, as the store places a pack.
#[test]
fn a_clone_onto_a_name_that_exists_fails_and_never_writes_through_it() {
    let d = crate::tests::scratch("clone-from-exists")
        .canonicalize()
        .unwrap();
    let src = d.join("src.h");
    let (held, away, link) = (d.join("held.h"), d.join("away.h"), d.join("link.h"));
    let (dangling, nowhere) = (d.join("dangling.h"), d.join("nowhere.h"));
    for (f, text) in [(&src, "new"), (&held, "held"), (&away, "away")] {
        fs::write(f, text).unwrap();
    }
    std::os::unix::fs::symlink(&away, &link).unwrap();
    std::os::unix::fs::symlink(&nowhere, &dangling).unwrap();
    let from = fs::File::open(&src).unwrap();
    for to in [&held, &link, &dangling] {
        let e = clone_at(&from, None, &path(to)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{}", to.display());
    }
    assert_eq!(fs::read_to_string(&held).unwrap(), "held");
    assert_eq!(fs::read_to_string(&away).unwrap(), "away");
    assert!(
        !fs::exists(&nowhere).unwrap(),
        "a link to nothing was followed"
    );
    let made = d.join("made.h");
    clone_at(&from, None, &path(&made)).unwrap();
    assert_eq!(fs::read_to_string(&made).unwrap(), "new");
}

/// The byte copy, which runs where the volume does not clone (Linux, an HFS+ disk), tested on every system: it never
/// writes through a name that exists, and one that fails part way leaves nothing at its name, where it left a partial
/// `.X.draftvm-own` beside a checkout's file, here a source it cannot read.
#[test]
fn a_byte_copy_never_writes_through_a_name_and_one_that_fails_leaves_nothing() {
    let d = crate::tests::scratch("copied").canonicalize().unwrap();
    let (src, held) = (d.join("src.h"), d.join("held.h"));
    let (made, cut) = (d.join("made.h"), d.join("cut.h"));
    fs::write(&src, "new").unwrap();
    fs::write(&held, "held").unwrap();
    let from = fs::File::open(&src).unwrap();
    let copied = |from: &fs::File, to: &Path| copied_at(from, None, &path(to));
    let e = copied(&from, &held).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(&held).unwrap(), "held");
    copied(&from, &made).unwrap();
    assert_eq!(fs::read_to_string(&made).unwrap(), "new");
    let unreadable = fs::File::options().write(true).open(&src).unwrap();
    assert!(copied(&unreadable, &cut).is_err());
    assert!(!fs::exists(&cut).unwrap());
}

/// The byte copy into an open folder makes its file there whatever the folder's path leads to since: the folder moved
/// aside and a link to another folder put at its path, the copy lands in the folder moved and none where the link
/// leads, and one that fails is removed from it; the folder removed, no copy is made anywhere. The runner's touch
/// copies so (`build/changed/touch/place.rs`), and a volume that does not clone takes this path (CI's Linux in every
/// touch test).
#[test]
fn a_byte_copy_into_an_open_folder_lands_there_never_where_its_path_leads_since() {
    for aside in [false, true] {
        let d = crate::tests::scratch(&format!("copied-at-{aside}"))
            .canonicalize()
            .unwrap();
        let (folder, moved, other) = (d.join("kit"), d.join(".kit-old"), d.join("other"));
        for f in [&folder, &other] {
            fs::create_dir_all(f).unwrap();
        }
        fs::write(folder.join("Kit.h"), "#define KIT 1\n").unwrap();
        let from = fs::File::open(folder.join("Kit.h")).unwrap();
        let dir = fs::File::open(&folder).unwrap();
        if aside {
            fs::rename(&folder, &moved).unwrap();
        } else {
            fs::remove_dir_all(&folder).unwrap();
        }
        std::os::unix::fs::symlink(&other, &folder).unwrap();
        let copied = copied_at(&from, Some(&dir), c"Kit.h.copy");
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0, "aside {aside}");
        if aside {
            copied.unwrap();
            let made = fs::read_to_string(moved.join("Kit.h.copy")).unwrap();
            assert_eq!(made, "#define KIT 1\n");
            // A copy that fails part way there is removed there, not from the working directory.
            let unreadable = fs::File::options()
                .write(true)
                .open(moved.join("Kit.h"))
                .unwrap();
            assert!(copied_at(&unreadable, Some(&dir), c"cut.h").is_err());
            assert!(!fs::exists(moved.join("cut.h")).unwrap());
        } else {
            assert!(copied.is_err());
        }
    }
}

/// A path holding a NUL is no path the calls can take: refused as invalid input, never cut at the NUL.
#[test]
fn a_path_with_a_nul_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    let nul = Path::new(std::ffi::OsStr::from_bytes(b"/tmp/a\0b"));
    assert_eq!(c_path(nul).unwrap_err().kind(), io::ErrorKind::InvalidInput);
}

/// `clone_or_copy_at` says which it did: on APFS a clone in one volume, and
/// a copy from the sealed system volume (`EXDEV`), whose bytes still land; off macOS always a copy.
#[test]
fn a_clone_says_whether_it_cloned_or_copied() {
    let d = crate::tests::scratch("clone-or-copy")
        .canonicalize()
        .unwrap();
    let src = d.join("src.h");
    fs::write(&src, "bytes").unwrap();
    let cloned = clone_or_copy_at(
        &fs::File::open(&src).unwrap(),
        None,
        &path(&d.join("same.h")),
    )
    .unwrap();
    assert_eq!(cloned, cfg!(target_os = "macos"));
    assert_eq!(fs::read_to_string(d.join("same.h")).unwrap(), "bytes");
    #[cfg(target_os = "macos")]
    {
        let system = Path::new("/System/Library/CoreServices/SystemVersion.plist");
        let from = fs::File::open(system).unwrap();
        let across = clone_or_copy_at(&from, None, &path(&d.join("across.plist"))).unwrap();
        assert!(!across, "a file of another volume cloned");
        assert_eq!(
            fs::read(d.join("across.plist")).unwrap(),
            fs::read(system).unwrap()
        );
    }
}

/// A tree's clone of a link is the link, never the folder it names (`CLONE_NOFOLLOW`; off macOS the copy makes it
/// again), so a link put where an app was never brings what it leads to.
#[test]
fn a_tree_clone_of_a_link_is_the_link_never_what_it_names() {
    let d = crate::tests::scratch("clone-tree-link");
    let (real, link, to) = (d.join("Real.app"), d.join("Link.app"), d.join("To.app"));
    fs::create_dir(&real).unwrap();
    fs::write(real.join("Real"), "kept away").unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    clone_tree(&link, &to).unwrap();
    assert!(
        fs::symlink_metadata(&to).unwrap().is_symlink(),
        "the link was followed"
    );
    assert_eq!(fs::read_link(&to).unwrap(), real);
}

/// Where the volume does not clone or the new name is on another volume, the tree is copied, every file, mode and
/// link; any other failure is the clone's, and nothing is made.
#[test]
fn a_tree_clone_the_volume_refuses_is_copied_and_another_failure_is_its_own() {
    let d = crate::tests::scratch("clone-tree-fallback");
    let src = d.join("Src.app");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("Bin"), "binary").unwrap();
    std::os::unix::fs::symlink("Bin", src.join("Link")).unwrap();
    for (errno, name) in [(libc::ENOTSUP, "notsup"), (libc::EXDEV, "xdev")] {
        let dst = d.join(name);
        or_copied(Err(io::Error::from_raw_os_error(errno)), &src, &dst).unwrap();
        assert_eq!(fs::read(dst.join("Bin")).unwrap(), b"binary", "{name}");
        assert_eq!(
            fs::read_link(dst.join("Link")).unwrap(),
            Path::new("Bin"),
            "{name}"
        );
    }
    let dst = d.join("eacces");
    let e = or_copied(Err(io::Error::from_raw_os_error(libc::EACCES)), &src, &dst).unwrap_err();
    assert_eq!(e.raw_os_error(), Some(libc::EACCES));
    assert!(
        !dst.exists(),
        "a failure that was no refusal of the volume's copied"
    );
    or_copied(Ok(()), &src, &dst).unwrap();
    assert!(!dst.exists(), "a clone that worked was copied over");
}
