//! Folders on the way to a keyed input or an install marker are asked for their identity, not their times: a child
//! added or removed during the build is recorded (CocoaPods' resource list in `Pods/`, the `project.xcworkspace`
//! xcodebuild makes in a fresh checkout's project), and every way to put other bytes under the same path is still
//! refused: a folder renamed over, renamed away and back, replaced by a link to itself, a link retargeted and back. A
//! record with no lookup of its key in this process asks the times, as before.

use super::*;

fn above(folder: &str, file: &str) -> Recorded {
    Recorded::Skipped {
        why: format!("{folder}, a folder or link above {file}, changed after the build started"),
    }
}

/// A rig whose `Pods/` holds the install marker, as a React Native app's does after `pod install`.
fn with_pods(name: &str) -> Rig {
    let rig = Rig::new(name);
    rig.repo
        .write(".gitignore", "local.cfg\nnode_modules/\nPods/\n");
    rig.repo.write("ios/Podfile.lock", "PODS: []\n");
    rig.repo.write("ios/Pods/Manifest.lock", "PODS: []\n");
    rig.repo.commit();
    rig
}

/// The CocoaPods shape: `[CP] Copy Pods Resources` makes and deletes `Pods/resources-to-copy-<target>.txt` on every
/// build that runs it, beside the marker `Pods/Manifest.lock`, a keyed input. The folder keeps its identity:
/// recorded, then a hit.
#[test]
fn a_child_made_and_deleted_in_the_markers_folder_during_the_build_is_recorded() {
    let rig = with_pods("id-cocoapods");
    let key = rig.miss();
    let started = build_start();
    let list = rig.repo.dir.join("ios/Pods/resources-to-copy-App.txt");
    fs::write(&list, "a.bundle\n").expect("the list");
    fs::remove_file(&list).expect("deleted");
    let recorded = rig.record_at(&key, started);
    assert!(matches!(recorded, Recorded::Stored), "{recorded:?}");
    assert_eq!(rig.hit().key, key);
}

/// The fresh checkout's shape: xcodebuild makes `project.xcworkspace/xcshareddata/swiftpm/configuration` in a project
/// that has none, a folder above the keyed `project.pbxproj`. Recorded: a fresh checkout's first build stores its
/// pack.
#[test]
fn folders_made_in_the_project_during_the_build_are_recorded() {
    let rig = Rig::new("id-xcworkspace");
    let key = rig.miss();
    let started = build_start();
    let made = rig
        .repo
        .dir
        .join("ios/App.xcodeproj/project.xcworkspace/xcshareddata/swiftpm/configuration");
    fs::create_dir_all(made).expect("the folders");
    let recorded = rig.record_at(&key, started);
    assert!(matches!(recorded, Recorded::Stored), "{recorded:?}");
}

/// A child added that is itself an input is caught all the same: the key is made again at the record and moved.
#[test]
fn a_child_added_that_is_an_input_moves_the_key_and_is_refused() {
    let rig = Rig::new("id-new-input");
    let key = rig.miss();
    let started = build_start();
    rig.repo.write("ios/Extra.swift", "let x = 1");
    assert_eq!(
        rig.record_at(&key, started),
        Recorded::Skipped {
            why: "the native inputs changed during the build: ios/Extra.swift changed after the build started"
                .into()
        }
    );
}

/// A folder above a keyed input renamed over by another folder made before the build, its file of the same bytes and
/// times: neither the key nor the file's times say anything, the folder's identity does.
#[test]
fn a_folder_renamed_over_is_refused() {
    let rig = with_pods("id-renamed-over");
    let other = rig.root.join("other-pods");
    fs::create_dir_all(&other).expect("the folder");
    fs::write(other.join("Manifest.lock"), "PODS: []\n").expect("the marker");
    let key = rig.miss();
    let started = build_start();
    let pods = rig.repo.dir.join("ios/Pods");
    fs::rename(&pods, rig.root.join("aside")).expect("aside");
    fs::rename(&other, &pods).expect("in");
    let refused = rig.record_at(&key, started);
    assert_eq!(refused, above("ios/Pods", "ios/Pods/Manifest.lock"));
}

/// A folder replaced by a link to itself (moved aside, a link to it in its place), inside the checkout or out:
/// never recorded (the manifest refuses a link out, the key moves with a link in, and the folder's identity is
/// another either way).
#[test]
fn a_folder_replaced_by_a_link_to_itself_is_refused() {
    for (name, real) in [
        ("id-link-out", "../../cache/pods-real"),
        ("id-link-in", "Pods.real"),
    ] {
        let rig = with_pods(name);
        let key = rig.miss();
        let started = build_start();
        let pods = rig.repo.dir.join("ios/Pods");
        fs::rename(&pods, pods.parent().unwrap().join(real)).expect("aside");
        std::os::unix::fs::symlink(real, &pods).expect("the link");
        let refused = rig.record_at(&key, started);
        assert!(
            matches!(&refused, Recorded::Skipped { .. }),
            "{name}: {refused:?}"
        );
    }
}

/// A link above a keyed input retargeted and put back: the key is the same, and the link is another one (a new inode
/// for every link made).
#[test]
fn a_link_retargeted_and_back_is_refused() {
    let rig = Rig::new("id-link-back");
    rig.repo.write("ios/ConfigA/Local.xcconfig", "A=1");
    rig.repo.write("ios/ConfigB/Local.xcconfig", "A=2");
    rig.repo.symlink("ConfigA", "ios/Config");
    rig.repo.commit();
    let key = rig.miss();
    let started = build_start();
    let link = rig.repo.dir.join("ios/Config");
    fs::remove_file(&link).expect("away");
    std::os::unix::fs::symlink("ConfigB", &link).expect("retargeted");
    rig.product("binary of A=2");
    fs::remove_file(&link).expect("away");
    std::os::unix::fs::symlink("ConfigA", &link).expect("back");
    let refused = rig.record_at(&key, started);
    assert!(
        matches!(&refused, Recorded::Skipped { why } if why.contains("ios/Config")),
        "{refused:?}"
    );
}

/// A link on the way to a keyed input, retargeted and put back while the build runs: its target text and the key are
/// as before, and a new link's two times are one value, so only its identity (another inode) says it is another link.
#[test]
fn a_link_on_the_way_retargeted_and_back_is_refused_by_its_identity() {
    let rig = Rig::new("id-link-on-the-way");
    rig.repo.write(
        ".gitignore",
        "local.cfg\nnode_modules/\nPods\nPodsA/\nPodsB/\n",
    );
    rig.repo.write("ios/PodsA/Manifest.lock", "PODS: []\n");
    rig.repo.write("ios/PodsB/Manifest.lock", "PODS: [B]\n");
    rig.repo.symlink("PodsA", "ios/Pods");
    rig.repo.commit();
    let key = rig.miss();
    let started = build_start();
    let link = rig.repo.dir.join("ios/Pods");
    fs::remove_file(&link).expect("away");
    std::os::unix::fs::symlink("PodsB", &link).expect("retargeted");
    rig.product("binary of B");
    fs::remove_file(&link).expect("away");
    std::os::unix::fs::symlink("PodsA", &link).expect("back");
    let refused = rig.record_at(&key, started);
    assert!(
        matches!(&refused, Recorded::Skipped { why } if why.contains("ios/Pods")),
        "{refused:?}"
    );
}

/// `--build always` makes no lookup of the pack, and its record still asks the identities: they are taken before
/// the build all the same. A record with no lookup of its key in this process (another process's store handle)
/// asks the times, as before: the CocoaPods shape is then refused, never served on a guess.
#[test]
fn identities_are_taken_for_build_always_and_never_trusted_from_another_process() {
    let rig = with_pods("id-always");
    let always = Request {
        always: true,
        ..rig.req()
    };
    let Decision::Always { key } = rig.packs.decide(&always) else {
        panic!("always");
    };
    let started = build_start();
    let list = rig.repo.dir.join("ios/Pods/resources-to-copy-App.txt");
    fs::write(&list, "a.bundle\n").expect("the list");
    fs::remove_file(&list).expect("deleted");
    let recorded = rig.packs.record(
        &always,
        &key,
        &rig.app,
        &Built {
            boundary: started,
            ..rig.built()
        },
    );
    assert!(matches!(recorded, Ok(Recorded::Stored)), "{recorded:?}");
    let rig = with_pods("id-other-process");
    let key = rig.miss();
    let started = build_start();
    let list = rig.repo.dir.join("ios/Pods/resources-to-copy-App.txt");
    fs::write(&list, "a.bundle\n").expect("the list");
    fs::remove_file(&list).expect("deleted");
    let elsewhere = AppPacks::open(&rig.root).expect("another handle");
    let refused = elsewhere.record(
        &rig.req(),
        &key,
        &rig.app,
        &Built {
            boundary: started,
            ..rig.built()
        },
    );
    assert_eq!(
        refused.expect("recorded or not"),
        above("ios/Pods", "ios/Pods/Manifest.lock")
    );
}

/// A process's second lookup, of another key, keeps what the first took: lookups are cleared only past
/// `LOOKUPS_MAX`.
#[test]
fn a_second_lookup_keeps_what_the_first_took() {
    let rig = Rig::new("id-two-lookups");
    let first = rig.miss();
    rig.repo.write("ios/Podfile", "pod 'Other'");
    let second = rig.miss();
    assert_ne!(first, second);
    assert!(rig.packs.lookup_of(&first).is_some());
    assert!(rig.packs.lookup_of(&second).is_some());
}
