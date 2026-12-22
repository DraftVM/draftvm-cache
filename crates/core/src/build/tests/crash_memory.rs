//! The crash memory: after a compiler crashed in a cached build whose uncached rerun passed, the lane's next builds
//! of the same settings on the same Xcode run uncached at once, for an hour, instead of crashing again first.

use super::*;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A crash report as `compiler_crash.rs` has it, short: the handler's line, then the compiler's program.
const CRASH: &str = "65 now Stack dump:\\n0.\tProgram arguments: /Dev/usr/bin/swift-frontend -frontend -c /w/A.swift";

/// Where the memory of `env`'s kept tree is: beside the times file, one per Xcode build.
fn memory(env: &Env) -> PathBuf {
    let xcode_build = env.derived_data.file_name().unwrap().to_str().unwrap();
    env.derived_data
        .parent()
        .unwrap()
        .join(format!("draftvm-crashed-{xcode_build}.json"))
}

/// Whether the build's first xcodebuild ran with the compilation cache.
fn first_was_cached(r: &Rig, env: &Env) -> bool {
    r.calls(env)[0].contains("COMPILATION_CACHE_ENABLE_CACHING=YES")
}

/// A crash in a cached build and its uncached rerun that passes: the memory is written.
async fn crash_remembered(r: &Rig, env: &Env) {
    let _ = fs::remove_file(memory(env));
    r.plan(env, &[CRASH, "0 now uncached ok"]);
    assert!(r.run(env, &[]).await.ok);
    assert!(memory(env).is_file(), "no memory of the crash");
}

/// The build right after a remembered crash runs no cached attempt: one xcodebuild, uncached, `off (compiler_crashed)`
/// with no rerun, and its log says how old the crash is, how long it holds and which file to delete.
#[tokio::test]
async fn a_build_after_a_remembered_crash_runs_no_cached_attempt() {
    let r = Rig::new("memo-skip").await;
    let env = r.env(true);
    crash_remembered(&r, &env).await;
    r.plan(&env, &["0 now uncached ok", "0 now never"]);
    let res = r.run(&env, &[]).await;
    assert!(res.ok);
    assert_eq!(r.calls(&env).len(), 1);
    assert!(!first_was_cached(&r, &env), "{}", r.calls(&env)[0]);
    assert_eq!(
        res.cache.status,
        Status::Off {
            reason: Reason::CompilerCrashed
        }
    );
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(!log.contains("rebuilding without the cache"), "{log}");
    let said = format!(
        "draftvm: swift-frontend crashed in this lane's cached build 0 min ago: this build ran without the cache, \
         off (compiler_crashed), and so will the next for 60 min more; delete {} to try the cache sooner",
        memory(&env).display()
    );
    assert!(log.contains(&said), "{log}");
}

/// One way the memory ends: its name, what ends it, the table and the agent's arguments of the build after.
type Case<'a> = (&'a str, &'a dyn Fn(), &'a Env, &'a [&'a str]);

/// Each thing that ends the memory brings the cached attempt back: an hour gone, the file deleted, a memory another
/// Xcode build wrote, another argument of the agent's, another row of the cached build's settings.
#[tokio::test]
async fn each_invalidation_brings_the_cached_attempt_back() {
    let r = Rig::new("memo-ends").await;
    let base = r.env(true);
    let other_xcode = memory(&base).with_file_name("draftvm-crashed-27Z99.json");
    let mut another_row = r.env(true);
    another_row
        .settings
        .push(("SWIFT_ENABLE_EXPLICIT_MODULES".into(), "NO".into()));
    let an_hour_ago = || {
        let text = fs::read_to_string(memory(&base)).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let old = SystemTime::now() - Duration::from_secs(3601);
        v["atUnixMs"] = (old.duration_since(UNIX_EPOCH).unwrap().as_millis() as u64).into();
        fs::write(memory(&base), v.to_string()).unwrap();
    };
    let cases: [Case; 5] = [
        ("an hour gone", &an_hour_ago, &base, &[]),
        (
            "deleted",
            &|| fs::remove_file(memory(&base)).unwrap(),
            &base,
            &[],
        ),
        (
            "another Xcode's",
            &|| fs::rename(memory(&base), &other_xcode).unwrap(),
            &base,
            &[],
        ),
        (
            "another argument",
            &|| {},
            &base,
            &["SWIFT_COMPILATION_MODE=wholemodule"],
        ),
        ("another settings row", &|| {}, &another_row, &[]),
    ];
    for (case, end, env, args) in cases {
        crash_remembered(&r, &base).await;
        end();
        r.plan(env, &["0 now cached ok"]);
        assert!(r.run(env, args).await.ok, "{case}");
        assert!(first_was_cached(&r, env), "{case}: {}", r.calls(env)[0]);
    }
}

/// A cached build that passes, the memory being another settings', forgets the crash: the next build of the crashed
/// settings tries the cache again.
#[tokio::test]
async fn a_cached_build_that_passes_forgets_the_crash() {
    let r = Rig::new("memo-forgot").await;
    let env = r.env(true);
    crash_remembered(&r, &env).await;
    r.plan(&env, &["0 now cached ok"]);
    assert!(
        r.run(&env, &["SWIFT_COMPILATION_MODE=wholemodule"])
            .await
            .ok
    );
    assert!(!memory(&env).exists());
    r.plan(&env, &["0 now cached ok"]);
    assert!(r.run(&env, &[]).await.ok);
    assert!(first_was_cached(&r, &env));
}

/// A rerun that crashes too is the build's failure, not the cache's: nothing is remembered.
#[tokio::test]
async fn a_rerun_that_crashes_too_remembers_nothing() {
    let r = Rig::new("memo-both").await;
    let env = r.env(true);
    r.plan(&env, &[CRASH, CRASH]);
    assert!(!r.run(&env, &[]).await.ok);
    assert!(!memory(&env).exists());
}

/// A memory that is torn, of another shape, unreadable or no file is no memory: the cached attempt runs and the build
/// passes, never an error.
#[tokio::test]
async fn a_torn_or_unreadable_memory_is_ignored_and_never_an_error() {
    let r = Rig::new("memo-torn").await;
    let env = r.env(true);
    let path = memory(&env);
    let cases: [(&str, &dyn Fn()); 4] = [
        ("torn", &|| {
            fs::write(&path, "{\"atUnixMs\": 17948").unwrap()
        }),
        ("another shape", &|| fs::write(&path, "[1, 2]").unwrap()),
        ("unreadable", &|| {
            fs::write(&path, "{}").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        }),
        ("a folder", &|| fs::create_dir(&path).unwrap()),
    ];
    for (case, make) in cases {
        let _ = fs::remove_file(&path).or_else(|_| fs::remove_dir(&path));
        make();
        r.plan(&env, &["0 now cached ok"]);
        let res = r.run(&env, &[]).await;
        assert!(res.ok, "{case}");
        assert!(first_was_cached(&r, &env), "{case}");
    }
    let _ = fs::remove_dir(&path);
}

/// The memory holds over every build of the hour, not the first after the crash alone: two builds after it, both
/// uncached at once.
#[tokio::test]
async fn two_builds_after_a_remembered_crash_both_run_uncached() {
    let r = Rig::new("memo-two").await;
    let env = r.env(true);
    crash_remembered(&r, &env).await;
    for n in 1..=2 {
        r.plan(&env, &["0 now uncached ok"]);
        assert!(r.run(&env, &[]).await.ok, "build {n}");
        assert_eq!(r.calls(&env).len(), 1, "build {n}");
        assert!(!first_was_cached(&r, &env), "build {n}");
    }
}

/// Only a compiler's crash is remembered: a rerun for a lost cache object passes and leaves no memory.
#[tokio::test]
async fn a_rerun_for_another_caching_failure_remembers_nothing() {
    let r = Rig::new("memo-cas").await;
    let env = r.env(true);
    r.plan(
        &env,
        &["65 now error: CAS error: object lost", "0 now uncached ok"],
    );
    let res = r.run(&env, &[]).await;
    assert!(res.ok);
    assert_eq!(
        res.cache.status,
        Status::Off {
            reason: Reason::CasError
        }
    );
    assert!(!memory(&env).exists());
}

/// A build that runs without the cache for its own reason (`cache: off` asked) is told nothing of a remembered crash.
#[tokio::test]
async fn a_build_asked_off_reads_no_memory() {
    let r = Rig::new("memo-off").await;
    let env = r.env(true);
    crash_remembered(&r, &env).await;
    r.plan(&env, &["0 now ok"]);
    let mut req = r.request(&[]);
    req.cache = CacheWanted::Off;
    let res = run(Path::new(FAKE), &req, &env, &r.cache, false)
        .await
        .unwrap();
    assert_eq!(
        res.cache.status,
        Status::Off {
            reason: Reason::CacheOffRequested
        }
    );
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(
        !log.contains("crashed in this lane's cached build"),
        "{log}"
    );
}

/// "The same build" is the same scheme, configuration and destination too: a crash of a Debug build keeps no other
/// scheme's, configuration's or destination's build from the cache.
#[tokio::test]
async fn another_scheme_configuration_or_destination_tries_the_cache() {
    let r = Rig::new("memo-same").await;
    let env = r.env(true);
    let others: [&dyn Fn(&mut BuildRequest); 3] = [
        &|q| q.scheme = "Other".into(),
        &|q| q.configuration = "Release".into(),
        &|q| q.destination = "platform=iOS Simulator,name=iPad".into(),
    ];
    for (n, other) in others.iter().enumerate() {
        crash_remembered(&r, &env).await;
        let mut req = r.request(&[]);
        other(&mut req);
        r.plan(&env, &["0 now cached ok"]);
        assert!(
            run(Path::new(FAKE), &req, &env, &r.cache, false)
                .await
                .unwrap()
                .ok
        );
        assert!(first_was_cached(&r, &env), "case {n}: {}", r.calls(&env)[0]);
    }
}

/// What a build killed between writing the memory and renaming it left, `<memory>.tmp`, goes with the next forget.
#[tokio::test]
async fn a_half_written_memory_a_killed_build_left_is_removed() {
    let r = Rig::new("memo-tmp").await;
    let env = r.env(true);
    let tmp = memory(&env).with_extension("json.tmp");
    fs::write(&tmp, "{\"atUnixMs\":1").unwrap();
    r.plan(&env, &["0 now cached ok"]);
    assert!(r.run(&env, &[]).await.ok);
    assert!(first_was_cached(&r, &env));
    assert!(!tmp.exists(), "the half-written memory stayed");
}

/// A fill (`CacheWanted::Only`) into a tree emptied while its crash memory beside it holds builds uncached, once: the
/// lane's next build of it runs uncached too, so that tree is the one it builds in, never one it rebuilds whole.
#[tokio::test]
async fn a_fill_after_a_remembered_crash_builds_uncached_as_the_lanes_next_build_would() {
    let r = Rig::new("memo-fill").await;
    let env = r.env(true);
    crash_remembered(&r, &env).await;
    fs::remove_dir_all(&env.derived_data).unwrap();
    fs::create_dir_all(&env.derived_data).unwrap();
    assert!(
        memory(&env).is_file(),
        "the memory lives beside the tree, so emptying it keeps the memory"
    );
    r.plan(&env, &["0 now uncached ok", "0 now never"]);
    let mut req = r.request(&[]);
    req.cache = CacheWanted::Only;
    let res = run(Path::new(FAKE), &req, &env, &r.cache, false)
        .await
        .unwrap();
    assert!(res.ran && res.ok, "{res:?}");
    assert_eq!(r.calls(&env).len(), 1);
    assert!(!first_was_cached(&r, &env), "{}", r.calls(&env)[0]);
    assert_eq!(
        res.cache.status,
        Status::Off {
            reason: Reason::CompilerCrashed
        }
    );
}
