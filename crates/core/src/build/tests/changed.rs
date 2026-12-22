//! A cached build that failed on an error in a file changed while it ran: the same build runs once more, cached, and
//! its result is the build's. A file older than the build, an uncached build, a caching failure in the same log or a
//! second failure that is no caching failure get no other run; a caching failure in the second run is rebuilt
//! uncached (`recover.rs`). Each file's time is set an hour from the start, so no clock's granularity puts it on the
//! other side.

use super::*;
use crate::apppack::testrepo::set_modified;
use crate::build::changed::during;
use std::time::{Duration, SystemTime};

const HOUR: Duration = Duration::from_secs(3600);

/// A header at `path`, its time an hour after now, as a script phase that rewrites it during the build leaves it, or an
/// hour before.
pub(super) fn header(path: &Path, after: bool) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "#pragma once\n").unwrap();
    let now = SystemTime::now();
    set_modified(path, if after { now + HOUR } else { now - HOUR });
    path.to_path_buf()
}

/// A failed run's plan line: clang's error in `path` on a line the header no longer has.
pub(super) fn error_in(path: &Path) -> String {
    format!(
        "65 now In file included from /w/App/A.m:3:\\n{}:7:1: error: unknown type name 'Gen'",
        path.display()
    )
}

/// The second run's result is the build's: both runs cached on the same command line, the log keeping both and saying
/// why between them, the lane's stores kept, no clean time for a build that ran twice, and a crash memory forgotten as
/// by any cached pass.
#[tokio::test]
async fn a_cached_build_failing_in_a_file_changed_while_it_ran_runs_once_more_cached() {
    let r = Rig::new("changed").await;
    let env = r.cache.prepare("app", CacheWanted::On).await.unwrap();
    let store = r.cache.plugin_store().join("v1.lnk");
    fs::write(&store, b"a store the plugin wrote").unwrap();
    let module = r.cache.module_cache().join("Foundation.pcm");
    fs::write(&module, b"a module the scanner wrote").unwrap();
    // A memory that does not read is none (`crashed.rs`): the build runs cached, and its pass deletes the file.
    let memory = format!("draftvm-crashed-{XCODE_BUILD}.json");
    let memory = env.derived_data.with_file_name(memory);
    fs::write(&memory, b"{}").unwrap();
    let gen = header(&r.root.join("src/Sample/Gen.h"), true);
    r.plan(&env, &[&error_in(&gen), "0 now retried ok"]);
    let res = r.run(&env, &[]).await;
    assert!(res.ok);
    assert_eq!(res.retried.as_ref(), Some(&gen));
    assert_eq!(res.to_json()["retried"], gen.display().to_string());
    let calls = r.calls(&env);
    assert_eq!(calls.len(), 2);
    assert!(
        calls[0].contains("COMPILATION_CACHE_ENABLE_CACHING=YES"),
        "{}",
        calls[0]
    );
    assert_eq!(calls[0], calls[1], "the same settings");
    assert!(
        !matches!(res.cache.status, Status::Off { .. }),
        "{:?}",
        res.cache.status
    );
    let log = fs::read_to_string(&res.log).unwrap();
    let said = format!(
        "draftvm: {} changed while this cached build ran, and the build failed on an error in it",
        gen.display()
    );
    let (first, second) = log.split_once(&said).unwrap_or_else(|| panic!("{log}"));
    assert!(
        first.contains(":7:1: error: unknown type name 'Gen'"),
        "{log}"
    );
    assert!(second.contains("runs once more, same settings\n"), "{log}");
    assert!(second.contains("retried ok"), "{log}");
    assert!(store.exists() && module.exists(), "the lane's stores stay");
    assert_eq!(times(&env.derived_data), Times::default());
    assert!(!memory.exists(), "a cached pass forgets the crash memory");
}

/// A file modified before the build started holds the bytes the build read: its error is the build's.
#[tokio::test]
async fn an_error_in_a_file_older_than_the_build_runs_once() {
    let r = Rig::new("changed-older").await;
    let env = r.env(true);
    let old = header(&r.root.join("src/Sample/Old.h"), false);
    r.plan(&env, &[&error_in(&old), "0 now never"]);
    let res = r.run(&env, &[]).await;
    assert!(!res.ok);
    assert_eq!(r.calls(&env).len(), 1);
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(!log.contains("changed while"), "{log}");
}

/// An uncached build has no scanner's file cache to read old bytes from: no other run.
#[tokio::test]
async fn an_uncached_build_failing_in_a_changed_file_runs_once() {
    let r = Rig::new("changed-uncached").await;
    let env = r.env(false);
    let gen = header(&r.root.join("src/Sample/Gen.h"), true);
    r.plan(&env, &[&error_in(&gen), "0 now never"]);
    let res = r.run(&env, &[]).await;
    assert!(!res.ok);
    assert_eq!(r.calls(&env).len(), 1);
}

/// Once only: a second run that fails on the same file is the build's failure, never a third.
#[tokio::test]
async fn a_changed_file_failing_again_fails_the_build_after_one_more_run() {
    let r = Rig::new("changed-again").await;
    let env = r.env(true);
    let gen = header(&r.root.join("src/Sample/Gen.h"), true);
    let error = error_in(&gen);
    r.plan(&env, &[&error, &error, "0 now never"]);
    let res = r.run(&env, &[]).await;
    assert!(!res.ok);
    assert_eq!(r.calls(&env).len(), 2);
}

/// A compiler's crash keeps its exit when the same log names a changed file: the uncached rebuild, `off
/// (compiler_crashed)`.
#[tokio::test]
async fn a_compiler_crash_beside_an_error_in_a_changed_file_takes_the_uncached_rebuild() {
    let r = Rig::new("changed-crash").await;
    let env = r.env(true);
    let gen = header(&r.root.join("src/Sample/Gen.h"), true);
    let crash =
        "Stack dump:\\n0.\tProgram arguments: /usr/bin/swift-frontend -frontend -c /w/A.swift";
    let first = format!("{}\\n{crash}", error_in(&gen));
    r.plan(&env, &[&first, "0 now uncached ok"]);
    let res = r.run(&env, &[]).await;
    assert!(res.ok);
    assert_eq!(
        res.cache.status,
        Status::Off {
            reason: Reason::CompilerCrashed
        }
    );
    let calls = r.calls(&env);
    assert_eq!(calls.len(), 2);
    assert!(
        calls[1].contains("COMPILATION_CACHE_ENABLE_CACHING=NO"),
        "{}",
        calls[1]
    );
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(!log.contains("changed while"), "{log}");
}

/// Every cache failure ends in a correct build (build-cache rule 6), the second run's too: a caching failure or a
/// compiler's crash there, read from that run's part of the log, is rebuilt uncached as the first run's is, the lane's
/// plugin store deleted and a crash whose rebuild passed remembered. Three runs, the last uncached, `off (<reason>)`.
#[tokio::test]
async fn a_caching_failure_or_a_compiler_crash_in_the_second_run_is_rebuilt_uncached() {
    let r = Rig::new("changed-then-cas").await;
    let crash = "65 now Stack dump:\\n0.\tProgram arguments: /usr/bin/swift-frontend -frontend -c /w/A.swift";
    for (second, reason) in [
        (
            "65 now error: CAS error: missing object for a key",
            Reason::CasError,
        ),
        (crash, Reason::CompilerCrashed),
    ] {
        let env = r.cache.prepare("app", CacheWanted::On).await.unwrap();
        let store = r.cache.plugin_store();
        fs::write(store.join("v1.lnk"), b"a store the plugin wrote").unwrap();
        let memory = format!("draftvm-crashed-{XCODE_BUILD}.json");
        let memory = env.derived_data.with_file_name(memory);
        let _ = fs::remove_file(&memory);
        let gen = header(&r.root.join("src/Sample/Gen.h"), true);
        r.plan(&env, &[&error_in(&gen), second, "0 now uncached ok"]);
        let res = r.run(&env, &[]).await;
        assert!(res.ok, "{second}");
        assert_eq!(res.cache.status, Status::Off { reason }, "{second}");
        assert_eq!(res.retried.as_ref(), Some(&gen), "{second}");
        let calls = r.calls(&env);
        assert_eq!(calls.len(), 3, "{second}");
        assert_eq!(calls[0], calls[1], "the same settings");
        assert!(
            calls[2].contains("COMPILATION_CACHE_ENABLE_CACHING=NO"),
            "{}",
            calls[2]
        );
        assert!(!store.exists(), "{} is still there", store.display());
        // The second run's failure between the two notes, the uncached run after them.
        let log = fs::read_to_string(&res.log).unwrap();
        let once_more = "runs once more, same settings\n";
        let (_, retried) = log.split_once(once_more).unwrap_or_else(|| panic!("{log}"));
        let said = format!(
            "draftvm: rebuilding without the cache: {}\n",
            reason.as_str()
        );
        let (failed, rebuilt) = retried.split_once(&said).unwrap_or_else(|| panic!("{log}"));
        assert!(failed.contains(&second[7..].replace("\\n", "\n")), "{log}");
        assert!(rebuilt.contains("uncached ok"), "{log}");
        let remembered = fs::read_to_string(&memory).unwrap_or_default();
        assert_eq!(
            remembered.contains("\"program\":\"swift-frontend\""),
            reason == Reason::CompilerCrashed,
            "{remembered}"
        );
    }
}

/// A fill's second run that fails on caching is not rebuilt uncached either: two runs, both cached, the build failed
/// `off (<reason>)`, the file it ran once more for named, the log's last part the second run's.
#[tokio::test]
async fn a_fills_second_run_that_fails_on_caching_is_not_rebuilt_uncached() {
    let r = Rig::new("changed-then-cas-fill").await;
    let env = r.cache.prepare("app", CacheWanted::On).await.unwrap();
    let gen = header(&r.root.join("src/Sample/Gen.h"), true);
    r.plan(
        &env,
        &[
            &error_in(&gen),
            "65 now error: CAS error: x",
            "0 now uncached ok",
        ],
    );
    let mut req = r.request(&[]);
    req.cache = CacheWanted::Only;
    let res = run(Path::new(FAKE), &req, &env, &r.cache, false)
        .await
        .unwrap();
    assert!(!res.ok);
    let reason = Reason::CasError;
    assert_eq!(res.cache.status, Status::Off { reason });
    assert_eq!(res.retried.as_ref(), Some(&gen));
    let calls = r.calls(&env);
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(calls[0], calls[1], "the same settings");
    let log = fs::read_to_string(&res.log).unwrap();
    let second = &log[usize::try_from(res.log_from).unwrap()..];
    assert!(
        second.contains("error: CAS error: x")
            && second.contains("draftvm: not rebuilt without the cache (cas_error)")
            && !log.contains("uncached ok"),
        "{log}"
    );
}

/// Clang puts the error about a stale declaration in the includer and names the header only in its note, as Xcode
/// 27.2's clang printed them: the header new and the includer old, the build runs once more for the header.
#[tokio::test]
async fn a_changed_header_named_only_in_a_note_runs_the_build_once_more() {
    let r = Rig::new("changed-note").await;
    let env = r.env(true);
    let includer = header(&r.root.join("src/Sample/c.c"), false);
    let declared = header(&r.root.join("src/Sample/h.h"), true);
    let failed = format!(
        "65 now {}:2:27: error: too many arguments to function call, expected 0, have 1\\n{}:1:5: note: 'f' declared here",
        includer.display(),
        declared.display()
    );
    r.plan(&env, &[&failed, "0 now retried ok"]);
    let res = r.run(&env, &[]).await;
    assert!(res.ok);
    assert_eq!(r.calls(&env).len(), 2);
    assert_eq!(res.retried, Some(declared));
}

/// A retried pass reports its own run's remarks, never the failed run's before it as well.
#[tokio::test]
async fn a_retried_pass_counts_only_its_own_remarks() {
    let r = Rig::new("changed-remarks").await;
    let env = r.env(true);
    let gen = header(&r.root.join("src/Sample/Gen.h"), true);
    let failed = format!("{}\\nCache hit\\nCache hit\\nCache miss", error_in(&gen));
    r.plan(
        &env,
        &[&failed, "0 now Cache hit\\nCache miss\\nCache miss"],
    );
    let res = r
        .run(&env, &["COMPILATION_CACHE_ENABLE_DIAGNOSTIC_REMARKS=YES"])
        .await;
    assert!(res.ok);
    assert_eq!(r.calls(&env).len(), 2);
    assert_eq!(res.remarks, Some(Remarks { hits: 1, misses: 2 }));
}

/// Only `<absolute path>:<line>:<column>: ` then `error: `, `fatal error: ` or an error's `note: ` names a file: a path
/// with a space is one; a bare `error:`, no column, a line or column empty or not a number, the words after a warning, a
/// relative path (read from the compiler's folder, not ours) or a warning is none. The first 64 distinct files are
/// asked, a file named again counting once. Which notes count and which files the build wrote itself: `diagnostics.rs`.
#[test]
fn only_a_compilers_error_or_note_line_with_an_absolute_path_line_and_column_names_a_file() {
    let d = crate::tests::scratch("changed-lines");
    let started = SystemTime::now();
    let (spaced, gen) = (
        header(&d.join("A h.h"), true),
        header(&d.join("Gen.h"), true),
    );
    let g = gen.display();
    let found = |log: &str| during(log, started, &d.join("kept"));
    assert_eq!(
        found(&format!("{}:3:1: error: x", spaced.display())),
        Some(spaced.clone())
    );
    assert_eq!(
        found(&format!("{g}:3:1: fatal error: 'x.h' file not found")),
        Some(gen.clone())
    );
    assert_eq!(
        found(&format!(
            "/none/c.c:2:27: error: e\n{g}:1:5: note: 'f' declared here"
        )),
        Some(gen.clone())
    );
    // Up from this process's folder to / and down again: the file from here, so only the rule skips it.
    let here = fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
    let up = "../".repeat(here.components().count() - 1);
    let real = fs::canonicalize(&gen).unwrap();
    let relative = Path::new(&up).join(real.strip_prefix("/").unwrap());
    assert!(relative.is_file(), "{}", relative.display());
    for none in [
        format!("error: {g}"),
        format!("{g}:3: error: x"),
        format!("{g}:x:1: error: e"),
        format!("{g}:3:x: error: e"),
        format!("{g}::1: error: e"),
        format!("{g}:3:: error: e"),
        format!("{g}:3:1: warning: see: error: x"),
        format!("{}:3:1: error: x", relative.display()),
        format!("{g}:3:1: warning: x"),
    ] {
        assert_eq!(found(&none), None, "{none}");
    }
    let others = |n: usize| -> String {
        (0..n)
            .map(|i| format!("/none/{i}.h:1:1: error: x\n"))
            .collect()
    };
    let last = format!("{g}:3:1: error: x");
    assert_eq!(found(&(others(63) + &last)), Some(gen.clone()));
    assert_eq!(found(&(others(64) + &last)), None, "the 65th file");
    let again = "/none/0.h:1:1: error: x\n".repeat(100);
    assert_eq!(found(&(others(63) + &again + &last)), Some(gen));
}

/// A file modified exactly when the build started counts as changed, one modified a nanosecond before does not.
#[test]
fn a_file_modified_exactly_when_the_build_started_counts_as_changed() {
    let d = crate::tests::scratch("changed-at-start");
    let gen = header(&d.join("Gen.h"), false);
    let at = fs::metadata(&gen).unwrap().modified().unwrap();
    let line = format!("{}:3:1: error: x", gen.display());
    let kept = d.join("kept");
    assert_eq!(during(&line, at, &kept), Some(gen));
    assert_eq!(during(&line, at + Duration::from_nanos(1), &kept), None);
}
