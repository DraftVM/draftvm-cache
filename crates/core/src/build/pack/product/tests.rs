//! Whose product an `.app` in a kept tree is.

use super::*;
use crate::tests::scratch;
use std::fs;

/// An `.app` counts as this build's when anything in it changed at or after the build's start, however deep, by
/// its modification time or its inode's change time; times are set, never waited for.
#[test]
fn a_bundle_is_touched_when_anything_in_it_changed_since_the_start() {
    let top = scratch("bp-touched");
    let app = top.join("Shopper.app");
    fs::create_dir_all(app.join("Frameworks/Kit.framework")).unwrap();
    fs::write(app.join("Shopper"), "x").unwrap();
    fs::write(app.join("Frameworks/Kit.framework/Kit"), "k").unwrap();
    let hour = Duration::from_secs(3600);
    let later = SystemTime::now() + hour;
    assert!(!touched_since(&app, later));
    assert!(touched_since(&app, SystemTime::now() - hour));
    assert!(!touched_since(&top.join("none.app"), UNIX_EPOCH));
    // A file deep inside, dated after the start by its modification time alone.
    let deep = fs::File::options()
        .write(true)
        .open(app.join("Frameworks/Kit.framework/Kit"))
        .unwrap();
    deep.set_modified(later + hour).unwrap();
    assert!(touched_since(&app, later));
    deep.set_modified(UNIX_EPOCH).unwrap();
    // Dated back by its modification time, it is still changed by its inode's time: `set_modified` moved that.
    assert!(touched_since(
        &app.join("Frameworks/Kit.framework/Kit"),
        SystemTime::now() - hour
    ));
    assert!(!touched_since(&app, later));
    // The edge: changed exactly at the start counts.
    let at = fs::metadata(app.join("Shopper"))
        .unwrap()
        .modified()
        .unwrap();
    deep.set_modified(at).unwrap();
    let changed = fs::metadata(app.join("Frameworks/Kit.framework/Kit")).unwrap();
    let ctime = UNIX_EPOCH + Duration::new(changed.ctime() as u64, changed.ctime_nsec() as u32);
    assert!(touched_since(
        &app.join("Frameworks/Kit.framework/Kit"),
        ctime
    ));
    assert!(!touched_since(
        &app.join("Frameworks/Kit.framework/Kit"),
        ctime + Duration::from_nanos(1)
    ));
}

/// What Xcode leaves of a build in the kept tree: its description's manifest, naming its app's output (`outputs` as
/// JSON strings); its signature appended to the file of them unless it is already the last line, as Xcode does; and
/// `build.db` written, dated two hours ahead, so a build ran since any start before then. Times are set, never
/// waited for.
fn describe(tree: &Path, signature: &str, outputs: &[String]) {
    let data = tree.join(DESCRIPTIONS);
    fs::create_dir_all(data.join(format!("{signature}.xcbuilddata"))).unwrap();
    let listed: Vec<String> = outputs
        .iter()
        .map(|o| serde_json::Value::String(o.clone()).to_string())
        .collect();
    fs::write(
        data.join(format!("{signature}.xcbuilddata/manifest.json")),
        format!(
            r#"{{"commands":{{"c":{{"outputs":[{}]}}}}}}"#,
            listed.join(",")
        ),
    )
    .unwrap();
    let mut prior = fs::read_to_string(data.join(PRIOR)).unwrap_or_default();
    if prior.lines().last() != Some(signature) {
        prior.push_str(signature);
        prior.push('\n');
        fs::write(data.join(PRIOR), prior).unwrap();
    }
    ran_at(tree, SystemTime::now() + Duration::from_secs(7200));
}

/// Dates the kept tree's `build.db` `at`, as llbuild's write of it in a build at that time does.
fn ran_at(tree: &Path, at: SystemTime) {
    let db = tree.join(DESCRIPTIONS).join(BUILD_DB);
    let file = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(db)
        .unwrap();
    file.set_modified(at).unwrap();
}

const A: &str = "0ee5fc05fcc0f916bc6bc308766177a2";
const B: &str = "3a0dee969509a7b4930ea5006370f5df";
const C: &str = "cccccccccccccccccccccccccccccccc";
const D: &str = "dddddddddddddddddddddddddddddddd";

/// The product is the one `.app` folder of the configuration's products folder, and only when the description the
/// last build used makes the app there, appended by that build or, for a null build, by an earlier one; with no
/// build in the tree since the start, only when the build changed it.
#[test]
fn the_product_is_the_one_app_the_builds_description_makes() {
    let tree = scratch("bp-find");
    let products = tree.join("Build/Products/Debug-iphonesimulator");
    let hour = Duration::from_secs(3600);
    let earlier = SystemTime::now() - hour;
    let later = SystemTime::now() + hour;
    let none = find(&tree, "Debug", earlier).unwrap_err();
    assert_eq!(
        none,
        "the build left no app in Xcode's folder for Debug Simulator apps (entity not found)"
    );
    fs::create_dir_all(&products).unwrap();
    // Neither a file named like a bundle nor a folder that is none is a product.
    fs::write(products.join("Stray.app"), "").unwrap();
    fs::create_dir_all(products.join("Shopper.app.dSYM")).unwrap();
    assert_eq!(
        find(&tree, "Debug", earlier),
        Err("the build left no app in Xcode's folder for Debug Simulator apps".into())
    );
    let app = products.join("Shopper.app");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("Shopper"), "x").unwrap();
    // No build in the tree: changed since the start, or not this build's.
    assert_eq!(find(&tree, "Debug", earlier), Ok(app.clone()));
    let unread = find(&tree, "Debug", later).unwrap_err();
    assert_eq!(
        unread,
        format!(
            "Shopper.app was not made by this build, and its build description could not be read (no build ran in this \
             kept tree ({BUILD_DB} was not written by this build))"
        )
    );
    // The last build's description makes the app here: its product, changed or not.
    let here = format!("<Touch {}>", app.display());
    describe(&tree, A, std::slice::from_ref(&here));
    assert_eq!(find(&tree, "Debug", later), Ok(app.clone()));
    // A null build: the signature is already the last line, so Xcode appends nothing, and the line is its own.
    let before = fs::read(tree.join(DESCRIPTIONS).join(PRIOR)).unwrap();
    describe(&tree, A, std::slice::from_ref(&here));
    assert_eq!(
        fs::read(tree.join(DESCRIPTIONS).join(PRIOR)).unwrap(),
        before
    );
    assert_eq!(find(&tree, "Debug", later), Ok(app.clone()));
    // A later build made its app elsewhere: the one here is not its product, though it changed since the start.
    describe(
        &tree,
        B,
        &[format!("<Touch {}/x/Shopper.app>", tree.display())],
    );
    let moved = "Shopper.app in Xcode's folder for Debug Simulator apps was not made by this build";
    assert_eq!(find(&tree, "Debug", earlier), Err(moved.into()));
    // Asked the same again, a null build: still that description, still not its product.
    describe(
        &tree,
        B,
        &[format!("<Touch {}/x/Shopper.app>", tree.display())],
    );
    assert_eq!(find(&tree, "Debug", earlier), Err(moved.into()));
    // The last line decides: back to the first description, appended again.
    describe(&tree, A, &[here]);
    assert_eq!(find(&tree, "Debug", later), Ok(app.clone()));
    // Another configuration's folder is another's.
    assert!(find(&tree, "Release", earlier).is_err());
    // Another scheme's app, built here before: each build's own is its product.
    let other = products.join("Other.app");
    let there = format!("<Touch {}>", other.display());
    fs::create_dir_all(&other).unwrap();
    assert_eq!(find(&tree, "Debug", later), Ok(app.clone()));
    describe(&tree, C, std::slice::from_ref(&there));
    assert_eq!(find(&tree, "Debug", later), Ok(other));
    // One scheme that makes both has no one product.
    describe(&tree, D, &[format!("<Touch {}>", app.display()), there]);
    assert_eq!(
        find(&tree, "Debug", earlier),
        Err(
            "this scheme builds 2 apps, Other.app and Shopper.app; pass a scheme that builds one"
                .into()
        )
    );
    // With no build in the tree since the start, the scheme is not blamed for an earlier one's app.
    let unread = find(&tree, "Debug", later + 2 * hour).unwrap_err();
    let two = "there are 2 apps, Other.app and Shopper.app, and which of them this build made could not be read (";
    assert!(unread.starts_with(two), "{unread}");
}

/// The description is read only when it is the one this build used: a build ran in the tree since the start (its
/// `build.db` written), the last line of the signatures file a signature of 32 hex digits, never a path, read from
/// the file's end; a manifest that is UTF-8 and under its bound; the app's output whole, so a longer path that merely
/// begins with the app's is no match, a path JSON escapes is matched as JSON spells it, and a path under
/// `/private/tmp` as Xcode writes it, under `/tmp`.
#[test]
fn a_description_is_read_only_as_xcode_writes_it_for_this_build() {
    let tree = scratch("bp-described");
    let app = tree.join("Build/Products/Debug-iphonesimulator/My \"Shop\".app");
    let data = tree.join(DESCRIPTIONS);
    let start = SystemTime::now() - Duration::from_secs(3600);
    let read = |app: &Path| described(&tree, app, start);
    assert!(read(&app).is_err(), "no file");
    describe(&tree, A, &[format!("<Touch {}>", app.display())]);
    assert_eq!(read(&app), Ok(true), "escaped as JSON");
    // No build ran in this tree since the start: the last line is an earlier build's (an `install`, which keeps its
    // descriptions elsewhere, leaves it so).
    let late = SystemTime::now() + Duration::from_secs(3 * 3600);
    assert_eq!(
        described(&tree, &app, late),
        Err(format!(
            "no build ran in this kept tree ({BUILD_DB} was not written by this build)"
        ))
    );
    for last in [
        "../../../etc",
        "0ee5fc05fcc0f916bc6bc308766177a",
        "0ee5fc05fcc0f916bc6bc308766177a2x",
        "",
    ] {
        fs::write(data.join(PRIOR), format!("{A}\n{last}\n")).unwrap();
        let got = read(&app);
        match last {
            "" => assert_eq!(got, Ok(true), "a blank last line is skipped"),
            _ => assert_eq!(
                got,
                Err(format!("{PRIOR} names no build description")),
                "{last:?}"
            ),
        }
    }
    // Only the end is read: a file of many builds' lines, its last one this build's.
    let many = format!("{B}\n").repeat(1000) + &format!("{A}\n");
    fs::write(data.join(PRIOR), many).unwrap();
    assert_eq!(read(&app), Ok(true));
    fs::write(data.join(PRIOR), format!("{B}\n")).unwrap();
    let missing = read(&app).unwrap_err();
    assert!(missing.starts_with("manifest.json: "), "{missing}");
    describe(&tree, B, &[format!("<Touch {}.extra>", app.display())]);
    assert_eq!(read(&app), Ok(false), "a longer path is no match");
    // Xcode writes a `-derivedDataPath` under `/private/tmp` as `/tmp/...`; `/private/tmpx` is no such path.
    describe(&tree, B, &["<Touch /tmp/zz/Shopper.app>".into()]);
    assert_eq!(read(Path::new("/private/tmp/zz/Shopper.app")), Ok(true));
    assert_eq!(read(Path::new("/tmp/zz/Shopper.app")), Ok(true));
    assert_eq!(read(Path::new("/private/tmpzz/Shopper.app")), Ok(false));
    describe(&tree, B, &["<Touch /private/tmp/zz/Shopper.app>".into()]);
    assert_eq!(read(Path::new("/private/tmp/zz/Shopper.app")), Ok(true));
    assert_eq!(read(Path::new("/tmp/zz/Shopper.app")), Ok(false));
    fs::write(
        data.join(format!("{B}.xcbuilddata/manifest.json")),
        b"\xff\xfe",
    )
    .unwrap();
    assert_eq!(read(&app), Err("its manifest is not UTF-8".into()));
}

/// A bounded read takes a file of exactly its bound, whole, and refuses one byte more.
#[test]
fn a_bounded_read_takes_a_file_at_its_bound_and_refuses_one_byte_more() {
    let top = scratch("bp-bounded");
    fs::write(top.join("at"), "12345").unwrap();
    assert_eq!(bounded(&top.join("at"), 5), Ok(b"12345".to_vec()));
    assert_eq!(
        bounded(&top.join("at"), 4),
        Err("at is over 4 bytes".to_string())
    );
    let none = bounded(&top.join("none"), 4).unwrap_err();
    assert!(none.starts_with("none: "), "{none}");
}
