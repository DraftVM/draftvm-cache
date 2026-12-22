//! A failed cached build whose diagnostics name no file it changed asks the passing case's question: clang's error
//! when the old bytes lack a declaration the rewrite adds is in the includer alone, so the header that changed is
//! found by `build.db` and the bytes, as after a pass. And the file the failing path names has its time moved before
//! the second run, as the passing path's has.

use super::*;
use crate::apppack::testrepo::{build_db, set_modified};
use std::time::{Duration, SystemTime};

/// A checkout outside the cache root (the rig's own is under it, which the passing question's filter leaves out),
/// canonical as `build.db` names files, and one build of its project.
fn checkout(name: &str) -> PathBuf {
    let ws = scratch(&format!("run-{name}-ws")).canonicalize().unwrap();
    fs::create_dir_all(ws.join("Sample.xcodeproj")).unwrap();
    ws
}

async fn build(r: &Rig, ws: &Path, env: &Env) -> BuildResult {
    let mut req = r.request(&[]);
    req.container = Container::Project(ws.join("Sample.xcodeproj"));
    run(Path::new(FAKE), &req, env, &r.cache, false)
        .await
        .unwrap()
}

fn file(ws: &Path, name: &str, text: &str) -> PathBuf {
    let path = ws.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

/// The includer's error, clang's real line for a declaration the rewritten header adds, with no note.
fn undeclared(includer: &Path) -> String {
    format!(
        "{}:2:32: error: call to undeclared function 'g'; ISO C99 and later do not support implicit function declarations",
        includer.display()
    )
}

/// The header a script phase rewrites during the failed run, read by the build: one more run, `retried` names it.
#[tokio::test]
async fn an_includer_only_error_with_a_header_changed_during_the_build_runs_once_more_for_the_header(
) {
    let r = Rig::new("fallback-changed").await;
    let ws = checkout("fallback-changed");
    let env = r.env(true);
    let includer = file(
        &ws,
        "src/a.c",
        "#include \"h.h\"\nint a(void) { return g(); }\n",
    );
    let header = file(&ws, "src/h.h", "#pragma once\n");
    build_db(
        &env.derived_data,
        &[
            format!("N{}", includer.display()),
            format!("N{}", header.display()),
        ],
    );
    let failed = format!("65 plant:{} {}", header.display(), undeclared(&includer));
    r.plan(&env, &[&failed, "0 now retried ok"]);
    let res = build(&r, &ws, &env).await;
    assert!(res.ok);
    assert_eq!(r.calls(&env).len(), 2);
    assert_eq!(res.retried.as_ref(), Some(&header));
}

/// The same error with nothing the build read changed: the failure is the build's own, one run.
#[tokio::test]
async fn an_includer_only_error_with_nothing_changed_runs_once() {
    let r = Rig::new("fallback-unchanged").await;
    let ws = checkout("fallback-unchanged");
    let env = r.env(true);
    let includer = file(
        &ws,
        "src/a.c",
        "#include \"h.h\"\nint a(void) { return g(); }\n",
    );
    let header = file(&ws, "src/h.h", "#pragma once\n");
    let hour_ago = SystemTime::now() - Duration::from_secs(3600);
    for f in [&includer, &header] {
        set_modified(f, hour_ago);
    }
    build_db(
        &env.derived_data,
        &[
            format!("N{}", includer.display()),
            format!("N{}", header.display()),
        ],
    );
    r.plan(
        &env,
        &[&format!("65 now {}", undeclared(&includer)), "0 now never"],
    );
    let res = build(&r, &ws, &env).await;
    assert!(!res.ok);
    assert_eq!(r.calls(&env).len(), 1);
    assert_eq!(res.retried, None);
}

/// The file a failed run's error names, changed during it, has its modification time set to now before the second
/// run, its bytes kept: dated an hour on, the second run sees it moved back to now.
#[tokio::test]
async fn the_file_a_failed_run_names_has_its_time_set_to_now_before_the_second_run() {
    let r = Rig::new("fallback-touch").await;
    let ws = checkout("fallback-touch");
    let env = r.env(true);
    let header = file(&ws, "src/Gen.h", "#pragma once\n");
    let later = SystemTime::now() + Duration::from_secs(3600);
    set_modified(&header, later);
    let failed = format!(
        "65 now {}:7:1: error: unknown type name 'Gen'",
        header.display()
    );
    let second = format!("0 stat:{} retried ok", header.display());
    r.plan(&env, &[&failed, &second]);
    let res = build(&r, &ws, &env).await;
    assert_eq!(res.retried.as_ref(), Some(&header));
    let seen = env.derived_data.parent().unwrap().join("fake-stat");
    let at_second = fs::metadata(seen).unwrap().modified().unwrap();
    assert!(
        at_second < later - Duration::from_secs(1800),
        "{at_second:?}"
    );
    assert_eq!(fs::read_to_string(&header).unwrap(), "#pragma once\n");
}

/// The bytes the fake xcodebuild's `plant:` writes.
const PLANTED: &str = ".env.planted\n";

/// A header a script phase writes again with the same bytes on every build, in a kept tree with no list, and the
/// agent's own includer-only error each time: the first failing build runs once more (nothing says what the header
/// held before it) and lists what moved; the next failing builds hash it first and run once.
#[tokio::test]
async fn a_failing_build_lists_what_moved_so_the_next_failing_build_runs_once() {
    let r = Rig::new("fallback-list").await;
    let ws = checkout("fallback-list");
    let env = r.env(true);
    let includer = file(
        &ws,
        "src/a.c",
        "#include \"Maps.h\"\nint a(void) { return g(); }\n",
    );
    let maps = file(&ws, "src/Maps.h", PLANTED);
    build_db(&env.derived_data, &[format!("N{}", maps.display())]);
    let failed = format!("65 plant:{} {}", maps.display(), undeclared(&includer));
    r.plan(&env, &[&failed, &failed]);
    let first = build(&r, &ws, &env).await;
    assert_eq!(r.calls(&env).len(), 2);
    assert_eq!(first.retried.as_ref(), Some(&maps));
    for _ in 0..2 {
        r.plan(&env, &[&failed, "0 now never"]);
        let next = build(&r, &ws, &env).await;
        assert!(!next.ok);
        assert_eq!(r.calls(&env).len(), 1);
        assert_eq!(next.retried, None);
    }
}

/// An error names A and the database names B, which changed too: `retried` is A, B's time is moved as well, and the
/// log counts one more file.
#[tokio::test]
async fn an_error_naming_one_file_moves_the_time_of_every_file_that_changed() {
    let r = Rig::new("fallback-more").await;
    let ws = checkout("fallback-more");
    let env = r.env(true);
    // B sorts first, so an answer that took over from the error's file would name B.
    let a = file(&ws, "src/Named.h", "#pragma once\n");
    let b = file(&ws, "src/Also.h", "#pragma once\n");
    let later = SystemTime::now() + Duration::from_secs(3600);
    for f in [&a, &b] {
        set_modified(f, later);
    }
    build_db(
        &env.derived_data,
        &[format!("N{}", a.display()), format!("N{}", b.display())],
    );
    let failed = format!("65 now {}:7:1: error: unknown type name 'Gen'", a.display());
    r.plan(&env, &[&failed, "0 now retried ok"]);
    let res = build(&r, &ws, &env).await;
    assert_eq!(res.retried.as_ref(), Some(&a));
    let moved = fs::metadata(&b).unwrap().modified().unwrap();
    assert!(moved < later - Duration::from_secs(1800), "{moved:?}");
    let log = fs::read_to_string(&res.log).unwrap();
    let said = format!(
        "draftvm: {} (and 1 more file it read) changed while this cached build ran",
        a.display()
    );
    assert!(log.contains(&said), "{log}");
}

/// No error names a file and two files the build read changed: the first is named, the other counted.
#[tokio::test]
async fn the_question_on_a_failed_build_counts_every_file_it_found() {
    let r = Rig::new("fallback-two").await;
    let ws = checkout("fallback-two");
    let env = r.env(true);
    let includer = file(
        &ws,
        "src/a.c",
        "#include \"h1.h\"\nint a(void) { return g(); }\n",
    );
    let (h1, h2) = (
        file(&ws, "src/h1.h", "#pragma once\n"),
        file(&ws, "src/h2.h", "#pragma once\n"),
    );
    let later = SystemTime::now() + Duration::from_secs(3600);
    for f in [&h1, &h2] {
        set_modified(f, later);
    }
    build_db(
        &env.derived_data,
        &[format!("N{}", h1.display()), format!("N{}", h2.display())],
    );
    r.plan(
        &env,
        &[
            &format!("65 now {}", undeclared(&includer)),
            "0 now retried ok",
        ],
    );
    let res = build(&r, &ws, &env).await;
    assert_eq!(res.retried.as_ref(), Some(&h1));
    let log = fs::read_to_string(&res.log).unwrap();
    let said = "(and 1 more file it read) changed while this cached build ran, and the build, which read it, failed on an \
                error that names no file that changed";
    assert!(log.contains(said), "{log}");
}

/// A failed build whose database cannot be read is not asked: one run, and the log says why, as after a pass.
#[tokio::test]
async fn a_failed_build_that_cannot_be_asked_runs_once_and_the_log_says_why() {
    let r = Rig::new("fallback-unasked").await;
    let ws = checkout("fallback-unasked");
    let env = r.env(true);
    let includer = file(&ws, "src/a.c", "int a(void) { return g(); }\n");
    let db = env
        .derived_data
        .join("Build/Intermediates.noindex/XCBuildData/build.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    fs::write(&db, "not a database").unwrap();
    r.plan(
        &env,
        &[&format!("65 now {}", undeclared(&includer)), "0 now never"],
    );
    let res = build(&r, &ws, &env).await;
    assert!(!res.ok);
    assert_eq!(r.calls(&env).len(), 1);
    let log = fs::read_to_string(&res.log).unwrap();
    let said = "draftvm: the files this cached build read were not asked whether they changed while it ran: sqlite3";
    assert!(log.contains(said), "{log}");
}
