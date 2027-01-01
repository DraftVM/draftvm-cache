//! The runner's question, by the pack's rule: which files a build read changed while it ran. Each changed time is set
//! an hour from now and the start taken ten seconds from now, so no clock's granularity puts a file on the other side.

use super::*;
use crate::apppack::learned::tests::roots;
use crate::apppack::testrepo::{build_db, existing_input, file, record_all, set_modified, HOUR};
use crate::tests::scratch;
use std::time::{Duration, Instant};

mod restored;

/// A world: a checkout, a cache root and a kept tree under it, all canonical.
fn world(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let top = scratch(name).canonicalize().unwrap();
    let (ws, cache) = (top.join("ws"), top.join("cache"));
    let derived = cache.join("derived/a/app/27B52");
    fs::create_dir_all(&ws).unwrap();
    fs::create_dir_all(&derived).unwrap();
    (ws, cache, derived)
}

/// Xcode names a kept tree under `/private/tmp` as `/tmp/...`: its own files there are the build's, so none of them runs
/// the build a second time.
#[test]
fn a_kept_tree_under_private_is_the_builds_by_either_name() {
    let tree = Path::new("/private/tmp/cache/derived/a");
    for own in [
        "/private/tmp/cache/derived/a/SDKStatCaches.noindex/x",
        "/tmp/cache/derived/a/SDKStatCaches.noindex/x",
    ] {
        assert!(written_by_the_build(own, tree), "{own}");
    }
    for other in [
        "/tmp/cache/derived/ab/x",
        "/tmp/src/a.h",
        "/cache/derived/a/x",
    ] {
        assert!(!written_by_the_build(other, tree), "{other}");
    }
    let temporary = Path::new("/private/var/folders/x/T/cache/derived/a");
    assert!(written_by_the_build(
        "/var/folders/x/T/cache/derived/a/x",
        temporary
    ));
    assert!(!written_by_the_build(
        "/var/folders/x/T/cache/derived/ab/x",
        temporary
    ));
    let elsewhere = Path::new("/private/other/derived/a");
    assert!(!written_by_the_build("/other/derived/a/x", elsewhere));
}

/// The kept tree's database naming `nodes`, its time `written`: an hour on, for one a build that began now wrote.
fn database(derived: &Path, nodes: &[&Path], written: SystemTime) {
    let keys: Vec<String> = nodes.iter().map(|n| format!("N{}", n.display())).collect();
    build_db(derived, &keys);
    set_modified(&derived.join(BUILD_DB), written);
}

/// A header and a source the build read and that changed after the start are named, in path order, and so is a file
/// named only in a node's directory form (`x/`); one older than the start, one gone, a folder node, the kept tree's own
/// outputs and a `build/generated` file are not, however late; a node named twice (`x/` and `x`) is one file.
#[test]
fn the_files_a_build_read_that_changed_after_it_started_are_named_and_no_output_is() {
    let (ws, cache, derived) = world("ln-during");
    let now = SystemTime::now();
    let started = now + Duration::from_secs(10);
    let late = |p: PathBuf| {
        set_modified(&p, now + HOUR);
        p
    };
    let header = late(file(&ws.join("ios/Pods/Kit/Kit.h"), "#define K 1\n"));
    let source = late(file(&ws.join("ios/App/AppDelegate.mm"), "int a;\n"));
    let old = file(&ws.join("ios/App/Old.h"), "#pragma once\n");
    let output = late(file(
        &derived.join("Build/Products/Debug-iphonesimulator/x.h"),
        "x",
    ));
    let generated = late(file(&ws.join("ios/build/generated/ios/Spec.h"), "x"));
    let folder = late(ws.join("ios/Pods"));
    let gone = ws.join("ios/App/Gone.h");
    let named_twice = format!("{}/", header.display());
    let dir_form = late(file(&ws.join("ios/App/Form.h"), "#pragma once\n"));
    let dir_form_node = format!("{}/", dir_form.display());
    let nodes = [
        source.as_path(),
        header.as_path(),
        Path::new(&named_twice),
        Path::new(&dir_form_node),
        old.as_path(),
        output.as_path(),
        generated.as_path(),
        folder.as_path(),
        gone.as_path(),
    ];
    database(&derived, &nodes, now + HOUR);
    let r = roots(&ws, &cache, &derived);
    assert_eq!(
        changed_during(&r, started),
        Ok(vec![source, dir_form, header])
    );
}

/// A file changed exactly at the start counts, one changed a nanosecond before does not.
#[test]
fn a_file_changed_exactly_at_the_start_counts() {
    let (ws, _, _) = world("ln-during-exact");
    let f = file(&ws.join("a.h"), "a");
    set_modified(&f, SystemTime::now() + HOUR);
    let at = changed_at(&fs::metadata(&f).unwrap());
    assert!(moved(&f, at));
    assert!(!moved(&f, at + Duration::from_nanos(1)));
}

/// The last name a link: the link remade after the start counts though its target is old, and an old link to a file
/// changed after it counts too; an old link to an old file does not, and a link to a folder is no file.
#[test]
fn a_link_remade_after_the_start_or_leading_to_a_changed_file_counts() {
    let (ws, cache, derived) = world("ln-during-link");
    let target = file(&ws.join("ios/Pods/Kit/Kit.h"), "#define K 1\n");
    let later = file(&ws.join("ios/Pods/Kit/Later.h"), "#define L 1\n");
    let to_later = ws.join("ios/Pods/Headers/Later.h");
    let remade = ws.join("ios/Pods/Headers/Kit.h");
    let to_folder = ws.join("ios/Pods/Headers/Kit");
    let unchanged = ws.join("ios/Pods/Headers/Old.h");
    fs::create_dir_all(to_later.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&later, &to_later).unwrap();
    std::os::unix::fs::symlink(&target, &unchanged).unwrap();
    std::os::unix::fs::symlink(ws.join("ios/Pods/Kit"), &to_folder).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let started = SystemTime::now();
    std::thread::sleep(Duration::from_millis(50));
    std::os::unix::fs::symlink(&target, &remade).unwrap();
    set_modified(&later, started + HOUR);
    database(
        &derived,
        &[&remade, &to_later, &to_folder, &unchanged, &target],
        started + HOUR,
    );
    let r = roots(&ws, &cache, &derived);
    assert_eq!(changed_during(&r, started), Ok(vec![remade, to_later]));
}

/// No answer, and why: no database, one an earlier build wrote (an archive keeps its own elsewhere), and a build
/// that read more files than the bound.
#[test]
fn no_database_an_earlier_builds_or_one_past_the_bound_is_no_answer() {
    let (ws, cache, derived) = world("ln-during-none");
    let now = SystemTime::now();
    let started = now + Duration::from_secs(10);
    let r = roots(&ws, &cache, &derived);
    let no = changed_during(&r, started).unwrap_err();
    assert!(no.starts_with("no build database at "), "{no}");
    let a = file(&ws.join("a.h"), "a");
    let b = file(&ws.join("b.h"), "b");
    database(&derived, &[&a, &b], now - HOUR);
    assert_eq!(
        changed_during(&r, started),
        Err("the kept tree's build database is an earlier build's".into())
    );
    database(&derived, &[&a, &b], now + HOUR);
    assert_eq!(changed_within(&r, started, 2), Ok(vec![]));
    assert_eq!(
        changed_within(&r, started, 1),
        Err("its build database names more than 1 files outside the build folders".into())
    );
}

/// A row the query prints counts toward the bound though `normal` then drops it (a name before `..` that is not
/// there): three rows past a bound of two are no answer, however few paths are left of them.
#[test]
fn a_row_normal_drops_counts_toward_the_bound() {
    let (ws, cache, derived) = world("ln-during-dropped");
    let now = SystemTime::now();
    let a = file(&ws.join("a.h"), "a");
    let b = file(&ws.join("b.h"), "b");
    let dropped = ws.join("gone/../c.h");
    database(&derived, &[&a, &dropped, &b], now + HOUR);
    let r = roots(&ws, &cache, &derived);
    let started = now + Duration::from_secs(10);
    assert_eq!(
        changed_within(&r, started, 2),
        Err("its build database names more than 2 files outside the build folders".into())
    );
    assert_eq!(changed_within(&r, started, 3), Ok(vec![]));
}

/// By hand: `cargo test --release time_the_question -- --ignored --nocapture` prints what the question costs a
/// passing build that read 1,000, 10,000 and 100,000 files (none changed; other counts as
/// `DRAFTVM_TIME_DURING=20000,30000`), what the restore's question costs before a build of the same tree (none
/// restored), what reading the records costs when it names a file, the median of five each, and how much of it the
/// query is.
#[test]
#[ignore = "wall-clock timing, run by hand"]
fn time_the_question() {
    let asked: Vec<usize> = std::env::var("DRAFTVM_TIME_DURING")
        .unwrap_or_default()
        .split(',')
        .filter_map(|n| n.parse().ok())
        .filter(|n| *n > 1)
        .collect();
    let counts = match asked.is_empty() {
        true => vec![1_000, 10_000, 100_000],
        false => asked,
    };
    for n in counts {
        let (ws, cache, derived) = world(&format!("ln-during-time-{n}"));
        // A package manager's shape: folders of 50 headers, two levels deep; and as the bare React Native app's
        // database holds beside its 9,600 files (27,263 file nodes, 2026-11-18): as many again under the kept tree's
        // `Build/`, half as many prefix-mapped, a quarter under Xcode, paths of 170 bytes.
        let deep = "a-scope/a-package-with-a-long-name/ios/Sources/Generated";
        let files: Vec<PathBuf> = (0..n)
            .map(|i| {
                let p = ws.join(format!(
                    "node_modules/p{}/{deep}/d{}/h{i}.h",
                    i / 500,
                    i / 50
                ));
                file(&p, "#pragma once\n")
            })
            .collect();
        let dev = "/Applications/Xcode-27.2.0.app/Contents/Developer";
        let dropped: Vec<PathBuf> = (0..n)
            .map(|i| {
                derived.join(format!(
                    "Build/Intermediates.noindex/App.build/{deep}/o{i}.o"
                ))
            })
            .chain((0..n / 2).map(|i| PathBuf::from(format!("/^src/node_modules/{deep}/m{i}.h"))))
            .chain((0..n / 4).map(|i| PathBuf::from(format!("{dev}/Platforms/{deep}/x{i}.h"))))
            .collect();
        let nodes: Vec<&Path> = files.iter().chain(&dropped).map(PathBuf::as_path).collect();
        let now = SystemTime::now();
        database(&derived, &nodes, now + HOUR);
        let r = roots(&ws, &cache, &derived);
        let median = |f: &dyn Fn()| {
            let mut ms: Vec<f64> = (0..5)
                .map(|_| {
                    let t = Instant::now();
                    f();
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            ms.sort_by(f64::total_cmp);
            ms[2]
        };
        let whole = median(&|| assert_eq!(changed_within(&r, now, 1 << 30), Ok(vec![])));
        let restored =
            median(&|| assert_eq!(restored_within(&r, None, 1 << 30), Ok(Restored::default())));
        let db = derived.join(BUILD_DB);
        let query = median(&|| drop(super::super::nodes(&db).unwrap()));
        let listed = median(&|| assert_eq!(super::read(&db, &r, 1 << 30).unwrap().len(), n));
        // every node given one existing input's record, as llbuild keeps one per node; the records' query keeps
        // Xcode's own nodes, which only `read`'s filter drops
        record_all(&derived, &existing_input(&fs::metadata(&files[0]).unwrap()));
        let records = median(&|| {
            assert_eq!(
                super::super::file_info::records(&db, 1 << 30)
                    .unwrap()
                    .len(),
                n + n / 4
            )
        });
        println!(
            "{n} files read: the question {whole:.1} ms, the restore's before a build {restored:.1} ms; the query \
             {query:.1} ms, with the filter {listed:.1} ms; the records, when the restore's names a file, {records:.1} ms"
        );
    }
}

/// By hand, on a real kept tree: `DRAFTVM_TIME_DURING_TREE=<kept tree> DEVELOPER_DIR=<the tree's own Xcode's>
/// cargo test --release time_the_question_on_a_kept_tree -- --ignored --nocapture` prints the rows its `build.db`
/// prints, the files the filter keeps, and what asking them costs (none changed since now), the median of five. Reads
/// only. Pass the Xcode the tree was built with, as the runner does: with another, that Xcode's SDK headers are asked
/// too.
#[test]
#[ignore = "wall-clock timing on a real kept tree, run by hand"]
fn time_the_question_on_a_kept_tree() {
    let Some(derived) = std::env::var_os("DRAFTVM_TIME_DURING_TREE") else {
        eprintln!("DRAFTVM_TIME_DURING_TREE names no kept tree: nothing timed");
        return;
    };
    let derived = PathBuf::from(derived).canonicalize().unwrap();
    // `<cache root>/derived/<lane>/<app>/<Xcode build>`.
    let cache = derived.ancestors().nth(4).unwrap().to_path_buf();
    let dev = std::env::var_os("DEVELOPER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/Applications/Xcode.app/Contents/Developer".into());
    let r = Roots {
        workspace: Path::new("/nonexistent-checkout"),
        cache_root: &cache,
        derived_data: &derived,
        developer_dir: &dev,
    };
    let db = derived.join(BUILD_DB);
    let rows = super::rows(&db, None).unwrap().len();
    let now = SystemTime::now();
    let mut ms: Vec<f64> = (0..5)
        .map(|_| {
            let t = Instant::now();
            let read = super::read(&db, &r, 1 << 30).unwrap();
            assert_eq!(super::asked(&read, |f| super::moved(f, now)), Ok(vec![]));
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    let files = super::read(&db, &r, 1 << 30).unwrap().len();
    println!(
        "{rows} rows, {files} files kept: the question {:.1} ms",
        ms[2]
    );
}
