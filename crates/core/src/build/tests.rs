//! The runner with the fake xcodebuild (`testdata/fake-xcodebuild.sh`) and a real service: its command line, the log,
//! the times file and the remarks; the uncached rebuild in `rebuild.rs` (a compiler's crash in `compiler_crash.rs`,
//! its memory in `crash_memory.rs`), the run once more after an error in a file changed during the build in
//! `changed.rs` (which line names that file in `diagnostics.rs`) and after a pass that read one in `passed.rs`, the
//! agent's xcconfig in `xcconfig.rs`.

use super::*;
use crate::buildcache::Status;
use crate::tests::{scratch, start, Running, XCODE_BUILD};
use std::fs;

/// The kept tree's lock, as a build holds it while it clears the tree (`cut::clear` hands it to each unlocking step).
fn locked(tree: &std::path::Path) -> crate::apppack::flight::Flight {
    let lock = super::tree::lock_path(tree);
    crate::apppack::flight::lock(&lock, std::time::Duration::ZERO)
        .unwrap()
        .expect("the tree's lock is free")
}

mod args;
mod changed;
mod checkout;
mod compiler_crash;
mod crash_memory;
mod cut;
mod diagnostics;
mod dsym;
mod envfile;
mod fallback;
mod lift;
mod mark;
mod module_cache;
mod orphaned_unlock;
mod packages;
mod passed;
mod rebuild;
mod restoring;
mod touch;
mod unlock;
mod xcconfig;

const FAKE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/fake-xcodebuild.sh");

struct Rig {
    root: PathBuf,
    cache: BuildCache,
    /// A real service, so a cached build reads its counts; `stop` takes it away.
    service: Option<Running>,
}

impl Rig {
    async fn new(name: &str) -> Rig {
        let root = scratch(&format!("run-{name}"));
        fs::create_dir_all(root.join("src/Sample")).unwrap();
        let service = start(&root).await;
        let cache = BuildCache {
            root: root.clone(),
            lane: "a".into(),
            home: "/Users/a".into(),
            uid: crate::tests::uid(),
            developer_dir: "/Dev".into(),
            socket: service.socket.clone(),
            xcode_build: XCODE_BUILD.into(),
            envfile: Some(root.join("envfile").into()),
            checkout: None,
        };
        Rig {
            root,
            cache,
            service: Some(service),
        }
    }

    /// The lane's envfile path, which `new` sets.
    fn envfile(&self) -> &Path {
        &self.cache.envfile.as_ref().unwrap().path
    }

    /// Stops the service: its counts can no longer be read.
    async fn stop(&mut self) {
        if let Some(s) = self.service.take() {
            s.stop().await;
        }
    }

    fn env(&self, cached: bool) -> Env {
        let e = self
            .cache
            .env("app", cached.then_some(self.cache.socket.as_path()));
        fs::create_dir_all(&e.derived_data).unwrap();
        e
    }

    fn plan(&self, env: &Env, lines: &[&str]) {
        let dir = env.derived_data.parent().unwrap();
        let _ = fs::remove_file(dir.join("fake-calls"));
        fs::write(dir.join("fake-plan"), lines.join("\n") + "\n").unwrap();
    }

    fn calls(&self, env: &Env) -> Vec<String> {
        let p = env.derived_data.parent().unwrap().join("fake-calls");
        fs::read_to_string(p)
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }

    fn request(&self, args: &[&str]) -> BuildRequest {
        BuildRequest {
            container: Container::Project(self.root.join("src/Sample/Sample.xcodeproj")),
            scheme: "Sample".into(),
            configuration: "Debug".into(),
            destination: "generic/platform=iOS Simulator".into(),
            app: None,
            cache: CacheWanted::On,
            agent_args: args.iter().map(|s| s.to_string()).collect(),
            env_xcconfig: None,
            default_xcconfig: None,
        }
    }

    async fn run(&self, env: &Env, args: &[&str]) -> BuildResult {
        run(
            Path::new(FAKE),
            &self.request(args),
            env,
            &self.cache,
            false,
        )
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn the_command_line_is_actions_then_the_container_then_ours_then_the_agents_then_the_settings(
) {
    let r = Rig::new("argv").await;
    let env = r.env(true);
    r.plan(&env, &["0 now done"]);
    let res = r
        .run(&env, &["-quiet", "test", "-derivedDataPath", "/elsewhere"])
        .await;
    assert!(res.ok);
    assert_eq!(res.overridden, ["-derivedDataPath"]);
    let dd = env.derived_data.display().to_string();
    let mut want = vec![
        "test",
        "-project",
        &format!("{}/src/Sample/Sample.xcodeproj", r.root.display()),
        "-scheme",
        "Sample",
        "-configuration",
        "Debug",
        "-destination",
        "generic/platform=iOS Simulator",
    ]
    .into_iter()
    .map(String::from)
    .collect::<Vec<_>>();
    want.extend(env.args.iter().cloned());
    want.push("-quiet".into());
    want.extend(env.settings.iter().map(|(k, v)| format!("{k}={v}")));
    assert_eq!(r.calls(&env), [want.join(" ")]);
    assert!(want.contains(&dd));
    let log = fs::read_to_string(&res.log).unwrap();
    assert_eq!(res.log, env.derived_data.join("draftvm-build.log"));
    let cwd = fs::canonicalize(r.root.join("src/Sample")).unwrap();
    assert_eq!(
        log,
        format!(
            "DEVELOPER_DIR=/Dev\ncwd={}\nXCODE_XCCONFIG_FILE=unset\ndone\n",
            cwd.display()
        )
    );
}

/// The agent's own flags stay and ours follow: one `OTHER_SWIFT_FLAGS`, since xcodebuild takes the last of two;
/// uncached, the agent's as given. And `clean` reaches xcodebuild, first, as an action.
#[tokio::test]
async fn the_agents_swift_flags_are_merged_into_ours_and_clean_reaches_xcodebuild() {
    let r = Rig::new("swiftflags").await;
    for (cached, want) in [
        (true, "OTHER_SWIFT_FLAGS=-DAGENT -driver-batch-count 8"),
        (false, "OTHER_SWIFT_FLAGS=-DAGENT"),
    ] {
        let env = r.env(cached);
        r.plan(&env, &["0 now done"]);
        let res = r
            .run(&env, &["build", "OTHER_SWIFT_FLAGS=-DAGENT", "clean"])
            .await;
        assert_eq!(res.overridden, ["OTHER_SWIFT_FLAGS"]);
        let call = &r.calls(&env)[0];
        assert!(call.starts_with("build clean -project "), "{call}");
        assert!(
            call.ends_with(want) || call.contains(&format!("{want} ")),
            "{call}"
        );
        assert_eq!(call.matches("OTHER_SWIFT_FLAGS=").count(), 1, "{call}");
        assert!(!call.contains("$(inherited)"), "{call}");
    }
}

#[tokio::test]
async fn a_workspace_is_passed_as_one() {
    let r = Rig::new("workspace").await;
    let env = r.env(false);
    r.plan(&env, &["0 now done"]);
    let mut req = r.request(&[]);
    req.container = Container::Workspace(r.root.join("src/Sample/Sample.xcworkspace"));
    run(Path::new(FAKE), &req, &env, &r.cache, false)
        .await
        .unwrap();
    let call = &r.calls(&env)[0];
    assert!(
        call.starts_with(&format!(
            "-workspace {}/src/Sample/Sample.xcworkspace -scheme",
            r.root.display()
        )),
        "{call}"
    );
}

/// `--project Sample/Sample.xcodeproj`, as an agent in its checkout types it: xcodebuild runs in the container's
/// directory, so the path it is given must still name the container from there.
#[tokio::test]
async fn a_relative_container_still_names_the_container_from_the_build_directory() {
    let r = Rig::new("relative").await;
    let env = r.env(false);
    r.plan(&env, &["0 now done"]);
    // Deeper than this process's directory, so the relative path below reaches / only from here.
    let project = fs::canonicalize(&r.root)
        .unwrap()
        .join("src/Sample".to_string() + &"/d".repeat(32) + "/Sample.xcodeproj");
    fs::create_dir_all(&project).unwrap();
    // The same project, relative to this process's directory: up to / and down again.
    let here = fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
    let up = "../".repeat(here.components().count() - 1);
    let rel = PathBuf::from(up).join(project.strip_prefix("/").unwrap());
    let mut req = r.request(&[]);
    req.container = Container::Project(rel);
    let res = run(Path::new(FAKE), &req, &env, &r.cache, false)
        .await
        .unwrap();
    let log = fs::read_to_string(&res.log).unwrap();
    let cwd = log.lines().find_map(|l| l.strip_prefix("cwd=")).unwrap();
    let call = &r.calls(&env)[0];
    let given = call
        .split(' ')
        .skip_while(|a| *a != "-project")
        .nth(1)
        .unwrap();
    assert!(
        Path::new(cwd).join(given).is_dir(),
        "xcodebuild in {cwd} is given -project {given}"
    );
}

/// A build whose app key `prepare` refused runs uncached and passes, its result `off (bad_app)` and its log naming the
/// rule, never a build failed for a cache's name.
#[tokio::test]
async fn a_bad_app_builds_uncached_and_says_why() {
    let r = Rig::new("badapp").await;
    let env = r
        .cache
        .prepare("github.com/o/x", CacheWanted::On)
        .await
        .unwrap();
    r.plan(&env, &["0 now uncached"]);
    let res = r.run(&env, &[]).await;
    assert!(res.ok);
    assert_eq!(
        res.cache.status,
        Status::Off {
            reason: Reason::BadApp
        }
    );
    assert_eq!(res.cache.status.label(), "off (bad_app)");
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(log.contains("one segment of A-Z a-z 0-9 . _ -"), "{log}");
}

#[tokio::test]
async fn the_log_is_overwritten_per_build() {
    let r = Rig::new("log").await;
    let env = r.env(false);
    r.plan(&env, &["0 now first", "0 now second"]);
    r.run(&env, &[]).await;
    let res = r.run(&env, &[]).await;
    let log = fs::read_to_string(res.log).unwrap();
    assert!(log.ends_with("second\n") && !log.contains("first"), "{log}");
}

/// The times file is a remembered hint for the line; a build that passed is still a passed build when it cannot be
/// written (here a directory stands at its name).
#[tokio::test]
async fn a_times_file_that_cannot_be_written_never_fails_a_passing_build() {
    let r = Rig::new("timesrw").await;
    let env = r.env(false);
    r.plan(&env, &["0 now cold uncached"]);
    let file = line::times_file(&env.derived_data);
    fs::create_dir_all(&file).unwrap();
    let res = run(Path::new(FAKE), &r.request(&[]), &env, &r.cache, false).await;
    assert!(res.is_ok_and(|res| res.ok));
    assert_eq!(times(&env.derived_data), Times::default());
}

#[tokio::test]
async fn times_are_kept_for_a_build_into_an_empty_kept_tree_only() {
    let r = Rig::new("times").await;
    let cached = r.env(true);
    r.plan(&cached, &["0 now cold cached", "0 now incremental"]);
    let first = r.run(&cached, &[]).await;
    let t = times(&cached.derived_data);
    assert_eq!(
        t,
        Times {
            cached_clean: Some(first.seconds),
            uncached: None
        }
    );
    r.run(&cached, &[]).await; // the tree holds the first build: not a clean one
    assert_eq!(times(&cached.derived_data), t);
    fs::remove_dir_all(&cached.derived_data).unwrap();
    let uncached = r.env(false);
    r.plan(&uncached, &["0 now cold uncached"]);
    let cold = r.run(&uncached, &[]).await;
    assert_eq!(
        times(&uncached.derived_data),
        Times {
            cached_clean: Some(first.seconds),
            uncached: Some(cold.seconds)
        }
    );
    let file = line::times_file(&cached.derived_data);
    let json: serde_json::Value = serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
    assert_eq!(
        json,
        serde_json::json!({"cachedCleanSeconds": first.seconds, "uncachedSeconds": cold.seconds})
    );
}

/// A time of 17 digits comes back from the times file as it was kept. `Duration::as_secs_f64` gives a build of
/// 1.4337995 s this value, and `serde_json`'s default parse reads it back one step off, so this fails on every run
/// without its `float_roundtrip` feature (`Cargo.toml`).
#[test]
fn a_time_of_seventeen_digits_reads_back_as_kept() {
    let kept = scratch("times-exact").join(XCODE_BUILD);
    let seconds = 1.0 + 433_799_500.0 / 1e9;
    assert_eq!(seconds.to_string(), "1.4337995000000001");
    line::keep_time(&kept, true, seconds).unwrap();
    assert_eq!(times(&kept).cached_clean, Some(seconds));
}

/// Counted only when the agent passed the setting itself: not for a build without it, with other arguments or none,
/// and not when it is spelled as an option's value.
#[tokio::test]
async fn remarks_are_counted_only_when_the_caller_asked_for_them() {
    let r = Rig::new("remarks").await;
    let env = r.env(true);
    let log = "0 now SwiftCompile a\\n  Cache hit\\nSwiftCompile b\\nCache miss\\nCache hit\\nnot Cache hit";
    r.plan(&env, &[log, log, log, log]);
    let res = r
        .run(&env, &["COMPILATION_CACHE_ENABLE_DIAGNOSTIC_REMARKS=YES"])
        .await;
    assert_eq!(res.remarks, Some(Remarks { hits: 2, misses: 1 }));
    assert!(r.calls(&env)[0].contains("COMPILATION_CACHE_ENABLE_DIAGNOSTIC_REMARKS=YES"));
    assert_eq!(r.run(&env, &[]).await.remarks, None);
    assert_eq!(r.run(&env, &["build"]).await.remarks, None);
    let as_value = [
        "-only-testing",
        "COMPILATION_CACHE_ENABLE_DIAGNOSTIC_REMARKS=YES",
    ];
    let res = r.run(&env, &as_value).await;
    assert!(res.ok);
    assert_eq!(res.remarks, None);
}

#[test]
fn a_kept_tree_is_empty_when_missing_or_holding_only_the_last_log() {
    let d = crate::tests::temp("empty");
    let _ = fs::remove_dir_all(&d);
    assert!(kept_tree_is_empty(&d).unwrap(), "missing");
    fs::create_dir_all(&d).unwrap();
    assert!(kept_tree_is_empty(&d).unwrap(), "empty");
    fs::write(d.join(LOG), b"last build").unwrap();
    assert!(kept_tree_is_empty(&d).unwrap(), "only the log");
    fs::write(d.join(XCCONFIG), b"FOO = 1;\n").unwrap();
    assert!(
        kept_tree_is_empty(&d).unwrap(),
        "the log and the agent's xcconfig"
    );
    fs::write(d.join("Build.db"), b"").unwrap();
    assert!(!kept_tree_is_empty(&d).unwrap(), "a build's state");
    assert!(
        kept_tree_is_empty(&d.join("Build.db")).is_err(),
        "a file is no tree"
    );
}
