//! The time a hit quotes for a native change, with a real service so a cached build counts its tasks: the fake
//! `xcodebuild` is held mid-build while the test asks the service keys, as Xcode's plugin asks them.

use super::super::fill::{fill, Filled};
use super::*;
use crate::buildcache::BuildCache;
use crate::client::connect;
use crate::rpc::kv::key_value_db_client::KeyValueDbClient;
use crate::rpc::kv::GetValueRequest;
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;

fn counted(rig: &Rig, rt: &Runtime, cache: &BuildCache, always: bool, gets: usize) -> Outcome {
    counted_with(rig, rt, cache, (always, &[]), gets)
}

fn counted_with(
    rig: &Rig,
    rt: &Runtime,
    cache: &BuildCache,
    (always, args): (bool, &[&str]),
    gets: usize,
) -> Outcome {
    let env = cache.env("app", Some(cache.socket.as_path()));
    let (xcodebuild, plutil) = rig.tools();
    let tools = Tools {
        xcodebuild: &xcodebuild,
        plutil: &plutil,
        simctl: rig.sim.devices.simctl.clone(),
    };
    let (req, wanted) = (
        rig.request("Debug", args),
        Wanted {
            always,
            ..rig.wanted()
        },
    );
    asked_during(rig, rt, cache, gets, || {
        rt.block_on(run_packed(&tools, &req, "app", &env, cache, &wanted, false))
            .unwrap()
    })
}

fn asked_during<T: Send>(
    rig: &Rig,
    rt: &Runtime,
    cache: &BuildCache,
    gets: usize,
    run: impl FnOnce() -> T + Send,
) -> T {
    let derived = cache.env("app", None).derived_data;
    fs::create_dir_all(&derived).unwrap();
    let lock = crate::build::tree::lock_path(&derived);
    fs::write(
        rig.bin.join("xcb-lock"),
        lock.as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    rig.flag("xcb-hold");
    let hold = rig.bin.join("xcb-hold");
    struct Release(std::path::PathBuf);
    impl Drop for Release {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let handed = rig.bin.join("xcb-lock-handed");
    let _ = fs::remove_file(&handed);
    std::thread::scope(|s| {
        let running = s.spawn(run);
        let release = Release(hold);
        // The bound only ends a hang (build-cache rule 16): the fake writes the file once it runs.
        let t0 = Instant::now();
        while !handed.exists() {
            assert!(
                !running.is_finished(),
                "the build ended before its xcodebuild ran"
            );
            assert!(
                t0.elapsed() < Duration::from_secs(120),
                "xcodebuild never ran"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        rt.block_on(async {
            let mut kv = KeyValueDbClient::new(connect(&cache.socket).await.unwrap());
            for _ in 0..gets {
                kv.get_value(GetValueRequest { key: vec![7; 65] })
                    .await
                    .unwrap();
            }
        });
        drop(release);
        running.join().unwrap()
    })
}

#[test]
fn a_cached_build_of_the_kept_tree_that_compiled_sets_the_quote_and_a_whole_or_empty_build_does_not(
) {
    let rig = Rig::new("bp-quote");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let service = rt.block_on(crate::tests::start(&rig.root));
    let cache = BuildCache {
        socket: service.socket.clone(),
        ..rig.cache("q")
    };
    let derived = cache.env("app", None).derived_data;

    let first = counted(&rig, &rt, &cache, false, 3);
    let report = &first.build.as_ref().unwrap().cache;
    assert_eq!((report.hits, report.misses), (0, 3), "{report:?}");
    assert!(
        times::last_build(&derived).is_some(),
        "the first build's time"
    );
    assert_eq!(times::last_edit(&derived), None, "a whole build quoted");
    build_db(&derived, &[]);

    let edit = counted_with(&rig, &rt, &cache, (true, &["build"]), 2);
    assert_eq!(built(&edit).1, &Packed::Stored, "{:?}", edit.pack);
    assert_eq!(edit.build.as_ref().unwrap().cache.misses, 2);
    let quoted = times::last_edit(&derived).expect("the incremental build quoted");

    let null = counted(&rig, &rt, &cache, true, 0);
    let report = &null.build.as_ref().unwrap().cache;
    assert_eq!((report.hits, report.misses), (0, 0), "{report:?}");
    assert_eq!(
        times::last_edit(&derived),
        Some(quoted),
        "a null build quoted"
    );

    let env = cache.env("app", Some(cache.socket.as_path()));
    let (xcodebuild, plutil) = rig.tools();
    let tools = Tools {
        xcodebuild: &xcodebuild,
        plutil: &plutil,
        simctl: rig.sim.devices.simctl.clone(),
    };
    let req = rig.request("Debug", &[]);
    let hit = rt
        .block_on(run_packed(
            &tools,
            &req,
            "app",
            &env,
            &cache,
            &rig.wanted(),
            false,
        ))
        .unwrap();
    match &hit.pack {
        PackReport::Served { last_edit, .. } => assert_eq!(*last_edit, Some(quoted)),
        built => panic!("no hit: {built:?}"),
    }
    rt.block_on(service.stop());
}

/// A build after a failed first build, a `clean build`, a bare `clean` followed by `build`, a failed `clean build`
/// followed by `build`, or non-build actions (`test`, `archive`) never overwrites the incremental quote.
#[test]
fn a_build_after_a_failed_first_build_or_a_clean_build_is_no_quote() {
    let rig = Rig::new("bp-quote-whole");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let service = rt.block_on(crate::tests::start(&rig.root));
    let cache = BuildCache {
        socket: service.socket.clone(),
        ..rig.cache("q")
    };
    let derived = cache.env("app", None).derived_data;

    rig.flag("xcb-fails");
    let failed = counted(&rig, &rt, &cache, false, 1);
    assert!(!failed.build.as_ref().unwrap().ok);
    fs::remove_file(rig.bin.join("xcb-fails")).unwrap();
    assert!(
        !crate::build::kept_tree_is_empty(&derived).unwrap(),
        "the failed build left the tree empty"
    );
    let whole = counted(&rig, &rt, &cache, true, 3);
    assert!(whole.build.as_ref().unwrap().ok);
    assert_eq!(
        times::last_edit(&derived),
        None,
        "a whole build after a failed one quoted"
    );
    build_db(&derived, &[]);

    let clean = counted_with(&rig, &rt, &cache, (true, &["clean", "build"]), 3);
    assert!(clean.build.as_ref().unwrap().ok);
    assert_eq!(times::last_edit(&derived), None, "a clean build quoted");

    // Non-build actions (`test`, `archive`) never quote or overwrite `last_build`.
    times::keep_last_build(&derived, 42.0);
    for action in ["test", "archive"] {
        let out = counted_with(&rig, &rt, &cache, (true, &[action]), 3);
        assert!(out.build.as_ref().unwrap().ok);
        assert_eq!(times::last_edit(&derived), None, "{action} quoted");
        assert_eq!(
            times::last_build(&derived),
            Some(Duration::from_secs(42)),
            "{action} overwrote last_build"
        );
    }

    // Bare `clean`, `build clean`, and `clean build clean` clear the built marker and do not overwrite `last_build`;
    // the next `build` is whole, not quoted.
    for actions in [
        &["clean"][..],
        &["build", "clean"][..],
        &["clean", "build", "clean"][..],
    ] {
        times::keep_last_build(&derived, 42.0);
        let cleaned = counted_with(&rig, &rt, &cache, (true, actions), 1);
        assert!(cleaned.build.as_ref().unwrap().ok);
        assert_eq!(
            times::last_build(&derived),
            Some(Duration::from_secs(42)),
            "{actions:?} overwrote last_build"
        );
        let after_clean = counted(&rig, &rt, &cache, true, 3);
        assert!(after_clean.build.as_ref().unwrap().ok);
        assert_eq!(
            times::last_edit(&derived),
            None,
            "whole build after {actions:?} quoted"
        );
    }

    // Failed `clean build` clears the built marker; the next `build` is whole, not quoted.
    rig.flag("xcb-fails");
    assert!(
        !counted_with(&rig, &rt, &cache, (true, &["clean", "build"]), 1)
            .build
            .unwrap()
            .ok
    );
    fs::remove_file(rig.bin.join("xcb-fails")).unwrap();
    let after_failed_clean = counted(&rig, &rt, &cache, true, 3);
    assert!(after_failed_clean.build.as_ref().unwrap().ok);
    assert_eq!(
        times::last_edit(&derived),
        None,
        "whole build after failed clean build quoted"
    );

    let edit = counted_with(&rig, &rt, &cache, (true, &["build"]), 2);
    assert!(edit.build.as_ref().unwrap().ok);
    assert!(
        times::last_edit(&derived).is_some(),
        "the edit after them not quoted"
    );
    rt.block_on(service.stop());
}

/// A tree emptied since its last passing build (even if followed by a failed build before the next passing one)
/// builds whole: no quote, though the passing build's time is still kept beside it; the incremental build after it is
/// quoted.
#[test]
fn a_build_of_an_emptied_tree_is_no_quote() {
    let rig = Rig::new("bp-quote-emptied");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let service = rt.block_on(crate::tests::start(&rig.root));
    let cache = BuildCache {
        socket: service.socket.clone(),
        ..rig.cache("q")
    };
    let derived = cache.env("app", None).derived_data;

    assert!(counted(&rig, &rt, &cache, false, 3).build.unwrap().ok);
    fs::remove_dir_all(&derived).unwrap();
    fs::create_dir_all(&derived).unwrap();
    assert!(
        times::last_build(&derived).is_some(),
        "the first build's time"
    );
    // A failed build into the wiped tree leaves files behind, but still no passing build.
    rig.flag("xcb-fails");
    assert!(!counted(&rig, &rt, &cache, true, 1).build.unwrap().ok);
    fs::remove_file(rig.bin.join("xcb-fails")).unwrap();
    let whole = counted(&rig, &rt, &cache, true, 3);
    assert!(whole.build.as_ref().unwrap().ok);
    assert_eq!(
        times::last_edit(&derived),
        None,
        "a build of an emptied tree quoted"
    );
    build_db(&derived, &[]);
    let edit = counted(&rig, &rt, &cache, true, 2);
    assert!(edit.build.as_ref().unwrap().ok);
    assert!(
        times::last_edit(&derived).is_some(),
        "the edit after it not quoted"
    );
    rt.block_on(service.stop());
}

/// A fill's build is whole whatever it compiled, though it ran through the cache in the lane's tree and counted
/// misses: its time bounds the pull and is never quoted; the lane's next edit build IS incremental and quoted.
#[test]
fn a_fill_that_compiled_is_no_quote() {
    let rig = Rig::new("bp-quote-fill");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let service = rt.block_on(crate::tests::start(&rig.root));
    let cache = BuildCache {
        socket: service.socket.clone(),
        ..rig.cache("q")
    };
    let env = cache.env("app", Some(cache.socket.as_path()));
    let (xcodebuild, _) = rig.tools();
    let req = rig.request("Debug", &[]);
    let filled = asked_during(&rig, &rt, &cache, 3, || {
        rt.block_on(fill(
            &xcodebuild,
            &req,
            (&env, "k"),
            &cache,
            std::future::ready(()),
        ))
        .unwrap()
    });
    match filled {
        Filled::Built(build) => assert_eq!((build.ok, build.cache.misses), (true, 3), "{build:?}"),
        skipped => panic!("{skipped:?}"),
    }
    assert!(
        times::last_build(&env.derived_data).is_some(),
        "the fill's time"
    );
    assert_eq!(times::last_edit(&env.derived_data), None, "a fill quoted");
    build_db(&env.derived_data, &[]);
    let edit = counted(&rig, &rt, &cache, true, 2);
    assert!(edit.build.as_ref().unwrap().ok);
    assert!(
        times::last_edit(&env.derived_data).is_some(),
        "the edit after a fill was not quoted"
    );
    rt.block_on(service.stop());
}
