//! What another process does to a file's path while the touch works on it: a second runner of the checkout, a name or
//! a folder on the way swapped for a link while the touch waits for the lock or after it checked the path (the byte
//! copy's own case, the store's `a_byte_copy_into_an_open_folder_lands_there_never_where_its_path_leads_since`).

use super::*;

/// Two runners of one checkout (two kept trees) touching one shared file at once: the second, let in while the first
/// holds the file's lock, waits for it, then finds the name moved on to the first's clone and sets that one's time,
/// so neither removes the other's clone nor sets the store's time.
#[test]
fn a_second_runner_waits_for_the_first_and_sets_the_time_of_its_clone() {
    let d = scratch("touch-two-runners").canonicalize().unwrap();
    let (ws, store) = (d.join("ws"), d.join("store"));
    let stored = file(&store.join("Kit.h"), "#define KIT 2\n");
    let kit = ws.join("node_modules/kit/Kit.h");
    fs::create_dir_all(kit.parent().unwrap()).unwrap();
    fs::hard_link(&stored, &kit).unwrap();
    let an_hour_ago = SystemTime::now() - HOUR;
    set_modified(&stored, an_hour_ago);
    let (now, until) = (SystemTime::now(), Instant::now() + LOCK_WAIT);
    let (done, finished) = std::sync::mpsc::channel();
    let first = touch_one_by(
        &kit,
        now,
        until,
        || {
            let kit = kit.clone();
            thread::spawn(move || done.send(touch_one(&kit, now, until).is_ok()));
            // Time for a second runner the lock did not hold to make the file its own and set its time.
            thread::sleep(Duration::from_millis(200));
            assert!(
                finished.try_recv().is_err(),
                "the second runner did not wait"
            );
        },
        || (),
    );
    assert!(first.is_ok());
    assert!(finished.recv().unwrap(), "the second runner left the file");
    assert_eq!(modified(&stored), an_hour_ago);
    let k = fs::symlink_metadata(&kit).unwrap();
    assert!(k.is_file() && k.nlink() == 1);
    assert_eq!(fs::read_to_string(&kit).unwrap(), "#define KIT 2\n");
    assert!(modified(&kit) > an_hour_ago + HOUR / 2);
}

/// A name swapped, while its runner waited for the lock, for a link to the store's file is never followed: the
/// store's file, now its inode's one name, keeps its time, and the checkout's file is left named.
#[test]
fn a_name_swapped_for_a_link_to_the_store_while_waiting_is_not_followed() {
    let d = scratch("touch-swapped-link").canonicalize().unwrap();
    let (ws, store) = (d.join("ws"), d.join("store"));
    let stored = file(&store.join("Kit.h"), "#define KIT 2\n");
    let kit = ws.join("node_modules/kit/Kit.h");
    fs::create_dir_all(kit.parent().unwrap()).unwrap();
    fs::hard_link(&stored, &kit).unwrap();
    let an_hour_ago = SystemTime::now() - HOUR;
    set_modified(&stored, an_hour_ago);
    let until = Instant::now() + LOCK_WAIT;
    let touched = touch_one_by(
        &kit,
        SystemTime::now(),
        until,
        || {
            fs::remove_file(&kit).unwrap();
            std::os::unix::fs::symlink(&stored, &kit).unwrap();
        },
        || (),
    );
    assert!(matches!(touched, Err(Untouched::Unset)));
    assert_eq!(modified(&stored), an_hour_ago);
}

/// A folder on the way to the name swapped, while its runner waited for the lock, for a link to the store's folder is
/// never followed either: the store's file keeps its time and the checkout's file is left named.
#[test]
fn a_folder_swapped_for_a_link_to_the_store_while_waiting_is_not_followed() {
    let d = scratch("touch-swapped-folder").canonicalize().unwrap();
    let (ws, store) = (d.join("ws"), d.join("store"));
    let stored = file(&store.join("Kit.h"), "#define KIT 2\n");
    let kit = ws.join("node_modules/kit/Kit.h");
    let folder = kit.parent().unwrap().to_path_buf();
    fs::create_dir_all(&folder).unwrap();
    fs::hard_link(&stored, &kit).unwrap();
    let an_hour_ago = SystemTime::now() - HOUR;
    set_modified(&stored, an_hour_ago);
    let until = Instant::now() + LOCK_WAIT;
    let touched = touch_one_by(
        &kit,
        SystemTime::now(),
        until,
        || {
            fs::remove_dir_all(&folder).unwrap();
            std::os::unix::fs::symlink(&store, &folder).unwrap();
        },
        || (),
    );
    assert!(matches!(touched, Err(Untouched::Unset)));
    assert_eq!(modified(&stored), an_hour_ago);
}

/// A folder on the way to a shared file swapped for a link after the touch checked the path and before it made the
/// file its own (a package manager placing that folder again): the copy, its rename and the time act on the folder
/// checked, never where the link leads, so neither version's file in the store gets a new inode, bytes or time, and
/// no copy is left beside them. The folder removed, the file is left; moved aside, the file there is made its own.
#[test]
fn a_folder_swapped_for_a_link_after_the_check_gets_nothing_where_the_link_leads() {
    for (to, aside) in [
        ("kit@2", false),
        ("kit@2", true),
        ("kit@1", false),
        ("kit@1", true),
    ] {
        let d = scratch(&format!("touch-swap-after-{to}-{aside}"))
            .canonicalize()
            .unwrap();
        let (ws, store) = (d.join("ws"), d.join("store"));
        let v1 = file(&store.join("kit@1/Kit.h"), "#define KIT 1\n");
        let v2 = file(&store.join("kit@2/Kit.h"), "#define KIT 2\n");
        let kit = ws.join("node_modules/kit/Kit.h");
        let folder = kit.parent().unwrap().to_path_buf();
        fs::create_dir_all(&folder).unwrap();
        fs::hard_link(&v1, &kit).unwrap();
        let an_hour_ago = SystemTime::now() - HOUR;
        for v in [&v1, &v2] {
            set_modified(v, an_hour_ago);
        }
        let was = |v: &Path| {
            let m = fs::metadata(v).unwrap();
            (
                fs::read_to_string(v).unwrap(),
                m.ino(),
                m.modified().unwrap(),
            )
        };
        let (was1, was2) = (was(&v1), was(&v2));
        let moved = ws.join("node_modules/.kit-old");
        let until = Instant::now() + LOCK_WAIT;
        let touched = touch_one_by(
            &kit,
            SystemTime::now(),
            until,
            || (),
            || {
                if aside {
                    fs::rename(&folder, &moved).unwrap();
                } else {
                    fs::remove_dir_all(&folder).unwrap();
                }
                std::os::unix::fs::symlink(store.join(to), &folder).unwrap();
            },
        );
        let case = format!("{to}, aside {aside}");
        assert_eq!((was(&v1), was(&v2)), (was1, was2), "{case}");
        for v in ["kit@1", "kit@2"] {
            assert_eq!(
                fs::read_dir(store.join(v)).unwrap().count(),
                1,
                "{case}: {v}"
            );
        }
        if aside {
            assert!(touched.is_ok(), "{case}");
            let m = fs::metadata(moved.join("Kit.h")).unwrap();
            assert_eq!(m.nlink(), 1, "{case}");
            assert!(m.modified().unwrap() > an_hour_ago + HOUR / 2, "{case}");
            assert_eq!(fs::read_dir(&moved).unwrap().count(), 1, "{case}");
        } else {
            assert!(matches!(touched, Err(Untouched::Shared)), "{case}");
        }
    }
}

/// A copy whose rename over the name fails (here the name made a folder after the check) is removed: nothing is left
/// beside the name, the file is left named, and the store's file keeps its time.
#[test]
fn a_copy_whose_rename_fails_is_removed() {
    let d = scratch("touch-rename-fails").canonicalize().unwrap();
    let (ws, store) = (d.join("ws"), d.join("store"));
    let stored = file(&store.join("Kit.h"), "#define KIT 2\n");
    let kit = ws.join("node_modules/kit/Kit.h");
    fs::create_dir_all(kit.parent().unwrap()).unwrap();
    fs::hard_link(&stored, &kit).unwrap();
    let an_hour_ago = SystemTime::now() - HOUR;
    set_modified(&stored, an_hour_ago);
    let touched = touch_one_by(
        &kit,
        SystemTime::now(),
        Instant::now() + LOCK_WAIT,
        || (),
        || {
            fs::remove_file(&kit).unwrap();
            file(&kit.join("Inside.h"), "#define INSIDE 1\n");
        },
    );
    assert!(matches!(touched, Err(Untouched::Shared)));
    assert_eq!(modified(&stored), an_hour_ago);
    let names: Vec<_> = fs::read_dir(kit.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["Kit.h"]);
}

/// The checkout itself swapped, while the touch waited for the lock, for a link to another checkout of the same
/// layout (its real path was taken before): no link on the way to a folder is followed, so the other checkout's
/// shared file keeps its inode and time, and the file is left named.
#[test]
fn a_checkout_swapped_for_a_link_while_waiting_is_not_followed() {
    let d = scratch("touch-swapped-checkout").canonicalize().unwrap();
    let (ws, other) = (d.join("ws"), d.join("ws2"));
    let stored = file(&d.join("store/Kit.h"), "#define KIT 2\n");
    let rel = "node_modules/kit/Kit.h";
    for w in [&ws, &other] {
        fs::create_dir_all(w.join(rel).parent().unwrap()).unwrap();
        fs::hard_link(&stored, w.join(rel)).unwrap();
    }
    let an_hour_ago = SystemTime::now() - HOUR;
    set_modified(&stored, an_hour_ago);
    let ino = fs::metadata(&stored).unwrap().ino();
    let touched = touch_one_by(
        &ws.join(rel),
        SystemTime::now(),
        Instant::now() + LOCK_WAIT,
        || {
            fs::rename(&ws, d.join("ws-old")).unwrap();
            std::os::unix::fs::symlink(&other, &ws).unwrap();
        },
        || (),
    );
    assert!(matches!(touched, Err(Untouched::Unset)));
    let theirs = fs::metadata(other.join(rel)).unwrap();
    assert_eq!(
        (theirs.ino(), modified(&other.join(rel))),
        (ino, an_hour_ago)
    );
}

/// A copy that does not open after its clone (here made unreadable between the two) is removed: nothing is left
/// beside the name. Never as root, whom no mode stops.
#[test]
fn a_copy_that_does_not_open_is_removed() {
    if crate::tests::uid() == 0 {
        return;
    }
    let d = scratch("touch-copy-unreadable").canonicalize().unwrap();
    let stored = file(&d.join("store/Kit.h"), "#define KIT 2\n");
    let kit = d.join("ws/node_modules/kit/Kit.h");
    fs::create_dir_all(kit.parent().unwrap()).unwrap();
    fs::hard_link(&stored, &kit).unwrap();
    let opened = open(&kit).unwrap();
    let meta = opened.metadata().unwrap();
    let place = Place::checked(&kit, &meta).unwrap();
    let copy = kit.with_file_name(".Kit.h.draftvm-own");
    let made = place.own_by(&opened, &meta, || {
        fs::set_permissions(&copy, fs::Permissions::from_mode(0o000)).unwrap()
    });
    assert!(made.is_err());
    let names: Vec<_> = fs::read_dir(kit.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["Kit.h"]);
}

/// A name put at the copy's between its clone and its open, a hard link to another version's file, a link to one or a
/// FIFO, is never given this file's mode or the checkout's name: `own` fails, the name is removed, and the other file
/// keeps its mode, its one name and its time.
#[test]
fn a_name_put_at_the_copys_after_its_clone_is_refused() {
    for put in ["hard", "symlink", "fifo"] {
        let d = scratch(&format!("touch-copy-replaced-{put}"))
            .canonicalize()
            .unwrap();
        let stored = file(&d.join("store/kit@1/Kit.h"), "#define KIT 1\n");
        let other = file(&d.join("store/kit@2/Kit.h"), "#define KIT 2\n");
        fs::set_permissions(&other, fs::Permissions::from_mode(0o444)).unwrap();
        let an_hour_ago = SystemTime::now() - HOUR;
        set_modified(&other, an_hour_ago);
        let kit = d.join("ws/node_modules/kit/Kit.h");
        fs::create_dir_all(kit.parent().unwrap()).unwrap();
        fs::hard_link(&stored, &kit).unwrap();
        let opened = open(&kit).unwrap();
        let meta = opened.metadata().unwrap();
        let place = Place::checked(&kit, &meta).unwrap();
        let copy = kit.with_file_name(".Kit.h.draftvm-own");
        let made = place.own_by(&opened, &meta, || {
            fs::remove_file(&copy).unwrap();
            match put {
                "hard" => fs::hard_link(&other, &copy).unwrap(),
                "symlink" => std::os::unix::fs::symlink(&other, &copy).unwrap(),
                _ => crate::tests::sys::mkfifo(&copy),
            }
        });
        assert!(made.is_err(), "{put}");
        let o = fs::metadata(&other).unwrap();
        let other_is = (o.mode() & 0o777, o.nlink(), modified(&other));
        assert_eq!(other_is, (0o444, 1, an_hour_ago), "{put}");
        let names: Vec<_> = fs::read_dir(kit.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["Kit.h"], "{put}");
    }
}
