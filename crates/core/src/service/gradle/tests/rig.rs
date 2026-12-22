use super::super::gate::MIN_CONNECTIONS;
use super::super::*;
use crate::service::{Log, Stop, DRAIN};
use crate::store::Store;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub(super) const SECRET: &[u8] = b"s3cret";
pub(super) const KEY: &str = "0123456789abcdef0123456789abcdef";

pub(super) struct Rig {
    pub(super) svc: Arc<Service>,
    pub(super) root: PathBuf,
    pub(super) gate: Arc<Gate>,
    pub(super) addr: std::net::SocketAddr,
    pub(super) task: tokio::task::JoinHandle<()>,
    /// Sends `serve` its stop (dropping it does too).
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Rig {
    pub(super) async fn new(name: &str) -> Rig {
        Rig::gated_fresh(name, Gate::new(SECRET, MIN_CONNECTIONS)).await
    }

    pub(super) async fn over(root: PathBuf) -> Rig {
        Rig::gated(root, Gate::new(SECRET, MIN_CONNECTIONS)).await
    }

    pub(super) async fn with_max(name: &str, max: u64) -> Rig {
        Rig::gated_fresh(name, Gate::with_max(SECRET, max)).await
    }

    pub(super) async fn gated_fresh(name: &str, gate: Gate) -> Rig {
        Rig::gated(fresh(name), gate).await
    }

    /// The real gate, and `drain` as the stop's bound (`Rig::stop`).
    pub(super) async fn draining(name: &str, drain: Duration) -> Rig {
        Rig::gated_draining(name, Gate::new(SECRET, MIN_CONNECTIONS), drain).await
    }

    /// A test's own `gate`, and `drain` as the stop's bound.
    pub(super) async fn gated_draining(name: &str, gate: Gate, drain: Duration) -> Rig {
        Rig::serving(fresh(name), gate, drain).await
    }

    async fn gated(root: PathBuf, gate: Gate) -> Rig {
        Rig::serving(root, gate, DRAIN).await
    }

    async fn serving(root: PathBuf, gate: Gate, drain: Duration) -> Rig {
        let store = Store::open(&root.join("store/gradle")).unwrap().0;
        let svc = Service::new(store, &root, Log::file(&root.join("cas.log")).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let gate = Arc::new(gate);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let stop = Stop::on(async move {
            let _ = rx.await;
        });
        let task = tokio::spawn(serve(listener, svc.clone(), gate.clone(), stop, drain));
        Rig {
            svc,
            root,
            gate,
            addr,
            task,
            stop: Some(tx),
        }
    }

    /// The stop `cas` sends `serve` at SIGTERM.
    pub(super) fn stop(&mut self) {
        let _ = self.stop.take().map(|tx| tx.send(()));
    }

    pub(super) async fn conn(&self) -> Conn {
        Conn {
            s: TcpStream::connect(self.addr).await.unwrap(),
            buf: Vec::new(),
        }
    }

    pub(super) async fn ask(&self, method: &str, path: &str, body: &[u8]) -> Reply {
        let mut c = self.conn().await;
        c.send(&request(method, path, body, &[auth()])).await;
        c.reply(method == "HEAD").await
    }

    /// The eight `gradle_*` counts as `cas-stats` prints them: the service's snapshot, not the atomics behind it.
    pub(super) async fn tally(&self) -> [u64; 8] {
        let r = self.svc.snapshot().await.unwrap();
        [
            r.gradle_hits,
            r.gradle_misses,
            r.gradle_puts,
            r.gradle_bytes_in,
            r.gradle_bytes_out,
            r.gradle_refused,
            r.gradle_failed,
            r.gradle_unauthorized,
        ]
    }
}

/// A test's own empty folder.
fn fresh(name: &str) -> PathBuf {
    let root = crate::tests::temp(&format!("gradle-{name}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

/// Waits for `done`, failing after 10 s with `what`.
pub(super) async fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(
            std::time::Instant::now() < deadline,
            "not within 10 s: {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The path of `key` in the tests' namespace.
pub(super) fn at(key: &str) -> String {
    format!("/cache/app/d1/{key}")
}

pub(super) fn auth() -> String {
    format!(
        "Authorization: {}",
        String::from_utf8(wire::credential(SECRET)).unwrap()
    )
}

pub(super) fn request(method: &str, path: &str, body: &[u8], headers: &[String]) -> Vec<u8> {
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n");
    if method == "PUT" {
        head += &format!(
            "Content-Type: application/vnd.gradle.build-cache-artifact.v2\r\nContent-Length: {}\r\n",
            body.len()
        );
    }
    for h in headers {
        head += &format!("{h}\r\n");
    }
    [format!("{head}\r\n").as_bytes(), body].concat()
}

#[derive(Debug)]
pub(super) struct Reply {
    pub(super) status: u16,
    headers: String,
    pub(super) body: Vec<u8>,
}

impl Reply {
    pub(super) fn header(&self, name: &str) -> Option<&str> {
        self.headers.lines().find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.eq_ignore_ascii_case(name).then(|| v.trim())
        })
    }
}

pub(super) struct Conn {
    s: TcpStream,
    buf: Vec<u8>,
}

impl Conn {
    pub(super) async fn send(&mut self, bytes: &[u8]) {
        self.s.write_all(bytes).await.unwrap();
    }

    pub(super) async fn reply(&mut self, head_only: bool) -> Reply {
        let end = loop {
            if let Some(i) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
            self.fill().await;
        };
        let text = String::from_utf8(self.buf.drain(..end).collect()).unwrap();
        let (line, headers) = text.split_once("\r\n").unwrap();
        let status: u16 = line.split(' ').nth(1).unwrap().parse().unwrap();
        let mut r = Reply {
            status,
            headers: headers.to_string(),
            body: Vec::new(),
        };
        let len: usize = r.header("content-length").map_or(0, |n| n.parse().unwrap());
        if !head_only && status >= 200 {
            r.body = self.take(len).await;
        }
        r
    }

    /// The next `len` bytes the server sends.
    pub(super) async fn take(&mut self, len: usize) -> Vec<u8> {
        while self.buf.len() < len {
            self.fill().await;
        }
        self.buf.drain(..len).collect()
    }

    pub(super) async fn shut_write(&mut self) {
        self.s.shutdown().await.unwrap();
    }

    /// The next response's status, or None when the server closed the connection without one.
    pub(super) async fn reply_or_close(&mut self) -> Option<u16> {
        let mut chunk = [0u8; 4096];
        loop {
            if let Some(i) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&self.buf[..i]).to_string();
                return head.split(' ').nth(1).and_then(|s| s.parse().ok());
            }
            match self.s.read(&mut chunk).await {
                Ok(0) | Err(_) => return None,
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
            }
        }
    }

    /// The bytes the server sends until it closes the connection, the buffered ones included.
    pub(super) async fn read_to_end(&mut self) -> usize {
        let mut rest = Vec::new();
        let _ = self.s.read_to_end(&mut rest).await; // a reset is a close too
        self.buf.len() + rest.len()
    }

    async fn fill(&mut self) {
        let mut chunk = [0u8; 65536];
        let n = self.s.read(&mut chunk).await.unwrap();
        assert!(n > 0, "the connection closed mid-response");
        self.buf.extend_from_slice(&chunk[..n]);
    }
}
