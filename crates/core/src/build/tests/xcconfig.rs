//! An agent's `-xcconfig` through the runner: xcodebuild gets the build's copy, so what it resolves, with the
//! xcconfig over the command line, is ours for every setting the build owns and the agent's for the rest; a file
//! Xcode would fail refuses the build before xcodebuild runs.

use super::*;
use crate::buildcache::StoredDefault;

/// The project's folder, where xcodebuild runs and a relative `-xcconfig` is read.
fn project(r: &Rig) -> PathBuf {
    r.root.join("src/Sample")
}

/// The token after `-xcconfig` in a call, if any.
fn xcconfig_of(call: &str) -> Option<PathBuf> {
    let mut it = call.split(' ');
    it.find(|a| *a == "-xcconfig");
    it.next().map(PathBuf::from)
}

/// What xcodebuild resolves for `key` in a call, as `-showBuildSettings` shows it: the passed xcconfig's last
/// assignment of it under any condition, which outranks the command line, else the command line's last `KEY=value`.
fn resolved(call: &str, key: &str) -> Option<String> {
    let from_file = xcconfig_of(call).and_then(|p| {
        fs::read_to_string(p)
            .unwrap()
            .lines()
            .filter_map(|l| l.split_once(" = "))
            .filter(|(name, _)| name.split('[').next() == Some(key))
            .map(|(_, v)| v.trim_end_matches(';').to_string())
            .next_back()
    });
    from_file.or_else(|| {
        call.split(' ')
            .filter_map(|a| a.split_once('='))
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v.to_string())
            .next_back()
    })
}

async fn build(r: &Rig, cache: CacheWanted, args: &[&str]) -> (BuildResult, String, Env) {
    let env = match cache {
        CacheWanted::On | CacheWanted::Only => r.env(true),
        CacheWanted::Off => r.cache.prepare("app", CacheWanted::Off).await.unwrap(),
    };
    r.plan(&env, &["0 now done"]);
    let req = BuildRequest {
        cache,
        ..r.request(args)
    };
    let res = run(Path::new(FAKE), &req, &env, &r.cache, false)
        .await
        .unwrap();
    let call = r.calls(&env).first().cloned().unwrap_or_default();
    (res, call, env)
}

/// Cached and with `--cache off`, a setting the build owns resolves to ours, though the agent's xcconfig or a file it
/// includes set it, under a condition too; the agent's other settings resolve to its own, `OTHER_SWIFT_FLAGS` with our
/// tail when cached, and its `DEBUG_INFORMATION_FORMAT` is the only one; each removed setting is named once.
#[tokio::test]
async fn the_builds_settings_win_over_the_agents_xcconfig_and_the_rest_stays_its_own() {
    let r = Rig::new("xcc-precedence").await;
    for (cache, caching, flags) in [
        (
            CacheWanted::On,
            "YES",
            "$(inherited) -DAGENT -driver-batch-count 8",
        ),
        (CacheWanted::Off, "NO", "$(inherited) -DAGENT"),
    ] {
        // The agent's file turns caching the other way from ours.
        let other = if caching == "YES" { "NO" } else { "YES" };
        fs::write(
            project(&r).join("agent.xcconfig"),
            format!(
                "COMPILATION_CACHE_ENABLE_CACHING = {other}\n#include \"more\"\nFOO = bar // the agent's\n\
                 OTHER_SWIFT_FLAGS = $(inherited) -DAGENT\nDEBUG_INFORMATION_FORMAT = dwarf-with-dsym\n"
            ),
        )
        .unwrap();
        fs::write(
            project(&r).join("more.xcconfig"),
            "ARCHS[sdk=iphonesimulator*] = x86_64\n#include \"more.xcconfig\"\nSWIFT_ENABLE_PREFIX_MAPPING = NO\n",
        )
        .unwrap();
        let (res, call, env) = build(&r, cache, &["archive", "-xcconfig", "agent.xcconfig"]).await;
        assert!(res.ok, "{cache:?}");
        assert_eq!(
            res.overridden,
            [
                "COMPILATION_CACHE_ENABLE_CACHING",
                "ARCHS",
                "SWIFT_ENABLE_PREFIX_MAPPING",
                "OTHER_SWIFT_FLAGS"
            ],
            "{cache:?}"
        );
        assert_eq!(
            xcconfig_of(&call),
            Some(env.derived_data.join(XCCONFIG)),
            "{call}"
        );
        let want = [
            ("COMPILATION_CACHE_ENABLE_CACHING", caching),
            ("ARCHS", "arm64"),
            ("CODE_SIGNING_ALLOWED", "NO"),
            ("FOO", "bar"),
            ("OTHER_SWIFT_FLAGS", flags),
            ("DEBUG_INFORMATION_FORMAT", "dwarf-with-dsym"),
        ];
        for (key, value) in want {
            assert_eq!(
                resolved(&call, key).as_deref(),
                Some(value),
                "{cache:?} {key}"
            );
        }
        if cache == CacheWanted::On {
            assert_eq!(
                resolved(&call, "SWIFT_ENABLE_PREFIX_MAPPING").as_deref(),
                Some("YES")
            );
        }
        assert!(
            !call.contains("DEBUG_INFORMATION_FORMAT="),
            "ours yields: {call}"
        );
        let log = fs::read_to_string(&res.log).unwrap();
        assert!(!log.contains("the archive has no dSYM"), "{log}");
        assert!(
            log.contains("more.xcconfig line 2: the #include of 'more.xcconfig' makes a cycle and is skipped"),
            "{log}"
        );
    }
}

/// An archive whose xcconfig sets `DEBUG_INFORMATION_FORMAT` under a condition keeps ours for the builds it does not
/// match, and gets no line saying it has no dSYM, since the file may make one.
#[tokio::test]
async fn an_archive_with_a_conditional_dsym_in_the_xcconfig_keeps_ours_and_gets_no_line() {
    let r = Rig::new("xcc-dsym").await;
    fs::write(
        project(&r).join("d.xcconfig"),
        "DEBUG_INFORMATION_FORMAT[config=Debug] = dwarf-with-dsym\n",
    )
    .unwrap();
    let (res, call, _) = build(&r, CacheWanted::On, &["archive", "-xcconfig", "d.xcconfig"]).await;
    assert!(res.ok);
    assert!(
        call.split(' ')
            .any(|a| a == "DEBUG_INFORMATION_FORMAT=dwarf"),
        "ours stays: {call}"
    );
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(!log.contains("the archive has no dSYM"), "{log}");
}

/// A file Xcode would fail (here a line it calls an error: BUILD FAILED, exit 65) refuses the build before xcodebuild
/// runs: `off (xcconfig_refused)`, the reason the log's one line, nothing spawned.
#[tokio::test]
async fn an_xcconfig_xcode_would_fail_refuses_the_build_before_xcodebuild_runs() {
    let r = Rig::new("xcc-refused").await;
    fs::write(project(&r).join("bad.xcconfig"), "FOO = 1\nthis is bad\n").unwrap();
    let (res, call, _) = build(
        &r,
        CacheWanted::On,
        &["build", "ARCHS=x86_64", "-xcconfig", "bad.xcconfig"],
    )
    .await;
    assert!(!res.ok);
    assert!(call.is_empty(), "xcodebuild ran: {call}");
    assert_eq!(res.cache.status.label(), "off (xcconfig_refused)");
    assert_eq!(res.overridden, ["ARCHS"]);
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(
        log.starts_with("draftvm: -xcconfig bad.xcconfig refused: "),
        "{log}"
    );
    assert!(
        log.contains("bad.xcconfig line 2: expected a ‘=’, but found i"),
        "{log}"
    );
    assert_eq!(log.lines().count(), 1, "{log}");
    // A trailing `-xcconfig` would take our first setting for its file: refused too.
    let (res, call, _) = build(&r, CacheWanted::On, &["build", "-xcconfig"]).await;
    assert!(!res.ok && call.is_empty(), "{call}");
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(log.starts_with("draftvm: -xcconfig names no file"), "{log}");
}

#[tokio::test]
async fn an_xcconfig_is_refused_when_the_lane_is_not_the_runners_user() {
    let mut r = Rig::new("xcc-lane").await;
    r.cache.uid ^= 1;
    fs::write(project(&r).join("a.xcconfig"), "OTHER_CFLAGS = -DX\n").unwrap();
    let (res, call, _) = build(&r, CacheWanted::On, &["build", "-xcconfig", "a.xcconfig"]).await;
    assert!(!res.ok && call.is_empty(), "xcodebuild ran: {call}");
    assert_eq!(res.cache.status.label(), "off (xcconfig_refused)");
    let log = fs::read_to_string(&res.log).unwrap();
    let want = format!("draftvm: -xcconfig a.xcconfig refused: xcodebuild reads it with the lane's rights (uid {})", r.cache.uid);
    assert!(log.starts_with(&want), "{log}");
    let (res, call, _) = build(&r, CacheWanted::On, &["build"]).await;
    assert!(res.ok && !call.is_empty(), "{call}");
}

/// `XCODE_XCCONFIG_FILE`: xcodebuild runs without it, however it reached the build's environment, and its settings
/// reach xcodebuild through the build's copy, the ones the build owns taken out and named.
#[tokio::test]
async fn xcodebuild_runs_without_the_environments_xcconfig_and_the_copy_holds_its_settings() {
    let r = Rig::new("xcc-env").await;
    fs::write(
        project(&r).join("env.xcconfig"),
        "FOO = env\nCOMPILATION_CACHE_ENABLE_CACHING = NO\n",
    )
    .unwrap();
    let mut env = r.env(true);
    env.vars
        .push(("XCODE_XCCONFIG_FILE".into(), "/elsewhere.xcconfig".into()));
    r.plan(&env, &["0 now done"]);
    let req = BuildRequest {
        env_xcconfig: Some("env.xcconfig".into()),
        ..r.request(&["build"])
    };
    let res = run(Path::new(FAKE), &req, &env, &r.cache, false)
        .await
        .unwrap();
    let call = r.calls(&env).first().cloned().unwrap_or_default();
    assert!(res.ok);
    assert_eq!(res.overridden, ["COMPILATION_CACHE_ENABLE_CACHING"]);
    assert_eq!(resolved(&call, "FOO").as_deref(), Some("env"), "{call}");
    assert_eq!(
        resolved(&call, "COMPILATION_CACHE_ENABLE_CACHING").as_deref(),
        Some("YES")
    );
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(log.contains("\nXCODE_XCCONFIG_FILE=unset\n"), "{log}");
    assert!(
        log.contains("draftvm: XCODE_XCCONFIG_FILE=env.xcconfig is read as -xcconfig is"),
        "{log}"
    );
}

/// The build user's `OverridingXCConfigPath` default replaces every `-xcconfig`, the build's copy too, in any of the
/// domains xcodebuild reads it from: the build is refused before xcodebuild runs, the line naming the default and the
/// command that deletes it where it was found.
#[tokio::test]
async fn a_build_users_overriding_xcconfig_default_refuses_the_build() {
    let r = Rig::new("xcc-default").await;
    let env = r.env(true);
    r.plan(&env, &["0 now done"]);
    let found = StoredDefault {
        path: "/x/ov.xcconfig".into(),
        delete: "defaults -currentHost delete -g OverridingXCConfigPath".into(),
    };
    let req = BuildRequest {
        default_xcconfig: Some(found),
        ..r.request(&["build", "-xcconfig", "agent.xcconfig"])
    };
    let res = run(Path::new(FAKE), &req, &env, &r.cache, false)
        .await
        .unwrap();
    assert!(!res.ok);
    assert!(r.calls(&env).is_empty(), "xcodebuild ran");
    assert_eq!(res.cache.status.label(), "off (xcconfig_refused)");
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(
        log.starts_with(
            "draftvm: the OverridingXCConfigPath user default names \"/x/ov.xcconfig\""
        ),
        "{log}"
    );
    assert!(
        log.contains("`defaults -currentHost delete -g OverridingXCConfigPath`"),
        "{log}"
    );
}

/// The copy is written only when it changes, so a build that changed nothing leaves it as it was; an edit to the
/// agent's file reaches it.
#[tokio::test]
async fn the_copy_is_written_only_when_the_agents_files_change() {
    let r = Rig::new("xcc-unchanged").await;
    let agent = project(&r).join("a.xcconfig");
    fs::write(&agent, "FOO = 1\n").unwrap();
    let (_, call, _) = build(&r, CacheWanted::On, &["-xcconfig", "a.xcconfig"]).await;
    let copy = xcconfig_of(&call).unwrap();
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    fs::File::options()
        .write(true)
        .open(&copy)
        .unwrap()
        .set_modified(old)
        .unwrap();
    build(&r, CacheWanted::On, &["-xcconfig", "a.xcconfig"]).await;
    assert_eq!(fs::metadata(&copy).unwrap().modified().unwrap(), old);
    fs::write(&agent, "FOO = 2\n").unwrap();
    let (_, call, _) = build(&r, CacheWanted::On, &["-xcconfig", "a.xcconfig"]).await;
    assert_eq!(resolved(&call, "FOO").as_deref(), Some("2"));
    assert_ne!(fs::metadata(&copy).unwrap().modified().unwrap(), old);
}
