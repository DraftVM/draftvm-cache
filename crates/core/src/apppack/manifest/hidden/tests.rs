//! The ignored files a key takes, on real checkouts: which are listed, which folders are left out, and what a
//! submodule's own `.gitignore` hides.

use super::*;
use crate::apppack::manifest::tests::{row, HELLO};
use crate::apppack::manifest::Mode;
use crate::apppack::testrepo::Repo;

fn dirs(of: &[&str]) -> BTreeSet<String> {
    of.iter().map(|d| d.to_string()).collect()
}

fn paths(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|r| r.path.as_str()).collect()
}

/// A native source, for these tests: a Swift file or a header.
fn native(path: &str) -> bool {
    path.ends_with(".swift") || path.ends_with(".h")
}

/// The ignored rows of a key that reads `whole` in full and whose build writes to `outputs`.
fn list(manifest: &Manifest, whole: &[&str], outputs: &[&str]) -> Result<Vec<Row>, String> {
    let reads = Reads {
        whole: &dirs(whole),
        outputs: &dirs(outputs),
        native,
        also: |_| false,
    };
    ignored_under(manifest, &Ignored::of(manifest)?, &reads, &|_| false)
}

/// A checkout whose `.gitignore` hides files of every kind under `ios/` and beside it.
fn checkout(name: &str) -> Repo {
    let repo = Repo::new(name);
    repo.write(".gitignore", "*.local\nGenerated/\nbuild/\nPods/\nnode_modules/\nDerivedData/\nxcuserdata/\n.DS_Store\n.env\n");
    repo.write("package.json", "{}");
    repo.write("ios/Podfile", "pod");
    repo.commit();
    for path in [
        "ios/Config.local",
        "ios/Generated/App.xcodeproj/project.pbxproj",
        "ios/Generated/Deep/a/b.swift",
        "ios/Generated/build/out.o",
        "ios/Generated/build/gen.h",
        "ios/Generated/.DS_Store",
        "ios/build/out.o",
        "ios/build/gen.h",
        "ios/Pods/Foo/Foo.h",
        "ios/Pods/Manifest.lock",
        "ios/Pods/Target Support Files/Pods-App/Pods-App.debug.xcconfig",
        "ios/Pods/Target Support Files/Pods-App/Pods-App-dummy.h",
        "ios/Pods/Target Support Files/Foo/deep/Foo.xcconfig",
        "ios/DerivedData/x.h",
        "ios/App.xcodeproj/xcuserdata/me.xcuserdatad/s.h",
        "ios/.DS_Store",
        "ios/node_modules/x/i.h",
        "other/Notes.local",
        "other/Key.local/Secret.swift",
        "vendor/Pods/Manifest.lock",
        ".env",
    ] {
        repo.write(path, "hello\n");
    }
    repo.symlink("Config.local", "ios/Generated/link");
    repo
}

/// CocoaPods' generated xcconfigs and the marker of a `Pods/` no Podfile the manifest holds stands beside.
const PODS: [&str; 3] = [
    "ios/Pods/Target Support Files/Foo/deep/Foo.xcconfig",
    "ios/Pods/Target Support Files/Pods-App/Pods-App.debug.xcconfig",
    "vendor/Pods/Manifest.lock",
];

#[test]
fn the_ignored_files_under_a_folder_are_rows_and_a_build_s_output_folders_are_left_out() {
    let repo = checkout("hd-ios");
    let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
    let rows = list(&manifest, &["ios"], &["ios/build"]).expect("listed");
    assert_eq!(
        paths(&rows),
        [
            "ios/Config.local",
            "ios/Generated/App.xcodeproj/project.pbxproj",
            "ios/Generated/Deep/a/b.swift",
            // Under a `build` folder that is not the iOS folder's own, the native source alone.
            "ios/Generated/build/gen.h",
            "ios/Generated/link",
            PODS[0],
            PODS[1],
            // Outside the folder, a native source wherever it is.
            "other/Key.local/Secret.swift",
            PODS[2],
        ]
    );
    // Each as git would store it: printf 'hello\n' | git hash-object --stdin; a link by its target.
    let (link, files): (Vec<&Row>, Vec<&Row>) = rows.iter().partition(|r| r.path.ends_with("link"));
    assert!(files.iter().all(|r| r.id == HELLO && r.mode == Mode::File));
    assert_eq!(link[0].mode, Mode::Link);
    // With no output folder named, the iOS folder's `build` is a folder like the other.
    let unnamed = list(&manifest, &["ios"], &[]).expect("listed");
    assert_eq!(unnamed.len(), 10);
    assert_eq!(paths(&unnamed)[7], "ios/build/gen.h");
    // The whole checkout: the file beside ios/ too, and not the `.env` or the marker the manifest already holds.
    let all = list(&manifest, &[""], &["ios/build"]).expect("listed");
    assert_eq!(all.len(), 10);
    assert_eq!(paths(&all)[8], "other/Notes.local");
    assert!(manifest.row(".env").is_some() && manifest.row("ios/Pods/Manifest.lock").is_some());
    // No folder read whole, or ones that hold nothing ignored: the native sources, the links and the Pods' files.
    for whole in [&[][..], &["other/none", "absent", "io", "ios0"]] {
        assert_eq!(
            paths(&list(&manifest, whole, &["ios/build"]).expect("listed")),
            [
                "ios/Generated/Deep/a/b.swift",
                "ios/Generated/build/gen.h",
                // A link is a row wherever it is.
                "ios/Generated/link",
                PODS[0],
                PODS[1],
                "other/Key.local/Secret.swift",
                PODS[2],
            ]
        );
    }
    // An edit to an ignored file moves its row.
    repo.write("ios/Config.local", "hello 2\n");
    let edited = list(&manifest, &["ios"], &["ios/build"]).expect("listed");
    assert_ne!(edited[0], rows[0]);
    assert_eq!(edited[1..], rows[1..]);
}

#[test]
fn a_submodule_s_own_ignored_files_are_listed_where_a_folder_meets_it() {
    let lib = Repo::new("hd-sub-lib");
    lib.write(".gitignore", "*.local\n");
    lib.write("ios/Lib.m", "m");
    lib.commit();
    let app = Repo::new("hd-sub-app");
    app.write("a.txt", "x");
    app.commit();
    app.submodule(&lib, "vendor/lib");
    app.commit();
    app.write("vendor/lib/ios/Secret.local", "s");
    app.write("vendor/lib/Top.local", "t");
    let manifest = Manifest::of_checkout(&app.dir).expect("a checkout");
    let list = |of: &[&str]| list(&manifest, of, &[]).expect("listed");
    let whole = ["vendor/lib/Top.local", "vendor/lib/ios/Secret.local"];
    assert_eq!(paths(&list(&[""])), whole);
    assert_eq!(paths(&list(&["vendor"])), whole);
    assert_eq!(paths(&list(&["vendor/lib"])), whole);
    assert_eq!(
        paths(&list(&["vendor/lib/ios"])),
        ["vendor/lib/ios/Secret.local"]
    );
    assert_eq!(paths(&list(&["vendor/library", "ios"])), Vec::<&str>::new());
}

#[test]
fn a_path_is_inside_a_folder_by_its_components_and_unlisted_from_the_first_folder_never_listed() {
    for (path, folder, want) in [
        ("ios/a", "ios", true),
        ("ios", "ios", true),
        ("anything", "", true),
        ("ios0/a", "ios", false),
        ("io", "ios", false),
        ("a/ios", "ios", false),
    ] {
        assert_eq!(inside(path, folder), want, "{path} in {folder}");
    }
    assert_eq!(unlisted("ios/Pods/Foo/a.h"), Some(("Pods", "ios/Pods")));
    assert_eq!(unlisted("Pods"), Some(("Pods", "Pods")));
    assert_eq!(unlisted("a/.git/x"), Some((".git", "a/.git")));
    assert_eq!(
        unlisted("a/node_modules/x/Pods/y"),
        Some(("node_modules", "a/node_modules"))
    );
    assert_eq!(unlisted("ios/Podsy/DerivedDatum/x"), None);
    assert!(listed("") && listed("shared/res") && !listed("a/xcuserdata"));
}

#[test]
fn an_install_marker_is_one_under_node_modules_or_pods_and_a_lockfile_s_is_its_own_manager_s() {
    let marker = [
        "node_modules/.package-lock.json",
        "apps/m/node_modules/.yarn-integrity",
        "node_modules/x/node_modules/.yarn-state.yml",
        "node_modules/.pnpm/lock.yaml",
        "Pods/Manifest.lock",
        "ios/Pods/Manifest.lock",
    ];
    let not = [
        "my_node_modules/.yarn-integrity",
        "node_modules/.modules.yaml",
        ".package-lock.json",
        "node_modules/x/.package-lock.json.bak",
        "MyPods/Manifest.lock",
        "Pods/Manifest.lock.orig",
        "node_modules/.pnpm/x/lock.yaml",
    ];
    assert!(marker.iter().all(|p| is_marker(p)));
    assert_eq!(not.iter().filter(|p| is_marker(p)).count(), 0);
    let id = "1".repeat(40);
    let rows = [
        row("apps/m/node_modules/.yarn-state.yml", &id, Mode::File),
        row("node_modules/.package-lock.json", &id, Mode::File),
        row("node_modules/.pnpm/lock.yaml", &id, Mode::File),
    ];
    let beside = |lock: &str| marker_beside(lock, &rows).map(|r| r.path.as_str());
    assert_eq!(
        beside("package-lock.json"),
        Some("node_modules/.package-lock.json")
    );
    assert_eq!(
        beside("pnpm-lock.yaml"),
        Some("node_modules/.pnpm/lock.yaml")
    );
    assert_eq!(
        beside("apps/m/yarn.lock"),
        Some("apps/m/node_modules/.yarn-state.yml")
    );
    assert_eq!(
        [
            beside("yarn.lock"),
            beside("apps/m/package-lock.json"),
            beside("bun.lock"),
            beside("bun.lockb")
        ],
        [None; 4]
    );
    assert_eq!(beside("Gemfile.lock"), None);
}

#[test]
fn more_ignored_files_than_the_bound_that_the_key_reads_are_refused() {
    let repo = checkout("hd-bound");
    let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
    let (whole, outputs) = (dirs(&["ios"]), dirs(&["ios/build"]));
    let reads = Reads {
        whole: &whole,
        outputs: &outputs,
        native,
        also: |_| false,
    };
    let listing = Ignored::of(&manifest).expect("the listing");
    let within = |max, visits| {
        ignored_within(&manifest, &listing, &reads, &|_| false, max, visits).map(|r| r.len())
    };
    // Ten are found, one of them the marker the manifest already holds.
    assert_eq!(within(10, 1000), Ok(9));
    let refused = "more than 9 ignored files that the key reads".to_string();
    assert_eq!(within(9, 1000), Err(refused));
    // The Pods' files count like any other: with room for the six others only, the first xcconfig is one too many.
    assert!(within(6, 1000).is_err());
}

#[test]
fn more_ignored_files_and_folders_than_the_bound_to_look_through_are_refused() {
    // What is looked through is bounded apart from what is kept: a folder of a million files that are no input
    // is a refusal, not a walk of them all.
    let repo = Repo::new("hd-visits");
    repo.write(".gitignore", "gen/\nPods/\n");
    repo.commit();
    for path in [
        "gen/a.txt",
        "gen/deep/b.txt",
        "Pods/Target Support Files/A/A.xcconfig",
    ] {
        repo.write(path, "x");
    }
    let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
    let (whole, outputs) = (dirs(&[]), dirs(&[]));
    let reads = Reads {
        whole: &whole,
        outputs: &outputs,
        native,
        also: |_| false,
    };
    // gen, a.txt, deep, b.txt and Pods as git lists them; then Pods, Target Support Files, A and its xcconfig.
    let listing = Ignored::of(&manifest).expect("the listing");
    let within = |visits| {
        ignored_within(&manifest, &listing, &reads, &|_| false, 10, visits).map(|r| r.len())
    };
    assert_eq!(within(9), Ok(1));
    assert_eq!(
        within(8),
        Err("more than 8 ignored files and folders to look through".to_string())
    );
    // The folders git listed alone are past this one: the walk stops there, before the Pods.
    assert!(within(4).is_err());
}

/// A compile record of `m.c`.
const M_C: &str = "{ \"directory\": \"/w\", \"file\": \"m.c\", \"arguments\": [\"clang\"]},\n";

#[test]
fn compile_records_are_no_rows_and_count_toward_the_bound() {
    let repo = Repo::new("hd-records");
    repo.write(".gitignore", "gen/\n");
    repo.commit();
    for n in 0..3 {
        repo.write(&format!("gen/m.c.000{n}.json"), M_C);
    }
    repo.write("gen/m.c.0003.json", "{}");
    let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
    let (whole, outputs) = (dirs(&[""]), dirs(&[]));
    let listing = Ignored::of(&manifest).expect("the listing");
    let within = |max| {
        let reads = Reads {
            whole: &whole,
            outputs: &outputs,
            native,
            also: |_| false,
        };
        let rows = ignored_within(&manifest, &listing, &reads, &|_| false, max, 1000)?;
        Ok(paths(&rows).join(" "))
    };
    assert_eq!(within(4), Ok("gen/m.c.0003.json".to_string()));
    let refused = "more than 3 ignored files that the key reads".to_string();
    assert_eq!(within(3), Err(refused));
    // One past the bound a record is read to is a row; one at it is none.
    let long = |len: usize| {
        let text = |pad| {
            format!("{{ \"directory\": \"/w\", \"file\": \"n.c\", \"arguments\": [\"{pad}\"]}},\n")
        };
        text("a".repeat(len - text(String::new()).len()))
    };
    repo.write("gen/n.c.0001.json", &long(1 << 20));
    repo.write("gen/n.c.0002.json", &long((1 << 20) + 1));
    let rows = "gen/m.c.0003.json gen/n.c.0002.json".to_string();
    assert_eq!(within(6), Ok(rows));
}

/// Where the ignore rule names the files, git lists their folder and each of them: one is read and counted once.
#[test]
fn a_compile_record_git_lists_twice_counts_once() {
    let repo = Repo::new("hd-records-twice");
    repo.write(".gitignore", "*.json\n");
    repo.commit();
    for n in 0..3 {
        repo.write(&format!("gen/m.c.000{n}.json"), M_C);
    }
    let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
    let (whole, outputs) = (dirs(&[""]), dirs(&[]));
    let listing = Ignored::of(&manifest).expect("the listing");
    let reads = Reads {
        whole: &whole,
        outputs: &outputs,
        native,
        also: |_| false,
    };
    let within = |max| ignored_within(&manifest, &listing, &reads, &|_| false, max, 1000);
    assert_eq!(paths(&within(3).expect("within 3")), Vec::<String>::new());
    // With no row beside them the records alone are past the bound.
    assert!(within(2).is_err());
}
