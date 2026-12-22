//! A cached build that passed after a file it read changed while it ran: the same build runs once more, cached, and
//! its result is the build's. The fake xcodebuild's `plant:<path>` is the script phase that rewrites the header
//! mid-build (it writes `.env.planted`); the kept tree's `build.db` names the files the build read. An output, a file
//! older than the build, a file the build writes again with the bytes it held (from the kept tree's second build on),
//! an uncached build and a build whose database cannot be read get no other run; a caching failure in the second run
//! is rebuilt uncached; never a third cached run. A build retried for an error in a changed file lists what moved
//! when its second run passes, and only then.

use super::*;
use crate::apppack::testrepo::build_db;
use crate::build::changed::LIST;
use std::time::{Duration, SystemTime};

const PLANTED: &str = ".env.planted\n";

mod fill;
mod second;

/// The runner's rig and a checkout outside its cache root: the rig's own checkout is under it, where the filter takes
/// every file for the cache's.
struct World {
    r: Rig,
    ws: PathBuf,
}

/// A checkout holding the project, canonical.
fn checkout(name: &str) -> PathBuf {
    let ws = scratch(&format!("run-{name}-ws")).canonicalize().unwrap();
    fs::create_dir_all(ws.join("Sample.xcodeproj")).unwrap();
    ws
}

impl World {
    async fn new(name: &str) -> World {
        World {
            r: Rig::new(name).await,
            ws: checkout(name),
        }
    }

    /// A header the build reads, holding `text`; canonical, as `build.db` names it.
    fn header(&self, name: &str, text: &str) -> PathBuf {
        let path = self.ws.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    /// One build of the checkout's project with `env`.
    async fn build(&self, env: &Env) -> BuildResult {
        let mut req = self.r.request(&[]);
        req.container = Container::Project(self.ws.join("Sample.xcodeproj"));
        run(Path::new(FAKE), &req, env, &self.r.cache, false)
            .await
            .unwrap()
    }
}

/// The kept tree's database naming `files` as read.
fn read(env: &Env, files: &[&Path]) {
    let keys: Vec<String> = files.iter().map(|f| format!("N{}", f.display())).collect();
    build_db(&env.derived_data, &keys);
}

fn plant(file: &Path, text: &str) -> String {
    format!("0 plant:{} {text}", file.display())
}

/// A failed run's plan line: the run writes `file`, and clang's error names it on a line it no longer has.
fn error_planting(file: &Path) -> String {
    let f = file.display();
    format!("65 plant:{f} {f}:7:1: error: unknown type name 'Gen'")
}

fn log(res: &BuildResult) -> String {
    fs::read_to_string(&res.log).unwrap()
}

/// The second run's result is the build's: both runs cached on the same command line, the log saying why between
/// them, no clean time for a build that ran twice, the file in `--json`'s `retried`, and the file listed for the next
/// build. The second run rewrites the header again and still no third run follows.
#[tokio::test]
async fn a_passing_cached_build_that_read_a_file_changed_while_it_ran_runs_once_more_cached() {
    let w = World::new("passed").await;
    let r = &w.r;
    let env = r.cache.prepare("app", CacheWanted::On).await.unwrap();
    let gen = w.header("Gen.h", "#define VALUE \"before\"\n");
    read(&env, &[&gen]);
    r.plan(&env, &[&plant(&gen, "first ok"), &plant(&gen, "second ok")]);
    let res = w.build(&env).await;
    assert!(res.ok);
    assert_eq!(res.retried.as_ref(), Some(&gen));
    assert_eq!(res.to_json()["retried"], gen.display().to_string());
    let calls = r.calls(&env);
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[0].contains("COMPILATION_CACHE_ENABLE_CACHING=YES"));
    assert_eq!(calls[0], calls[1], "the same settings");
    assert!(
        !matches!(res.cache.status, Status::Off { .. }),
        "{:?}",
        res.cache.status
    );
    let log = log(&res);
    let said = format!(
        "draftvm: {} changed while this cached build ran, and the build passed: a cached build can compile a file \
         from the bytes it had before the change, so the build runs once more, same settings, each such file's time \
         set to now so that every task that read it runs again\n",
        gen.display()
    );
    let (first, second) = log.split_once(&said).unwrap_or_else(|| panic!("{log}"));
    assert!(
        first.contains("first ok") && second.contains("second ok"),
        "{log}"
    );
    assert_eq!(times(&env.derived_data), Times::default());
    // By its path from the checkout's root, here the container's folder: no lookup gave git's top level.
    let listed = fs::read_to_string(env.derived_data.join(LIST)).unwrap();
    assert_eq!(listed, "Gen.h\n");
}

/// Before the second run each file that changed has its modification time set to now, its bytes kept: a task that read
/// it after the change recorded its new signature and would not run again, so a script that patches a header once
/// would leave the output built from the old bytes in place. Here the header is dated an hour on (a change the check
/// sees) and the runs write nothing: the second run already sees its time moved to now, and the second build is asked
/// of none.
#[tokio::test]
async fn the_files_that_changed_have_their_time_set_to_now_before_the_second_run() {
    let w = World::new("passed-touch").await;
    let r = &w.r;
    let env = r.env(true);
    let patched = w.header("Patched.h", "#define PATCHED 1\n");
    let other = w.header("Patched2.h", "#define OTHER 1\n");
    let later = SystemTime::now() + Duration::from_secs(3600);
    for f in [&patched, &other] {
        crate::apppack::testrepo::set_modified(f, later);
    }
    read(&env, &[&patched, &other]);
    let second = format!("0 stat:{} second ok", patched.display());
    r.plan(&env, &["0 now first ok", &second]);
    let res = w.build(&env).await;
    assert_eq!(res.retried.as_ref(), Some(&patched));
    let seen = env.derived_data.parent().unwrap().join("fake-stat");
    let at_second = fs::metadata(seen).unwrap().modified().unwrap();
    assert!(
        at_second < later - Duration::from_secs(1800),
        "{at_second:?}"
    );
    let said = format!(
        "draftvm: {} (and 1 more file it read) changed while this cached build ran",
        patched.display()
    );
    assert!(log(&res).contains(&said), "{}", log(&res));
    for f in [&patched, &other] {
        let modified = fs::metadata(f).unwrap().modified().unwrap();
        assert!(modified < later - Duration::from_secs(1800), "{modified:?}");
    }
    assert_eq!(fs::read_to_string(&patched).unwrap(), "#define PATCHED 1\n");
    r.plan(&env, &["0 now third ok", "0 now never"]);
    assert_eq!(w.build(&env).await.retried, None);
    assert_eq!(r.calls(&env).len(), 1);
}

/// A dependency's script phase that writes its header again on every build with the bytes it holds (a maps library
/// on a real app), or a file changed and changed back: the kept tree's first build runs once more, since nothing
/// says what the file held before it; the next build hashed the listed file before it and runs once; a change of the
/// file between builds, which the script then writes over, runs once more again.
#[tokio::test]
async fn a_file_written_again_with_the_same_bytes_runs_once_more_only_on_the_first_build_of_the_tree(
) {
    let w = World::new("passed-same").await;
    let r = &w.r;
    let env = r.env(true);
    let maps = w.header("Maps.h", PLANTED);
    read(&env, &[&maps]);
    r.plan(
        &env,
        &[&plant(&maps, "first ok"), &plant(&maps, "again ok")],
    );
    assert_eq!(w.build(&env).await.retried.as_ref(), Some(&maps));
    assert_eq!(r.calls(&env).len(), 2);
    r.plan(&env, &[&plant(&maps, "second build ok"), "0 now never"]);
    let second = w.build(&env).await;
    assert!(second.ok);
    assert_eq!(second.retried, None);
    assert_eq!(r.calls(&env).len(), 1, "{}", log(&second));
    assert!(!log(&second).contains("changed while"), "{}", log(&second));
    fs::write(&maps, "#define MAPS 2\n").unwrap();
    r.plan(&env, &[&plant(&maps, "third build ok"), "0 now again ok"]);
    assert_eq!(w.build(&env).await.retried.as_ref(), Some(&maps));
    assert_eq!(r.calls(&env).len(), 2);
}

/// Every clone of a repo in a lane builds in one kept tree (the app key names the repo): a header its script phase
/// writes again with the same bytes costs one more run on the tree's first build, and none on the first build of
/// another clone at another path, which finds the header listed by its path from the checkout's root.
#[tokio::test]
async fn another_clone_at_another_path_runs_once_for_a_file_written_again_with_the_same_bytes() {
    let mut w = World::new("passed-clones").await;
    let env = w.r.env(true);
    let maps = w.header("ios/Maps.h", PLANTED);
    read(&env, &[&maps]);
    w.r.plan(
        &env,
        &[&plant(&maps, "first ok"), &plant(&maps, "again ok")],
    );
    assert_eq!(w.build(&env).await.retried.as_ref(), Some(&maps));
    w.ws = checkout("passed-clones-two");
    let theirs = w.header("ios/Maps.h", PLANTED);
    read(&env, &[&theirs]);
    w.r.plan(&env, &[&plant(&theirs, "clone ok"), "0 now never"]);
    let res = w.build(&env).await;
    assert!(res.ok);
    assert_eq!(res.retried, None, "{}", log(&res));
    assert_eq!(w.r.calls(&env).len(), 1);
}

/// What the build writes is no input: a file under the kept tree's products, one under `build/generated`, one under
/// any `Build/Intermediates.noindex`, each rewritten during the build, and a file older than the build, get no other
/// run and no line.
#[tokio::test]
async fn an_output_or_a_file_older_than_the_build_gets_no_other_run() {
    let w = World::new("passed-outputs").await;
    let r = &w.r;
    let env = r.env(true);
    let old = w.header("Old.h", "#pragma once\n");
    let products = fs::canonicalize(&env.derived_data)
        .unwrap()
        .join("Build/Products/Debug-iphonesimulator/x.h");
    let elsewhere = w.header("other/Build/Intermediates.noindex/y.h", "y");
    let generated = w.header("build/generated/ios/Spec.h", "s");
    fs::create_dir_all(products.parent().unwrap()).unwrap();
    fs::write(&products, "x").unwrap();
    for out in [&products, &elsewhere, &generated] {
        read(&env, &[&old, out]);
        r.plan(&env, &[&plant(out, "ok"), "0 now never"]);
        let res = w.build(&env).await;
        assert!(res.ok);
        assert_eq!(res.retried, None, "{}", out.display());
        assert_eq!(r.calls(&env).len(), 1, "{}", out.display());
        assert!(!log(&res).contains("draftvm:"), "{}", log(&res));
    }
    // And the file itself, written the same way, is one: the outputs above were left out by the filter alone.
    read(&env, &[&old]);
    r.plan(&env, &[&plant(&old, "ok"), "0 now again ok"]);
    assert_eq!(w.build(&env).await.retried.as_ref(), Some(&old));
}

/// An uncached build compiles what is on disk: it is not asked.
#[tokio::test]
async fn an_uncached_passing_build_is_not_asked() {
    let w = World::new("passed-uncached").await;
    let r = &w.r;
    let env = r.env(false);
    let gen = w.header("Gen.h", "a");
    read(&env, &[&gen]);
    r.plan(&env, &[&plant(&gen, "ok"), "0 now never"]);
    let res = w.build(&env).await;
    assert!(res.ok);
    assert_eq!(r.calls(&env).len(), 1);
    assert!(!log(&res).contains("changed while"), "{}", log(&res));
}

/// Every cache failure ends in a correct build (build-cache rule 6): a caching failure in the run after a pass is
/// rebuilt uncached, three runs, `off (cas_error)`, the file still named.
#[tokio::test]
async fn a_caching_failure_in_the_run_after_a_pass_is_rebuilt_uncached() {
    let w = World::new("passed-then-cas").await;
    let r = &w.r;
    let env = r.cache.prepare("app", CacheWanted::On).await.unwrap();
    let gen = w.header("Gen.h", "a");
    read(&env, &[&gen]);
    r.plan(
        &env,
        &[
            &plant(&gen, "first ok"),
            "65 now error: CAS error: missing object for a key",
            "0 now uncached ok",
        ],
    );
    let res = w.build(&env).await;
    assert!(res.ok);
    assert_eq!(
        res.cache.status,
        Status::Off {
            reason: Reason::CasError
        }
    );
    assert_eq!(res.retried.as_ref(), Some(&gen));
    let calls = r.calls(&env);
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[0], calls[1]);
    assert!(
        calls[2].contains("COMPILATION_CACHE_ENABLE_CACHING=NO"),
        "{}",
        calls[2]
    );
}

/// Once only: a second run that fails with no caching failure is the build's failure, and a build retried for an error
/// in a changed file is not asked again when its second run passes, though that run rewrote a file it read.
#[tokio::test]
async fn never_a_third_cached_run() {
    let w = World::new("passed-once").await;
    let r = &w.r;
    let env = r.env(true);
    let gen = w.header("Gen.h", "a");
    read(&env, &[&gen]);
    let boom = "65 now /w/B.m:1:1: error: boom";
    r.plan(&env, &[&plant(&gen, "first ok"), boom, "0 now never"]);
    let res = w.build(&env).await;
    assert!(!res.ok);
    assert_eq!(res.retried.as_ref(), Some(&gen));
    assert_eq!(r.calls(&env).len(), 2);
    let failed = error_planting(&gen);
    r.plan(&env, &[&failed, &plant(&gen, "retried ok"), "0 now never"]);
    let res = w.build(&env).await;
    assert!(res.ok);
    assert_eq!(r.calls(&env).len(), 2, "{}", log(&res));
}

/// A fresh checkout's first build fails on a stale header and passes once more: that pass lists what moved during the
/// build, as a passing first run does, so the tree's next build, in which a script phase writes the header again with
/// the same bytes, runs once (on a real app with Xcode 26.6 it ran twice).
#[tokio::test]
async fn a_build_retried_for_an_error_lists_what_moved_so_the_next_build_runs_once() {
    let w = World::new("passed-failed-listed").await;
    let r = &w.r;
    let env = r.env(true);
    let maps = w.header("Maps.h", PLANTED);
    read(&env, &[&maps]);
    let failed = error_planting(&maps);
    r.plan(&env, &[&failed, &plant(&maps, "retried ok"), "0 now never"]);
    let res = w.build(&env).await;
    assert!(res.ok);
    assert_eq!(res.retried.as_ref(), Some(&maps));
    assert_eq!(r.calls(&env).len(), 2, "{}", log(&res));
    let listed = fs::read_to_string(env.derived_data.join(LIST)).unwrap_or_default();
    assert_eq!(listed, "Maps.h\n");
    r.plan(&env, &[&plant(&maps, "next build ok"), "0 now never"]);
    let next = w.build(&env).await;
    assert!(next.ok);
    assert_eq!(next.retried, None, "{}", log(&next));
    assert_eq!(r.calls(&env).len(), 1, "{}", log(&next));
}

/// A retried build whose second run fails keeps what its failed first run listed (the question after a failed run lists
/// what moved, as after a pass), so the next build hashes the header first.
#[tokio::test]
async fn a_retried_build_whose_second_run_fails_keeps_the_first_runs_list() {
    let w = World::new("passed-failed-twice").await;
    let r = &w.r;
    let env = r.env(true);
    let maps = w.header("Maps.h", PLANTED);
    read(&env, &[&maps]);
    let failed = error_planting(&maps);
    r.plan(&env, &[&failed, &failed, "0 now never"]);
    let res = w.build(&env).await;
    assert!(!res.ok);
    assert_eq!(r.calls(&env).len(), 2, "{}", log(&res));
    let listed = fs::read_to_string(env.derived_data.join(LIST)).unwrap();
    assert_eq!(listed, "Maps.h\n");
}

/// No answer is no other run, and the log says why: here a database sqlite3 cannot read.
#[tokio::test]
async fn a_build_whose_database_cannot_be_read_is_not_asked_and_the_log_says_why() {
    let w = World::new("passed-unasked").await;
    let r = &w.r;
    let env = r.env(true);
    let db = env
        .derived_data
        .join("Build/Intermediates.noindex/XCBuildData/build.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    fs::write(&db, "not a database").unwrap();
    r.plan(&env, &["0 now ok", "0 now never"]);
    let res = w.build(&env).await;
    assert!(res.ok);
    assert_eq!(r.calls(&env).len(), 1);
    let said = "draftvm: the files this cached build read were not asked whether they changed while it ran: sqlite3";
    assert!(log(&res).contains(said), "{}", log(&res));
}
