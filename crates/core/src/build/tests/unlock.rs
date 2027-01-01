//! What a killed build's script left in its tree, closed, locked or denied, `unlock` opens before the tree goes, without
//! hanging on a FIFO or reaching through a link.

use super::lift::{acl_of, flag, plant, Lift};
use super::*;
use crate::build::cut;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A folder a script closed fails no build, this one or a later one, and what an earlier delete left goes too.
#[test]
fn a_closed_folder_in_a_killed_builds_tree_goes_with_it() {
    let r = scratch("cutclosed");
    let tree = r.join("27B52");
    let closed = tree.join("Build/closed");
    fs::create_dir_all(closed.join("deep")).unwrap();
    fs::create_dir_all(r.join("27B52.cut-1/left")).unwrap();
    fs::create_dir_all(r.join("27B52-other")).unwrap();
    let outside = r.join("outside");
    fs::write(&outside, "").unwrap();
    std::os::unix::fs::symlink(&outside, tree.join("link")).unwrap();
    for (at, mode) in [
        (&closed.join("deep"), 0),
        (&closed, 0o500),
        (&outside, 0o400),
    ] {
        fs::set_permissions(at, fs::Permissions::from_mode(mode)).unwrap();
    }
    let _killed = cut::begin(&tree).unwrap();
    let said = cut::clear(&tree, &locked(&tree)).unwrap().unwrap();
    assert!(!said.contains("could not be deleted"), "{said}");
    let mut left: Vec<_> = fs::read_dir(&r)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    left.sort();
    assert_eq!(left, ["27B52", "27B52-other", "outside"]);
    let mode = |at: &Path| fs::metadata(at).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&tree), mode(&outside)), (0o700, 0o400));
    fs::remove_dir_all(&r).unwrap();
}

/// A FIFO a script left, in the tree, in a folder nobody may read and under a deny of its delete, holds up no build:
/// `chmod -R -N` waits forever on one it opens. So do a flagged file
/// in that folder, two folders denying their listing over a file denying its delete and a shut folder, and a folder denying its
/// attributes, which find cannot look at; a FIFO outside, behind a link, keeps its deny.
#[test]
fn a_fifo_in_a_killed_builds_tree_holds_up_no_build() {
    let r = scratch("cutfifo");
    let _lift = Lift(r.clone());
    let tree = r.join("27B52");
    let shut = tree.join("Build/shut");
    fs::create_dir_all(&shut).unwrap();
    let outside = r.join("outside");
    fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, tree.join("Build/out")).unwrap();
    std::os::unix::fs::symlink(outside.join("theirs"), tree.join("Build/theirs")).unwrap();
    for at in [
        tree.join("draftvm-build.log"),
        tree.join("Build/pids"),
        shut.join("p"),
        outside.join("theirs"),
    ] {
        let made = crate::one_spawn::status(Command::new("/usr/bin/mkfifo").arg(&at)).unwrap();
        assert!(made.success(), "{}", at.display());
    }
    if cfg!(target_os = "macos") {
        let attrs = tree.join("Build/attrs");
        fs::create_dir(&attrs).unwrap();
        fs::write(attrs.join("f"), "").unwrap();
        let hidden = tree.join("Build/hidden");
        fs::create_dir_all(hidden.join("sub")).unwrap();
        fs::write(hidden.join("sub/f"), "").unwrap();
        // Shut behind the listing denies, so only a chmod after the ACLs go opens it.
        fs::create_dir(hidden.join("sub/shut")).unwrap();
        fs::write(hidden.join("sub/shut/f"), "").unwrap();
        let mode = fs::Permissions::from_mode(0o000);
        fs::set_permissions(hidden.join("sub/shut"), mode).unwrap();
        fs::write(shut.join("u"), "").unwrap();
        flag(&shut.join("u"), "uchg");
        plant(&tree.join("Build/pids"), "everyone deny delete");
        plant(&shut.join("p"), "everyone deny delete");
        plant(&outside.join("theirs"), "everyone deny delete");
        // The link's own ACL, which `-acl` matches: `chmod -N` on it would clear the target's.
        let mut own = Command::new("/bin/chmod");
        own.args(["-h", "+a", "everyone deny delete"])
            .arg(tree.join("Build/theirs"));
        assert!(crate::one_spawn::status(&mut own).unwrap().success());
        plant(&attrs, "everyone deny readattr");
        plant(&hidden.join("sub/f"), "everyone deny delete");
        plant(&hidden.join("sub"), "everyone deny list,search");
        plant(&hidden, "everyone deny list,search");
        // A FIFO behind a folder denying its search, and what only `chmod -R -N` clears: denies of reading the ACL or
        // the attributes.
        let ns = tree.join("Build/ns");
        fs::create_dir(&ns).unwrap();
        let made = crate::one_spawn::status(Command::new("/usr/bin/mkfifo").arg(ns.join("p")));
        assert!(made.unwrap().success());
        plant(&ns.join("p"), "everyone deny delete");
        plant(&ns, "everyone deny search");
        let dc = tree.join("Build/dc");
        fs::create_dir(&dc).unwrap();
        fs::write(dc.join("x"), "").unwrap();
        plant(&dc, "everyone deny delete_child,readsecurity");
        for (name, deny) in [
            ("f1", "everyone deny delete,readsecurity"),
            ("f2", "everyone deny delete,readattr"),
        ] {
            fs::write(tree.join("Build").join(name), "").unwrap();
            plant(&tree.join("Build").join(name), deny);
        }
    }
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
    let _killed = cut::begin(&tree).unwrap();
    let start = std::time::Instant::now();
    let said = cut::clear(&tree, &locked(&tree)).unwrap().unwrap();
    assert!(!said.contains("could not be deleted"), "{said}");
    // What the first steps refused the later ones undid, so the line names none of it.
    assert!(!said.contains("unlocking it"), "{said}");
    assert!(tree.exists() && !tree.join("Build").exists());
    assert!(
        fs::symlink_metadata(outside.join("theirs")).is_ok(),
        "a link's FIFO stays"
    );
    if cfg!(target_os = "macos") {
        let acl = acl_of(&outside.join("theirs"));
        assert!(
            acl.contains("deny delete"),
            "a link's FIFO keeps its ACL: {acl}"
        );
    }
    // With `chmod -R -N` the unlock waits out its 120 s bound on a FIFO: under a second against 120, judged at 60.
    let took = start.elapsed();
    assert!(took < std::time::Duration::from_secs(60), "{took:?}");
}

/// A tree a script flagged immutable cannot be moved aside until `unlock` lifts the flag.
#[cfg(target_os = "macos")]
#[test]
fn a_flagged_tree_is_moved_aside_after_its_unlock() {
    let r = scratch("cutuchg");
    let _lift = Lift(r.clone());
    let tree = r.join("27B52");
    fs::create_dir_all(tree.join("Build")).unwrap();
    fs::write(tree.join("Build/log"), "").unwrap();
    flag(&tree.join("Build/log"), "uappnd");
    flag(&tree, "uchg");
    let _killed = cut::begin(&tree).unwrap();
    let said = cut::clear(&tree, &locked(&tree)).unwrap().unwrap();
    assert!(!said.contains("could not be deleted"), "{said}");
    assert!(tree.exists() && !tree.join("Build").exists());
}

/// A flag behind a folder denying its listing or search, which the first `chflags` cannot reach, goes once the ACLs
/// are lifted: a flagged file, and a flagged FIFO, which would hold `chmod -R -N` to its bound; so does a FIFO denying
/// its delete and then flagged, whose ACL no lift clears before the first `chflags`.
#[cfg(target_os = "macos")]
#[test]
fn a_flag_behind_a_deny_goes() {
    let r = scratch("cutbehind");
    let _lift = Lift(r.clone());
    let tree = r.join("27B52");
    let (h, s) = (tree.join("Build/h"), tree.join("Build/s"));
    fs::create_dir_all(&h).unwrap();
    fs::create_dir_all(&s).unwrap();
    fs::write(h.join("u"), "").unwrap();
    let made = crate::one_spawn::status(Command::new("/usr/bin/mkfifo").arg(s.join("p"))).unwrap();
    assert!(made.success());
    flag(&h.join("u"), "uchg");
    flag(&s.join("p"), "uchg");
    let q = tree.join("Build/q");
    let made = crate::one_spawn::status(Command::new("/usr/bin/mkfifo").arg(&q)).unwrap();
    assert!(made.success());
    plant(&q, "everyone deny delete");
    flag(&q, "uchg");
    plant(&h, "everyone deny list,search");
    plant(&s, "everyone deny search");
    let _killed = cut::begin(&tree).unwrap();
    let said = cut::clear(&tree, &locked(&tree)).unwrap().unwrap();
    assert!(
        !said.contains("could not be deleted") && !said.contains("took"),
        "{said}"
    );
    assert!(tree.exists() && !tree.join("Build").exists());
}

/// A tree a script left as a file, or as a FIFO denying its delete, goes; the build after it starts in a folder.
#[test]
fn a_tree_left_as_a_file_or_a_fifo_goes() {
    let r = scratch("cutnotdir");
    let _lift = Lift(r.clone());
    let tree = r.join("27B52");
    fs::write(&tree, "").unwrap();
    let _killed = cut::begin(&tree).unwrap();
    let said = cut::clear(&tree, &locked(&tree)).unwrap().unwrap();
    assert!(!said.contains("could not be deleted"), "{said}");
    assert!(tree.is_dir());
    if cfg!(target_os = "macos") {
        fs::remove_dir(&tree).unwrap();
        let made = crate::one_spawn::status(Command::new("/usr/bin/mkfifo").arg(&tree)).unwrap();
        assert!(made.success());
        plant(&tree, "everyone deny delete");
        let _killed = cut::begin(&tree).unwrap();
        let said = cut::clear(&tree, &locked(&tree)).unwrap().unwrap();
        assert!(!said.contains("could not be deleted"), "{said}");
        assert!(tree.is_dir());
    }
}

/// Denies nested under a folder denying its search and the reading of its ACL stay one unlock (`chmod -R` does not go
/// past that folder, and find visits none of it), and the line says what `unlock` refused on the way; a move that still
/// fails after `unlock` says the same in its error. A tree whose own folder denies its listing goes.
#[cfg(target_os = "macos")]
#[test]
fn what_stays_says_what_unlock_refused() {
    let r = scratch("cutstays");
    let _lift = Lift(r.clone());
    let root = r.join("root");
    fs::create_dir_all(root.join("Build")).unwrap();
    plant(&root, "everyone deny list,search,delete_child");
    let _killed = cut::begin(&root).unwrap();
    let said = cut::clear(&root, &locked(&root)).unwrap().unwrap();
    assert!(!said.contains("could not be deleted"), "{said}");

    let tree = r.join("27B52");
    let c = tree.join("a/b/c");
    fs::create_dir_all(&c).unwrap();
    fs::write(c.join("f"), "").unwrap();
    plant(&c.join("f"), "everyone deny delete");
    plant(&c, "everyone deny list,search,delete_child");
    plant(&tree.join("a/b"), "everyone deny list,search");
    plant(&tree.join("a"), "everyone deny search,readsecurity");
    let _killed = cut::begin(&tree).unwrap();
    let said = cut::clear(&tree, &locked(&tree)).unwrap().unwrap();
    assert!(said.contains("could not be deleted"), "{said}");
    assert!(said.contains("unlocking it, /"), "{said}");

    let other = r.join("other");
    fs::create_dir_all(other.join("27B52/Build")).unwrap();
    plant(
        &other.join("27B52"),
        "everyone deny list,search,delete_child",
    );
    let _killed = cut::begin(&other.join("27B52")).unwrap();
    let lock = locked(&other.join("27B52")); // beside the tree, so taken before its parent closes
    fs::set_permissions(&other, fs::Permissions::from_mode(0o500)).unwrap();
    let e = cut::clear(&other.join("27B52"), &lock).unwrap_err();
    assert!(e.to_string().contains("unlocking it, /"), "{e}");
}

/// A tree a script swapped for a link, with an ACL of its own that refuses its move or the reading of its attributes
/// (so `lstat` of it fails), goes as a link: its target, outside, keeps its ACL and what it holds. Under a folder that
/// also refuses its listing, or with the link denying its `read` (so `readlink` is refused too) under one refusing its
/// delete, the link may stay, but its target is still left alone; a link denying `delete` and `read` would outlive
/// the test's `Lift`.
#[cfg(target_os = "macos")]
#[test]
fn a_tree_swapped_for_a_link_leaves_its_target_alone() {
    let cases = [
        ("delete", None),
        ("readattr", None),
        ("readsecurity", None),
        ("delete,readattr", None),
        ("delete,readsecurity", None),
        ("delete,readattr", Some("everyone deny list")),
        ("read", Some("everyone deny delete_child")),
        ("readattr,read", None),
    ];
    for (i, (own, folder)) in cases.into_iter().enumerate() {
        let r = scratch(&format!("cutswap{i}"));
        let _lift = Lift(r.clone());
        let outside = r.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("kept"), "").unwrap();
        plant(&outside, "everyone deny delete");
        let lane = r.join("lane");
        fs::create_dir_all(&lane).unwrap();
        let tree = lane.join("27B52");
        std::os::unix::fs::symlink(&outside, &tree).unwrap();
        let mut deny = Command::new("/bin/chmod");
        deny.args(["-h", "+a", &format!("everyone deny {own}")])
            .arg(&tree);
        assert!(crate::one_spawn::status(&mut deny).unwrap().success());
        let _killed = cut::begin(&tree).unwrap();
        if let Some(acl) = folder {
            plant(&lane, acl);
        }
        let said = cut::clear(&tree, &locked(&tree));
        if folder.is_none() {
            let said = said.unwrap().unwrap();
            assert!(!said.contains("could not be deleted"), "{own}: {said}");
        }
        assert!(outside.join("kept").exists(), "{own}");
        let acl = acl_of(&outside);
        assert!(
            acl.contains("deny delete"),
            "{own}: the target keeps its ACL: {acl}"
        );
    }
}

/// A tree that is not a link, whose own ACL refuses its move and the reading of its attributes or ACL under a folder
/// refusing its listing, so nothing tells what it is: `readlink` says it is no link, so it is unlocked by its own name,
/// a FIFO among them without waiting on it, and an empty folder takes its place.
#[cfg(target_os = "macos")]
#[test]
fn a_tree_nothing_can_list_is_unlocked_by_its_name() {
    for (i, own) in ["delete,readattr", "delete,readsecurity"]
        .iter()
        .enumerate()
    {
        for shape in ["fifo", "folder", "file"] {
            let r = scratch(&format!("cutunlisted{i}{shape}"));
            let _lift = Lift(r.clone());
            let lane = r.join("lane");
            fs::create_dir_all(&lane).unwrap();
            let tree = lane.join("27B52");
            match shape {
                "fifo" => {
                    let made = crate::one_spawn::status(Command::new("/usr/bin/mkfifo").arg(&tree));
                    assert!(made.unwrap().success());
                }
                "folder" => fs::create_dir_all(tree.join("Build")).unwrap(),
                _ => fs::write(&tree, "").unwrap(),
            }
            plant(&tree, &format!("everyone deny {own}"));
            let _killed = cut::begin(&tree).unwrap();
            plant(&lane, "everyone deny list");
            let start = std::time::Instant::now();
            let said = cut::clear(&tree, &locked(&tree));
            let took = start.elapsed();
            let said = said.unwrap().unwrap();
            assert!(
                !said.contains("could not be deleted"),
                "{own} {shape}: {said}"
            );
            assert!(
                took < std::time::Duration::from_secs(60),
                "{own} {shape}: {took:?}"
            );
            let empty = fs::read_dir(&tree).is_ok_and(|mut d| d.next().is_none());
            assert!(empty, "{own} {shape}: an empty folder in its place");
        }
    }
}

/// The line names what `unlock` refused, and how long it took, when the delete after it failed or the unlocking took
/// as long as one step may; otherwise neither.
#[test]
fn the_line_names_refusals_only_when_they_cost_something() {
    let refused = vec!["chmod: no".to_string()];
    let quick = cut::Unlocks {
        refused: refused.clone(),
        took: cut::UNLOCK_WAIT - std::time::Duration::from_secs(1),
    };
    let slow = cut::Unlocks {
        refused,
        took: cut::UNLOCK_WAIT,
    };
    let left = || Some((PathBuf::from("/x.cut-1"), std::io::Error::other("busy")));
    assert!(!cut::line(None, &quick).contains("unlocking it"));
    let failed = cut::line(left(), &quick);
    assert!(
        failed.contains("/x.cut-1 could not be deleted: busy; unlocking it, chmod: no"),
        "{failed}"
    );
    assert!(!failed.contains("took"), "{failed}");
    let late = cut::line(None, &slow);
    assert!(
        late.ends_with("; unlocking it, chmod: no; unlocking it took 120 s"),
        "{late}"
    );
}

/// A move refused after `unlock` (a parent nobody may write) is an error that says why, on every OS.
#[test]
fn a_refused_move_is_an_error_that_says_why() {
    let r = scratch("cutmove");
    let _lift = Lift(r.clone());
    let parent = r.join("parent");
    fs::create_dir_all(parent.join("27B52/Build")).unwrap();
    let _killed = cut::begin(&parent.join("27B52")).unwrap();
    let lock = locked(&parent.join("27B52")); // beside the tree, so taken before its parent closes
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o500)).unwrap();
    if fs::write(parent.join("probe"), "").is_ok() {
        return; // root writes past the mode, so nothing refuses the move
    }
    let e = cut::clear(&parent.join("27B52"), &lock).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{e}");
    assert!(e.to_string().starts_with("Permission denied"), "{e}");
}
