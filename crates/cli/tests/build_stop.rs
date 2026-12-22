//! The `build` verb as a process, stopped by SIGTERM while a fake xcodebuild runs: the signal reaches the build and
//! its own child, the tool exits 128 plus the signal, and a stopped cached build is never taken for a cache
//! failure.

use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!(concat!("CARGO_BIN_EXE_", env!("CARGO_PKG_NAME")));

/// A fake xcodebuild: `-version` prints a build version; a build starts a `sleep` of its own in its group, writes both
/// pids for the test and waits, as xcodebuild waits on its tools. The sleep outlives `within`'s 120 s ceiling, so a
/// stop that never reaches the tool fails the test rather than passing once the sleep ends by itself. With
/// `FAKE_CRASH` set it answers SIGTERM with the line Xcode prints when its build service dies, which a cached build
/// reads as a cache failure.
const FAKE: &str = r#"#!/bin/sh
if [ "$1" = -version ]; then echo "Xcode 27.2"; echo "Build version 27B52"; exit 0; fi
[ -n "$FAKE_CRASH" ] && trap 'echo "The Xcode build system has crashed. Build again to continue."; exit 65' TERM
sleep 1000 &
echo "$$ $!" > "$FAKE_PIDS"
wait
"#;

fn alive(pid: i32) -> bool {
    // SAFETY: kill(2) with signal 0 sends nothing; it only asks whether the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Polls `f` every 20 ms until it holds, for up to 120 s. It waits for a state (the fake started, the service
/// answering, a process gone), never for a time: a loaded host takes seconds to start a build, its fifteen default
/// reads among them (3.7 to 7.4 s alone on a host at load 7, 2026-11-14), and one at load 60 took 10 s to start a
/// shell, so the ceiling only ends a hang. The stop's own 5 s grace is asserted by the tool's `stopped in` line,
/// not by this wait.
fn within(f: impl Fn() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(120);
    while Instant::now() < until {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// A directory with the fake xcodebuild on its `bin/`.
fn rig(name: &str) -> io::Result<PathBuf> {
    let root = std::env::temp_dir().join(format!("dvw-{name}-{}", std::process::id()));
    // A run before this one may have left it; none is fine.
    let _cleared = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("bin"))?;
    let fake = root.join("bin/xcodebuild");
    // Written by a child `sh`, never by this process: on Linux a file open for writing cannot be executed (ETXTBSY),
    // and a child another test thread forks holds a copy of this process's descriptors until its `exec`, so a script
    // written here and run at once failed with "Text file busy".
    let written = Command::new("/bin/sh")
        .args([
            "-c",
            "printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"",
            "sh",
            FAKE,
        ])
        .arg(&fake)
        .status()?;
    assert!(written.success(), "{} was not written", fake.display());
    Ok(root)
}

/// The fake's two pids, once it has written both.
fn fake_pids(file: &Path) -> Option<[i32; 2]> {
    let text = std::fs::read_to_string(file).ok()?;
    let ids: Vec<i32> = text
        .split_whitespace()
        .filter_map(|p| p.parse().ok())
        .collect();
    ids.try_into().ok()
}

/// Starts the build, waits for the fake to start, sends the tool SIGTERM, and returns its output and the fake's pids.
fn stop_a_build(root: &Path, cached: bool) -> io::Result<(Output, [i32; 2])> {
    let pids = root.join("pids");
    let mut tool = Command::new(BIN);
    tool.args(["build", "--project"])
        .arg(root.join("App.xcodeproj"))
        .args(["--scheme", "App", "--lane", "t", "--root"])
        .arg(root.join("cache"))
        .arg("--socket")
        .arg(root.join("cas.sock"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .env("HOME", root)
        .env("DEVELOPER_DIR", "/nonexistent")
        .env("FAKE_PIDS", &pids)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if cached {
        tool.env("FAKE_CRASH", "1");
    } else {
        tool.args(["--cache", "off"]);
    }
    let tool = tool.spawn()?;
    assert!(
        within(|| fake_pids(&pids).is_some()),
        "the fake build never started"
    );
    let ids = fake_pids(&pids).ok_or_else(|| io::Error::other("no pids"))?;
    // SAFETY: kill(2) to the tool this test spawned.
    assert_eq!(unsafe { libc::kill(tool.id() as i32, libc::SIGTERM) }, 0);
    Ok((tool.wait_with_output()?, ids))
}

/// The stop ends the build and its tool within the grace, and the tool says so and exits 128 plus the signal.
#[test]
fn a_sigterm_stops_xcodebuild_and_its_tools() {
    let root = rig("stop").unwrap();
    let (out, [build, tool]) = stop_a_build(&root, false).unwrap();
    assert_eq!(
        out.status.code(),
        Some(128 + libc::SIGTERM),
        "{:?}",
        out.status
    );
    assert!(out.status.signal().is_none());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(
            "build: signal 15, exiting; the running xcodebuild or simctl call: stopped in"
        ),
        "{err}"
    );
    assert!(
        within(|| !alive(build) && !alive(tool)),
        "build {build} or its tool {tool} outlived the stop"
    );
}

/// The service, stopped (SIGTERM, as launchd does) when dropped.
struct Cas(Child);

impl Drop for Cas {
    fn drop(&mut self) {
        // SAFETY: kill(2) on a child pid this struct owns.
        unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
        let _reaped = self.0.wait();
    }
}

fn find(dir: &Path, name: &str) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.file_name().is_some_and(|n| n == name) {
            return Some(p);
        }
        if p.is_dir() {
            if let Some(found) = find(&p, name) {
                return Some(found);
            }
        }
    }
    None
}

/// A cached build stopped while its log says Xcode's build service crashed (its service dies with the group): not a
/// cache failure, so the lane's plugin store is kept and no uncached rebuild is noted or run, and the exit is still
/// 128 plus the signal, not the failed build's 1.
#[test]
fn a_stopped_cached_build_keeps_its_plugin_store() {
    let root = rig("stopcached").unwrap();
    let cache = root.join("cache");
    let _cas = Cas(Command::new(BIN)
        .args(["cas", "--root"])
        .arg(&cache)
        .args(["--xcode-build", "27B52", "--socket"])
        .arg(root.join("cas.sock"))
        .stderr(Stdio::null())
        .spawn()
        .unwrap());
    let stats = || {
        Command::new(BIN)
            .args(["cas-stats", "--socket"])
            .arg(root.join("cas.sock"))
            .output()
            .is_ok_and(|o| o.status.success())
    };
    assert!(within(stats), "the service never answered");
    let (out, _) = stop_a_build(&root, true).unwrap();
    assert_eq!(
        out.status.code(),
        Some(128 + libc::SIGTERM),
        "{:?}",
        out.status
    );
    assert!(
        cache.join("plugin/t/27B52").is_dir(),
        "the plugin store was deleted"
    );
    let log = find(&cache, "draftvm-build.log").expect("the build's log");
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(
        text.contains("has crashed"),
        "the fake's crash line: {text}"
    );
    assert!(!text.contains("rebuilding without the cache"), "{text}");
}
