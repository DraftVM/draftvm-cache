//! The `cas` verb as a process with Gradle's front end, stopped by SIGTERM as launchd stops it: both servers hear the
//! one stop, so the process exits 0 within the drain, an idle Gradle connection closed and no new one accepted, and
//! the drain line, written once both have drained, counts a PUT Gradle's drain answered.

// The helpers unwrap as the tests do: clippy's test allowance reaches a cfg(test) module, not a free helper.
#[cfg(test)]
mod stop {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};
    use std::time::{Duration, Instant};

    const BIN: &str = env!(concat!("CARGO_BIN_EXE_", env!("CARGO_PKG_NAME")));

    /// The service's credentials, `draftvm:s3cret`, as Gradle's front end reads them.
    const AUTH: &str = "Authorization: Basic ZHJhZnR2bTpzM2NyZXQ=";

    /// The service, killed when dropped if it is still running, so a stop it never heard fails the test, never hangs it.
    struct Cas(Child);

    impl Drop for Cas {
        fn drop(&mut self) {
            if self.0.try_wait().ok().flatten().is_none() {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
    }

    /// Waits up to 10 s for `done`, failing with `what`.
    fn until<T>(what: &str, mut done: impl FnMut() -> Option<T>) -> T {
        let t0 = Instant::now();
        loop {
            if let Some(v) = done() {
                return v;
            }
            assert!(t0.elapsed() < Duration::from_secs(10), "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A test's folder, removed when dropped, a failed test's too.
    struct Root(PathBuf);

    impl std::ops::Deref for Root {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A fresh root under the temp folder, named `name` and this process.
    fn root(name: &str) -> Root {
        let root = std::env::temp_dir().join(format!("dvw-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Root(root)
    }

    /// `cas` with Gradle's front end on a port the system picks, and that address once its start line names it.
    fn gradle_cas(root: &Path) -> (Cas, String) {
        let secret = root.join("secret");
        std::fs::write(&secret, "s3cret\n").unwrap();
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o600)).unwrap();
        let log = root.join("cas.log");
        let cas = Cas(Command::new(BIN)
            .args(["cas", "--root"])
            .arg(root)
            .args(["--xcode-build", "gradle", "--socket"])
            .arg(root.join("cas.sock"))
            .arg("--log")
            .arg(&log)
            .args(["--gradle-listen", "127.0.0.1:0", "--gradle-secret"])
            .arg(&secret)
            .spawn()
            .unwrap());
        let addr = until("no start line naming Gradle's address", || {
            let text = std::fs::read_to_string(&log).ok()?;
            let rest = text.split_once("Gradle's HTTP build cache on http://")?.1;
            rest.split_once("/cache/").map(|(a, _)| a.to_string())
        });
        (cas, addr)
    }

    /// SIGTERM, as launchd stops the job.
    fn stop(cas: &Cas) {
        // SAFETY: kill(2) on the child this test spawned and still holds.
        assert_eq!(unsafe { libc::kill(cas.0.id() as i32, libc::SIGTERM) }, 0);
    }

    #[test]
    fn sigterm_stops_both_servers_and_exits_0_with_a_gradle_connection_open() {
        let root = root("stop");
        let (mut cas, addr) = gradle_cas(&root);
        let mut idle = TcpStream::connect(&addr).unwrap();
        // Answered once, so the server holds it accepted and idle at the stop: one still in the listener's queue is
        // reset at the close, never ended.
        let head = format!(
            "HEAD /cache/app/d1/{} HTTP/1.1\r\nHost: x\r\n{AUTH}\r\n\r\n",
            "f".repeat(32)
        );
        idle.write_all(head.as_bytes()).unwrap();
        idle.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut answer = Vec::new();
        while !answer.ends_with(b"\r\n\r\n") {
            let mut byte = [0u8; 1];
            assert_eq!(
                idle.read(&mut byte).unwrap(),
                1,
                "closed before its answer: {answer:?}"
            );
            answer.push(byte[0]);
        }
        assert!(
            answer.starts_with(b"HTTP/1.1 404"),
            "{}",
            String::from_utf8_lossy(&answer)
        );
        stop(&cas);
        let status = until("cas did not exit after SIGTERM", || {
            cas.0.try_wait().unwrap()
        });
        assert_eq!(status.code(), Some(0));
        let read = idle.read(&mut [0u8; 16]);
        assert!(
            matches!(read, Ok(0)),
            "the idle connection closed: {read:?}"
        );
        assert!(TcpStream::connect(&addr).is_err(), "still accepting");
        let text = std::fs::read_to_string(root.join("cas.log")).unwrap();
        assert!(text.ends_with("stop: exiting 0\n"), "{text}");
        // The exit closes every socket, so the end of file alone holds even when the stop left the connection open:
        // the drain's line says whether it was the stop or the drain's end that closed it.
        assert!(
            !text.contains("still open after the drain"),
            "the idle connection was cut by the drain, not closed by the stop: {text}"
        );
    }

    /// A PUT whose body is still on its way at the stop is answered 201 in Gradle's drain, and the drain line, the
    /// service's last counts, is written after it, so it counts that PUT rather than only what the
    /// RPCs' drain saw. The head's `Expect: 100-continue` is the sign the server read it and waits for the body.
    #[test]
    fn the_drain_line_counts_a_put_gradles_drain_answered() {
        let root = root("stop-drain");
        let (mut cas, addr) = gradle_cas(&root);
        let mut put = TcpStream::connect(&addr).unwrap();
        let head = format!("PUT /cache/app/d1/0123456789abcdef0123456789abcdef HTTP/1.1\r\nHost: x\r\n{AUTH}\r\nContent-Length: 11\r\nExpect: 100-continue\r\n\r\n");
        put.write_all(head.as_bytes()).unwrap();
        put.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut continued = [0u8; 25];
        put.read_exact(&mut continued).unwrap();
        assert_eq!(&continued, b"HTTP/1.1 100 Continue\r\n\r\n");
        stop(&cas);
        until("the listener still accepts after SIGTERM", || {
            TcpStream::connect(&addr).is_err().then_some(())
        });
        put.write_all(b"an artifact").unwrap();
        let mut answer = [0u8; 12];
        put.read_exact(&mut answer).unwrap();
        assert_eq!(&answer, b"HTTP/1.1 201", "answered in Gradle's drain");
        let status = until("cas did not exit after SIGTERM", || {
            cas.0.try_wait().unwrap()
        });
        assert_eq!(status.code(), Some(0));
        let text = std::fs::read_to_string(root.join("cas.log")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        let drain = lines[lines.len() - 2];
        assert!(
            drain.contains(" cas: drain ") && drain.contains(" gradle_puts=1 "),
            "{text}"
        );
        assert_eq!(text.matches(" cas: drain ").count(), 1, "{text}");
    }

    /// A hit whose reader takes its head and stalls holds its answer past the stop: Gradle's drain cuts it, so the process
    /// still exits 0 within `DRAIN` (5 s), well before the write wait (30 s) would let it go, so the drain, not the wait,
    /// bounds a stop.
    #[test]
    fn a_stop_ends_within_the_drain_while_a_reader_stalls() {
        let root = root("stop-stalled");
        let (mut cas, addr) = gradle_cas(&root);
        let path = "/cache/app/d1/0123456789abcdef0123456789abcdef";
        let artifact = vec![0x1f; 64 << 20];
        let mut put = TcpStream::connect(&addr).unwrap();
        let head = format!(
            "PUT {path} HTTP/1.1\r\nHost: x\r\n{AUTH}\r\nContent-Length: {}\r\n\r\n",
            artifact.len()
        );
        put.write_all(head.as_bytes()).unwrap();
        put.write_all(&artifact).unwrap();
        put.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut answer = [0u8; 12];
        put.read_exact(&mut answer).unwrap();
        assert_eq!(&answer, b"HTTP/1.1 201");
        let mut get = TcpStream::connect(&addr).unwrap();
        get.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n{AUTH}\r\n\r\n").as_bytes())
            .unwrap();
        get.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut first = [0u8; 12];
        get.read_exact(&mut first).unwrap();
        assert_eq!(&first, b"HTTP/1.1 200", "its head, then nothing read");
        stop(&cas);
        let status = until(
            "cas did not exit within 10 s of SIGTERM with a reader stalled",
            || cas.0.try_wait().unwrap(),
        );
        assert_eq!(status.code(), Some(0));
        let text = std::fs::read_to_string(root.join("cas.log")).unwrap();
        assert!(
            text.contains("stop: Gradle's requests still open after the drain; exiting"),
            "{text}"
        );
    }
}
