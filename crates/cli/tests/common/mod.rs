//! What the verbs' process tests share: the binary, a live `cas` on a socket.

use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

pub const BIN: &str = env!(concat!("CARGO_BIN_EXE_", env!("CARGO_PKG_NAME")));

pub struct Cas(Child);

impl Drop for Cas {
    fn drop(&mut self) {
        // SAFETY: kill(2) on a child pid this struct owns.
        unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
        let _ = self.0.wait();
    }
}

pub fn cas(root: &Path, socket: &Path) -> Cas {
    let c = Cas(Command::new(BIN)
        .args(["cas", "--root"])
        .arg(root)
        .args(["--xcode-build", "27B52", "--socket"])
        .arg(socket)
        .spawn()
        .unwrap());
    let t0 = Instant::now();
    while std::os::unix::net::UnixStream::connect(socket).is_err() {
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "the service never answered"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    c
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
