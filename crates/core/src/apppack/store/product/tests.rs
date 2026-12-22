//! A bundle into entries and back, and the bundles the store does not keep.

use super::*;
use crate::apppack::store::tests::{file, names, store, ABC};
use crate::apppack::store::BLOBS;
use crate::apppack::testrepo::tree;

/// One walk of the bundle, then its entries: what `land` does.
fn read(s: &Store, app: &Path) -> io::Result<Result<Vec<Entry>, String>> {
    match Walked::of(app)? {
        Ok(walked) => s.read_product(app, walked).map(Ok),
        Err(why) => Ok(Err(why)),
    }
}

#[test]
fn a_bundle_is_read_into_entries_and_materialised_back_file_for_file() {
    let s = store("st-product");
    let app = s.dir.join("src/App.app");
    for (path, body) in [
        ("Info.plist", "plist"),
        ("App", "binary"),
        ("Frameworks/X.framework/X", "binary"),
        ("a b/ü.txt", ""),
    ] {
        fs::create_dir_all(app.join(path).parent().expect("a parent")).expect("the folder");
        fs::write(app.join(path), body).expect("the file");
        fs::set_permissions(app.join(path), fs::Permissions::from_mode(0o644)).expect("chmod");
    }
    fs::set_permissions(app.join("App"), fs::Permissions::from_mode(0o755)).expect("chmod");
    fs::create_dir_all(app.join("Empty/Nested")).expect("an empty folder");
    std::os::unix::fs::symlink("X", app.join("Frameworks/X.framework/Current")).expect("a link");
    let entries = read(&s, &app)
        .expect("read")
        .expect("a bundle the store keeps");
    let paths: Vec<&str> = entries.iter().map(Entry::path).collect();
    assert_eq!(
        paths,
        [
            "App",
            "Empty/Nested",
            "Frameworks/X.framework/Current",
            "Frameworks/X.framework/X",
            "Info.plist",
            "a b/ü.txt"
        ]
    );
    assert_eq!(names(&s.dir.join(BLOBS)).len(), 3); // "binary" twice is one blob
    let out = s.dir.join("out/App.app");
    fs::create_dir_all(out.parent().expect("a parent")).expect("the folder");
    s.materialize(&entries, &out).expect("materialised");
    assert_eq!(tree(&out), tree(&app));
    assert_eq!(tree(&out)["App"], "file 755 binary");
    assert_eq!(tree(&out)["Info.plist"], "file 644 plist");
    // A second bundle at the same place is refused and the first is untouched.
    assert_eq!(
        s.materialize(&entries, &out).expect_err("taken").kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(tree(&out), tree(&app));
    // The product's id is over what the bundle holds: the same for the same bytes, another for any change.
    let id = product_id(&entries);
    let again = read(&s, &app).expect("read").expect("kept");
    assert_eq!(product_id(&again), id);
    fs::set_permissions(app.join("Info.plist"), fs::Permissions::from_mode(0o755)).expect("chmod");
    let exec = read(&s, &app).expect("read").expect("kept");
    fs::remove_file(app.join("Frameworks/X.framework/Current")).expect("unlink");
    std::os::unix::fs::symlink("Y", app.join("Frameworks/X.framework/Current")).expect("a link");
    let relinked = read(&s, &app).expect("read").expect("kept");
    fs::remove_dir(app.join("Empty/Nested")).expect("rmdir");
    let emptied = read(&s, &app).expect("read").expect("kept");
    let ids = [
        id.clone(),
        product_id(&exec),
        product_id(&relinked),
        product_id(&emptied),
    ];
    assert_eq!(
        ids.iter().collect::<std::collections::BTreeSet<_>>().len(),
        4
    );
}

#[test]
fn a_bundle_missing_a_blob_materialises_nothing() {
    let s = store("st-noblob");
    let entries = [file("A", ABC, 3), file("B", &"1".repeat(64), 3)];
    s.land_bytes(b"abc").expect("a blob");
    let out = s.dir.join("App.app");
    assert_eq!(
        s.materialize(&entries, &out)
            .expect_err("a missing blob")
            .kind(),
        io::ErrorKind::NotFound
    );
    assert!(!out.exists());
}

#[test]
fn a_bundle_holding_a_link_out_of_itself_or_something_that_is_no_file_is_not_kept() {
    let s = store("st-badproduct");
    for (name, to) in [("abs", "/etc/hosts"), ("up", "../../outside")] {
        let app = s.dir.join(name).join("App.app");
        fs::create_dir_all(&app).expect("the bundle");
        std::os::unix::fs::symlink(to, app.join("link")).expect("a link");
        assert_eq!(
            read(&s, &app).expect("read"),
            Err("link is a link the store does not keep".to_string())
        );
    }
    assert!(read(&s, &s.dir.join("absent.app")).is_err());
}

#[test]
fn a_file_s_exec_bit_is_its_owner_s_and_an_empty_bundle_has_no_entry() {
    let s = store("st-exec");
    let app = s.dir.join("src/App.app");
    fs::create_dir_all(&app).expect("the bundle");
    assert_eq!(read(&s, &app).expect("read"), Ok(vec![]));
    for (name, mode) in [("owner", 0o744), ("others", 0o645)] {
        fs::write(app.join(name), name).expect("the file");
        fs::set_permissions(app.join(name), fs::Permissions::from_mode(mode)).expect("chmod");
    }
    fs::create_dir(app.join("Empty")).expect("a folder");
    std::os::unix::fs::symlink("owner", app.join("link")).expect("a link");
    let entries = read(&s, &app).expect("read").expect("kept");
    let exec: Vec<(&str, bool)> = entries
        .iter()
        .filter_map(|e| match e {
            Entry::File { path, exec, .. } => Some((path.as_str(), *exec)),
            _ => None,
        })
        .collect();
    assert_eq!(exec, [("others", false), ("owner", true)]);
}

#[test]
fn a_bundle_of_more_entries_than_the_bound_is_not_kept() {
    let s = store("st-many");
    let app = s.dir.join("App.app");
    fs::create_dir_all(app.join("d")).expect("the bundle");
    for name in ["a", "b", "d/c"] {
        fs::write(app.join(name), "x").expect("the file");
    }
    assert_eq!(walk(&app, 3).expect("read").map(|found| found.len()), Ok(3));
    assert_eq!(
        walk(&app, 2).expect("read").err(),
        Some("the product holds more than 2 entries".to_string())
    );
}
