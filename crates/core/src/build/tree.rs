//! One build at a time in a kept tree. Every worktree of a repo shares one kept DerivedData for one user
//! (the lane is the user, the app the remote's hash), so two builds can run there at once: Xcode refuses the second
//! ("database is locked... two concurrent builds running in the same filesystem location"), and the first's product
//! can be rewritten between its xcodebuild and its record. A kernel lock on `<kept tree>.lock`, beside the tree, is
//! taken before xcodebuild and held until the product is copied out and recorded, which follows its install and
//! launch (`pack/keep.rs`); a second build of the tree waits for it, bounded, and says so. A fill behind a served
//! pack holds it too, and a build that finds it held waits for the fill as for any build (`pack/fill.rs`).
//!
//! A stop of xcodebuild ends the build service with it and frees the lock while the service's compilers, orphaned in
//! process groups of their own, write on for seconds over what a build that took the lock at once compiled. A killed
//! runner's build service can also outlive its xcodebuild and write in-process (materializing cached outputs,
//! copying) with no path in its arguments. So a build that takes the tree, and `recover::rebuild` before deleting the
//! lane's stores, waits within the same bound until no process of this user names `<tree>/Build/` in its arguments
//! and no build service holds a file under it open.
//!
//! The lock order of a build: the kept tree, then the key's flight (`flight::enter`), then the device
//! (`Devices::start`). Each is taken only while holding the ones before it, and none is waited for while holding a
//! later one, so no two builds wait on each other; each wait is bounded (`Wanted::tree_wait`, `Wanted::join`, the
//! device's turn).

use crate::apppack::flight::{self, Flight};
use std::ffi::OsString;
use std::fs::{OpenOptions, TryLockError};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

mod sys;

/// How long a build waits for another build of its kept tree: longer than any build measured (a fresh lane of the
/// bare React Native app, 44 to 91.5 s) by an order of magnitude and more, so only a build that never ends reaches
/// it. 30 minutes, in seconds.
pub(crate) const TREE_WAIT: Duration = Duration::from_secs(1_800);

/// How often `settled` asks again: a compiler's end is seen within it.
const POLL: Duration = Duration::from_millis(100);

/// The program of Xcode 27's build service (`SwiftBuild.framework/.../SWBBuildService`, its first argument): the one
/// process of a build that writes in the tree with no path in its arguments.
const SERVICE: &[u8] = b"SWBBuildService";

const PRIVATE_LINKS: &[&[u8]] = &[b"/tmp/", b"/var/", b"/etc/"];

/// Strips `/private` from `/private/{tmp,var,etc}/`, which Xcode spells without `/private` in manifests and
/// arguments.
pub(super) fn unprivate(path: &[u8]) -> Option<&[u8]> {
    let rest = path.strip_prefix(b"/private")?;
    PRIVATE_LINKS
        .iter()
        .any(|p| rest.starts_with(p))
        .then_some(rest)
}

/// The lock file of the kept tree at `derived_data`: beside it, since the runner reads an empty tree as a first build.
pub(super) fn lock_path(derived_data: &Path) -> PathBuf {
    let mut name = OsString::from(derived_data.as_os_str());
    name.push(".lock");
    PathBuf::from(name)
}

/// Whether another process holds the kept tree at `derived_data` now, asked without waiting: a tree with no lock file,
/// or whose lock cannot be asked, is not held; anything at the lock's path but a regular file (a FIFO, a link: nothing
/// a build makes) is taken as held, so no fill starts on it, and its open neither blocks (`O_NONBLOCK`) nor follows a
/// link (`O_NOFOLLOW`), so the hit that asks returns. A lock taken here is let go as the file drops.
pub(super) fn held(derived_data: &Path) -> bool {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(lock_path(derived_data));
    match opened {
        Err(e) => e.raw_os_error() == Some(libc::ELOOP),
        Ok(file) if !file.metadata().is_ok_and(|m| m.is_file()) => true,
        Ok(file) => matches!(file.try_lock(), Err(TryLockError::WouldBlock)),
    }
}

pub(super) fn lock(derived_data: &Path, wait: Duration, echo: bool) -> io::Result<Flight> {
    let until = Instant::now() + wait;
    let held = taken(derived_data, wait, echo)?;
    settled_until(derived_data, until, echo)?;
    Ok(held)
}

pub(super) fn try_lock(derived_data: &Path) -> io::Result<Result<Flight, String>> {
    let Some(held) = flight::lock(&lock_path(derived_data), Duration::ZERO)? else {
        return Ok(Err("a build holds the kept tree".to_string()));
    };
    let pids = others(derived_data, std::process::id())?;
    if !pids.is_empty() {
        return Ok(Err(format!(
            "a stopped build's processes ({}) still work in the kept tree",
            listed(&pids)
        )));
    }
    Ok(Ok(held))
}

pub(super) fn settled(derived_data: &Path, wait: Duration, echo: bool) -> io::Result<()> {
    settled_until(derived_data, Instant::now() + wait, echo)
}

fn settled_until(derived_data: &Path, until: Instant, echo: bool) -> io::Result<()> {
    let mut said = false;
    loop {
        let pids = others(derived_data, std::process::id()).map_err(|e| {
            io::Error::other(format!(
                "could not ask which processes work in the kept tree {}: {e}",
                derived_data.display()
            ))
        })?;
        if pids.is_empty() {
            return Ok(());
        }
        if Instant::now() >= until {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "a stopped build's processes ({}) still worked in the kept tree {} at the tree's bound",
                    listed(&pids),
                    derived_data.display()
                ),
            ));
        }
        if echo && !said {
            println!(
                "draftvm: a stopped build's processes ({}) still work in the kept tree {}; waiting for them to end",
                listed(&pids),
                derived_data.display()
            );
        }
        said = true;
        thread::sleep(POLL);
    }
}

fn taken(derived_data: &Path, wait: Duration, echo: bool) -> io::Result<Flight> {
    let path = lock_path(derived_data);
    if let Some(held) = flight::lock(&path, Duration::ZERO)? {
        return Ok(held);
    }
    if echo {
        println!(
            "draftvm: another build holds the kept tree {}; waiting up to {} s for it (a fill behind a served pack \
             writes its line beside the tree, in draftvm-fill-<Xcode build>.log)",
            derived_data.display(),
            wait.as_secs()
        );
    }
    flight::lock(&path, wait)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::TimedOut,
            format!(
                "another build held the kept tree {} for {} s; no build ran",
                derived_data.display(),
                wait.as_secs()
            ),
        )
    })
}

fn others(derived_data: &Path, me: u32) -> io::Result<Vec<u32>> {
    let marks = marks(derived_data);
    let mut found = Vec::new();
    for pid in sys::pids()? {
        if pid == me {
            continue;
        }
        let Some(args) = sys::args(pid)? else {
            continue;
        };
        if names(&args, &marks) || serves(&args) && holds(&sys::opened(pid)?, &marks) {
            found.push(pid);
        }
    }
    Ok(found)
}

fn canonicalize_deepest(path: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut cur = path;
    loop {
        if let Ok(real) = std::fs::canonicalize(cur) {
            let mut out = real;
            for part in tail.into_iter().rev() {
                out.push(part);
            }
            return out;
        }
        let Some(name) = cur.file_name() else {
            return path.to_path_buf();
        };
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            return path.to_path_buf();
        };
        cur = parent;
    }
}

fn marks(derived_data: &Path) -> Vec<Vec<u8>> {
    let mut bases: Vec<Vec<u8>> = Vec::new();
    let mut push = |bytes: &[u8]| {
        let mut trimmed = bytes;
        while trimmed.len() > 1 && trimmed.ends_with(b"/") {
            trimmed = &trimmed[..trimmed.len() - 1];
        }
        let mark = [trimmed, b"/Build/"].concat();
        if !bases.contains(&mark) {
            bases.push(mark);
        }
    };
    let mut add = |bytes: &[u8]| {
        push(bytes);
        if let Some(standard) = unprivate(bytes) {
            push(standard);
        }
        if PRIVATE_LINKS.iter().any(|p| bytes.starts_with(p)) {
            push(&[b"/private".as_slice(), bytes].concat());
        }
    };
    let canonical = canonicalize_deepest(derived_data);
    for candidate in [
        canonical.as_os_str().as_bytes(),
        derived_data.as_os_str().as_bytes(),
    ] {
        add(candidate);
        // `realpath` keeps `/System/Volumes/Data/...` where `F_GETPATH` / `proc_pidfdinfo` returns the firmlinked
        // path; expand `/private` on it too so Xcode's `/tmp/` spelling hits.
        if let Some(firmlinked) = candidate.strip_prefix(b"/System/Volumes/Data") {
            if firmlinked.starts_with(b"/") {
                add(firmlinked);
            }
        }
    }
    bases
}

fn serves(args: &[u8]) -> bool {
    let program = args.split(|&b| b == 0).next().unwrap_or_default();
    program.rsplit(|&b| b == b'/').next() == Some(SERVICE)
}

fn holds(paths: &[Vec<u8>], marks: &[Vec<u8>]) -> bool {
    paths.iter().any(|p| {
        marks
            .iter()
            .any(|m| p.starts_with(m) || p.as_slice() == &m[..m.len() - 1])
    })
}

fn names(args: &[u8], marks: &[Vec<u8>]) -> bool {
    args.split(|&b| b == 0).any(|arg| {
        marks
            .iter()
            .any(|mark| arg.windows(mark.len()).any(|w| w == mark.as_slice()))
    })
}

fn listed(pids: &[u32]) -> String {
    let named: Vec<String> = pids.iter().map(u32::to_string).collect();
    named.join(", ")
}

#[cfg(test)]
pub(super) mod tests;
