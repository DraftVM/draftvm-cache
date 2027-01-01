//! When a served pack starts a fill behind it, and the fill it starts: its arguments, its log and a stop that reaches
//! it. The fill's own run is core's (`build/pack/tests/fill.rs`), the whole path the binary's (`build_pack_fill.rs`).

use super::*;
use crate::apppack::device::Started;
use crate::apppack::Provenance;
use crate::build::pack::{Packed, Why};
use crate::buildcache::CacheWanted;
use std::fs;
use std::time::Duration;

/// A lane `t` of the Xcode build 27B52 on the cache root `root`, its service at `socket`.
fn cache_at(root: &Path) -> BuildCache {
    BuildCache {
        root: root.to_path_buf(),
        lane: "t".into(),
        home: root.to_path_buf(),
        uid: 0,
        developer_dir: "/d".into(),
        socket: root.join("cas.sock"),
        xcode_build: "27B52".into(),
        envfile: None,
        checkout: None,
    }
}

fn request(cache: CacheWanted) -> BuildRequest {
    BuildRequest {
        container: Container::Workspace("/w/App.xcworkspace".into()),
        scheme: "App".into(),
        configuration: "Debug".into(),
        destination: "generic/platform=iOS Simulator".into(),
        app: None,
        cache,
        agent_args: vec!["-quiet".into(), "--".into(), "X=1".into()],
        env_xcconfig: None,
        default_xcconfig: None,
    }
}

/// A served pack's outcome, or a build's.
fn outcome(served: bool) -> Outcome {
    let pack = match served {
        true => PackReport::Served {
            key: "k".into(),
            native: "n".into(),
            since: Provenance {
                lane: "a".into(),
                at_unix_ms: 0,
            },
            started: Started {
                installed: None,
                launched: Duration::ZERO,
                pid: 1,
            },
            last_edit: None,
        },
        false => PackReport::Built {
            why: Why::Off {
                reason: "no_device".into(),
                detail: String::new(),
            },
            key: String::new(),
            packed: Packed::Unkeyed,
            device: None,
        },
    };
    Outcome {
        pack,
        build: None,
        seconds: 0.0,
    }
}

/// The fill is `build` of the same target in the same lane with the resolved key, the root and socket, `--fill` with
/// the pack's native inputs, and the agent's arguments after `--` as given, a `--` among them too; no device. The
/// order is pinned: the drivers find a fill by it.
#[test]
fn the_fill_is_the_same_build_in_the_same_lane_with_no_device_or_store() {
    let cache = cache_at(Path::new("/r"));
    let args = argv(&request(CacheWanted::On), ("shop", "k"), &cache);
    let said: Vec<String> = args.iter().map(|a| a.to_string_lossy().into()).collect();
    assert_eq!(
        said,
        [
            "build",
            "--workspace",
            "/w/App.xcworkspace",
            "--scheme",
            "App",
            "--configuration",
            "Debug",
            "--destination",
            "generic/platform=iOS Simulator",
            "--lane",
            "t",
            "--app",
            "shop",
            "--root",
            "/r",
            "--socket",
            "/r/cas.sock",
            "--fill",
            "k",
            "--",
            "-quiet",
            "--",
            "X=1",
        ]
    );
}

/// No fill after a build, nor after a hit whose lane asked for no cache, has no service, keeps a tree that is not
/// empty or is held by a build: nothing is said and no log is made. The start itself is the next test's.
#[test]
fn no_fill_starts_but_behind_a_served_pack_into_an_empty_unheld_cached_tree() {
    let dir = crate::tests::scratch("fill-behind-none");
    let cache = cache_at(&dir);
    let socket = cache.socket.clone();
    let on = cache.env("shop", Some(&socket));
    let log = log_of(&on, &cache);
    let mut asked = Vec::new();
    asked.push(
        start(
            &outcome(false),
            (&request(CacheWanted::On), "shop"),
            &on,
            &cache,
        )
        .is_some(),
    );
    let off = request(CacheWanted::Off);
    asked.push(start(&outcome(true), (&off, "shop"), &on, &cache).is_some());
    let down = cache.env("shop", None);
    asked.push(
        start(
            &outcome(true),
            (&request(CacheWanted::On), "shop"),
            &down,
            &cache,
        )
        .is_some(),
    );
    fs::create_dir_all(on.derived_data.join("Build")).unwrap();
    asked.push(
        start(
            &outcome(true),
            (&request(CacheWanted::On), "shop"),
            &on,
            &cache,
        )
        .is_some(),
    );
    fs::remove_dir_all(on.derived_data.join("Build")).unwrap();
    // A tree that cannot be read, a file where its folder is, is not filled.
    fs::remove_dir(&on.derived_data).unwrap();
    fs::write(&on.derived_data, "").unwrap();
    asked.push(
        start(
            &outcome(true),
            (&request(CacheWanted::On), "shop"),
            &on,
            &cache,
        )
        .is_some(),
    );
    fs::remove_file(&on.derived_data).unwrap();
    fs::create_dir(&on.derived_data).unwrap();
    let mut lock = OsString::from(on.derived_data.as_os_str());
    lock.push(".lock");
    let lock = PathBuf::from(lock);
    let holder = crate::tests::holding(std::slice::from_ref(&lock));
    asked.push(
        start(
            &outcome(true),
            (&request(CacheWanted::On), "shop"),
            &on,
            &cache,
        )
        .is_some(),
    );
    drop(holder);
    assert_eq!(asked, [false; 6]);
    assert!(!log.exists(), "{}", log.display());
    let filled = fills_within_10s(&request(CacheWanted::On), &on);
    // What `fills` asks, said when it refuses after the wait: a refusal here once read under the whole suite's load.
    let entries: Result<Vec<_>, String> = fs::read_dir(&on.derived_data)
        .and_then(|d| d.map(|e| e.map(|e| e.file_name())).collect())
        .map_err(|e| e.to_string());
    let lock_free = fs::File::open(&lock).map(|f| f.try_lock().is_ok());
    assert!(
        filled,
        "the tree empty, unheld and cached: filled within 10 s; the tree's entries {entries:?}, its lock free {lock_free:?}"
    );
    fs::remove_dir_all(&dir).unwrap();
}

/// `--json` says why a fill started and its pid, or why it did not, and nothing when none was asked for; the line on
/// stderr says which of the two trees it fills.
#[test]
fn the_json_and_the_line_say_why_a_fill_started_or_did_not() {
    let r = outcome(true);
    assert!(to_json(&r, None).get("fill").is_none());
    let behind = |why, started| Behind {
        why,
        started,
        log: "/l".into(),
    };
    let ran = behind(Unbuilt::Behind, Ok(7));
    assert_eq!(
        to_json(&r, Some(&ran))["fill"],
        json!({"reason": "tree_behind", "pid": 7})
    );
    assert!(
        ran.line().starts_with(
            "fill: started behind the app pack (pid 7), building this lane's kept tree (last built from other native \
             inputs) in 3 s, unless a build comes first, for its next native edit"
        ),
        "{}",
        ran.line()
    );
    let failed = behind(Unbuilt::Empty, Err("no".into()));
    assert_eq!(
        to_json(&r, Some(&failed))["fill"],
        json!({"reason": "tree_empty", "error": "no"})
    );
    assert!(failed.line().starts_with("fill: not started (no); "));
}

/// Whether `fills` says yes within 10 s of the tree's holder's release: what else holds the lock a moment after is
/// waited for, bounded only to end a hang (rule 16), never asked once.
fn fills_within_10s(req: &BuildRequest, env: &Env) -> bool {
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while fills(req, env, "k") != Some(Unbuilt::Empty) {
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

#[test]
fn the_fills_log_is_beside_the_kept_tree() {
    let dir = crate::tests::scratch("fill-behind-log");
    let cache = cache_at(&dir);
    let env = cache.env("shop", Some(&cache.socket));
    assert_eq!(
        log_of(&env, &cache),
        env.derived_data
            .parent()
            .unwrap()
            .join("draftvm-fill-27B52.log")
    );
    fs::remove_dir_all(&dir).unwrap();
}

/// `build --fill` with the cache asked off, or with no service, builds nothing, so a tree is never filled uncached, and
/// passes: the fill is the hit's extra, never its failure.
#[test]
fn the_fills_own_run_builds_nothing_uncached() {
    let dir = crate::tests::scratch("fill-run-uncached");
    let calls = dir.join("calls");
    let fake = dir.join("xcodebuild");
    crate::tests::script(
        &fake,
        &format!(
            "#!/bin/sh
echo \"$*\" >> '{}'
",
            calls.display()
        ),
    );
    let cache = cache_at(&dir);
    // The lane's folder and the container's made, so a fill that went on would reach xcodebuild.
    fs::create_dir_all(cache.env("shop", None).derived_data).unwrap();
    fs::create_dir_all(dir.join("ws")).unwrap();
    let here = |wanted: CacheWanted| BuildRequest {
        container: Container::Workspace(dir.join("ws/App.xcworkspace")),
        ..request(wanted)
    };
    let run_of = |req: BuildRequest, env: Env| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(run(&fake, &req, (&env, "k"), &cache))
            .unwrap()
    };
    assert!(
        run_of(here(CacheWanted::On), cache.env("shop", None)),
        "no service"
    );
    let with_service = cache.env("shop", Some(&cache.socket));
    assert!(
        run_of(here(CacheWanted::Off), with_service),
        "the cache off"
    );
    assert!(!calls.exists(), "{:?}", fs::read_to_string(&calls));
}

/// The fill's own run exits as its build did, so the session's log of the fill tells a failed fill from a filled tree:
/// each in a lane of its own, since a build leaves its start's mark in the tree and the next fill finds it filled, with
/// the service answering, since a fill builds with the cache or not at all; each run built, by the fake's count.
#[test]
fn the_fills_own_run_fails_when_its_build_fails() {
    let dir = crate::tests::scratch("fill-run-fails");
    let fake = dir.join("xcodebuild");
    let ran = dir.join("ran");
    fs::create_dir_all(dir.join("ws")).unwrap();
    let req = BuildRequest {
        container: Container::Workspace(dir.join("ws/App.xcworkspace")),
        ..request(CacheWanted::On)
    };
    let fill_in = |lane: &str, code: u8| {
        let cache = BuildCache {
            lane: lane.into(),
            uid: crate::tests::uid(),
            ..cache_at(&dir)
        };
        let env = cache.env("shop", Some(&cache.socket));
        fs::create_dir_all(&env.derived_data).unwrap();
        let script = format!("#!/bin/sh\necho ran >> '{}'\nexit {code}\n", ran.display());
        crate::tests::script(&fake, &script);
        (cache, env)
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let service = crate::tests::start(&dir).await;
            let (cache, env) = fill_in("t1", 65);
            assert!(
                !run(&fake, &req, (&env, "k"), &cache).await.unwrap(),
                "a failed build"
            );
            let (cache, env) = fill_in("t2", 0);
            assert!(
                run(&fake, &req, (&env, "k"), &cache).await.unwrap(),
                "a passing build"
            );
            service.stop().await;
        });
    assert_eq!(
        fs::read_to_string(&ran).unwrap(),
        "ran\nran\n",
        "each fill built"
    );
}

/// The fill's own process waits `START_AFTER` for a tree that is behind and nothing for an empty one, on a
/// clock that jumps to its next timer. The tree is held, so neither goes on to a build.
#[test]
fn the_fills_own_run_waits_three_seconds_for_a_tree_that_is_behind_and_none_for_an_empty_one() {
    let dir = crate::tests::scratch("fill-run-waits");
    let cache = cache_at(&dir);
    let env = cache.env("shop", Some(&cache.socket));
    fs::create_dir_all(&env.derived_data).unwrap();
    let mut lock = OsString::from(env.derived_data.as_os_str());
    lock.push(".lock");
    let holder = crate::tests::holding(&[PathBuf::from(lock)]);
    let req = request(CacheWanted::On);
    let waited = || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(async {
                let from = tokio::time::Instant::now();
                assert!(run(Path::new("/nowhere"), &req, (&env, "k"), &cache)
                    .await
                    .unwrap());
                from.elapsed()
            })
    };
    assert_eq!(waited(), Duration::ZERO, "an empty tree");
    fs::create_dir(env.derived_data.join("Build")).unwrap();
    let line = env.derived_data.with_file_name("draftvm-built-at-27B52");
    fs::write(line, "other\n/w/App.xcworkspace\n").unwrap();
    let behind = waited();
    assert!(
        (START_AFTER..START_AFTER + Duration::from_millis(10)).contains(&behind),
        "{behind:?}"
    );
    assert_eq!(START_AFTER, Duration::from_secs(3));
    drop(holder);
    fs::remove_dir_all(&dir).unwrap();
}
