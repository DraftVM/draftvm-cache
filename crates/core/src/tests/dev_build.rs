//! A build end to end with no network: a real service under a temporary root, the fake xcodebuild making no
//! RPC itself while this test makes the plugin's during the build, and the result line read back for a hit, a
//! partial, a miss and an off, with and without the clean clause.

use super::{scratch, start, uid, XCODE_BUILD};
use crate::build::{result_line, run, times, BuildRequest, BuildResult, Container};
use crate::buildcache::{BuildCache, CacheWanted, Env, Reason, Status};
use crate::client::connect;
use crate::rpc::kv::key_value_db_client::KeyValueDbClient;
use crate::rpc::kv::{GetValueRequest, PutValueRequest, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const FAKE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/fake-xcodebuild.sh");

fn cache(root: &Path, socket: PathBuf) -> BuildCache {
    BuildCache {
        root: root.to_path_buf(),
        lane: "a".into(),
        home: "/Users/a".into(),
        uid: uid(),
        developer_dir: "/Dev".into(),
        socket,
        xcode_build: XCODE_BUILD.into(),
        envfile: Some(root.join("envfile").into()),
        checkout: None,
    }
}

fn request(root: &Path, cache: CacheWanted) -> BuildRequest {
    BuildRequest {
        container: Container::Project(root.join("Sample.xcodeproj")),
        scheme: "Sample".into(),
        configuration: "Debug".into(),
        destination: "generic/platform=iOS Simulator".into(),
        app: Some("app".into()),
        cache,
        agent_args: vec![],
        env_xcconfig: None,
        default_xcconfig: None,
    }
}

/// One build whose fake xcodebuild waits while `gets` keys are queried, as the plugin queries them mid-build.
async fn build(c: &BuildCache, env: &Env, wanted: CacheWanted, gets: &[[u8; 65]]) -> BuildResult {
    let dir = env.derived_data.parent().unwrap().to_path_buf();
    fs::write(dir.join("fake-plan"), "0 wait built\n").unwrap();
    let (c2, env2, req) = (c.clone(), env.clone(), request(&c.root, wanted));
    let running =
        tokio::spawn(async move { run(Path::new(FAKE), &req, &env2, &c2, false).await.unwrap() });
    started(&dir, &running).await;
    if !gets.is_empty() {
        let mut kv = KeyValueDbClient::new(connect(&c.socket).await.unwrap());
        for k in gets {
            kv.get_value(GetValueRequest { key: k.to_vec() })
                .await
                .unwrap();
        }
    }
    fs::write(dir.join("fake-go"), b"").unwrap();
    running.await.unwrap()
}

/// Waits for the fake xcodebuild of the kept tree beside `dir` to start its build. It waits on that condition: a
/// `run` that ended without starting it is the failure, named at once; the bound only ends a hang, and is 120 s
/// because on a host with every core taken a start was seen at 1.1 s alone and the whole suite once ran 38 s.
async fn started(dir: &Path, running: &tokio::task::JoinHandle<BuildResult>) {
    let t0 = std::time::Instant::now();
    while !fs::exists(dir.join("fake-started")).unwrap() {
        assert!(
            !running.is_finished(),
            "the build ended before the fake xcodebuild started it"
        );
        assert!(
            t0.elapsed() < Duration::from_secs(120),
            "the fake xcodebuild never started its build"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn line(r: &BuildResult, env: &Env) -> String {
    result_line(r, &times(&env.derived_data))
}

#[tokio::test]
async fn the_result_line_for_a_hit_a_partial_a_miss_and_an_off() {
    let root = scratch("devbuild");
    let s = start(&root).await;
    let (held, absent, other) = ([1; 65], [2; 65], [3; 65]);
    let mut kv = KeyValueDbClient::new(connect(&s.socket).await.unwrap());
    let v = Value {
        entries: BTreeMap::from([("value".to_string(), vec![9; 160])]),
    };
    kv.put_value(PutValueRequest {
        key: held.to_vec(),
        value: Some(v),
    })
    .await
    .unwrap();
    let c = cache(&root, s.socket.clone());
    let tail = "the next build is incremental in the kept tree;";

    let env = c.prepare("app", CacheWanted::On).await.unwrap();
    assert_eq!(env.socket.as_deref(), Some(s.socket.as_path()));
    let hit = build(&c, &env, CacheWanted::On, &[held, held, held]).await;
    assert!(hit.ok);
    assert_eq!(
        (hit.cache.status, hit.cache.hits, hit.cache.misses),
        (Status::Hit, 3, 0)
    );
    assert_eq!(
        line(&hit, &env),
        format!(
            "cache: hit, 3 of 3, {:.1} s; {tail} keep DerivedData",
            hit.seconds
        )
    );

    let partial = build(&c, &env, CacheWanted::On, &[held, absent, held]).await;
    assert_eq!(
        line(&partial, &env),
        format!(
            "cache: partial, 2 of 3, {:.1} s; {tail} keep DerivedData",
            partial.seconds
        )
    );

    fs::remove_dir_all(&env.derived_data).unwrap();
    let off_env = c.prepare("app", CacheWanted::Off).await.unwrap();
    assert_eq!(off_env.socket, None);
    assert_eq!(
        off_env.settings[0],
        ("COMPILATION_CACHE_ENABLE_CACHING".into(), "NO".into()),
        "--cache off turns off a project's own caching too"
    );
    let cold = build(&c, &off_env, CacheWanted::Off, &[]).await;
    assert_eq!(
        cold.cache.status,
        Status::Off {
            reason: Reason::CacheOffRequested
        }
    );

    let clause = format!(
        "a clean costs about {:.0} s, not {:.0} s;",
        hit.seconds, cold.seconds
    );
    let miss = build(&c, &env, CacheWanted::On, &[absent, other]).await;
    assert_eq!(
        line(&miss, &env),
        format!(
            "cache: miss, 0 of 2, {:.1} s; {tail} {clause} keep DerivedData",
            miss.seconds
        )
    );

    let down = cache(&root, root.join("no-service.sock"));
    let down_env = down.prepare("app", CacheWanted::On).await.unwrap();
    assert_eq!(down_env.socket, None);
    assert_eq!(
        down_env.settings.len(),
        6,
        "no cache settings without a service"
    );
    let off = build(&down, &down_env, CacheWanted::On, &[]).await;
    assert_eq!(
        line(&off, &down_env),
        format!(
            "cache: off (service_down), 0 of 0, {:.1} s; {tail} {clause} keep DerivedData",
            off.seconds
        )
    );
    s.stop().await;
}

#[tokio::test]
async fn prepare_makes_the_lanes_directories_and_twice_returns_the_same_env() {
    let root = scratch("prepare");
    let s = start(&root).await;
    let c = cache(&root, s.socket.clone());
    let first = c.prepare("app", CacheWanted::On).await.unwrap();
    let second = c.prepare("app", CacheWanted::On).await.unwrap();
    assert_eq!(first, second);
    assert_eq!(first.settings.len(), 17);
    use std::os::unix::fs::PermissionsExt;
    for dir in [
        first.derived_data.clone(),
        root.join("plugin/a").join(XCODE_BUILD),
        root.join("modules/a").join(XCODE_BUILD),
        root.join("spm/a"),
        root.join("repo/a"),
    ] {
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700,
            "{}",
            dir.display()
        );
    }
    // The service wrote only under store/: prepare is the lane's, not the service's.
    assert!(
        fs::read_dir(root.join("store").join(XCODE_BUILD).join("keys"))
            .unwrap()
            .next()
            .is_none()
    );
    s.stop().await;
}

/// One service per Xcode build: a build whose `DEVELOPER_DIR` names another Xcode than the store the service on its
/// socket serves never reaches that store. It runs on Xcode's local store alone and says why, and its lane line goes
/// under its own Xcode's store, never the service's.
#[tokio::test]
async fn a_build_never_reaches_the_service_of_another_xcode_build() {
    let root = scratch("otherxcode");
    let s = start(&root).await; // serves store/27B52
    let other = BuildCache {
        xcode_build: "27C10".into(),
        ..cache(&root, s.socket.clone())
    };
    let env = other.prepare("app", CacheWanted::On).await.unwrap();
    assert_eq!(
        env.socket, None,
        "the cache settings went to another Xcode's service"
    );
    assert_eq!(env.off, Some(Reason::XcodeMismatch));
    assert!(
        !env.settings
            .iter()
            .any(|(k, _)| k.starts_with("COMPILATION_CACHE_")),
        "{:?}",
        env.settings
    );
    let r = build(&other, &env, CacheWanted::On, &[]).await;
    assert_eq!(
        r.cache.status,
        Status::Off {
            reason: Reason::XcodeMismatch
        }
    );
    assert_eq!(r.cache.status.label(), "off (xcode_mismatch)");
    let log = fs::read_to_string(&r.log).unwrap();
    assert!(
        log.contains(&format!(
            "draftvm: the service on {} does not serve Xcode build 27C10",
            s.socket.display()
        )) && log.contains("this Xcode's service listens on cas-27C10.sock\n"),
        "{log}"
    );
    // The runner checks the counts it reads before the build too, so cache settings `prepare` gave without reading the
    // service's Xcode (its counts unread there) never reach another Xcode's store.
    let unchecked = other.env("app", Some(&s.socket));
    let r = build(&other, &unchecked, CacheWanted::On, &[]).await;
    assert_eq!(
        r.cache.status,
        Status::Off {
            reason: Reason::XcodeMismatch
        }
    );
    assert!(fs::read_to_string(&r.log)
        .unwrap()
        .contains("does not serve Xcode build 27C10"));
    // The same lane on the service's own Xcode is served.
    let same = cache(&root, s.socket.clone());
    let env = same.prepare("app", CacheWanted::On).await.unwrap();
    assert_eq!(
        (env.socket.as_deref(), env.off),
        (Some(s.socket.as_path()), None)
    );
    s.stop().await;
}

/// The service gone by the end of a build: its counts after cannot be read, so the build cannot say it hit.
#[tokio::test]
async fn a_service_gone_by_the_end_of_the_build_reports_counts_unavailable() {
    let root = scratch("aftergone");
    let s = start(&root).await;
    let c = cache(&root, s.socket.clone());
    let env = c.prepare("app", CacheWanted::On).await.unwrap();
    let dir = env.derived_data.parent().unwrap().to_path_buf();
    fs::write(dir.join("fake-plan"), "0 wait built\n").unwrap();
    let (c2, env2, req) = (c.clone(), env.clone(), request(&root, CacheWanted::On));
    let running =
        tokio::spawn(async move { run(Path::new(FAKE), &req, &env2, &c2, false).await.unwrap() });
    started(&dir, &running).await;
    s.stop().await;
    fs::write(dir.join("fake-go"), b"").unwrap();
    let r = running.await.unwrap();
    assert!(r.ok);
    assert_eq!(
        r.cache.status,
        Status::Off {
            reason: Reason::CountsUnavailable
        }
    );
    let log = fs::read_to_string(&r.log).unwrap();
    assert!(
        log.contains("draftvm: the service's counts were unreadable after the build: off (counts_unavailable)"),
        "{log}"
    );
}
