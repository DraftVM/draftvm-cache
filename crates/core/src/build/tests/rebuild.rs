//! The uncached rebuild: which failures rerun once without the cache, what the rerun reports, and the plugin store it
//! deletes; and a build whose counts cannot be read.

use super::*;

#[tokio::test]
async fn each_caching_failure_rebuilds_once_without_the_cache() {
    let r = Rig::new("rerun").await;
    let env = r.env(true);
    for (text, reason) in [
        ("error: CAS error: plugin store", Reason::CasError),
        (
            "/w/A.swift:3:1: error: missing object 0~abc",
            Reason::MissingObject,
        ),
        ("error: cache poisoned", Reason::CachePoisoned),
        (
            "The Xcode build system has crashed. Build again.",
            Reason::BuildSystemCrashed,
        ),
    ] {
        r.plan(&env, &[&format!("65 now {text}"), "0 now uncached ok"]);
        let res = r.run(&env, &[]).await;
        assert!(res.ok, "{text}");
        assert_eq!(res.cache.status, Status::Off { reason }, "{text}");
        let calls = r.calls(&env);
        assert_eq!(calls.len(), 2, "{text}");
        assert!(calls[0].contains("COMPILATION_CACHE_ENABLE_CACHING=YES"));
        assert_eq!(
            calls[1].matches("COMPILATION_CACHE_").count(),
            1,
            "the rebuild's one cache setting turns caching off: {}",
            calls[1]
        );
        let modules = fs::canonicalize(&r.root)
            .unwrap()
            .join("modules/a")
            .join(XCODE_BUILD);
        let tail = format!("COMPILATION_CACHE_ENABLE_CACHING=NO ONLY_ACTIVE_ARCH=YES ARCHS=arm64 COMPILER_INDEX_STORE_ENABLE=NO CODE_SIGNING_ALLOWED=NO DEBUG_INFORMATION_FORMAT=dwarf MODULE_CACHE_DIR={}", modules.display());
        assert!(calls[1].ends_with(&tail), "{}", calls[1]);
        assert!(!calls[1].contains("PREFIX_MAPPING"), "{}", calls[1]);
        let log = fs::read_to_string(&res.log).unwrap();
        assert!(
            log.contains(text) && log.contains("uncached ok"),
            "the log keeps both builds: {log}"
        );
        assert!(
            log.contains(&format!(
                "draftvm: rebuilding without the cache: {}",
                reason.as_str()
            )),
            "{log}"
        );
    }
}

/// A fill (`CacheWanted::Only`) whose cached run fails on caching, on its first run or on its run once more, is not
/// rebuilt uncached: a tree filled uncached is rebuilt whole by the lane's next cached build. It fails, off for the
/// reason, its stores deleted all the same, and says why in the log.
#[tokio::test]
async fn a_fill_whose_cached_run_fails_on_caching_is_not_rebuilt_uncached() {
    let r = Rig::new("rerun-fill").await;
    let env = r.env(true);
    let mut req = r.request(&[]);
    req.cache = CacheWanted::Only;
    r.plan(
        &env,
        &["65 now error: CAS error: plugin store", "0 now uncached ok"],
    );
    let store = r.cache.plugin_store();
    fs::create_dir_all(&store).unwrap();
    let res = run(Path::new(FAKE), &req, &env, &r.cache, false)
        .await
        .unwrap();
    assert!(!res.ok);
    let reason = Reason::CasError;
    assert_eq!(res.cache.status, Status::Off { reason });
    assert_eq!(r.calls(&env).len(), 1, "an uncached rerun ran");
    assert!(!store.exists(), "the plugin store was kept");
    let log = fs::read_to_string(&res.log).unwrap();
    let said = "draftvm: not rebuilt without the cache (cas_error): a fill builds with the cache or not at all";
    assert!(
        log.contains(said) && !log.contains("rebuilding without"),
        "{log}"
    );
    assert_eq!(res.log_from, 0, "the failed run's part of the log");
}

/// The lane's module cache goes with it, since its scanning modules name the store's include trees, and is there
/// again, empty and the lane's, for the rebuild.
#[tokio::test]
async fn a_rebuild_deletes_the_lanes_plugin_store_and_prepare_makes_it_empty() {
    use std::os::unix::fs::PermissionsExt;
    let r = Rig::new("plugin").await;
    let env = r.cache.prepare("app", CacheWanted::On).await.unwrap();
    let store = r.cache.plugin_store();
    fs::write(store.join("v1.lnk"), b"a store the plugin wrote").unwrap();
    let modules = fs::canonicalize(&r.root)
        .unwrap()
        .join("modules/a")
        .join(XCODE_BUILD);
    fs::write(
        modules.join("Foundation.pcm"),
        b"a module the scanner wrote",
    )
    .unwrap();
    r.plan(&env, &["65 now error: CAS error: x", "0 now ok"]);
    r.run(&env, &[]).await;
    assert!(!store.exists(), "{} is still there", store.display());
    assert_eq!(fs::read_dir(&modules).unwrap().count(), 0, "emptied");
    let mode = fs::metadata(&modules).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700, "the lane's again");
    assert_eq!(r.cache.prepare("app", CacheWanted::On).await.unwrap(), env);
    assert_eq!(fs::read_dir(&store).unwrap().count(), 0);
}

/// A warning is the plugin losing the service for one operation and compiling locally: the build failed for another
/// reason, so a rerun would fail the same way.
#[tokio::test]
async fn a_cas_warning_or_another_failure_is_the_builds_failure() {
    let mut r = Rig::new("fail").await;
    let env = r.env(true);
    for log in [
        "65 now error: no such module 'Foo'",
        "65 now warning: CAS error: deadlineExceeded\\nerror: no such module 'Foo'",
        "65 now warning: missing object 0~ab\\nwarning: cache poisoned",
    ] {
        r.plan(&env, &[log, "0 now never"]);
        let res = r.run(&env, &[]).await;
        assert!(!res.ok, "{log}");
        assert_eq!(
            res.cache.status,
            Status::Off {
                reason: Reason::BuildFailed
            },
            "no task counted before it failed: {log}"
        );
        assert_eq!(r.calls(&env).len(), 1, "{log}");
    }
    r.plan(
        &env,
        &["65 now error: CAS error", "65 now error: still broken"],
    );
    let res = r.run(&env, &[]).await;
    assert!(!res.ok);
    assert_eq!(
        res.cache.status,
        Status::Off {
            reason: Reason::CasError
        }
    );
    assert_eq!(r.calls(&env).len(), 2);
    r.stop().await;
}

#[tokio::test]
async fn a_build_that_fails_before_any_task_asks_the_cache_is_no_hit_and_a_no_op_is_one() {
    let mut r = Rig::new("before-cache").await;
    let env = r.env(true);
    r.plan(
        &env,
        &["65 now error: the build description failed", "0 now never"],
    );
    let failed = r.run(&env, &["IPHONEOS_DEPLOYMENT_TARGET=12.0"]).await;
    let c = &failed.cache;
    assert_eq!(
        (failed.ok, c.status, c.hits, c.misses),
        (
            false,
            Status::Off {
                reason: Reason::BuildFailed
            },
            0,
            0
        )
    );
    assert_eq!(r.calls(&env).len(), 1, "never rebuilt");
    // It ran and failed: its line never says no xcodebuild ran.
    let line = result_line(&failed, &Times::default());
    assert!(
        line.ends_with("; the build failed before the cache counted any task; keep DerivedData"),
        "{line}"
    );
    r.plan(&env, &["0 now ok"]);
    let noop = r.run(&env, &[]).await;
    let c = &noop.cache;
    assert_eq!(
        (noop.ok, c.status, c.hits, c.misses),
        (true, Status::Hit, 0, 0)
    );
    r.stop().await;
}

#[tokio::test]
async fn an_uncached_build_is_never_rebuilt_and_says_why_it_was_uncached() {
    let r = Rig::new("uncached").await;
    let env = r.env(false);
    r.plan(&env, &["65 now error: CAS error", "0 now never"]);
    let res = r.run(&env, &[]).await;
    assert!(!res.ok);
    assert_eq!(r.calls(&env).len(), 1);
    assert_eq!(
        res.cache.status,
        Status::Off {
            reason: Reason::ServiceDown
        }
    );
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
}

/// Without the counts before it, a build's hits cannot be told from another's: it runs uncached and says so.
#[tokio::test]
async fn unreadable_counts_before_the_build_run_it_uncached() {
    let mut r = Rig::new("nocounts").await;
    let env = r.env(true);
    r.stop().await;
    r.plan(&env, &["0 now ok"]);
    let res = r.run(&env, &[]).await;
    assert!(res.ok);
    assert_eq!(
        res.cache.status,
        Status::Off {
            reason: Reason::CountsUnavailable
        }
    );
    let call = &r.calls(&env)[0];
    assert!(
        call.contains("COMPILATION_CACHE_ENABLE_CACHING=NO"),
        "{call}"
    );
    assert!(
        !call.contains("COMPILATION_CACHE_REMOTE_SERVICE_PATH"),
        "{call}"
    );
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(
        log.contains(
            "draftvm: the service's counts were unreadable before the build: it ran uncached"
        ),
        "{log}"
    );
}

/// A rebuilt pass reports its own run's remarks, none without the cache, never the failed cached run's before it.
#[tokio::test]
async fn a_rebuilt_pass_counts_only_its_own_remarks() {
    let r = Rig::new("rerun-remarks").await;
    let env = r.env(true);
    let failed = "65 now Cache hit\\nCache miss\\nerror: CAS error: x";
    r.plan(&env, &[failed, "0 now uncached ok"]);
    let res = r
        .run(&env, &["COMPILATION_CACHE_ENABLE_DIAGNOSTIC_REMARKS=YES"])
        .await;
    assert!(res.ok);
    assert_eq!(r.calls(&env).len(), 2);
    assert_eq!(res.remarks, Some(Remarks { hits: 0, misses: 0 }));
}

#[tokio::test]
async fn a_rebuild_keeps_no_time() {
    let r = Rig::new("rerun-times").await;
    let env = r.env(true);
    r.plan(&env, &["65 now error: CAS error", "0 now ok"]);
    r.run(&env, &[]).await;
    assert_eq!(times(&env.derived_data), Times::default());
}

#[test]
fn the_rebuild_reason_is_an_error_lines_string_or_the_crash_line() {
    assert_eq!(
        rebuild_reason("x\nerror: CAS error: a\nerror: missing object"),
        Some(Reason::CasError)
    );
    assert_eq!(
        rebuild_reason("/a.swift:1:2: error: missing object 0~a"),
        Some(Reason::MissingObject)
    );
    assert_eq!(
        rebuild_reason("warning: CAS error: x\nerror: cache poisoned"),
        Some(Reason::CachePoisoned)
    );
    assert_eq!(
        rebuild_reason("** BUILD FAILED **\nThe Xcode build system has crashed. Build again."),
        Some(Reason::BuildSystemCrashed)
    );
    for none in [
        "warning: CAS error: deadlineExceeded(connectionError: x)",
        "CAS error",
        "note: missing object",
        "error: cas error",
        "error: no such module",
        "",
    ] {
        assert_eq!(rebuild_reason(none), None, "{none}");
    }
}

/// A plugin store already gone is nothing to say; one that will not go is a line in the log, and the rebuild runs.
#[tokio::test]
async fn a_plugin_store_that_will_not_go_is_a_log_line_and_one_already_gone_is_none() {
    use std::os::unix::fs::PermissionsExt;
    let r = Rig::new("plugin-stuck").await;
    let env = r.cache.prepare("app", CacheWanted::On).await.unwrap();
    let store = r.cache.plugin_store();
    fs::remove_dir_all(&store).unwrap();
    r.plan(&env, &["65 now error: CAS error: x", "0 now ok"]);
    let res = r.run(&env, &[]).await;
    assert!(res.ok);
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(!log.contains("not deleted"), "{log}");
    // The lane's directory read-only: the store's own directory cannot be unlinked from it.
    fs::create_dir_all(&store).unwrap();
    let lane = store.parent().unwrap();
    fs::set_permissions(lane, fs::Permissions::from_mode(0o500)).unwrap();
    r.plan(&env, &["65 now error: CAS error: x", "0 now ok"]);
    let res = r.run(&env, &[]).await;
    fs::set_permissions(lane, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(res.ok);
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(
        log.contains("draftvm: the plugin store was not deleted: "),
        "{log}"
    );
    assert!(
        log.contains("draftvm: rebuilding without the cache: cas_error"),
        "{log}"
    );
}
