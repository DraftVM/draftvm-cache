//! A file put in place while the build ran with a modification time from before it: `mv`, `cp -p`, `tar x`, `unzip`
//! and `rsync -t` all keep a file's time, and a tool that writes whole seconds rounds one down. The inode's change
//! time says when the name got these bytes, so each is not recorded. And a folder renamed over, or a link retargeted,
//! above a file leaves the file's own two times alone (the third review, finding 1): each folder and link from the
//! checkout down to the file is asked too.

use super::*;
use std::process::Command;
use std::time::{Duration, SystemTime};

/// `path`'s modification time put an hour back, as an older file's is.
fn aged(path: &Path) {
    set_modified(path, SystemTime::now() - Duration::from_secs(3600));
}

fn skipped(file: &str) -> Recorded {
    Recorded::Skipped {
        why: format!("{file} changed after the build started"),
    }
}

/// A rig whose build read `rel` (a learned or an installed file), and an older file with other bytes beside it.
fn read_by_the_build(name: &str, rel: &str) -> (Rig, PathBuf) {
    let rig = Rig::new(name);
    rig.repo.write(rel, "v1");
    rig.repo.write("local.cfg", "v2, made earlier");
    rig.repo.commit();
    let older = rig.repo.dir.join("local.cfg");
    aged(&older);
    build_db(&rig.derived, &[rig.node(rel)]);
    (rig, older)
}

#[test]
fn a_file_the_build_read_replaced_by_a_rename_of_an_older_file_is_not_stored() {
    for (name, rel) in [
        ("mv-learned", "assets/logo.png"),
        ("mv-installed", "node_modules/rn-foo/ios/Foo.m"),
    ] {
        let (rig, older) = read_by_the_build(name, rel);
        let key = rig.miss();
        let started = build_start();
        fs::rename(&older, rig.repo.dir.join(rel)).expect("mv");
        assert_eq!(rig.record_at(&key, started), skipped(rel), "{name}");
        assert!(rig.keys().is_empty(), "{name}");
    }
}

#[test]
fn a_file_the_build_read_copied_over_with_its_times_kept_is_not_stored() {
    let rel = "assets/logo.png";
    let (rig, older) = read_by_the_build("cp-p-learned", rel);
    let key = rig.miss();
    let started = build_start();
    let cp = crate::one_spawn::status(
        Command::new("/bin/cp")
            .arg("-p")
            .arg(&older)
            .arg(rig.repo.dir.join(rel)),
    )
    .expect("cp runs");
    assert!(cp.success());
    assert_eq!(rig.record_at(&key, started), skipped(rel));
}

#[test]
fn a_keyed_input_swapped_and_swapped_back_by_renames_is_not_stored() {
    // A, B, A with every time kept: the key made again is the key from before, and the product is of "pod 2".
    let rig = Rig::new("mv-keyed-aba");
    rig.repo.write("local.cfg", "pod 2");
    let key = rig.miss();
    let (pod, keep, other) = (
        rig.repo.dir.join("ios/Podfile"),
        rig.repo.dir.join("ios/Podfile.keep"),
        rig.repo.dir.join("local.cfg"),
    );
    aged(&pod);
    aged(&other);
    let started = build_start();
    fs::rename(&pod, &keep).expect("A aside");
    fs::rename(&other, &pod).expect("B in");
    rig.product("binary of pod 2");
    fs::rename(&pod, &other).expect("B out");
    fs::rename(&keep, &pod).expect("A back");
    assert_eq!(rig.record_at(&key, started), skipped("ios/Podfile"));
}

#[test]
fn a_write_after_the_start_by_a_tool_that_keeps_whole_seconds_is_not_stored() {
    let rel = "assets/logo.png";
    let (rig, _) = read_by_the_build("whole-second", rel);
    let key = rig.miss();
    // A start that is not itself a whole second, so the second it is in is before it.
    let whole = |at: &SystemTime| at.duration_since(UNIX_EPOCH).expect("after 1970");
    let started = std::iter::repeat_with(build_start)
        .find(|at| whole(at).subsec_nanos() != 0)
        .expect("a start");
    let since = whole(&started);
    rig.repo.write(rel, "v2");
    // The second the write was in.
    let second = UNIX_EPOCH + Duration::from_secs(since.as_secs());
    set_modified(&rig.repo.dir.join(rel), second);
    assert_eq!(rig.record_at(&key, started), skipped(rel));
}

fn above(folder: &str, file: &str) -> Recorded {
    Recorded::Skipped {
        why: format!("{folder}, a folder or link above {file}, changed after the build started"),
    }
}

#[test]
fn a_folder_above_a_file_the_build_read_renamed_over_is_not_stored() {
    let installed = "node_modules/rn-foo/ios/Foo.m";
    for (name, rel, folder, why) in [
        (
            "dir-learned",
            "assets/logo.png",
            "assets",
            above("assets", "assets/logo.png"),
        ),
        (
            "dir-installed",
            installed,
            "node_modules/rn-foo/ios",
            above("node_modules/rn-foo/ios", installed),
        ),
        // A package's own folder is a child of `node_modules/`, where the install marker, a keyed input, is: that
        // folder is asked for its identity, which a child renamed in keeps, and the package's folder, on the way to a
        // learned input alone, by its times.
        (
            "dir-package",
            installed,
            "node_modules/rn-foo",
            above("node_modules/rn-foo", installed),
        ),
    ] {
        let rig = Rig::new(name);
        rig.repo.write(rel, "v1");
        // The same file in a folder made earlier, with other bytes: its own two times are from before the build.
        let (old, new) = (rig.repo.dir.join(folder), rig.root.join("made-earlier"));
        let inner = rel.strip_prefix(folder).expect("under the folder");
        fs::create_dir_all(new.join(&inner[1..]).parent().expect("a parent")).expect("the folder");
        fs::write(new.join(&inner[1..]), "v2, made earlier").expect("the file");
        rig.repo.commit();
        build_db(&rig.derived, &[rig.node(rel)]);
        let key = rig.miss();
        let started = build_start();
        fs::rename(&old, rig.root.join("aside")).expect("the folder aside");
        fs::rename(&new, &old).expect("the other in");
        assert_eq!(rig.record_at(&key, started), why, "{name}");
        assert!(rig.keys().is_empty(), "{name}");
    }
}

#[test]
fn a_link_above_a_file_the_build_read_retargeted_is_not_stored() {
    let rig = Rig::new("link-above");
    rig.repo.write("assets-v1/logo.png", "v1");
    rig.repo.write("assets-v2/logo.png", "v2, made earlier");
    rig.repo.symlink("assets-v1", "assets");
    rig.repo.commit();
    build_db(&rig.derived, &[rig.node("assets/logo.png")]);
    let key = rig.miss();
    let started = build_start();
    fs::remove_file(rig.repo.dir.join("assets")).expect("the link away");
    rig.repo.symlink("assets-v2", "assets");
    // The link is a row itself (every link is, `inputs.rs`), so the key moved too, and that is said first; with
    // the key where it was, the link above the file is what refuses (`learned/since/tests.rs`, the walk).
    let why = "the native inputs changed during the build: assets changed after the build started";
    assert_eq!(
        rig.record_at(&key, started),
        Recorded::Skipped { why: why.into() }
    );
}

#[test]
fn a_keyed_input_s_folder_swapped_and_swapped_back_by_renames_is_not_stored() {
    // A, B, A a folder up: the key made again is the key from before, every file has the times it had, and the
    // product is of "A=2".
    let rig = Rig::new("dir-keyed-aba");
    rig.repo.write("ios/App/Local.xcconfig", "A=1");
    rig.repo.commit();
    let (app, hold) = (rig.repo.dir.join("ios/App"), rig.root.join("hold"));
    fs::create_dir_all(hold.join("b")).expect("the folder");
    fs::write(hold.join("b/Local.xcconfig"), "A=2").expect("the file");
    let key = rig.miss();
    let started = build_start();
    fs::rename(&app, hold.join("a")).expect("A aside");
    fs::rename(hold.join("b"), &app).expect("B in");
    rig.product("binary of A=2");
    fs::rename(&app, hold.join("b")).expect("B out");
    fs::rename(hold.join("a"), &app).expect("A back");
    // `ios` only had a child renamed out and in, which keeps its identity; `ios/App` was renamed itself: its change
    // time moved after the start and left its modification time behind.
    assert_eq!(
        rig.record_at(&key, started),
        above("ios/App", "ios/App/Local.xcconfig")
    );
}

#[test]
fn a_file_added_beside_an_input_during_the_build_names_the_folder_and_one_added_elsewhere_costs_nothing(
) {
    // The price of asking the folders: the folder's change time moves with any child added or removed.
    let rig = Rig::new("dir-child");
    rig.repo.write("assets/logo.png", "v1");
    rig.repo.commit();
    build_db(&rig.derived, &[rig.node("assets/logo.png")]);
    let key = rig.miss();
    let started = build_start();
    // Neither the checkout's own folder nor one no input is under is asked.
    rig.repo.write("made-by-the-build.log", "l");
    rig.repo.write("src/generated/x.ts", "x");
    assert!(matches!(rig.record_at(&key, started), Recorded::Stored));
    let rig = Rig::new("dir-child-beside");
    rig.repo.write("assets/logo.png", "v1");
    rig.repo.commit();
    build_db(&rig.derived, &[rig.node("assets/logo.png")]);
    let key = rig.miss();
    let started = build_start();
    rig.repo.write("assets/made-by-the-build.json", "{}");
    assert_eq!(
        rig.record_at(&key, started),
        above("assets", "assets/logo.png")
    );
}

#[test]
fn a_file_made_beside_a_link_during_the_build_costs_nothing() {
    // A link is asked about itself alone: what it leads to is rows of its own, and its folder holds no input for
    // being the link's (the re-check: a stamp file beside `scripts/current` left every build unrecorded).
    let rig = Rig::new("link-beside");
    rig.repo.write("scripts/v1/run.sh", "echo 1");
    rig.repo.symlink("v1", "scripts/current");
    rig.repo.commit();
    let key = rig.miss();
    let started = build_start();
    rig.repo.write("scripts/.stamp", "built");
    assert!(matches!(rig.record_at(&key, started), Recorded::Stored));
}
