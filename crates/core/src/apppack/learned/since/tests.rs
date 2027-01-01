//! When an input counts as changed since a build started: by the later of its modification time and its inode's
//! change time, the start itself included; for a link by the link and by what it leads to; and by each folder and
//! link on the way to it from the checkout.

use super::*;
use crate::apppack::learned::tests::CanonicalOrMake;
use crate::apppack::testrepo::{build_start, set_modified};
use std::os::unix::fs::symlink;

const NANO: Duration = Duration::from_nanos(1);

fn folder(name: &str) -> PathBuf {
    crate::tests::temp(name).canonicalize_or_make()
}

fn inode_changed(path: &Path) -> SystemTime {
    let meta = fs::symlink_metadata(path).expect("metadata");
    UNIX_EPOCH + Duration::new(meta.ctime() as u64, meta.ctime_nsec() as u32)
}

fn stamp_of(path: &Path) -> SystemTime {
    changed_at(&fs::symlink_metadata(path).expect("metadata"))
}

/// The file asked alone: its folder is the checkout, which is never asked.
fn written_since(file: &Path, started: SystemTime) -> bool {
    let root = file.parent().expect("a folder");
    Since::new(root, started).written(file).is_some()
}

fn asked(root: &Path, file: &str, started: SystemTime) -> Option<Written> {
    Since::new(root, started).written(&root.join(file))
}

fn above(folder: &str) -> Option<Written> {
    Some(Written::Above(folder.to_string()))
}

fn write(path: &Path) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("the folder");
    fs::write(path, "x").expect("the file");
}

#[test]
fn a_file_counts_from_the_later_of_its_two_times_and_a_change_exactly_at_the_start_counts() {
    let file = folder("times-file").join("f");
    fs::write(&file, "x").expect("the file");
    // The modification time ahead: a file dated into the future.
    let ahead = SystemTime::now() + Duration::from_secs(3600);
    set_modified(&file, ahead);
    assert_eq!(stamp_of(&file), ahead);
    assert!(written_since(&file, ahead), "exactly at the start");
    assert!(!written_since(&file, ahead + NANO));
    // The change time ahead: a file dated back, as `cp -p` and `mv` leave one.
    let back = SystemTime::now() - Duration::from_secs(3600);
    set_modified(&file, back);
    let changed = inode_changed(&file);
    assert!(changed > back + Duration::from_secs(1800));
    assert_eq!(stamp_of(&file), changed);
    assert!(written_since(&file, changed), "exactly at the start");
    assert!(!written_since(&file, changed + NANO));
    assert!(!written_since(&file.with_extension("gone"), UNIX_EPOCH));
}

#[test]
fn a_link_counts_by_itself_and_by_what_it_leads_to() {
    let dir = folder("times-link");
    let (target, link) = (dir.join("target"), dir.join("link"));
    fs::write(&target, "x").expect("the file");
    // The link made after its target: only the link itself is as late as the start.
    for _ in 0..100 {
        let _ = fs::remove_file(&link);
        symlink("target", &link).expect("the link");
        if stamp_of(&link) > stamp_of(&target) {
            break;
        }
        // Linux's clock for files moves in ticks of milliseconds.
        std::thread::sleep(Duration::from_millis(5));
    }
    let made = stamp_of(&link);
    assert!(made > stamp_of(&target));
    assert!(written_since(&link, made));
    assert!(!written_since(&link, made + NANO));
    assert!(!written_since(&target, made));
    // The target changed after the link was made: only what the link leads to is as late as the start.
    let later = made + Duration::from_secs(3600);
    set_modified(&target, later);
    assert!(written_since(&link, later));
    assert!(!written_since(&link, later + NANO));
    // A link that leads nowhere still counts by itself.
    fs::remove_file(&target).expect("delete");
    assert!(written_since(&link, made));
    assert!(!written_since(&link, made + NANO));
}

#[test]
fn a_change_time_no_file_system_gives_reads_as_1970() {
    assert_eq!(stamp(1, 999_999_999), (1, 999_999_999));
    for (secs, nanos) in [(-1, 0), (1, -1), (1, 1_000_000_000)] {
        assert_eq!(stamp(secs, nanos), (0, 0), "{secs} {nanos}");
    }
}

#[test]
fn each_folder_on_the_way_from_the_checkout_is_asked_and_the_deepest_that_changed_is_named() {
    let top = folder("since-above");
    let root = top.join("ws");
    write(&root.join("a/b/f"));
    write(&top.join("out/g"));
    let started = build_start();
    assert_eq!(asked(&root, "a/b/f", started), None);
    // The checkout's own folder is not asked: a build writes there.
    write(&root.join("new"));
    assert_eq!(asked(&root, "a/b/f", started), None);
    // A child added to a folder moves the folder's change time, as a rename of the folder does.
    write(&root.join("a/new"));
    assert_eq!(asked(&root, "a/b/f", started), above("a"));
    write(&root.join("a/b/new"));
    assert_eq!(asked(&root, "a/b/f", started), above("a/b"));
    // The file itself says more than a folder above it.
    write(&root.join("a/b/f"));
    assert_eq!(asked(&root, "a/b/f", started), Some(Written::Itself));
    // Outside the checkout only the file is asked.
    write(&top.join("out/new"));
    let outside = top.join("out/g");
    assert_eq!(Since::new(&root, started).written(&outside), None);
    write(&outside);
    assert_eq!(
        Since::new(&root, started).written(&outside),
        Some(Written::Itself)
    );
}

#[test]
fn a_link_on_the_way_is_asked_and_followed_whatever_the_form_of_its_target() {
    let root = folder("since-links").join("ws");
    write(&root.join("real/f"));
    write(&root.join("sub/x"));
    symlink("real", root.join("via")).expect("a link");
    symlink("via", root.join("hop")).expect("a link to a link");
    symlink("../real", root.join("sub/up")).expect("a link up");
    symlink("./real", root.join("dot")).expect("a link from here");
    symlink(root.join("real"), root.join("abs")).expect("an absolute link");
    let files = ["hop/f", "sub/up/f", "dot/f", "abs/f"];
    let started = build_start();
    // The checkout's folder changed, and no walk through `..`, `.` or `/` counts it.
    write(&root.join("new"));
    for file in files {
        assert_eq!(asked(&root, file, started), None, "{file}");
    }
    // The folder every link leads to.
    write(&root.join("real/new"));
    for file in files {
        assert_eq!(asked(&root, file, started), above("real"), "{file}");
    }
    // A link in the middle retargeted: the second hop is where the walk now turns.
    let started = build_start();
    fs::remove_file(root.join("via")).expect("the link away");
    symlink("real", root.join("via")).expect("the link again");
    assert_eq!(asked(&root, "hop/f", started), above("via"));
    assert_eq!(asked(&root, "dot/f", started), None);
}

#[test]
fn a_name_is_asked_of_the_file_system_once_for_a_record() {
    let root = folder("since-once").join("ws");
    write(&root.join("d/f1"));
    write(&root.join("d/f2"));
    let started = build_start();
    let mut since = Since::new(&root, started);
    assert_eq!(since.written(&root.join("d/f1")), None);
    write(&root.join("d/new"));
    assert_eq!(since.written(&root.join("d/f2")), None, "asked again");
    assert_eq!(asked(&root, "d/f2", started), above("d"));
}

#[test]
fn links_that_lead_round_count_as_changed_since_what_they_lead_to_cannot_be_asked() {
    let root = folder("since-loop").join("ws");
    fs::create_dir_all(&root).expect("the folder");
    symlink("y", root.join("x")).expect("a link");
    symlink("x", root.join("y")).expect("a link back");
    let later = SystemTime::now() + Duration::from_secs(3600);
    assert_eq!(asked(&root, "x", later), Some(Written::Itself));
    assert_eq!(asked(&root, "x/f", later), Some(Written::Itself));
}

#[test]
fn the_reason_names_the_input_and_what_above_it_changed() {
    assert_eq!(
        Written::Itself.why("a/f"),
        "a/f changed after the build started"
    );
    assert_eq!(
        Written::Above("a".to_string()).why("a/f"),
        "a, a folder or link above a/f, changed after the build started"
    );
}

#[test]
fn a_name_that_cannot_be_asked_counts_as_written_and_one_that_is_gone_does_not() {
    use std::os::unix::fs::PermissionsExt;
    let root = folder("since-locked");
    fs::create_dir_all(root.join("locked")).expect("the folder");
    fs::write(root.join("locked/a.txt"), "a").expect("the file");
    let later = SystemTime::now() + Duration::from_secs(3600);
    assert_eq!(asked(&root, "locked/a.txt", later), None);
    assert_eq!(asked(&root, "locked/gone.txt", later), None);
    assert_eq!(asked(&root, "locked/a.txt/under-a-file", later), None);
    fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o000)).expect("chmod");
    let locked = asked(&root, "locked/a.txt", later);
    fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o755)).expect("chmod");
    assert_eq!(locked, Some(Written::Itself));
}

/// A folder with an identity from the lookup is asked for it: another identity at its path is a change however old
/// its times, its own identity is none however new; and a folder with none from the lookup is asked its times.
#[test]
fn a_folder_the_lookup_saw_is_asked_for_its_identity_and_one_it_did_not_for_its_times() {
    let root = folder("since-identity");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("ios/Pods")).expect("the folders");
    fs::write(root.join("ios/Pods/Manifest.lock"), "m").expect("the marker");
    let file = root.join("ios/Pods/Manifest.lock");
    let seen = Folders::of(&root, std::iter::once(file.clone()));
    assert!(seen.0.contains_key(&root.join("ios/Pods")) && seen.0.contains_key(&root.join("ios")));
    assert!(!seen.0.contains_key(&file) && !seen.0.contains_key(&root));
    // Nothing is after this start: by times no folder moved.
    let later = SystemTime::now() + Duration::from_secs(3600);
    assert_eq!(Since::with(&root, later, Some(&seen)).written(&file), None);
    let mut other = seen.clone();
    other.0.get_mut(&root.join("ios/Pods")).expect("seen").ino ^= 1;
    assert_eq!(
        Since::with(&root, later, Some(&other)).written(&file),
        Some(Written::Above("ios/Pods".into()))
    );
    // A child made now moves the folder's times, which its identity overrules; with no identity, the times say.
    let start = build_start();
    fs::write(root.join("ios/Pods/resources-to-copy-App.txt"), "r").expect("a child");
    assert_eq!(Since::with(&root, start, Some(&seen)).written(&file), None);
    assert_eq!(
        Since::new(&root, start).written(&file),
        Some(Written::Above("ios/Pods".into()))
    );
}
