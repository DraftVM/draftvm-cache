//! What `record` stores, holds or skips: two and eight records of one key, an edit during the build, a file the build
//! rewrote, a product or a tree the store does not keep, a store that cannot be written.

use super::faults::blobs;
use super::*;
use std::sync::Barrier;
use std::time::Duration;

#[test]
fn two_records_of_one_key_keep_the_first() {
    let rig = Rig::new("ap-two");
    let key = rig.miss();
    assert_eq!(rig.record(&key), Recorded::Stored);
    let first = rig.hit().product;
    rig.product("binary 2");
    assert_eq!(rig.record(&key), Recorded::Held);
    let second = rig
        .packs
        .land(&rig.app)
        .expect("landed")
        .expect("a bundle")
        .product;
    assert_ne!(first, second);
    assert_eq!(rig.hit().product, first);
}

#[test]
fn eight_lanes_recording_one_key_at_once_store_one_pack() {
    let rig = Rig::new("ap-race");
    let key = rig.miss();
    let start = Barrier::new(8);
    let outcomes: Vec<Recorded> = std::thread::scope(|s| {
        let lanes: Vec<_> = (0..8)
            .map(|_| {
                s.spawn(|| {
                    start.wait();
                    rig.record(&key)
                })
            })
            .collect();
        lanes
            .into_iter()
            .map(|l| l.join().expect("a lane"))
            .collect()
    });
    let stored = outcomes
        .iter()
        .filter(|o| matches!(o, Recorded::Stored))
        .count();
    let held = outcomes
        .iter()
        .filter(|o| matches!(o, Recorded::Held))
        .count();
    assert_eq!((stored, held), (1, 7), "{outcomes:?}");
    assert_eq!(rig.keys(), [key.to_string()]);
    assert_eq!(
        crate::store::entries(&rig.packs.dir().join("tmp")).expect("tmp/"),
        Vec::<PathBuf>::new()
    );
    assert_eq!(rig.served(), tree(&rig.app));
}

#[test]
fn an_edit_during_the_build_stores_nothing() {
    let rig = Rig::new("ap-moved");
    let key = rig.miss();
    rig.repo.write("ios/Podfile", "pod 2");
    let recorded = rig.record(&key);
    assert_eq!(
        recorded,
        Recorded::Skipped {
            why: "the native inputs changed during the build".into()
        }
    );
    assert!(rig.keys().is_empty());
    super::faults::landed_and_reaped_after_the_grace(&rig, &[]);
    // A JavaScript edit during the build moves no key: the product is stored.
    let key = rig.miss();
    rig.repo.write("src/App.tsx", "app 2");
    assert!(matches!(
        rig.packs.record(&rig.req(), &key, &rig.app, &rig.built()),
        Ok(Recorded::Stored)
    ));
}

#[test]
fn a_pod_header_the_build_rewrites_costs_one_extra_build_and_then_hits() {
    // A pod's script phase rewrites another pod's header
    // during the first build after `pod install`. Pods/ here is ignored, as the template ignores it, so the header
    // is one of the installed files the build read.
    let rig = Rig::new("ap-podheader");
    rig.repo
        .write(".gitignore", "local.cfg\nnode_modules/\nPods/\n");
    rig.repo.write("ios/Pods/SDK/SDK.h", "@import SDK;\n");
    rig.repo.commit();
    let header = rig.repo.dir.join("ios/Pods/SDK/SDK.h");
    build_db(&rig.derived, &[rig.node("ios/Pods/SDK/SDK.h")]);
    let key = rig.miss();
    // The first build: the script rewrote the header a second after `xcodebuild` started. Not recorded.
    let started = build_start();
    rig.repo
        .write("ios/Pods/SDK/SDK.h", "#import <SDK/SDK.h>\n");
    let at = started + Duration::from_secs(1);
    set_modified(&header, at);
    let first = rig.record_at(&key, started);
    assert_eq!(
        first,
        Recorded::Skipped {
            why: "ios/Pods/SDK/SDK.h changed after the build started".into()
        }
    );
    // It lists the header for the next build to compare.
    let list = rig.derived.join(crate::apppack::learned::rewritten::LIST);
    assert_eq!(
        fs::read_to_string(&list).ok().as_deref(),
        Some("ios/Pods/SDK/SDK.h\n")
    );
    // The second build starts after the rewrite and leaves the header alone: recorded, the header by its times,
    // and the list it leaves is none; the third is a hit.
    let started = at + Duration::from_secs(1);
    let second = rig.record_at(&key, started);
    assert!(matches!(second, Recorded::Stored), "{second:?}");
    assert!(!list.exists());
    assert_eq!(rig.hit().key, key);
}

#[test]
fn a_product_or_a_tree_the_store_does_not_keep_is_skipped_with_its_reason() {
    let rig = Rig::new("ap-skip");
    let key = rig.miss();
    let skipped = |product: &Path, built: &Built| match rig
        .packs
        .record(&rig.req(), &key, product, built)
        .expect("recorded")
    {
        Recorded::Skipped { why } => why,
        other => panic!("not skipped: {other:?}"),
    };
    let not_app = rig.app.parent().expect("a parent");
    assert_eq!(
        skipped(not_app, &rig.built()),
        format!("{} is no .app bundle", not_app.display())
    );
    assert!(
        skipped(&rig.root.join("Gone.app"), &rig.built()).ends_with("Gone.app is no .app bundle")
    );
    let facts = "x".repeat(4097);
    assert_eq!(
        skipped(
            &rig.app,
            &Built {
                facts: &facts,
                ..rig.built()
            }
        ),
        "the product's facts are over 4096 bytes"
    );
    let no_db = rig.root.join("derived/other");
    assert!(skipped(
        &rig.app,
        &Built {
            derived_data: &no_db,
            ..rig.built()
        }
    )
    .starts_with("no build database at "));
    let before = blobs(&rig);
    std::os::unix::fs::symlink("/etc/hosts", rig.app.join("hosts")).expect("a link");
    assert_eq!(
        skipped(&rig.app, &rig.built()),
        "hosts is a link the store does not keep"
    );
    assert_eq!(blobs(&rig), before); // refused before any of its files landed
    let outside = rig.root.join("not-a-checkout");
    fs::create_dir_all(&outside).expect("the folder");
    let none = rig
        .packs
        .record(
            &Request {
                checkout: &outside,
                ..rig.req()
            },
            &key,
            &rig.app,
            &rig.built(),
        )
        .expect("recorded");
    assert!(matches!(none, Recorded::Skipped { why } if why.starts_with("git rev-parse: ")));
    assert!(rig.keys().is_empty());
    // The same refusals for a key already held: no product id is made up for a bundle the store would not keep.
    fs::remove_file(rig.app.join("hosts")).expect("unlink");
    rig.build();
    std::os::unix::fs::symlink("/etc/hosts", rig.app.join("hosts")).expect("a link");
    assert_eq!(
        skipped(&rig.app, &rig.built()),
        "hosts is a link the store does not keep"
    );
}

#[test]
fn a_store_that_cannot_be_written_records_nothing_and_the_next_record_converges() {
    let rig = Rig::new("ap-full");
    let key = rig.miss();
    let blobs_dir = rig.packs.dir().join("blobs");
    fs::set_permissions(&blobs_dir, fs::Permissions::from_mode(0o500)).expect("read-only");
    let failed = rig.packs.record(&rig.req(), &key, &rig.app, &rig.built());
    fs::set_permissions(&blobs_dir, fs::Permissions::from_mode(0o700)).expect("writable");
    assert!(failed.is_err(), "{failed:?}");
    // Nothing a lookup can see, nothing left on its way; the build's result stands and the next record lands.
    assert!(rig.keys().is_empty());
    assert_eq!(
        crate::store::entries(&rig.packs.dir().join("tmp")).expect("tmp/"),
        Vec::<PathBuf>::new()
    );
    assert_eq!(rig.missed().1, Miss::NoPack);
    assert_eq!(rig.build(), key);
}

#[test]
fn a_submodule_s_folder_written_during_the_build_is_no_edit_of_an_input() {
    // The row of a submodule is its commit: its folder's own time moves whenever a file is made inside it, and the
    // files inside that are inputs are rows of their own.
    let lib = crate::apppack::testrepo::Repo::new("ap-sub-touched-lib");
    lib.write("README.md", "one");
    lib.commit();
    let rig = Rig::new("ap-sub-touched");
    rig.repo.submodule(&lib, "vendor/lib");
    rig.repo.commit();
    let key = rig.miss();
    let built = rig.built();
    let folder = rig.repo.dir.join("vendor/lib");
    set_modified(&folder, built.boundary + Duration::from_secs(5));
    let recorded = rig
        .packs
        .record(&rig.req(), &key, &rig.app, &built)
        .expect("recorded");
    assert!(matches!(recorded, Recorded::Stored), "{recorded:?}");
}

#[test]
fn an_edit_that_moves_the_key_during_the_build_names_what_was_written_since_its_start() {
    // The third review's finding 5: a keyed file some step rewrites on every build is never recorded, and the
    // reason has to say which file.
    let record = |rig: &Rig, key: &PackKey, started: SystemTime| {
        let built = Built {
            boundary: started,
            ..rig.built()
        };
        match rig.packs.record(&rig.req(), key, &rig.app, &built) {
            Ok(Recorded::Skipped { why }) => why,
            other => panic!("not skipped: {other:?}"),
        }
    };
    let moved = "the native inputs changed during the build: ";
    let rig = Rig::new("ap-moved-names");
    rig.repo.write(
        ".gitignore",
        "local.cfg\nnode_modules/\nios/Generated*.xcconfig\n",
    );
    let key = rig.miss();
    let started = build_start();
    rig.repo.write("ios/Generated.xcconfig", "A=1");
    assert_eq!(
        record(&rig, &key, started),
        format!("{moved}ios/Generated.xcconfig changed after the build started")
    );
    // A list is bounded: five names, then how many more.
    for n in 0..7 {
        rig.repo.write(&format!("ios/Generated{n}.xcconfig"), "A=1");
    }
    assert_eq!(
        record(&rig, &key, started),
        format!(
            "{moved}ios/Generated.xcconfig, ios/Generated0.xcconfig, ios/Generated1.xcconfig, \
             ios/Generated2.xcconfig, ios/Generated3.xcconfig and 3 more changed after the build started"
        )
    );
    // A file that went leaves no row to name, and its folder, which only lost a child, keeps its identity: the key
    // moved, and that is the reason.
    let rig = Rig::new("ap-moved-gone");
    let key = rig.miss();
    let started = build_start();
    fs::remove_file(rig.repo.dir.join("ios/Podfile")).expect("delete");
    assert_eq!(record(&rig, &key, started), moved.trim_end_matches(": "));
}

/// A build reads pod headers through CocoaPods' search paths, and llbuild names some as written there:
/// `ios/Pods/<pod>/Core/aes/../Handler.h`, `./`, `//`, a folder's trailing `/.` (18 of about 5,500 nodes of the bare
/// React Native app). Each is recorded as the path the build read (`..` after a real folder taken back, after a link
/// through the link's real path, two forms of one file one entry), so the pack's lists read back and the very next
/// lookup is a hit; a node through a folder that is not there is no input. Before, the installed list held the `..`
/// form, which no lookup reads back: every lookup dropped the pack as corrupt and every build stored it again.
#[test]
fn nodes_with_dots_and_double_slashes_are_recorded_as_the_files_read_and_the_next_lookup_hits() {
    let rig = Rig::new("ap-dot-nodes");
    rig.repo
        .write(".gitignore", "local.cfg\nnode_modules/\nPods/\n");
    for header in ["Core/Handler.h", "Core/aes/Key.h", "a.h", "b.h", "Sub/c.h"] {
        rig.repo
            .write(&format!("ios/Pods/X/{header}"), "#pragma once\n");
    }
    rig.repo.symlink("X", "ios/Pods/Link");
    rig.repo.commit();
    let nodes: Vec<String> = [
        "ios/Pods/X/Core/aes/../Handler.h",
        "ios/Pods/X/Core/Handler.h",
        "ios/Pods/X/./a.h",
        "ios/Pods//X/b.h",
        "ios/Pods/X/Sub/.",
        "ios/Pods/Link/Core/../a.h",
        "ios/Pods/Link/../X/b.h",
        "ios/Pods/Gone/../a.h",
    ]
    .iter()
    .map(|rel| rig.node(rel))
    .collect();
    build_db(&rig.derived, &nodes);
    let key = rig.miss();
    let recorded = rig.record(&key);
    assert!(matches!(recorded, Recorded::Stored), "{recorded:?}");
    assert_eq!(rig.hit().key, key);
    let record = crate::apppack::store::Record::parse(
        &fs::read(rig.packs.dir().join("keys").join(key.as_str())).unwrap(),
        key.as_str(),
    )
    .expect("the record");
    let list = rig
        .packs
        .store
        .read_blob(&record.head.installed, 1 << 20)
        .expect("the list");
    let paths: Vec<String> = crate::apppack::learned::parse_pack_list(&list)
        .expect("the list reads back")
        .1
        .into_iter()
        .map(|i| i.path)
        .collect();
    // `Link/Core/..` is `Link` (Core is a real folder in the link's target); `Link/..` is the target's folder.
    let want = [
        "ios/Pods/Link/a.h",
        "ios/Pods/X/Core/Handler.h",
        "ios/Pods/X/a.h",
        "ios/Pods/X/b.h",
    ];
    assert_eq!(paths, want);
}
