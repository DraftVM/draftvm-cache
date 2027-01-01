//! Single-flight for a pack key across the Mac's `draftvm-cache build` processes: a kernel lock on
//! `apps/locks/<key>.lock`, held by the process that builds the key. A second build of the key waits for the first,
//! bounded, and then reads its pack. The kernel drops the lock when its holder dies, so no dead holder is ever waited
//! for; a pid file would need a liveness guess. A holder that runs a tool under the lock hands the lock to it
//! (`Flight::pass_to`), so a holder killed while its tool runs leaves the lock held until the tool is gone too.
//!
//! It also holds `locked_by`, which waits, bounded, for another process to let go of its lock on a file the caller
//! has open: the restore's touch uses it (`build/changed/touch.rs`), as any lock a second process waits on lives here
//! (PLACEMENT.md).

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

/// How long a miss waits for another build of its key: a fresh lane's build of the bare React Native sample twice
/// (153 to 265 s, the proofs of 2026-11-15, where 120 s cut each waiter short), and a third of the kept tree's wait
/// (`TREE_WAIT`, 30 min), since the waiter holds its tree the whole wait and a build of that tree behind it must
/// still get it. The key's lock dies with its holder, so the bound only guards a holder that hangs.
pub(crate) const PACK_WAIT: Duration = Duration::from_secs(600);

/// How often a waiter tries the lock: the release is seen at most this late, against builds of seconds.
const POLL: Duration = Duration::from_millis(20);

/// A held lock: its file is removed and the lock released when this drops, or by the kernel if the process dies
/// first (the empty file then stays until the path's next holder drops).
#[derive(Debug)]
pub(crate) struct Flight {
    path: PathBuf,
    /// Held for its lock, which closing it releases.
    file: File,
}

impl Flight {
    /// Hands the lock to `cmd`'s child too: the lock's descriptor stays open in the child alone (`FD_CLOEXEC` cleared
    /// there, between fork and exec), and a kernel lock lasts while any descriptor of it is open, so a holder killed
    /// while the child runs leaves the lock held until the child is gone. Neither `xcodebuild` nor `simctl` passes it
    /// on: their build service, compilers and CoreSimulatorService never held it, during the run or after. The holder
    /// waits for its child before it drops, so a normal end never leaves the child holding a removed file.
    pub(crate) fn pass_to(&self, cmd: &mut Command) {
        let fd = self.file.as_raw_fd();
        // SAFETY: the closure runs in the child between fork and exec, where only async-signal-safe calls are allowed:
        // fcntl(2) is one, and it allocates nothing. It changes the descriptor's flags in the child's table only.
        unsafe {
            cmd.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) == 0 {
                    Ok(())
                } else {
                    Err(io::Error::last_os_error())
                }
            });
        }
    }
}

impl Drop for Flight {
    /// Removed while still locked: a waiter that then locks the removed file finds the path no longer names it and
    /// starts over (`lock`), so the path never has two holders.
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Enters the flight of `key` under `locks` (`apps/locks`, which the caller makes), waiting up to `wait` for a
/// build of it that is running. `key` is a pack key's hex, a file name by construction.
///
/// `Some`: no build of the key runs now. One may have ended while this waited, or between the caller's lookup and
/// this call, so the caller looks the pack up again and builds, holding the flight, only if it is still not there.
/// `None`: a build of the key still runs after `wait`; the caller builds without the lock (the store's first writer
/// wins).
pub(crate) fn enter(locks: &Path, key: &str, wait: Duration) -> io::Result<Option<Flight>> {
    lock(&locks.join(format!("{key}.lock")), wait)
}

/// Locks the file at `path`, made if missing in a folder that exists, exclusively; `None` when its holder kept it past `wait`.
pub(crate) fn lock(path: &Path, wait: Duration) -> io::Result<Option<Flight>> {
    let until = Instant::now() + wait;
    loop {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => match held(file, path) {
                Some(flight) => return Ok(Some(flight)),
                None => continue,
            },
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(e)) => return Err(e),
        }
        if Instant::now() >= until {
            return Ok(None);
        }
        thread::sleep(POLL);
    }
}

/// Locks an existing regular lock file at `path` without creating one (`leftovers::sweep`): `None` when absent,
/// a non-regular entry (symlink, FIFO or directory, opened with `O_NONBLOCK | O_NOFOLLOW` so a hostile entry never
/// hangs the sweep), held by another build, or removed before the lock landed, so a concurrent holder dropping its
/// lock never causes a phantom lock file to be created and counted as a leftover.
pub(crate) fn try_lock_existing(path: &Path) -> io::Result<Option<Flight>> {
    let file = match OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(file) => file,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) || matches!(
                e.raw_os_error(),
                Some(libc::ELOOP | libc::ENXIO | libc::EISDIR)
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    if !file.metadata()?.is_file() {
        return Ok(None);
    }
    match file.try_lock() {
        Ok(()) => Ok(held(file, path)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// Whether the open `file` is locked by this descriptor by `until`, tried every `POLL`, or is where no lock can be
/// taken (`flock` refused, as on a FIFO), which the caller takes as locked and says what that leaves; false when
/// another holds it past `until`. For a lock on a file another process may hold that is no flight's
/// (`build/changed/touch.rs`).
pub(crate) fn locked_by(file: &File, until: Instant) -> bool {
    loop {
        match file.try_lock() {
            Ok(()) | Err(TryLockError::Error(_)) => return true,
            Err(TryLockError::WouldBlock) if Instant::now() >= until => return false,
            Err(TryLockError::WouldBlock) => thread::sleep(POLL),
        }
    }
}

/// The flight of a `file` just locked, only if `path` still names it: a holder removes its file as it leaves, and the
/// lock on a removed file excludes nobody, so the caller opens the path again.
fn held(file: File, path: &Path) -> Option<Flight> {
    same_file(&file, path).then(|| Flight {
        path: path.to_path_buf(),
        file,
    })
}

/// Whether `path` still names the open `file` without following symlinks.
fn same_file(file: &File, path: &Path) -> bool {
    match (file.metadata(), fs::symlink_metadata(path)) {
        (Ok(a), Ok(b)) => a.ino() == b.ino() && a.dev() == b.dev(),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
