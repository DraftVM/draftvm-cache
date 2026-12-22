//! Where the service listens and how it stops: a socket it binds itself (`--socket`), or the descriptor launchd
//! opened under the plist's `Sockets` key (`--launchd-socket`), which keeps accepting while the service restarts;
//! SIGTERM drains in-flight RPCs, and Gradle's requests beside them, bounded by `DRAIN` (`Stop`).

use super::Service;
use crate::rpc::cas::casdb_service_server::CasdbServiceServer;
use crate::rpc::counts::counts_server::CountsServer;
use crate::rpc::kv::key_value_db_server::KeyValueDbServer;
use std::convert::Infallible;
use std::fs;
use std::future::Future;
use std::io;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UnixListener;
use tokio::sync::{watch, Notify};
use tokio_stream::wrappers::UnixListenerStream;

/// How long a stop waits for in-flight RPCs: a `Save` of the largest blob is milliseconds, so 5 s only bounds a stuck
/// peer; launchd restarts the job either way. Gradle's requests drain for the
/// same 5 s, beside the RPCs, so a stop still ends within it: the largest, a PUT of `MAX_ENTRY` (256 MiB), is a
/// loopback upload and a save, about a second, and launchd's SIGKILL comes after its `ExitTimeOut`,
/// "system-defined", which no plist here sets, so a short drain is the one that is sure to finish.
pub(crate) const DRAIN: Duration = Duration::from_secs(5);

/// The stop every server of `cas` hears at once, the RPCs' (`serve`) and Gradle's front end (`gradle::serve`), so each
/// stops accepting and drains beside the other. Clones share it.
#[derive(Clone)]
pub(crate) struct Stop(watch::Receiver<bool>);

impl Stop {
    /// A stop that comes when `signal` ends: SIGTERM or SIGINT in `cas`, a test's channel in the tests.
    pub(crate) fn on(signal: impl Future<Output = ()> + Send + 'static) -> Stop {
        let (tx, rx) = watch::channel(false);
        tokio::spawn(async move {
            signal.await;
            // Refused only once every `Stop` is dropped, when no server is left to hear it.
            let _ = tx.send(true);
        });
        Stop(rx)
    }

    /// Ends once the stop has come, at once when it came before.
    pub(crate) async fn wait(&self) {
        // An error is the sender gone, which only the runtime's end drops before it sends: a stop too.
        let _ = self.0.clone().wait_for(|stopped| *stopped).await;
    }
}

/// How often the status line may be written. The drivers sample every 10 s, so a line a minute is plenty to join to
/// theirs and reads a day in 1,440 lines; it is written only in a minute that saw an RPC, so an idle service is silent.
pub(crate) const STATUS_EVERY: Duration = Duration::from_secs(60);

pub(crate) struct Listing(Option<std::path::PathBuf>);

impl Listing {
    pub(crate) fn begin(listener: &UnixListener) -> Listing {
        let marker = listener
            .local_addr()
            .ok()
            .and_then(|a| a.as_pathname().map(crate::client::listing_marker))
            .filter(|m| make_new(m).is_ok());
        Listing(marker)
    }
}

fn make_new(marker: &Path) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    // What cannot be unlinked (a folder, another user's file) fails the create below instead.
    let _ = fs::remove_file(marker);
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o644)
        .open(marker)?;
    writeln!(f, "{}", std::process::id())
}

impl Drop for Listing {
    fn drop(&mut self) {
        if let Some(m) = &self.0 {
            // Gone already (a second start's, a person's) is the same end: no marker.
            let _ = fs::remove_file(m);
        }
    }
}

/// Binds `path` with mode 0660, first unlinking a stale socket a crash left. A path where a service still answers, or
/// that holds anything but a socket, is refused rather than taken.
pub(crate) fn bind(path: &Path) -> io::Result<UnixListener> {
    if std::os::unix::net::UnixStream::connect(path).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!("a service already answers on {}", path.display()),
        ));
    }
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_socket() => fs::remove_file(path)?,
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} exists and is not a socket", path.display()),
            ))
        }
        Err(_) => {} // nothing there, or nothing this process can see: `bind` says which
    }
    let l = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(l)
}

/// The listening socket launchd opened under the plist's `Sockets` key `name`, through `launch_activate_socket(3)`.
#[cfg(target_os = "macos")]
pub(crate) fn launchd(name: &str) -> io::Result<UnixListener> {
    use std::os::fd::FromRawFd;
    extern "C" {
        fn launch_activate_socket(
            name: *const libc::c_char,
            fds: *mut *mut libc::c_int,
            cnt: *mut libc::size_t,
        ) -> libc::c_int;
    }
    let cname = std::ffi::CString::new(name)?;
    let mut fds: *mut libc::c_int = std::ptr::null_mut();
    let mut cnt: libc::size_t = 0;
    // SAFETY: `cname` is a valid C string; launchd writes a malloc'd array of `cnt` descriptors into `fds`.
    let err = unsafe { launch_activate_socket(cname.as_ptr(), &mut fds, &mut cnt) };
    if err != 0 {
        return Err(io::Error::from_raw_os_error(err));
    }
    if fds.is_null() {
        // from_raw_parts on null is undefined even at length 0; launchd may leave it null when it gives none
        return Err(io::Error::other(format!(
            "launchd gave no socket for {name}"
        )));
    }
    // SAFETY: on success `fds` is non-null and holds `cnt` descriptors this process now owns.
    let all = unsafe { std::slice::from_raw_parts(fds, cnt) }.to_vec();
    // SAFETY: `fds` is launchd's malloc'd array, copied into `all` above and never read again.
    unsafe { libc::free(fds.cast()) };
    let (&first, rest) = all
        .split_first()
        .ok_or_else(|| io::Error::other(format!("launchd gave no socket for {name}")))?;
    for &fd in rest {
        // SAFETY: an owned descriptor this process does not use.
        unsafe { libc::close(fd) };
    }
    // SAFETY: `first` is an owned, listening Unix socket.
    let l = unsafe { std::os::unix::net::UnixListener::from_raw_fd(first) };
    l.set_nonblocking(true)?;
    UnixListener::from_std(l)
}

/// Serves the three services on `listener` until `stop` ends, then drains in-flight RPCs for at most `DRAIN`. Writes a
/// status line every `status_every` that saw an RPC; the drain line, which the drivers read, is its caller's, written
/// once every server of the process has drained (`Service::log_drain`, `cli/cas.rs`), so it counts Gradle's drain too.
pub(crate) async fn serve(
    listener: UnixListener,
    service: Arc<Service>,
    stop: impl Future<Output = ()>,
    status_every: Duration,
) -> Result<(), tonic::transport::Error> {
    let stopping = Arc::new(Notify::new());
    let signal = {
        let stopping = stopping.clone();
        async move {
            stop.await;
            stopping.notify_one();
        }
    };
    let server = tonic::transport::Server::builder()
        .add_service(KeyValueDbServer::new(service.clone()))
        .add_service(CasdbServiceServer::new(service.clone()))
        .add_service(CountsServer::new(service.clone()))
        .serve_with_incoming_shutdown(UnixListenerStream::new(listener), signal);
    let served = tokio::select! {
        r = server => r,
        never = status_lines(&service, status_every) => match never {},
        () = async { stopping.notified().await; tokio::time::sleep(DRAIN).await } => {
            service.log("stop: in-flight RPCs still open after the drain; exiting");
            Ok(())
        }
    };
    served
}

/// Never ends: it is a branch of `serve`'s select, so it stops with the service and with a dropped `serve`.
async fn status_lines(service: &Service, every: Duration) -> Infallible {
    let mut tick = tokio::time::interval(every);
    tick.reset(); // the first tick of an interval is at once, and a service just started has had no RPC
    let mut seen = 0;
    loop {
        tick.tick().await;
        seen = service.log_status(seen).await;
    }
}
