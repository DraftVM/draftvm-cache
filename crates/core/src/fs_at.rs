//! A file made or opened by name in a folder held open, or at a path (the `*at(2)` calls): the clone or byte copy the
//! app pack's store places a pack's files with, by path, and the runner's touch makes a shared file its own with, in
//! the folder it checked, so a folder on that path swapped for a link after the check never takes the copy; and the
//! constant and helpers the clones in core share (`CLONE_NOFOLLOW`, for a clone onto a name another process can
//! place; `os_result`; `c_path`; the compile cache's `store/clone.rs`, the app pack's `snapshot.rs`); and the folder
//! made and the name removed in a held folder, which an uploaded app's unpack makes each entry with
//! (`apps/unpack.rs`). The clone, copy, open, make and remove by name are here, unsafe calls and all, apart from the
//! code that uses them.

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// `sys/clonefile.h`'s `CLONE_NOFOLLOW`, which the libc crate does not name: a link at the source path or the new
/// name is never followed. Without it `fclonefileat` follows a link to nothing at the new name and makes the clone
/// where it leads.
#[cfg(target_os = "macos")]
pub(crate) const CLONE_NOFOLLOW: u32 = 0x0001;

/// The open file `from` at the new name `to` in the open folder `dir`, or at the path `to` with none, which must not
/// exist: an APFS clone of it (`fclonefileat(2)`), a copy where the volume does not clone (`copied_at`).
pub(crate) fn clone_at(from: &File, dir: Option<&File>, to: &CStr) -> io::Result<()> {
    if cloned_at(from, raw(dir), to)? {
        return Ok(());
    }
    copied_at(from, dir, to)
}

/// `from`'s bytes at the new name `to` in `dir`, never through a name that exists, a link included; a copy that fails
/// part way (a full disk) is removed: it made `to`, so nothing else is there to remove. Apart from `clone_at` so it
/// is tested on every system.
fn copied_at(from: &File, dir: Option<&File>, to: &CStr) -> io::Result<()> {
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW;
    let mut out = open_at(dir, to, flags, 0o600)?;
    io::copy(&mut &*from, &mut out).map(drop).inspect_err(|_| {
        // SAFETY: unlinkat(2) reads a NUL-terminated name that lives through the call, in a folder the caller holds
        // open or the working directory; a name already gone is nothing to remove.
        let _gone = unsafe { libc::unlinkat(raw(dir), to.as_ptr(), 0) };
    })
}

/// `name` in the open folder `dir`, or the path `name` with none, opened with `flags`, which name how links are
/// refused (`O_NOFOLLOW` for the last name, macOS's `O_NOFOLLOW_ANY` for every one: the two together are `EINVAL`);
/// `mode` is a new file's.
pub(crate) fn open_at(
    dir: Option<&File>,
    name: &CStr,
    flags: libc::c_int,
    mode: libc::c_uint,
) -> io::Result<File> {
    let flags = flags | libc::O_CLOEXEC;
    // SAFETY: openat(2) reads a NUL-terminated name that lives through the call, in a folder the caller holds open or
    // the working directory.
    let fd = unsafe { libc::openat(raw(dir), name.as_ptr(), flags, mode) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat returned a new descriptor that nothing else owns.
    Ok(File::from(unsafe { OwnedFd::from_raw_fd(fd) }))
}

/// The path `p` as the C string a call takes; a NUL in it is no path.
pub(crate) fn c_path(p: &Path) -> io::Result<CString> {
    CString::new(p.as_os_str().as_bytes()).map_err(|_| io::ErrorKind::InvalidInput.into())
}

/// A system call's 0 or -1 as a result.
pub(crate) fn os_result(r: libc::c_int) -> io::Result<()> {
    if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The folder's descriptor, or the working directory's (`AT_FDCWD`) for none.
fn raw(dir: Option<&File>) -> RawFd {
    dir.map_or(libc::AT_FDCWD, AsRawFd::as_raw_fd)
}

/// Its own name per platform.
#[cfg(target_os = "macos")]
mod apfs {
    use std::ffi::CStr;
    use std::fs::File;
    use std::io;
    use std::os::fd::{AsRawFd, RawFd};

    use super::CLONE_NOFOLLOW;

    /// Whether `from` was cloned to the new name `to` in the folder `dir` (`clone_at`'s, or `AT_FDCWD`); false on a
    /// volume that does not clone, or across volumes.
    pub(super) fn cloned_at(from: &File, dir: RawFd, to: &CStr) -> io::Result<bool> {
        let from = from.as_raw_fd();
        // SAFETY: fclonefileat(2) reads a descriptor we hold open, a folder's the caller holds open or AT_FDCWD, and a
        // NUL-terminated name that lives through the call.
        if unsafe { libc::fclonefileat(from, dir, to.as_ptr(), CLONE_NOFOLLOW) } == 0 {
            return Ok(true);
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::ENOTSUP) | Some(libc::EXDEV) => Ok(false),
            _ => Err(e),
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod no_clone {
    use std::ffi::CStr;
    use std::fs::File;
    use std::io;
    use std::os::fd::RawFd;

    /// Off macOS nothing clones.
    pub(super) fn cloned_at(_: &File, _: RawFd, _: &CStr) -> io::Result<bool> {
        Ok(false)
    }
}

#[cfg(target_os = "macos")]
use apfs::cloned_at;
#[cfg(not(target_os = "macos"))]
use no_clone::cloned_at;

#[cfg(test)]
mod tests;
