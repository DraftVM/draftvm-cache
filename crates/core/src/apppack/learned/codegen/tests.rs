//! The listing of a folder codegen writes in: what counts as the same, and what is not listed at all.

use super::*;
use crate::apppack::testrepo::build_start;
use std::os::unix::fs::{symlink, PermissionsExt};

/// `gen/a/b/f`, `gen/a/g` and a link beside `a`.
fn made(name: &str) -> PathBuf {
    let gen = crate::tests::temp(name).join("gen");
    fs::create_dir_all(gen.join("a/b")).expect("the folders");
    fs::write(gen.join("a/b/f"), "f").expect("a file");
    fs::write(gen.join("a/g"), "g").expect("a file");
    symlink("a", gen.join("link")).expect("a link");
    gen
}

#[test]
fn new_times_on_every_folder_leave_a_listing_unmoved_and_anything_else_moves_it() {
    type Change = fn(&Path);
    let changes: [(&str, Change); 7] = [
        ("a file added", |g| fs::write(g.join("a/b/n"), "n").unwrap()),
        ("a file gone", |g| fs::remove_file(g.join("a/g")).unwrap()),
        ("a file written in place", |g| {
            fs::write(g.join("a/g"), "h").unwrap();
        }),
        ("a file replaced", |g| {
            fs::write(g.join("../n"), "g").unwrap();
            fs::rename(g.join("../n"), g.join("a/g")).unwrap();
        }),
        ("a folder replaced", |g| {
            fs::rename(g.join("a/b"), g.join("../b")).unwrap();
            fs::create_dir(g.join("a/b")).unwrap();
            fs::rename(g.join("../b/f"), g.join("a/b/f")).unwrap();
        }),
        ("a folder made", |g| fs::create_dir(g.join("a/c")).unwrap()),
        ("a link to another place", |g| {
            fs::remove_file(g.join("link")).unwrap();
            symlink("a/b", g.join("link")).unwrap();
        }),
    ];
    for (what, change) in changes {
        let gen = made(&format!("codegen-{}", what.replace(' ', "-")));
        let before = Listing::of(&gen).expect("a listing");
        for folder in ["a", "a/b"] {
            let folder = fs::File::open(gen.join(folder)).expect("the folder");
            folder.set_modified(SystemTime::now()).expect("its time");
        }
        let dated = before.unmoved().expect("only folders' times moved");
        assert_eq!(dated.len(), 2, "{what}");
        // A write in the tick of the one before it leaves both times as they were, on Linux's coarse file times.
        build_start();
        change(&gen);
        assert_eq!(before.unmoved(), None, "{what}");
    }
}

#[test]
fn a_folder_is_listed_whole_or_not_at_all() {
    let gen = made("codegen-whole");
    // a, a/b, a/b/f, a/g and the link.
    assert!(Listing::within(&gen, 5).is_some());
    assert_eq!(Listing::within(&gen, 4), None);
    assert_eq!(Listing::of(&gen.join("gone")), None);
    fs::set_permissions(gen.join("a/b"), fs::Permissions::from_mode(0o000)).expect("chmod");
    let locked = Listing::of(&gen);
    fs::set_permissions(gen.join("a/b"), fs::Permissions::from_mode(0o755)).expect("chmod");
    assert_eq!(locked, None);
}

/// The bound at its own number, not a shortened one: a folder
/// of exactly 20,000 entries is listed, and one entry more is not, so a `MAX` moved either way turns it red.
#[test]
fn a_folder_of_max_entries_is_listed_and_one_more_is_not() {
    let gen = crate::tests::temp("codegen-max").join("gen");
    fs::create_dir_all(&gen).expect("the folder");
    for n in 0..20_000 {
        fs::write(gen.join(n.to_string()), "").expect("a file");
    }
    let listed = Listing::of(&gen).is_some();
    fs::write(gen.join("one-more"), "").expect("a file");
    let over = Listing::of(&gen);
    // Gone before the asserts: twenty thousand files a red run left would wait for the next process's bounded sweep
    // (`crate::tests::temp`).
    fs::remove_dir_all(&gen).expect("the files gone");
    assert!(listed, "20,000 entries are listed");
    assert_eq!(over, None, "20,001 are not");
}
