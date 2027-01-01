//! The tests that go through the socket, and their rig: a real `cas` service on a temporary Unix socket.

mod clone;
mod dev_build;
mod golden;
mod health;
mod holding;
mod record;
mod service;
mod sweep;
pub mod sys;

use crate::service::{bind, serve, Log, Service, STATUS_EVERY};
use crate::store::Store;
pub use holding::holding;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

pub const XCODE_BUILD: &str = "27B52";

/// A value naming `ids` as the plugin's do: a `Value` whose entry is a run of 32-byte length-delimited fields, the
/// shape `store::named` reads.
pub fn naming(ids: &[[u8; 32]]) -> Vec<u8> {
    use prost::Message;
    let entry: Vec<u8> = ids
        .iter()
        .flat_map(|id| [&[0x12, 32][..], id].concat())
        .collect();
    crate::rpc::kv::Value {
        entries: [("value".to_string(), entry)].into(),
    }
    .encode_to_vec()
}

/// Where a test's folder goes: `<temp>/dvt/<pid>/<name>`, as short as the old `dvc-<pid>-<name>` (a socket path is at
/// most 104 bytes on macOS). The first call in a process starts a sweep of the folders of test processes that are
/// gone (killed ones: a finished process deletes its own, `remove_own_folder`); one folder per test and process left
/// forever once filled the temp folder with 327,534 folders and 59.6 GB in a day. The sweep runs on its own
/// thread and deletes at most `SWEEP_BUDGET` entries, so no test waits for it.
pub fn temp(name: &str) -> PathBuf {
    static SWEPT: std::sync::Once = std::sync::Once::new();
    let top = dvt_root();
    SWEPT.call_once(|| {
        // A folder this pid has already is an earlier process's of the same pid, since pids come round again: set aside
        // before any test's path is handed out, or a test meets its files ("the link: File exists").
        set_aside(&top, std::process::id());
        // Made before the first path: nextest gives each test a process of its own, where no earlier test made it.
        std::fs::create_dir_all(own_folder()).expect("the test process's folder");
        raise_open_files();
        // SAFETY: atexit(3) is given a plain `extern "C"` function that takes nothing.
        unsafe { libc::atexit(remove_own_folder) };
        let top = top.clone();
        // Not joined: the process may end before the sweep does, and the next process's sweep goes on from there.
        std::thread::spawn(move || sweep_gone(&top, SWEEP_BUDGET));
    });
    own_folder().join(name)
}

/// `<temp>/dvt`, the folder of every test process's folder: the one place the Rust writes the layout.
fn dvt_root() -> PathBuf {
    std::env::temp_dir().join("dvt")
}

/// This process's folder, `<temp>/dvt/<pid>`: where `temp` puts a test's, and what the exit handler deletes.
fn own_folder() -> PathBuf {
    dvt_root().join(std::process::id().to_string())
}

/// Runs as the process ends, after a pass and after a panicked test (a failed assertion is one) alike, since libtest
/// ends the process by `exit` in each. Deletes this process's `<temp>/dvt/<pid>` whole, a read-only folder in it too
/// (`remove_some`). A test thread still writing at `exit` can leave a file, for the next sweep.
/// Without it every local `cargo test` left its folder: 4,328 of them and 19.5 GB in one laptop's temp folder.
/// A process that is killed still leaves its folder, for the next sweep.
extern "C" fn remove_own_folder() {
    // The budget is for the sweep, which must not hold a test; the process's own folder goes whole, whatever its size.
    let mut no_limit = usize::MAX;
    remove_some(&own_folder(), &mut no_limit);
}

/// Raises this test process's soft open-file limit to 4096 within its hard one, once, before any test's folder: a
/// terminal, ssh or launchd caller starts it at 256, and the suite's tests at once (the Gradle front end's of near
/// 100 connections, two files each, among them) pass that.
fn raise_open_files() {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit(2) and setrlimit(2) read and write one rlimit, `lim`, ours and live for both calls.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) == 0 && lim.rlim_cur < 4096 {
            lim.rlim_cur = lim.rlim_max.min(4096);
            libc::setrlimit(libc::RLIMIT_NOFILE, &lim);
        }
    }
}

/// Moves `<top>/<pid>`, when there is one, to `<top>/.gone.<pid>.<nanos>` (the mutation guard's name for a folder set
/// aside), which the sweep deletes: one rename, so no test waits for a stale folder's files (`SWEEP_BUDGET` says why).
fn set_aside(top: &Path, pid: u32) {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let aside = top.join(format!(".gone.{pid}.{nanos}"));
    let _none_or_unmovable = fs::rename(top.join(pid.to_string()), aside);
}

/// The most entries one process's sweep deletes. A test process that died once left millions of files under its
/// folder, and a sweep that emptied it before the first test could start held every core test for minutes; the rest is
/// left for the next process's sweep, and a run starts several.
const SWEEP_BUDGET: usize = 10_000;

/// Deletes up to `budget` entries in each `<top>/<pid>` whose process is gone: `kill(pid, 0)` fails with `ESRCH`
/// (`EPERM` is alive, another user's); and in each folder set aside (`set_aside`).
fn sweep_gone(top: &Path, mut budget: usize) {
    let Ok(entries) = fs::read_dir(top) else {
        return;
    };
    for e in entries.flatten() {
        if budget == 0 {
            return;
        }
        let name = e.file_name();
        let name = name.to_str().unwrap_or_default();
        if name.starts_with(".gone.") {
            remove_some(&e.path(), &mut budget);
            continue;
        }
        let Ok(pid) = name.parse::<i32>() else {
            continue;
        };
        // SAFETY: signal 0 only checks that the process exists; nothing is sent and no memory is touched.
        let gone = unsafe { libc::kill(pid, 0) } != 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        if gone {
            remove_some(&e.path(), &mut budget);
        }
    }
}

/// Deletes what is in `dir`, depth first, then `dir`, each entry deleted counted against `budget`, stopping when it
/// is spent. Each folder is first made the owner's to write: a test that failed between making a folder read-only and
/// restoring it leaves one. Errors are left: another test process may be sweeping the same folder.
fn remove_some(dir: &Path, budget: &mut usize) {
    use std::os::unix::fs::PermissionsExt;
    // A folder another user owns refuses it; its entries then refuse their deletes, and the sweep goes on past them.
    let _chmod_refused = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if *budget == 0 {
            return;
        }
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            remove_some(&e.path(), budget);
        } else if fs::remove_file(e.path()).is_ok() {
            *budget -= 1;
        }
    }
    if *budget > 0 && fs::remove_dir(dir).is_ok() {
        *budget -= 1;
    }
}

/// A fresh directory for one test (`temp`), removed first.
pub fn scratch(name: &str) -> PathBuf {
    let d = temp(name);
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// Writes `body` to `path` as a program (mode 755) through a child `sh`, never from this process: on Linux a file
/// open for writing cannot be executed (ETXTBSY), and a child another test thread forks holds a copy of this
/// process's descriptors until its `exec`, so a script written with `fs::write` and run at once failed with "Text
/// file busy". `body` is `printf`'s argument, never its format, so its `%` and `\` land as written. Every test that
/// runs a program it wrote writes it here.
pub fn script(path: &Path, body: &str) {
    let written = crate::one_spawn::status(
        std::process::Command::new("/bin/sh")
            .args([
                "-c",
                "printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"",
                "sh",
                body,
            ])
            .arg(path),
    )
    .unwrap();
    assert!(written.success(), "{} was not written", path.display());
}

pub fn uid() -> u32 {
    // SAFETY: getuid(2) always succeeds and touches no memory.
    unsafe { libc::getuid() }
}

pub struct Running {
    pub root: PathBuf,
    pub socket: PathBuf,
    pub log: PathBuf,
    pub service: std::sync::Arc<Service>,
    /// The listening descriptor, for the test that holds a copy of it as a spawned child does.
    pub listening: std::os::fd::RawFd,
    stop: oneshot::Sender<()>,
    served: JoinHandle<Result<(), tonic::transport::Error>>,
}

/// The service for the cache root `root`, on `<root>/cas.sock`, logging to `<root>/cas.log`.
pub async fn start(root: &Path) -> Running {
    start_every(root, STATUS_EVERY).await
}

/// `start` with a status line every `status_every`, for the test of that line.
pub async fn start_every(root: &Path, status_every: Duration) -> Running {
    let socket = root.join("cas.sock");
    let log = root.join("cas.log");
    let store = Store::open(&root.join("store").join(XCODE_BUILD))
        .unwrap()
        .0;
    let service = Service::new(store, root, Log::file(&log).unwrap());
    let listener = bind(&socket).unwrap();
    let listening = std::os::fd::AsRawFd::as_raw_fd(&listener);
    let (stop, stopped) = oneshot::channel::<()>();
    // The drain line after `serve`, as `cas` writes it once its servers have drained.
    let served = {
        let service = service.clone();
        tokio::spawn(async move {
            let stop = async {
                let _ = stopped.await;
            };
            let served = serve(listener, service.clone(), stop, status_every).await;
            service.log_drain().await;
            served
        })
    };
    Running {
        root: root.to_path_buf(),
        socket,
        log,
        service,
        listening,
        stop,
        served,
    }
}

impl Running {
    /// Stops the service as SIGTERM does, waits for it to drain, then waits until nothing answers on its socket.
    ///
    /// Closing the listener on `serve`'s return is not enough to refuse a connect: a process another test spawns in
    /// that moment inherits a copy of every descriptor until its exec closes the close-on-exec ones, and while the
    /// copy lives the socket still accepts. A restart on the same path (`bind` refuses a path that answers) waits on
    /// that condition, with a bound far past an exec.
    pub async fn stop(self) {
        let _ = self.stop.send(());
        self.served.await.unwrap().unwrap();
        until_refused(&self.socket).await;
    }
}

/// Waits until `socket` refuses a connect, bounded at 60 s, far past an exec: a listener closed here still accepts
/// while a process another test spawns holds an inherited copy, until its exec.
pub async fn until_refused(socket: &Path) {
    let t0 = std::time::Instant::now();
    while std::os::unix::net::UnixStream::connect(socket).is_ok() {
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "{} still answers 60 s after its listener closed",
            socket.display()
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Every file under `dir`, by path relative to it, with its bytes: two equal snapshots are a byte-identical tree.
pub fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            let t = fs::symlink_metadata(&p).unwrap().file_type();
            if t.is_dir() {
                todo.push(p);
            } else if t.is_file() {
                out.push((
                    p.strip_prefix(dir).unwrap().to_path_buf(),
                    fs::read(&p).unwrap(),
                ));
            }
        }
    }
    out.sort();
    out
}

/// A copy of the listening descriptor outlives `serve` (a spawned child's, in the field): `stop` returns only once it
/// is closed, so a restart on the same path never meets a socket that still answers. The copy is closed by a thread
/// after a pause; a stop that did not wait returns first and sees `closed` unset, and a slow host only makes the
/// pause shorter than the stop, never the test red.
#[tokio::test]
async fn stop_returns_only_once_nothing_answers_on_the_socket() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let root = scratch("stop-waits");
    let s = start(&root).await;
    // Close-on-exec from its making, so no child another test starts keeps the listener past this test's own close.
    // SAFETY: fcntl(2) duplicating a descriptor this process owns and has not yet closed.
    let held = unsafe { libc::fcntl(s.listening, libc::F_DUPFD_CLOEXEC, 0) };
    assert!(held >= 0);
    let closed = std::sync::Arc::new(AtomicBool::new(false));
    let flag = closed.clone();
    let closer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        flag.store(true, SeqCst);
        // SAFETY: `held` is the duplicate made above, closed once.
        unsafe { libc::close(held) };
    });
    let socket = s.socket.clone();
    s.stop().await;
    assert!(
        closed.load(SeqCst),
        "stop returned while a copy of the listener was open"
    );
    assert!(std::os::unix::net::UnixStream::connect(&socket).is_err());
    closer.join().unwrap();
}
