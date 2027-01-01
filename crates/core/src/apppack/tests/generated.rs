//! React Native's codegen in an iOS folder's `build/generated` during the build: on Node 24 and 26 its copy
//! sets the times of every folder it copies into and writes no file, and the build is recorded from the first one on. A
//! build during which anything else changed there is refused as it was before that rule. The
//! build reads each header through CocoaPods' link under `Pods/Headers`: a node under `build/generated` itself is no
//! learned input (`learned::keep`), and a test on one would pass whatever the folders' rule is.

use super::*;
use crate::apppack::testrepo::HOUR;
use std::time::SystemTime;

const CODEGEN: &str = "ios/build/generated/ios/ReactCodegen";
const PROVIDERS: &str = "ios/build/generated/ios/ReactCodegen/RCTModuleProviders.h";
const PROPS: &str = "ios/build/generated/ios/ReactCodegen/react/renderer/components/rnsvg/Props.h";

/// The links the build reads the two through.
const PROVIDERS_LINK: &str = "ios/Pods/Headers/Private/ReactCodegen/RCTModuleProviders.h";
const PROPS_LINK: &str =
    "ios/Pods/Headers/Private/ReactCodegen/react/renderer/components/rnsvg/Props.h";

/// An app after `pod install`, whose build reads two generated headers, one deep in nested folders.
fn after_pod_install(name: &str) -> Rig {
    let rig = Rig::new(name);
    rig.repo.write(
        ".gitignore",
        "local.cfg\nnode_modules/\nios/build/\nios/Pods/\n",
    );
    rig.repo
        .write("ios/build/generated/autolinking/autolinking.json", "{}");
    rig.repo.write(PROVIDERS, "providers");
    rig.repo.write(PROPS, "props");
    for (link, header) in [(PROVIDERS_LINK, PROVIDERS), (PROPS_LINK, PROPS)] {
        let at = rig.repo.dir.join(link);
        fs::create_dir_all(at.parent().expect("a folder")).expect("the folder");
        let up = "../".repeat(link.matches('/').count());
        rig.repo.symlink(&format!("{up}{header}"), link);
    }
    rig.repo.commit();
    build_db(
        &rig.derived,
        &[rig.node(PROVIDERS_LINK), rig.node(PROPS_LINK)],
    );
    rig
}

/// Every folder at or under `top`, as Node 24's and 26's copy leaves it: the modification time of a folder made during
/// the build, set after it, so the change time is later.
fn dated_by_codegen(top: &Path) {
    let twin = SystemTime::now();
    let mut todo = vec![top.to_path_buf()];
    while let Some(folder) = todo.pop() {
        for entry in fs::read_dir(&folder).expect("the folder").flatten() {
            if entry.path().is_dir() {
                todo.push(entry.path());
            }
        }
        set_modified(&folder, twin);
    }
}

fn above(rel: &str, file: &str) -> Recorded {
    Recorded::Skipped {
        why: format!("{rel}, a folder or link above {file}, changed after the build started"),
    }
}

#[test]
fn the_first_build_is_recorded_when_codegen_only_sets_its_folders_times() {
    let rig = after_pod_install("gen-dated");
    let key = rig.miss();
    let started = build_start();
    dated_by_codegen(&rig.repo.dir.join(CODEGEN));
    let recorded = rig.record_at(&key, started);
    assert!(matches!(recorded, Recorded::Stored), "{recorded:?}");
    assert_eq!(rig.hit().key, key);
}

/// Everything else under the folder is what the lookup listed, or its times count: what no question reaches shows in
/// them alone. A file beside the headers, a source a build compiles and no list names, a header deleted once compiled:
/// each refused, whether codegen set the folders' times after it or before.
#[test]
fn anything_but_the_folders_times_changed_there_is_refused() {
    const SOURCE: &str =
        "ios/build/generated/ios/ReactCodegen/react/renderer/components/rnsvg/EventEmitters.cpp";
    type Change = fn(&Path);
    let changes: [(&str, Change); 4] = [
        ("added", |ws| {
            fs::write(ws.join(CODEGEN).join("New.txt"), "new").expect("a file");
        }),
        ("removed", |ws| {
            fs::remove_file(ws.join(CODEGEN).join("Old.txt")).expect("deleted");
        }),
        ("source", |ws| {
            fs::write(ws.join(SOURCE), "v2").expect("the source");
        }),
        ("compiled-and-gone", |ws| {
            fs::write(ws.join(PROVIDERS), "another module").expect("the header");
            fs::remove_file(ws.join(PROVIDERS)).expect("deleted");
        }),
    ];
    for (what, change) in changes {
        for after in [true, false] {
            let rig = after_pod_install("gen-changed");
            let ws = &rig.repo.dir;
            fs::write(ws.join(CODEGEN).join("Old.txt"), "old").expect("a file");
            rig.repo.write(SOURCE, "v1");
            let key = rig.miss();
            let started = build_start();
            if after {
                change(ws);
                dated_by_codegen(&ws.join(CODEGEN));
            } else {
                dated_by_codegen(&ws.join(CODEGEN));
                change(ws);
            }
            let recorded = rig.record_at(&key, started);
            assert!(
                matches!(&recorded, Recorded::Skipped { why } if why.contains(CODEGEN)),
                "{what}, dated after: {after}: {recorded:?}"
            );
            assert!(rig.keys().is_empty(), "{what}");
        }
    }
}

/// A header made, compiled and deleted during the build leaves the listing the lookup's: its folder's two times, moved
/// to one value, say so, with codegen's dates set before it or not at all.
#[test]
fn a_header_made_compiled_and_deleted_during_the_build_is_refused() {
    for dated in [false, true] {
        let rig = after_pod_install("gen-made-and-gone");
        let key = rig.miss();
        let started = build_start();
        let folder = rig.repo.dir.join(CODEGEN);
        if dated {
            dated_by_codegen(&folder);
        }
        fs::write(folder.join("New.h"), "new").expect("the header");
        fs::remove_file(folder.join("New.h")).expect("deleted");
        let recorded = rig.record_at(&key, started);
        assert_eq!(recorded, above(CODEGEN, PROVIDERS_LINK), "dated: {dated}");
    }
}

/// A wrong hit is worse than a miss: whatever the folders' times say, each header the build read is asked by itself.
#[test]
fn a_header_codegen_writes_during_the_build_is_refused_and_one_changed_after_it_is_a_miss() {
    let itself = Recorded::Skipped {
        why: format!("{PROVIDERS_LINK} changed after the build started"),
    };
    for (header, refused) in [
        (PROVIDERS, itself),
        // The other header is asked first: the folders' times count once anything there is another.
        (PROPS, above(CODEGEN, PROVIDERS_LINK)),
    ] {
        let rig = after_pod_install("gen-header");
        let key = rig.miss();
        let started = build_start();
        rig.repo.write(header, "another module");
        dated_by_codegen(&rig.repo.dir.join(CODEGEN));
        assert_eq!(rig.record_at(&key, started), refused);
        assert!(rig.keys().is_empty(), "{header}");
        // The next build reads it as it now is and is recorded; another change is a miss, and put back, a hit.
        assert_eq!(rig.build(), key, "{header}");
        assert!(rig.is_hit(), "{header}");
        rig.repo.write(header, "a third module");
        assert!(!rig.is_hit(), "{header}");
        rig.repo.write(header, "another module");
        assert!(rig.is_hit(), "{header}");
    }
}

/// Another folder put in place, its header older than the build and of other bytes: only its identity says so, and
/// codegen setting its times after does not hide it.
#[test]
fn a_generated_folder_renamed_over_is_refused_with_its_times_set_or_not() {
    for (name, dated) in [("gen-over", false), ("gen-over-dated", true)] {
        let rig = after_pod_install(name);
        let folder = "ios/build/generated/ios/ReactCodegen/react/renderer/components/rnsvg";
        let (at, other) = (rig.repo.dir.join(folder), rig.root.join("other"));
        fs::create_dir_all(&other).expect("the folder");
        fs::write(other.join("Props.h"), "other props").expect("the header");
        let key = rig.miss();
        let started = build_start();
        fs::rename(&at, rig.root.join("aside")).expect("aside");
        fs::rename(&other, &at).expect("in");
        if dated {
            dated_by_codegen(&at);
        }
        assert_eq!(
            rig.record_at(&key, started),
            above(folder, PROPS_LINK),
            "{name}"
        );
    }
}

/// Moved aside and back, its modification time the lookup's: another folder may have been read in between.
#[test]
fn a_generated_folder_renamed_away_and_back_is_refused() {
    let rig = after_pod_install("gen-back");
    let (at, aside) = (rig.repo.dir.join(CODEGEN), rig.root.join("aside"));
    set_modified(&at, SystemTime::now() - HOUR);
    let key = rig.miss();
    let started = build_start();
    fs::rename(&at, &aside).expect("aside");
    fs::rename(&aside, &at).expect("back");
    assert_eq!(rig.record_at(&key, started), above(CODEGEN, PROVIDERS_LINK));
}

/// Codegen's folders alone: one that only learned inputs are in elsewhere keeps the times' rule.
#[test]
fn a_folder_outside_the_generated_ones_keeps_the_times() {
    let rig = after_pod_install("gen-elsewhere");
    let header = "node_modules/rn-foo/ios/Foo.h";
    rig.repo.write(header, "foo");
    build_db(&rig.derived, &[rig.node(header)]);
    let key = rig.miss();
    let started = build_start();
    dated_by_codegen(&rig.repo.dir.join("node_modules/rn-foo/ios"));
    assert_eq!(
        rig.record_at(&key, started),
        above("node_modules/rn-foo/ios", header)
    );
}
