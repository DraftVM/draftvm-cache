//! The fill behind a served pack, on the rig's fakes: a lane served another lane's pack has no time on its hit line
//! and an empty tree; the fill builds that tree and keeps its time for the pull's bound, and the lane's next hit
//! still quotes none, since a whole build is no native change's cost; a fill finds the tree held or filled, and runs
//! no xcodebuild.

use super::super::fill::{fill, Filled};
use super::*;
use crate::build::{kept_tree_is_empty, tree};
use std::path::PathBuf;
use std::time::Duration;

/// The pack a fill of an empty tree is behind: which one it is changes nothing there.
const KEY: &str = "k";

/// `fill` of lane `lane`'s kept tree, uncached as the rig's builds run, to its end.
fn filled(rig: &Rig, lane: &str) -> Filled {
    let cache = rig.cache(lane);
    filled_in(rig, &cache, cache.env("app", None))
}

/// `fill` of `env`'s kept tree in `cache`, to its end.
fn filled_in(rig: &Rig, cache: &BuildCache, env: Env) -> Filled {
    fs::create_dir_all(&env.derived_data).unwrap();
    let (xcodebuild, _) = rig.tools();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(fill(
            &xcodebuild,
            &rig.request("Debug", &[]),
            (&env, KEY),
            cache,
            std::future::ready(()),
        ))
        .unwrap()
}

/// The hit's measure of a native change, as its line quotes it.
fn quoted(outcome: &Outcome) -> Option<Duration> {
    match &outcome.pack {
        PackReport::Served { last_edit, .. } => *last_edit,
        built => panic!("a build ran: {built:?}"),
    }
}

/// Lane b is served lane a's pack with no time to quote; its fill builds the empty tree once and keeps its time,
/// which bounds the lane's next pull, and the next hit in lane b quotes no time, since the fill's is a whole build's,
/// several times the native edit it stands for; a second fill finds the tree filled and builds nothing.
#[test]
fn a_fill_builds_the_served_lanes_tree_and_keeps_its_time_and_its_next_hit_quotes_none() {
    let rig = Rig::new("bp-fill");
    assert!(rig.build("a").ok());
    let first = rig.run("b", &rig.request("Debug", &[]), &rig.wanted());
    served(&first);
    assert_eq!(quoted(&first), None, "lane b never built");
    let before = rig.xcodebuilds();
    let derived = rig.cache("b").env("app", None).derived_data;
    // The rig's run gives an unbuilt lane a `build.db` of its own (`run_limited`); the fill is of an empty tree.
    fs::remove_dir_all(&derived).unwrap();
    match filled(&rig, "b") {
        Filled::Built(build) => assert!(build.ok, "{build:?}"),
        skipped => panic!("{skipped:?}"),
    }
    assert_eq!(rig.xcodebuilds(), before + 1);
    assert!(derived.join("Build").exists(), "the tree is filled");
    let second = rig.run("b", &rig.request("Debug", &[]), &rig.wanted());
    served(&second);
    assert!(
        times::last_build(&derived).is_some(),
        "the fill's time kept"
    );
    assert_eq!(
        quoted(&second),
        None,
        "a whole build quoted: {:?}",
        second.pack
    );
    assert!(matches!(filled(&rig, "b"), Filled::Skipped(why) if why.contains("no longer empty")));
    assert_eq!(
        rig.xcodebuilds(),
        before + 1,
        "a filled tree is not built again"
    );
}

/// A fill whose tree another build, or another fill, holds goes at once with no xcodebuild and keeps no time: it never
/// waits, and the holder fills the tree.
#[test]
fn a_fill_that_finds_the_tree_held_runs_no_xcodebuild() {
    let rig = Rig::new("bp-fill-held");
    let derived = rig.cache("b").env("app", None).derived_data;
    fs::create_dir_all(&derived).unwrap();
    let tree_held = tree::lock(&derived, Duration::ZERO, false).unwrap();
    assert!(matches!(filled(&rig, "b"), Filled::Skipped(why) if why.contains("a build holds")));
    drop(tree_held);
    assert_eq!(rig.xcodebuilds(), 0);
    assert_eq!(times::last_build(&derived), None);
}

/// A fill of a tree a killed build left empties it first, as a build does, and its log says so.
#[test]
fn a_fill_of_a_killed_builds_tree_starts_without_it() {
    let rig = Rig::new("bp-fill-cut");
    let derived = rig.cache("b").env("app", None).derived_data;
    fs::create_dir_all(&derived).unwrap();
    fs::write(derived.join("half-written"), "").unwrap();
    let mark = PathBuf::from(format!("{}.building", derived.display()));
    fs::write(&mark, "").unwrap();
    assert!(matches!(filled(&rig, "b"), Filled::Built(_)));
    assert!(!derived.join("half-written").exists() && !mark.exists());
    assert!(rig.log("b").contains("the last build here was killed"));
}

/// A fill into a tree in which a stopped build's compiler still writes runs no xcodebuild: it never waits, and the
/// lane's next build waits for the compiler instead.
#[test]
fn a_fill_that_finds_a_stopped_builds_process_in_the_tree_runs_no_xcodebuild() {
    let rig = Rig::new("bp-fill-leftover");
    let derived = rig.cache("b").env("app", None).derived_data;
    fs::create_dir_all(&derived).unwrap();
    let compiler = tree::tests::Working::in_tree(&derived);
    let pid = compiler.pid().to_string();
    assert!(
        matches!(filled(&rig, "b"), Filled::Skipped(why) if why.contains("still work in the kept tree") && why.contains(&pid)),
    );
    drop(compiler);
    assert_eq!(rig.xcodebuilds(), 0);
    assert!(kept_tree_is_empty(&derived).unwrap());
}

/// A fill whose build the runner would run uncached, here as the service's counts go unread before it (N fills at once
/// can leave one so), runs no xcodebuild and leaves the tree empty: filled uncached, it would be rebuilt whole by the
/// lane's next cached build, which waited for it.
#[test]
fn a_fill_whose_build_would_run_uncached_runs_no_xcodebuild() {
    let rig = Rig::new("bp-fill-uncached");
    let cache = rig.cache("b");
    let env = Env {
        socket: Some(cache.socket.clone()),
        ..cache.env("app", None)
    };
    let derived = env.derived_data.clone();
    match filled_in(&rig, &cache, env) {
        Filled::Built(build) => assert!(!build.ran && !build.ok, "{build:?}"),
        skipped => panic!("{skipped:?}"),
    }
    assert_eq!(rig.xcodebuilds(), 0);
    assert!(kept_tree_is_empty(&derived).unwrap());
    let log = fs::read_to_string(derived.join(LOG)).unwrap();
    assert!(
        log.contains("a fill builds with the cache or not at all"),
        "{log}"
    );
    assert_eq!(times::last_build(&derived), None);
}

/// A failed fill keeps no time: the lane's next hit quotes none, and its pull keeps the default bound.
#[test]
fn a_failed_fill_keeps_no_time() {
    let rig = Rig::new("bp-fill-fails");
    let derived = rig.cache("b").env("app", None).derived_data;
    rig.flag("xcb-fails");
    match filled(&rig, "b") {
        Filled::Built(build) => assert!(!build.ok, "{build:?}"),
        skipped => panic!("{skipped:?}"),
    }
    assert_eq!(rig.xcodebuilds(), 1);
    assert_eq!(times::last_build(&derived), None);
}

/// The fill holds the kept tree from before its xcodebuild to its end, and hands the lock to that xcodebuild, so a
/// native edit waits for the whole fill and a fill killed mid-build leaves the tree held until its xcodebuild ends.
#[test]
fn the_fill_holds_its_tree_through_its_build_and_hands_xcodebuild_the_lock() {
    let rig = Rig::new("bp-fill-holds");
    let derived = rig.cache("b").env("app", None).derived_data;
    let lock = tree::lock_path(&derived);
    fs::write(
        rig.bin.join("xcb-lock"),
        lock.as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    rig.flag("xcb-hold");
    let handed = rig.bin.join("xcb-lock-handed");
    let (held_mid, filled) = std::thread::scope(|s| {
        let filling = s.spawn(|| filled(&rig, "b"));
        let until = std::time::Instant::now() + Duration::from_secs(60);
        while !handed.exists() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        let held_mid = tree::held(&derived);
        fs::remove_file(rig.bin.join("xcb-hold")).unwrap();
        (held_mid, filling.join().unwrap())
    });
    assert!(matches!(filled, Filled::Built(ref b) if b.ok), "{filled:?}");
    assert_eq!(
        fs::read_to_string(&handed).unwrap().trim(),
        "yes",
        "xcodebuild was not handed the lock"
    );
    assert!(
        held_mid,
        "the tree was free while the fill's xcodebuild ran"
    );
    assert!(!tree::held(&derived), "the tree still held after the fill");
}

/// Actions that do not leave the kept tree built (`clean`, `build clean`), and `clean build`, whose next build would empty a filled one, never start or run a fill behind a hit,
/// and never record `last_build` or `draftvm-built`.
#[test]
fn a_clean_action_starts_and_runs_no_fill() {
    let rig = Rig::new("bp-fill-clean");
    let cache = rig.cache("b");
    let env = cache.env("app", Some(cache.socket.as_path()));
    fs::create_dir_all(&env.derived_data).unwrap();
    let (xcodebuild, _) = rig.tools();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for actions in [
        &["clean"][..],
        &["build", "clean"][..],
        &["clean", "build"][..],
    ] {
        let req = rig.request("Debug", actions);
        assert!(
            super::super::fill::fills(&req, &env, KEY).is_none(),
            "fills() allowed {actions:?}"
        );
        let res = rt
            .block_on(fill(
                &xcodebuild,
                &req,
                (&env, KEY),
                &cache,
                std::future::ready(()),
            ))
            .unwrap();
        assert!(
            matches!(res, Filled::Skipped(ref why) if why.contains("do not build")),
            "{actions:?}: {res:?}"
        );
    }
    assert_eq!(rig.xcodebuilds(), 0);
    assert_eq!(times::last_build(&env.derived_data), None);
}
