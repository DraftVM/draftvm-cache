//! A fill (`CacheWanted::Only`, `build/pack/fill.rs`) that passed runs once: a file it read that changed while it ran
//! has its time set to now and is listed, as before a build's run once more, and the lane's next build, the edit's
//! own that waits for the fill, compiles it; a second run would build what that build builds again, and makes it
//! wait. A fill that failed runs once more, as any cached build does.

use super::*;

/// One fill of the checkout's project with `env`.
async fn fill(w: &World, env: &Env) -> BuildResult {
    let mut req = w.r.request(&[]);
    req.container = Container::Project(w.ws.join("Sample.xcodeproj"));
    req.cache = CacheWanted::Only;
    run(Path::new(FAKE), &req, env, &w.r.cache, false)
        .await
        .unwrap()
}

fn modified(f: &Path) -> SystemTime {
    fs::metadata(f).unwrap().modified().unwrap()
}

/// The time the fake's plant ran, after which a moved time is the runner's.
fn planted(env: &Env) -> SystemTime {
    modified(&env.derived_data.parent().unwrap().join("fake-planted"))
}

/// A fill that passed after a header it read changed: one run, its result its own and retried for nothing, the header's
/// time moved past the plant and the header listed for the next build, and the log saying the next build compiles it.
#[tokio::test]
async fn a_fill_that_passed_after_a_file_it_read_changed_runs_once() {
    let w = World::new("fill-once-passed").await;
    let env = w.r.env(true);
    let gen = w.header("Gen.h", "#define VALUE \"before\"\n");
    read(&env, &[&gen]);
    w.r.plan(&env, &[&plant(&gen, "first ok"), "0 second ok"]);
    let res = fill(&w, &env).await;
    let log = log(&res);
    assert!(res.ok, "{log}");
    assert_eq!(w.r.calls(&env).len(), 1, "{log}");
    assert_eq!(res.retried, None);
    assert!(modified(&gen) > planted(&env), "{log}");
    let listed = fs::read_to_string(env.derived_data.join(LIST)).unwrap();
    assert_eq!(listed, "Gen.h\n");
    let said = format!(
        "draftvm: {} changed while this cached build ran, and the build passed: a cached build can compile a file \
         from the bytes it had before the change, so each such file's time is set to now and the lane's next build \
         runs every task that read it; a fill that passed runs once\n",
        gen.display()
    );
    assert!(log.contains(&said), "{log}");
}

/// A fill that failed on an error in a header that changed while it ran runs once more, as any cached build does: a
/// script phase that rewrites a header another target read fails a fresh tree's first cached build, and a fill is
/// always one. Run once, the fill would fail and leave the tree part built; its second run passes, the header's time
/// moved first.
#[tokio::test]
async fn a_fill_that_failed_on_a_file_changed_while_it_ran_runs_once_more() {
    let w = World::new("fill-once-failed").await;
    let env = w.r.env(true);
    let gen = w.header("Gen.h", "typedef int Gen;\n");
    read(&env, &[&gen]);
    w.r.plan(&env, &[&error_planting(&gen), "0 second ok"]);
    let res = fill(&w, &env).await;
    let log = log(&res);
    assert!(res.ok, "{log}");
    assert_eq!(w.r.calls(&env).len(), 2, "{log}");
    assert_eq!(res.retried.as_ref(), Some(&gen), "{log}");
    assert!(modified(&gen) > planted(&env), "{log}");
    assert!(
        log.contains("and the build failed on an error in it: a cached build can compile a file from the bytes it \
             had before the change, so each such file's time is set to now and the build runs once more, same \
             settings\n"),
        "{log}"
    );
}

/// A fill that fails on caching is not rebuilt uncached and leaves its cached tree for the lane's next cached build;
/// a file modified during that failed run still has its time moved to now, so the next build recompiles every task
/// that read its bytes before the edit, and the log says so of its one run, never "once more".
#[tokio::test]
async fn a_file_changed_during_a_fills_caching_failure_has_its_time_moved() {
    let w = World::new("fill-cas-first-changed").await;
    let env = w.r.env(true);
    let saved = w.header("Saved.h", "a");
    read(&env, &[&saved]);
    w.r.plan(
        &env,
        &[&format!("65 plant:{} error: CAS error: x", saved.display())],
    );
    let res = fill(&w, &env).await;
    assert!(!res.ok, "{}", log(&res));
    assert_eq!(w.r.calls(&env).len(), 1);
    let log = log(&res);
    assert!(
        modified(&saved) > planted(&env),
        "the changed file not touched:\n{log}"
    );
    let said = format!(
        "draftvm: {} changed while this cached build ran: each such file's time is set to now",
        saved.display()
    );
    assert!(log.contains(&said), "{log}");
}

/// A fill whose first run failed runs once more, and when that run fails on caching it is not rebuilt uncached
/// either; a file changed during that second run still has its time moved, and the log says so of the run once more.
#[tokio::test]
async fn a_file_changed_during_a_fills_second_run_caching_failure_has_its_time_moved() {
    let w = World::new("fill-cas-second-changed").await;
    let env = w.r.env(true);
    let gen = w.header("Gen.h", "typedef int Gen;\n");
    let saved = w.header("Saved.h", "b");
    read(&env, &[&gen, &saved]);
    w.r.plan(
        &env,
        &[
            &error_planting(&gen),
            &format!("65 plant:{} error: CAS error: x", saved.display()),
        ],
    );
    let res = fill(&w, &env).await;
    let log = log(&res);
    assert!(!res.ok, "{log}");
    assert_eq!(w.r.calls(&env).len(), 2, "{log}");
    let reason = Reason::CasError;
    assert_eq!(res.cache.status, Status::Off { reason }, "{log}");
    assert!(modified(&saved) > planted(&env), "{log}");
    let said = format!(
        "draftvm: {} changed while this cached build ran once more: each such file's time is set to now",
        saved.display()
    );
    assert!(log.contains(&said), "{log}");
}
