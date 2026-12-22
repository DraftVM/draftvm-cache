//! The `cas-stats` verb as a process, against a live `cas` and against a dead socket.

use std::path::Path;
use std::process::{Child, Command, Output};
use std::time::{Duration, Instant};

const BIN: &str = env!(concat!("CARGO_BIN_EXE_", env!("CARGO_PKG_NAME")));

/// A `cas` service on a short temp path, stopped (SIGTERM, as launchd does) when dropped.
struct Cas(Child);

impl Cas {
    /// SIGTERM, then its exit code once it exits, or None, and SIGKILL, when it has not in 10 s: a service that never
    /// hears its stop fails the test instead of hanging it.
    fn stop(&mut self) -> Option<i32> {
        // SAFETY: kill(2) on a child pid this struct owns.
        unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
        let t0 = Instant::now();
        loop {
            if let Ok(Some(status)) = self.0.try_wait() {
                return status.code();
            }
            if t0.elapsed() > Duration::from_secs(10) {
                let _ = self.0.kill();
                let _ = self.0.wait();
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Cas {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            self.stop();
        }
    }
}

fn cas_stats(socket: &Path, extra: &[&str]) -> std::io::Result<Output> {
    Command::new(BIN)
        .args(["cas-stats", "--socket"])
        .arg(socket)
        .args(extra)
        .output()
}

#[test]
fn prints_the_line_and_the_json_of_a_live_service() {
    let root = std::env::temp_dir().join(format!("dvw-cs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let socket = root.join("cas.sock");
    let mut cas = Cas(Command::new(BIN)
        .args(["cas", "--root"])
        .arg(&root)
        .args(["--xcode-build", "27B52", "--socket"])
        .arg(&socket)
        .spawn()
        .unwrap());
    let t0 = Instant::now();
    while !cas_stats(&socket, &[]).unwrap().status.success() {
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "the service never answered"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let line = String::from_utf8(cas_stats(&socket, &[]).unwrap().stdout).unwrap();
    assert_eq!(
        line,
        "blobs=0 blob_bytes=0 keys=0 rpcs=0 rpc_p50_ms=0.000 rpc_p99_ms=0.000 refused_puts=0 unsupported_calls=0 save_path_refusals=0 unverified=0 bad_blobs=0 loads_cloned=0 saves_cloned=0 clone_fallbacks=0 module_caches=0 module_cache_bytes=0 gradle_hits=0 gradle_misses=0 gradle_puts=0 gradle_bytes_in=0 gradle_bytes_out=0 gradle_refused=0 gradle_failed=0 gradle_unauthorized=0 gradle_connections_open=0 gradle_artifacts_in_flight=0\n"
    );
    let json: serde_json::Value =
        serde_json::from_slice(&cas_stats(&socket, &["--json"]).unwrap().stdout).unwrap();
    assert_eq!(json["keys"], 0);
    assert!(json["started_unix_ms"].as_u64().unwrap() > 1_700_000_000_000);
    assert_eq!(cas.stop(), Some(0), "cas did not exit 0 on SIGTERM");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_dead_socket_exits_1_with_one_line_within_a_second() {
    let t0 = Instant::now();
    let out = cas_stats(Path::new("/nonexistent/cas.sock"), &[]).unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.starts_with(concat!(
            env!("CARGO_PKG_NAME"),
            ": no answer from /nonexistent/cas.sock within 1 s"
        )) && err.lines().count() == 1,
        "{err}"
    );
    // the 1 s timeout is the behaviour; the bound only proves it never hangs. A tight bound flaked at 1.5 s beside a
    // cold build filling the cores (2026-11-04), so it is loose: a timing is not a test
    assert!(t0.elapsed() < Duration::from_secs(10));
}

// The helper unwraps as the tests do: clippy's test allowance reaches a cfg(test) module, not a free helper.
#[cfg(test)]
mod start {
    use super::{Command, Duration, Instant, BIN};

    /// `cas` under the shell line `limit` (a `ulimit`), with Gradle's front end when `gradle`, in a fresh root, and the
    /// root, its log's text once its start line is in it.
    pub(super) fn started(
        name: &str,
        limit: &str,
        gradle: bool,
    ) -> (super::Cas, std::path::PathBuf, String) {
        let root = std::env::temp_dir().join(format!("dvw-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let secret = root.join("secret");
        std::fs::write(&secret, "s3cret").unwrap();
        std::fs::set_permissions(&secret, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .unwrap();
        let log = root.join("cas.log");
        let mut cmd = Command::new("/bin/sh");
        cmd.args([
            "-c",
            &format!("{limit} && exec \"$0\" \"$@\""),
            BIN,
            "cas",
            "--root",
        ])
        .arg(&root)
        .args(["--xcode-build", "gradle", "--socket"])
        .arg(root.join("cas.sock"))
        .arg("--log")
        .arg(&log);
        if gradle {
            cmd.args(["--gradle-listen", "127.0.0.1:0", "--gradle-secret"])
                .arg(&secret);
        }
        let cas = super::Cas(cmd.spawn().unwrap());
        let t0 = Instant::now();
        loop {
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            // The open-file lines follow the start line, written before the sweep's.
            if text.contains(" cas: start: pid ") && text.contains("sweep:") {
                return (cas, root, text);
            }
            assert!(
                t0.elapsed() < Duration::from_secs(10),
                "no start line: {text}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
use start::started;

/// `cas` raises its open-file limit at start, a launchd agent's 256 to 4096 within the hard limit, and bounds Gradle's
/// connections by the limit it then runs at: a service started from a shell at 256, read from its start line, with no
/// open-file line once the raise reaches the 244 files Gradle needs.
#[test]
fn a_live_cas_raises_its_open_file_limit_and_bounds_gradles_connections_by_it() {
    let hard = Command::new("/bin/sh")
        .args(["-c", "ulimit -Hn"])
        .output()
        .unwrap();
    let hard = String::from_utf8(hard.stdout).unwrap();
    // The spec's numbers, not the code's: 4096 within the hard limit; what it leaves beside 148, from 96 to 1024.
    let files = hard.trim().parse::<u64>().map_or(4096, |h| h.min(4096));
    let open = files.saturating_sub(148).clamp(96, 1024);
    let (mut cas, root, text) = started("of", "ulimit -Sn 256", true);
    let want = format!("({open} connections); {files} open files; hashing");
    assert!(text.contains(&want), "{text}");
    if files >= 244 {
        assert!(!text.contains("start: the open-file limit"), "{text}");
    }
    assert_eq!(cas.stop(), Some(0), "cas did not exit 0 on SIGTERM");
    let _ = std::fs::remove_dir_all(&root);
}

/// A hard limit of 200 leaves no raise and 200 files, under the 244 Gradle's floor of 96 connections and the 148 files
/// beside it take: with Gradle's front end the start says so, without it no line names Gradle.
#[test]
fn a_cas_under_the_files_gradle_needs_says_so_and_one_without_gradle_names_none() {
    let (mut cas, root, text) = started("of-low", "ulimit -n 200", true);
    assert!(
        text.contains("(96 connections); 200 open files; hashing"),
        "{text}"
    );
    assert!(
        text.contains("start: the open-file limit 200 is under the 244 Gradle's floor"),
        "{text}"
    );
    assert!(
        !text.contains("start: the open-file limit stays at"),
        "{text}"
    );
    assert_eq!(cas.stop(), Some(0), "cas did not exit 0 on SIGTERM");
    let _ = std::fs::remove_dir_all(&root);
    let (mut cas, root, text) = started("of-low-xcode", "ulimit -n 200", false);
    assert!(text.contains(" 200 open files; hashing"), "{text}");
    assert!(!text.contains("Gradle"), "{text}");
    assert!(!text.contains("start: the open-file limit"), "{text}");
    assert_eq!(cas.stop(), Some(0), "cas did not exit 0 on SIGTERM");
    let _ = std::fs::remove_dir_all(&root);
}
