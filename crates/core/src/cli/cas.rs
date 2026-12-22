//! The `cas` verb: the compilation-cache service as its own process, its own launchd job in production, one per
//! installed Xcode build, each serving `store/<xcode build>` on its own socket (`buildcache::socket_for`), which
//! `prepare` picks from the build's Xcode and checks.

use crate::buildcache::check_xcode_build;
use crate::cli::{Beside, Program};
use crate::service::{
    bind, gradle_connections, reaper, serve, serve_gradle, GradleGate, Listing, Log, Service, Stop,
    DRAIN, GRADLE_FILES_NEEDED, GRADLE_PREFIX, GRADLE_STORE, REAP_EVERY, STATUS_EVERY,
};
use crate::store::{opened, store_dir, stores_dir, Index, Rebuilt, Store};
use std::error::Error;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::net::{TcpListener, UnixListener};
use tokio::signal::unix::{signal, SignalKind};

const USAGE: &str = "cas --root <cache root> --xcode-build <build> (--socket <path> | --launchd-socket <name>) [--log <file>] [--store-bytes <n>] [--gradle-listen <loopback ip:port> --gradle-secret <file> (with --xcode-build gradle)]";

/// The stores' share of the cache root's volume when `--store-bytes` is not given, shared evenly among the stores
/// under the root (`Budget`), so the defaults of an Xcode build's store and Gradle's beside it, or of two Xcode
/// builds', sum to it.
const STORE_PERCENT: u64 = 40;

#[derive(Debug, PartialEq)]
enum Listen {
    /// Bind this path (a stale socket unlinked first).
    Socket(PathBuf),
    /// Take the descriptor launchd opened under the plist's `Sockets` key of this name (macOS only).
    Launchd(String),
}

#[derive(Debug, PartialEq)]
struct Args {
    root: PathBuf,
    xcode_build: String,
    listen: Listen,
    log: Option<PathBuf>,
    /// `STORE_BYTES`: the reaper's budget for this store's blobs; None is its share of `STORE_PERCENT` (`Budget`).
    store_bytes: Option<u64>,
    gradle: Option<(SocketAddr, PathBuf)>,
}

fn parse(prog: &str, a: &[String]) -> Result<Args, String> {
    let usage = super::usage(prog, USAGE);
    let get = |n: &str| super::args::value(a, n);
    let need = |n: &str| get(n).ok_or_else(|| format!("{n} is missing\n{usage}"));
    let listen = match (get("--socket"), get("--launchd-socket")) {
        (Some(p), None) => Listen::Socket(p.into()),
        (None, Some(_)) if !cfg!(target_os = "macos") => {
            return Err(format!("--launchd-socket is macOS only\n{usage}"))
        }
        (None, Some(n)) => Listen::Launchd(n),
        _ => {
            return Err(format!(
                "exactly one of --socket and --launchd-socket\n{usage}"
            ))
        }
    };
    let store_bytes = get("--store-bytes")
        .map(|n| {
            n.parse()
                .map_err(|_| format!("--store-bytes takes a byte count, not {n}\n{usage}"))
        })
        .transpose()?;
    let gradle = match (get("--gradle-listen"), get("--gradle-secret")) {
        (None, None) => None,
        (Some(addr), Some(secret)) => match addr.parse::<SocketAddr>() {
            Ok(a) if a.ip().is_loopback() => Some((a, secret.into())),
            _ => {
                return Err(format!(
                    "--gradle-listen takes a loopback ip:port, not {addr}\n{usage}"
                ))
            }
        },
        _ => {
            return Err(format!(
                "--gradle-listen and --gradle-secret go together\n{usage}"
            ))
        }
    };
    let xcode_build = need("--xcode-build").and_then(|xb| check_xcode_build(&xb).map(|()| xb))?;
    if gradle.is_some() && xcode_build != GRADLE_STORE {
        return Err(format!(
            "--gradle-listen serves a store of its own, --xcode-build {GRADLE_STORE}: the store's name is a namespace's \
             second segment, so on an Xcode build's store an Xcode update would re-key every Gradle pack\n{usage}"
        ));
    }
    Ok(Args {
        gradle,
        root: need("--root")?.into(),
        xcode_build,
        listen,
        log: get("--log").map(PathBuf::from),
        store_bytes,
    })
}

pub(super) fn main(p: &Program, a: &[String]) -> Result<(), Box<dyn Error>> {
    let args = parse(p.name, a)?;
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(args, p.beside))
}

async fn run(a: Args, beside: Option<Beside>) -> Result<(), Box<dyn Error>> {
    // First, so every file and connection after it counts against the raised limit; a refused raise is a line below.
    let (files, unraised) = open_files::raise();
    let log = match &a.log {
        Some(p) => Log::file(p)?,
        None => Log::stderr(),
    };
    // The socket first: a refused second service must not sweep or repair the live one's store. Then the marker, so a
    // health check that reaches the socket while the store is listed waits instead of reading a service that is down;
    // under launchd a connection before this process starts finds no marker, and the check's three tries cover the
    // start (`client::LISTING_WAIT`).
    let listener = listen(&a.listen)?;
    let open = gradle_connections(files);
    let gradle = match &a.gradle {
        Some((addr, secret)) => Some((
            TcpListener::bind(addr)
                .await
                .map_err(|e| format!("--gradle-listen {addr}: {e}"))?,
            Arc::new(GradleGate::new(
                super::token::token(secret)?.as_bytes(),
                open,
            )),
        )),
        None => None,
    };
    let listing = Listing::begin(&listener);
    let (store, rebuilt) = Store::open(&store_dir(&a.root, &a.xcode_build))?;
    let budget = Budget::new(a.store_bytes, &a.root, || volume_bytes(&a.root))?;
    let index = store.index();
    let service = Service::new(store, &a.root, log);
    let gradle_at = gradle
        .as_ref()
        .and_then(|(l, _)| l.local_addr().ok())
        .map(|at| (at, open));
    service.log(&start_line(
        &a,
        &index,
        &rebuilt,
        budget.bytes()?,
        files,
        gradle_at,
    ));
    let need = a.gradle.is_some().then_some(GRADLE_FILES_NEEDED);
    for line in open_files::lines(files, unraised.as_ref(), need) {
        service.log(&line);
    }
    for line in rebuilt.lines() {
        service.log(&line);
    }
    service.start_sweep();
    // The caller's work beside the service, starts here.
    let beside = match beside {
        Some(start) => start(&service, &a.root, &a.xcode_build),
        None => Box::pin(std::future::pending()),
    };
    // One stop for both servers: each stops accepting and drains, Gradle's beside the RPCs, within `DRAIN`.
    let stop = Stop::on(stopped(
        signal(SignalKind::terminate())?,
        signal(SignalKind::interrupt())?,
    ));
    let gradle = {
        let (service, stop) = (service.clone(), stop.clone());
        async move {
            if let Some((l, gate)) = gradle {
                serve_gradle(l, service, gate, stop, DRAIN).await;
            }
            Ok(())
        }
    };
    let rpcs = serve(
        listener,
        service.clone(),
        async move { stop.wait().await },
        STATUS_EVERY,
    );
    drop(listing); // the service answers from here

    // The RPCs' server failing ends the service at once, as it always did; drained, it waits for Gradle's drain.
    let served = async { tokio::try_join!(rpcs, gradle) };
    let drained = tokio::select! {
        r = served => r.map(|_| ()),
        never = reaper(service.clone(), move || budget.bytes(), REAP_EVERY) => match never {},
        never = beside => match never {},
    };
    // The drain line once both servers have drained, so its counts hold what Gradle's drain answered.
    service.log_drain().await;
    drained?;
    service.log("stop: exiting 0");
    Ok(())
}

/// SIGTERM (launchd's stop) or SIGINT.
async fn stopped(mut term: tokio::signal::unix::Signal, mut int: tokio::signal::unix::Signal) {
    tokio::select! {
        _ = term.recv() => {}
        _ = int.recv() => {}
    }
}

/// The service's first line: what the store holds and what its open repaired, the reaper's budget and where it serves,
/// Gradle's address, its URL's shape and its connection bound when it listens (the port the system picked for a `:0`),
/// and the open-file limit it runs at.
fn start_line(
    a: &Args,
    index: &Index,
    rebuilt: &Rebuilt,
    budget: u64,
    files: u64,
    gradle: Option<(SocketAddr, usize)>,
) -> String {
    let gradle = gradle.map_or_else(String::new, |(g, open)| {
        format!(" and Gradle's HTTP build cache on http://{g}{GRADLE_PREFIX}<app>/<env digest>/ ({open} connections)")
    });
    format!(
        "start: pid {}, store/{} holds {} blobs of {} bytes and {} keys; swept {} temp files, dropped {} blobs and values that failed their checks; the reaper keeps blobs under {budget} bytes; serving {:?}{gradle}; {files} open files; hashing the blobs in the background",
        std::process::id(),
        a.xcode_build,
        index.blobs.len(),
        index.blobs.values().sum::<u64>(),
        index.keys.len(),
        rebuilt.swept_tmp,
        rebuilt.dropped.len(),
        a.listen,
    )
}

/// The reaper's budget, read at each pass: `--store-bytes` as given, else `STORE_PERCENT` of the volume, shared
/// evenly among the stores under the cache root. The stores are counted at each pass, since a service may first start
/// after this one; one an uninstalled Xcode left keeps its share until its folder is deleted.
struct Budget {
    given: Option<u64>,
    /// The volume's bytes, read once at start and only when no `--store-bytes` is given.
    volume: u64,
    root: PathBuf,
}

impl Budget {
    fn new(
        given: Option<u64>,
        root: &Path,
        volume: impl FnOnce() -> io::Result<u64>,
    ) -> io::Result<Budget> {
        let volume = if given.is_some() { 0 } else { volume()? };
        Ok(Budget {
            given,
            volume,
            root: root.to_path_buf(),
        })
    }

    fn bytes(&self) -> io::Result<u64> {
        match self.given {
            Some(bytes) => Ok(bytes),
            None => Ok(self.volume / 100 * STORE_PERCENT / stores(&self.root)?),
        }
    }
}

/// The stores under the cache root `root`: the folders of `store/` a service opened (`store::opened`), this service's
/// among them, so at least one.
fn stores(root: &Path) -> io::Result<u64> {
    let mut n = 0;
    for e in std::fs::read_dir(stores_dir(root))? {
        let e = e?;
        n += u64::from(e.file_type()?.is_dir() && opened(&e.path()));
    }
    Ok(n.max(1))
}

/// The size of the volume holding `path`, by `statvfs(3)`.
fn volume_bytes(path: &Path) -> io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: an all-zero statvfs is a valid value for the call to fill.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid C string and `s` a writable statvfs.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // `as`, not `from`: f_blocks is u32 on macOS and u64 on Linux, and clippy skips casts of libc's type aliases
    Ok(s.f_blocks as u64 * s.f_frsize as u64)
}

fn listen(l: &Listen) -> io::Result<UnixListener> {
    match l {
        Listen::Socket(p) => bind(p),
        Listen::Launchd(name) => launchd(name),
    }
}

#[cfg(target_os = "macos")]
fn launchd(name: &str) -> io::Result<UnixListener> {
    crate::service::launchd(name)
}

#[cfg(not(target_os = "macos"))]
fn launchd(_: &str) -> io::Result<UnixListener> {
    Err(io::Error::other(USAGE)) // parse refuses the flag here first
}

mod open_files;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_budget;
