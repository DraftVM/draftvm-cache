//! The lane's module cache through the runner: a folder that cannot be made costs the build its default and says so
//! in the log, cached or not; once ours reaches xcodebuild, the kept tree's own goes, and the agent's own value,
//! given or in its xcconfig, keeps it.

use super::*;

/// The `MODULE_CACHE_DIR` arguments of a call.
fn given(call: &str) -> Vec<&str> {
    call.split(' ')
        .filter(|a| a.starts_with("MODULE_CACHE_DIR="))
        .collect()
}

#[tokio::test]
async fn a_module_cache_that_cannot_be_made_is_a_log_line_and_xcodes_own() {
    let r = Rig::new("modules-unmade").await;
    fs::write(r.root.join("modules"), b"not a folder").unwrap();
    for wanted in [CacheWanted::On, CacheWanted::Off] {
        let env = r.cache.prepare("app", wanted).await.unwrap();
        r.plan(&env, &["0 now done"]);
        let req = BuildRequest {
            cache: wanted,
            ..r.request(&[])
        };
        let res = run(Path::new(FAKE), &req, &env, &r.cache, false)
            .await
            .unwrap();
        assert!(res.ok, "{wanted:?}");
        let call = r.calls(&env).remove(0);
        assert_eq!(given(&call), Vec::<&str>::new(), "{wanted:?}: {call}");
        let log = fs::read_to_string(&res.log).unwrap();
        let lines: Vec<_> = log
            .lines()
            .filter(|l| l.starts_with("draftvm: the lane's module cache "))
            .collect();
        assert_eq!(lines.len(), 1, "{wanted:?}: {log}");
        assert!(lines[0].contains(" could not be made ("), "{}", lines[0]);
    }
}

/// A kept tree from before the row holds Xcode's own module cache, which no build reads once ours is set: the build
/// deletes it. The agent's own `MODULE_CACHE_DIR`, given or set in its xcconfig under any condition, or its own
/// `CLANG_MODULE_CACHE_PATH`, the path clang and Swift are given, may name it, so the build leaves it.
#[tokio::test]
async fn the_kept_trees_own_module_cache_goes_once_ours_is_set() {
    let r = Rig::new("modules-tree").await;
    let env = r.cache.prepare("app", CacheWanted::On).await.unwrap();
    let theirs = env.derived_data.join("ModuleCache.noindex");
    let plant = || {
        fs::create_dir_all(theirs.join("ctx")).unwrap();
        fs::write(theirs.join("ctx/Foundation.pcm"), b"pcm").unwrap();
    };
    fs::write(
        r.root.join("src/Sample/m.xcconfig"),
        "MODULE_CACHE_DIR[config=Debug] = $(DERIVED_DATA_DIR)/ModuleCache.noindex\n",
    )
    .unwrap();
    fs::write(
        r.root.join("src/Sample/c.xcconfig"),
        "CLANG_MODULE_CACHE_PATH[sdk=*] = $(DERIVED_DATA_DIR)/ModuleCache.noindex\n",
    )
    .unwrap();
    for (args, kept) in [
        (&["MODULE_CACHE_DIR=/mine"][..], true),
        (&["-xcconfig", "m.xcconfig"], true),
        (
            &["CLANG_MODULE_CACHE_PATH=$(DERIVED_DATA_DIR)/ModuleCache.noindex"],
            true,
        ),
        (&["-xcconfig", "c.xcconfig"], true),
        (&[], false),
    ] {
        plant();
        r.plan(&env, &["0 now done"]);
        let res = r.run(&env, args).await;
        assert!(res.ok, "{args:?}");
        assert_eq!(theirs.exists(), kept, "{args:?}");
    }
    let ours = format!(
        "MODULE_CACHE_DIR={}",
        fs::canonicalize(&r.root)
            .unwrap()
            .join("modules/a")
            .join(XCODE_BUILD)
            .display()
    );
    assert_eq!(given(&r.calls(&env).remove(0)), [ours.as_str()]);
    r.plan(&env, &["0 now done"]);
    assert!(r.run(&env, &[]).await.ok, "a tree with none is no failure");
    // One that is no folder will not go: a line, and the build stands.
    fs::write(&theirs, b"not a folder").unwrap();
    r.plan(&env, &["0 now done"]);
    let res = r.run(&env, &[]).await;
    assert!(res.ok);
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(
        log.contains("draftvm: the kept tree's ModuleCache.noindex was not deleted: "),
        "{log}"
    );
    assert!(theirs.is_file());
}
