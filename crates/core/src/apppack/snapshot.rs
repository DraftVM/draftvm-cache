//! A product copied out of the kept tree once, right after the build that made it: what the checks read, `record`
//! stores and a miss installs, so another build writing the shared kept tree afterwards (every worktree of a repo
//! shares one) reaches neither the store nor the device. An APFS clone of the whole bundle
//! (`clonefile(2)`, one call), a copy elsewhere; in the store's `tmp/`, on the cache root's volume as the kept tree
//! is, and removed when dropped (a killed build's is the reaper's).

use super::AppPacks;
use crate::fs_at::clone_tree;
use std::ffi::OsStr;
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

    /// The snapshot folder's name under `tmp/`, which this build's reaper spares while the build holds it.
    pub(crate) fn dir_name(&self) -> Option<&OsStr> {
        self.folder.file_name()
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
        crate::fs_at::copy_tree(&app, &copied).unwrap();
        assert_eq!(tree(&copied), tree(&app));
        let fifo = crate::fs_at::c_path(&app.join("fifo")).unwrap();
        // SAFETY: mkfifo(2) reads a NUL-terminated path that lives through the call.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let e = crate::fs_at::copy_tree(&app, &top.join("with-fifo.app")).unwrap_err();
        assert!(e.to_string().contains("fifo is no file"), "{e}");
    }
}
