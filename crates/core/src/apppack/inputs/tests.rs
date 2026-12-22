//! The rounds that follow links, on real checkouts: which rows a link adds, and the two bounds.

use super::*;
use crate::apppack::manifest::WORK;
use crate::apppack::testrepo::Repo;

fn chosen(manifest: &Manifest, under: &str) -> Chosen {
    Chosen {
        rows: manifest.under(under).cloned().collect(),
        whole: BTreeSet::from([under.to_string()]),
        outputs: BTreeSet::from([format!("{under}/build")]),
        native: BTreeSet::from([under.to_string()]),
    }
}

fn paths(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|r| r.path.as_str()).collect()
}

#[test]
fn a_link_adds_the_file_it_leads_to_or_every_row_of_its_folder_once() {
    let repo = Repo::new("in-links");
    repo.write(".gitignore", "*.local\n/hidden/\n");
    repo.write("shared/res/a.json", "a");
    repo.write("shared/res/deep/b.json", "b");
    repo.write("shared/resident.txt", "no member of shared/res");
    repo.write("shared/one.txt", "1");
    repo.write("ios/App.m", "m");
    repo.write("other/c.txt", "c");
    repo.symlink("../shared/res", "ios/res");
    repo.symlink("../shared/one.txt", "ios/one");
    repo.symlink("one", "ios/again");
    repo.symlink("../../other", "shared/res/more");
    repo.symlink("../hidden/secret.txt", "ios/secret");
    repo.symlink("App.m", "ios/self");
    repo.commit();
    repo.write("shared/res/x.local", "ignored, in a folder a link leads to");
    repo.write("hidden/secret.txt", "s");
    repo.write("hidden/unlinked.txt", "u");
    let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
    let rows = inputs(&manifest, chosen(&manifest, "ios")).expect("the inputs");
    assert_eq!(
        paths(&rows),
        [
            "hidden/secret.txt",
            "ios/App.m",
            "ios/again",
            "ios/one",
            "ios/res",
            "ios/secret",
            "ios/self",
            "other/c.txt",
            "shared/one.txt",
            "shared/res/a.json",
            "shared/res/deep/b.json",
            "shared/res/more",
            "shared/res/x.local",
        ]
    );
    // A file the manifest holds comes with the manifest's own row; one it does not hold is hashed as git would.
    assert_eq!(
        rows.iter().find(|r| r.path == "shared/one.txt"),
        manifest.row("shared/one.txt")
    );
    assert_eq!(rows[0].mode, Mode::File);
    assert_eq!(rows[0].id.len(), 40);
}

#[test]
fn every_round_walks_the_one_ignored_listing_and_reads_no_ignored_file_twice() {
    // Round 1 lists the checkout's ignored files; the link to shared/res makes that folder whole, and round 2 takes
    // its ignored file from the same listing: git's answer depends on the files and the ignore rules alone.
    let repo = Repo::new("in-one-listing");
    repo.write(".gitignore", "*.local\n");
    repo.write("ios/App.m", "m");
    repo.write("shared/res/a.json", "a");
    repo.symlink("../shared/res", "ios/res");
    repo.commit();
    repo.write("ios/Config.local", "taken in round 1");
    repo.write("shared/res/x.local", "taken in round 2");
    let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
    let before = WORK.get();
    let rows = inputs(&manifest, chosen(&manifest, "ios")).expect("the inputs");
    let after = WORK.get();
    assert_eq!(
        paths(&rows),
        [
            "ios/App.m",
            "ios/Config.local",
            "ios/res",
            "shared/res/a.json",
            "shared/res/x.local"
        ]
    );
    // One listing, and each of the two ignored files read once.
    assert_eq!((after.0 - before.0, after.1 - before.1), (1, 2));
}

#[test]
fn links_are_followed_within_a_count_and_a_depth() {
    // a leads to a folder holding b, which leads to a folder holding c: three links, each found a round later.
    let repo = Repo::new("in-bounds");
    repo.write("ios/App.m", "m");
    repo.write("one/f.txt", "1");
    repo.write("two/f.txt", "2");
    repo.write("three/f.txt", "3");
    repo.symlink("../one", "ios/a");
    repo.symlink("../two", "one/b");
    repo.symlink("../three", "two/c");
    repo.commit();
    let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
    let within = |links, rounds| {
        let bounds = Bounds { links, rounds };
        inputs_within(&manifest, chosen(&manifest, "ios"), &bounds).map(|rows| rows.len())
    };
    // The round after the last link is the one that finds no more.
    assert_eq!(within(3, 4), Ok(7));
    assert_eq!(
        within(3, 3),
        Err("links lead to links more than 3 deep".to_string())
    );
    assert_eq!(
        within(2, 4),
        Err("more than 2 links among the key's inputs".to_string())
    );
}

#[test]
fn a_link_to_a_folder_the_key_does_not_list_or_the_build_writes_is_refused() {
    let repo = Repo::new("in-unlisted");
    repo.write(".gitignore", "build/\nPods/\n");
    repo.write("ios/App.m", "m");
    repo.write("ios/build/out.o", "o");
    repo.write("ios/Pods/Foo/Foo.h", "h");
    repo.symlink("build", "ios/products");
    repo.commit();
    let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
    assert_eq!(
        inputs(&manifest, chosen(&manifest, "ios")),
        Err("ios/products links to ios/build, a folder the key does not list".to_string())
    );
    std::fs::remove_file(repo.dir.join("ios/products")).expect("delete");
    repo.symlink("Pods/Foo", "ios/foo");
    let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
    assert_eq!(
        inputs(&manifest, chosen(&manifest, "ios")),
        Err("ios/foo links to ios/Pods/Foo, a folder the key does not list".to_string())
    );
    // Under any `build` folder the ignored files are no rows, so a link to one keys nothing of it.
    std::fs::remove_file(repo.dir.join("ios/foo")).expect("delete");
    repo.write("web/build/index.html", "ignored");
    repo.symlink("../web/build", "ios/web");
    let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
    assert_eq!(
        inputs(&manifest, chosen(&manifest, "ios")),
        Err("ios/web links to web/build, a folder the key does not list".to_string())
    );
    // A file there is one file: hashed.
    std::fs::remove_file(repo.dir.join("ios/web")).expect("delete");
    repo.symlink("Pods/Foo/Foo.h", "ios/Foo.h");
    let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
    let rows = inputs(&manifest, chosen(&manifest, "ios")).expect("the inputs");
    assert_eq!(
        paths(&rows),
        ["ios/App.m", "ios/Foo.h", "ios/Pods/Foo/Foo.h"]
    );
}

#[test]
fn a_link_git_ignores_is_followed_only_under_a_native_folder_or_by_a_native_name() {
    // The whole checkout is read, as recipe tree reads it, and `ios` is its one native folder.
    let tree = |manifest: &Manifest| Chosen {
        rows: manifest.rows.clone(),
        whole: BTreeSet::from([String::new()]),
        outputs: BTreeSet::new(),
        native: BTreeSet::from(["ios".to_string()]),
    };
    let repo = Repo::new("in-follows");
    repo.write(".gitignore", "/local/\n/ios/local/\n");
    repo.write("ios/App.m", "m");
    repo.commit();
    for dir in ["local", "ios/local"] {
        std::fs::create_dir_all(repo.dir.join(dir)).expect("the folder");
    }
    // No row of git's, under no native folder, and neither it nor its target named like a native source.
    repo.symlink("/usr/bin/python3", "local/python");
    let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
    let rows = inputs(&manifest, tree(&manifest)).expect("the inputs");
    let link = rows.iter().find(|r| r.path == "local/python");
    assert_eq!(
        link.map(|r| r.mode),
        Some(Mode::Link),
        "a row, not followed"
    );
    // Each of the four ways a link is followed, alone: every one leads out of the checkout, so each refuses.
    for (to, link) in [
        ("/etc/hosts", "listed"),
        ("/etc/hosts", "ios/local/hosts"),
        ("/etc/hosts", "local/Secrets.xcconfig"),
        ("/opt/gone/Secrets.xcconfig", "local/current"),
    ] {
        repo.symlink(to, link);
        let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
        let refused = inputs(&manifest, tree(&manifest)).expect_err("followed");
        assert!(refused.starts_with(link), "{refused}");
        std::fs::remove_file(repo.dir.join(link)).expect("delete");
    }
}
