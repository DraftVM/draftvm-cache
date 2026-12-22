//! A product copied out of the kept tree once, right after the build that made it: what the checks read, `record`
//! stores and a miss installs, so another build writing the shared kept tree afterwards (every worktree of a repo
//! shares one) reaches neither the store nor the device. An APFS clone of the whole bundle
//! (`clonefile(2)`, one call), a copy elsewhere; in the store's `tmp/`, on the cache root's volume as the kept tree
//! is, and removed when dropped (a killed build's is the reaper's).

use super::AppPacks;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A copy of a product, removed with its folder when dropped.
#[derive(Debug)]
pub(crate) struct Snapshot {
    folder: PathBuf,
    app: PathBuf,
}

impl Snapshot {
    /// The copied `.app`, under the same name as the product.
    pub(crate) fn app(&self) -> &Path {
        &self.app
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        // What stays is the reaper's: `tmp/` entries older than the grace go.
        let _ = fs::remove_dir_all(&self.folder);
    }
}

impl AppPacks {
    /// A copy of the bundle at `app`: a clone where the volume clones, else a copy of each file, link and folder.
    pub(crate) fn snapshot(&self, app: &Path) -> io::Result<Snapshot> {
        static N: AtomicU64 = AtomicU64::new(0);
        let name = app
            .file_name()
            .ok_or_else(|| io::Error::other(format!("{} names no bundle", app.display())))?;
        let folder = self.store.dir.join(super::store::TMP).join(format!(
            "snap-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        // A killed build of this pid and number left one: it is ours to replace.
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder)?;
        let snapshot = Snapshot {
            app: folder.join(name),
            folder,
        };
        clone_tree(app, &snapshot.app)?;
        Ok(snapshot)
    }
}

#[cfg(target_os = "macos")]
use apfs::clone_tree;
#[cfg(not(target_os = "macos"))]
use no_clone::clone_tree;

/// Its own name per platform.
#[cfg(target_os = "macos")]
mod apfs {
    use crate::fs_at::{c_path, CLONE_NOFOLLOW};
    use std::io;
    use std::path::Path;

    /// `src`'s tree at `dst`, which must not exist: one `clonefile(2)` on APFS, never following a link at `src`.
    pub(super) fn clone_tree(src: &Path, dst: &Path) -> io::Result<()> {
        let (s, d) = (c_path(src)?, c_path(dst)?);
        // SAFETY: clonefile(2) reads two NUL-terminated paths that live through the call and writes no memory of ours.
        if unsafe { libc::clonefile(s.as_ptr(), d.as_ptr(), CLONE_NOFOLLOW) } == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            // A volume that does not clone, or another volume: a copy.
            Some(libc::ENOTSUP) | Some(libc::EXDEV) => super::copy_tree(src, dst),
            _ => Err(e),
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod no_clone {
    use std::io;
    use std::path::Path;

    /// Off macOS there is no clone: `src`'s tree at `dst` by copy.
    pub(super) fn clone_tree(src: &Path, dst: &Path) -> io::Result<()> {
        super::copy_tree(src, dst)
    }
}

/// `src`'s tree at `dst`, file by file: folders made, files copied with their mode, links made again as written.
fn copy_tree(src: &Path, dst: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.is_symlink() {
        return std::os::unix::fs::symlink(fs::read_link(src)?, dst);
    }
    if !meta.is_dir() {
        return fs::copy(src, dst).map(drop);
    }
    fs::create_dir(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        copy_tree(&entry.path(), &dst.join(entry.file_name()))?;
    }
    fs::set_permissions(dst, meta.permissions())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::scratch;
    use std::os::unix::fs::PermissionsExt;

    /// A snapshot holds the bundle's files, modes and links, does not change when the product is rewritten after it,
    /// and is gone when dropped; the copy that stands in where the volume does not clone makes the same tree.
    #[test]
    fn a_snapshot_is_the_product_as_it_was_and_goes_when_dropped() {
        let top = scratch("ap-snapshot");
        let app = top.join("App.app");
        fs::create_dir_all(app.join("Frameworks/Kit.framework")).unwrap();
        fs::write(app.join("App"), "binary 1").unwrap();
        fs::set_permissions(app.join("App"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(app.join("Frameworks/Kit.framework/Kit"), "kit").unwrap();
        std::os::unix::fs::symlink("Kit.framework/Kit", app.join("Frameworks/Kit")).unwrap();
        let packs = AppPacks::open(&top.join("cache")).unwrap();
        let snap = packs.snapshot(&app).unwrap();
        assert_eq!(snap.app().file_name(), app.file_name());
        let tree = crate::apppack::testrepo::tree;
        assert_eq!(tree(snap.app()), tree(&app));
        fs::write(app.join("App"), "binary 2").unwrap();
        assert_eq!(fs::read(snap.app().join("App")).unwrap(), b"binary 1");
        let folder = snap.app().parent().unwrap().to_path_buf();
        drop(snap);
        assert!(!folder.exists());
        let copied = top.join("copied.app");
        copy_tree(&app, &copied).unwrap();
        assert_eq!(tree(&copied), tree(&app));
    }
}
