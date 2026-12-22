//! A file's place: its folder held open and its name there. The folder is opened once, with no link on its way, then
//! every name the touch makes, renames or opens goes through that descriptor, so a folder on the path swapped for a
//! link after the check is never where a copy lands.

use crate::fs_at::{c_path, clone_at, open_at, os_result};
use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// A file's folder, open, and its name in it.
pub(super) struct Place {
    dir: File,
    name: CString,
}

impl Place {
    /// `real`'s place, when its folder opens with no link on its way (`unlinked`) and its name there, not followed, is
    /// still the file `meta` describes (the one the touch opened); none when either moved on or does not open. `real`
    /// must be a real path, which holds no link.
    pub(super) fn checked(real: &Path, meta: &fs::Metadata) -> Option<Place> {
        let (folder, name) = (real.parent()?, real.file_name()?);
        let place = Place {
            dir: unlinked(folder).ok()?,
            name: CString::new(name.as_bytes()).ok()?,
        };
        // The casts go back to `stat`'s own types, which std widened to u64.
        let file = (meta.dev() as libc::dev_t, meta.ino() as libc::ino_t);
        (place.id(&place.name).ok()? == file).then_some(place)
    }

    /// The file `opened` made its own here, `meta` its metadata, and opened: cloned beside it under one name for it
    /// (`fs_at::clone_at` in this folder, bytes where the volume does not clone), its mode set as the file's, the clone
    /// renamed over it, so another name of the old file keeps that file and its time. Called under the file's lock
    /// (`touch_one_by`), so no other runner uses that name meanwhile. A copy a runner stopped before its rename left
    /// there is removed first; the clone makes only a new file, so a link put at the name, to a file or to nothing,
    /// fails it and is never written through (std's `fs::copy` opens an existing name and truncates it); and a copy
    /// that does not open, whose name holds no regular file of one name when it is checked (another version's hard
    /// link, a link or a FIFO put there since its clone), or whose rename fails is removed, a folder put at its name
    /// aside, which stays. A write between the clone and the rename, or a name a writer puts at the copy's while the
    /// touch makes it its own, is left unhandled.
    pub(super) fn own(&self, opened: &File, meta: &fs::Metadata) -> io::Result<File> {
        self.own_by(opened, meta, || ())
    }

    /// `own` with `cloned` run once the copy is made, where a test makes it fail to open.
    pub(super) fn own_by(
        &self,
        opened: &File,
        meta: &fs::Metadata,
        cloned: impl FnOnce(),
    ) -> io::Result<File> {
        let mut copy = b".".to_vec();
        copy.extend_from_slice(self.name.as_bytes());
        copy.extend_from_slice(b".draftvm-own");
        let copy = CString::new(copy)?;
        // Nothing there is the usual case, and anything else is the clone's to refuse.
        let _cleared = self.remove(&copy);
        clone_at(opened, Some(&self.dir), &copy)?;
        cloned();
        // The copy opened before its rename, so its mode and then its time are set on the file made; a fresh clone or
        // copy is a regular file of one name, so anything else at its name now is a writer's, refused (`own`'s doc).
        let renamed = self.open(&copy).and_then(|made| {
            let m = made.metadata()?;
            if !m.is_file() || m.nlink() != 1 {
                return Err(io::Error::other("the copy's name holds another file"));
            }
            made.set_permissions(meta.permissions())?;
            self.rename(&copy, &self.name)?;
            Ok(made)
        });
        if renamed.is_err() {
            // A name already gone, another runner's removal, is nothing to remove.
            let _gone = self.remove(&copy);
        }
        renamed
    }

    /// `name` here opened to read, a link at it never followed, a FIFO never waited on.
    fn open(&self, name: &CStr) -> io::Result<File> {
        let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW;
        open_at(Some(&self.dir), name, flags, 0)
    }

    /// `from` here renamed to `to` here.
    fn rename(&self, from: &CStr, to: &CStr) -> io::Result<()> {
        let dir = self.dir.as_raw_fd();
        // SAFETY: renameat(2) reads two NUL-terminated names that live through the call, both in a folder we hold open.
        os_result(unsafe { libc::renameat(dir, from.as_ptr(), dir, to.as_ptr()) })
    }

    /// `name` here removed: a file or a link, never a folder.
    fn remove(&self, name: &CStr) -> io::Result<()> {
        // SAFETY: unlinkat(2) reads a NUL-terminated name that lives through the call, in a folder we hold open.
        os_result(unsafe { libc::unlinkat(self.dir.as_raw_fd(), name.as_ptr(), 0) })
    }

    /// The device and inode of `name` here, not followed: a link's own.
    fn id(&self, name: &CStr) -> io::Result<(libc::dev_t, libc::ino_t)> {
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        let flags = libc::AT_SYMLINK_NOFOLLOW;
        // SAFETY: fstatat(2) reads a NUL-terminated name that lives through the call, in a folder we hold open, and
        // writes only the stat it is given, which lives through the call.
        os_result(unsafe {
            libc::fstatat(self.dir.as_raw_fd(), name.as_ptr(), st.as_mut_ptr(), flags)
        })?;
        // SAFETY: fstatat returned 0, so it filled the stat.
        let st = unsafe { st.assume_init() };
        Ok((st.st_dev, st.st_ino))
    }
}

// `unlinked`, the folder at the real path `folder` opened with no link on its way: each platform's body has its own
// name.
#[cfg(target_os = "macos")]
use self::nofollow_any as unlinked;
#[cfg(not(target_os = "macos"))]
use self::proc_fd_checked as unlinked;

/// The folder, opened only to search through, by a path the kernel walks refusing a link anywhere on it
/// (`O_NOFOLLOW_ANY`): a real path holds none, so a link a package manager put on it since is refused, never
/// followed, while a firmlink (`/Users`, a path named through `/System/Volumes/Data`) is no link; and search needs no
/// read permission, so a folder of mode 0o311 opens too. The descriptor serves every `*at` call the touch makes.
#[cfg(target_os = "macos")]
fn nofollow_any(folder: &Path) -> io::Result<File> {
    let flags = libc::O_SEARCH | libc::O_NOFOLLOW_ANY;
    open_at(None, &c_path(folder)?, flags, 0)
}

/// Off macOS (CI's Linux), where `openat(2)` has no flag refusing every link on the way (`openat2`'s
/// `RESOLVE_NO_SYMLINKS` is a system call of its own, and only CI's tests run there): the folder opened to read, then
/// the path the process reads its descriptor at compared with `folder` (a removed folder's reads with " (deleted)"
/// after it).
#[cfg(not(target_os = "macos"))]
fn proc_fd_checked(folder: &Path) -> io::Result<File> {
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let dir = open_at(None, &c_path(folder)?, flags, 0)?;
    if fs::read_link(format!("/proc/self/fd/{}", dir.as_raw_fd()))? == folder {
        Ok(dir)
    } else {
        Err(io::Error::other("the folder is not at its real path"))
    }
}
