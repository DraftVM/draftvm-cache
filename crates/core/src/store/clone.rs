//! Blobs in and out by APFS clone. A `Save` by `file_path` lands the plugin's file as a clone of the descriptor the
//! service opened and checked, hashed from the clone; a `Load` that asks `write_to_disk` gets a clone in the lane's
//! spool, which Xcode's plugin clones again into its own store and then deletes (`OnDiskGraphDB::storeFile`, blobs
//! over 64 KiB). A clone shares its blocks until a side writes, and none does: a blob is never overwritten. So a
//! large blob is written once on the Mac, at the compile that made it. Off macOS, across volumes or on any clone
//! error the callers take the copy they had, so a build never sees the difference.

use super::{hex, link_new, lock, Id, Store, BLOBS};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io;

pub(crate) const CLONE_MIN: u64 = 64 * 1024;

#[cfg(target_os = "macos")]
mod apfs {
    use crate::fs_at::{c_path, os_result, CLONE_NOFOLLOW};
    use std::fs::File;
    use std::io;
    use std::os::fd::AsRawFd;
    use std::path::Path;

    /// `src` cloned to the new file `dst`: the service's own fresh `tmp/` name, in a folder only the service writes,
    /// so no flag refuses a link there (`CLONE_NOFOLLOW` is for a name another process can place).
    pub(super) fn clone_fd(src: &File, dst: &Path) -> io::Result<()> {
        let d = c_path(dst)?;
        // SAFETY: the descriptor is open for the call and the path is NUL-terminated.
        os_result(unsafe { libc::fclonefileat(src.as_raw_fd(), libc::AT_FDCWD, d.as_ptr(), 0) })
    }

    /// The blob file `src` cloned to `name` in the open directory `dir`, symlinks not followed, so a directory
    /// swapped after it was opened cannot redirect the clone.
    pub(super) fn clone_into(src: &Path, dir: &File, name: &str) -> io::Result<()> {
        let (s, n) = (c_path(src)?, c_path(Path::new(name))?);
        // SAFETY: both paths are NUL-terminated and the directory is open for the call.
        os_result(unsafe {
            libc::clonefileat(
                libc::AT_FDCWD,
                s.as_ptr(),
                dir.as_raw_fd(),
                n.as_ptr(),
                CLONE_NOFOLLOW,
            )
        })
    }
}

/// Off macOS there is no clone: every caller takes its copy path.
#[cfg(not(target_os = "macos"))]
mod no_clone {
    use std::fs::File;
    use std::io;
    use std::path::Path;

    pub(super) fn clone_fd(_: &File, _: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub(super) fn clone_into(_: &Path, _: &File, _: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}
#[cfg(target_os = "macos")]
use apfs::{clone_fd, clone_into};
#[cfg(not(target_os = "macos"))]
use no_clone::{clone_fd, clone_into};

impl Store {
    /// Lands the open file `src` as a blob by clone: cloned into `tmp/`, hashed from the clone, linked under its id, as
    /// `save` lands bytes. Answers the id and the length; an error when the clone fails, and the caller reads instead.
    pub(crate) fn save_clone(&self, src: &File) -> io::Result<(Id, u64)> {
        let tmp = self.tmp_path();
        clone_fd(src, &tmp)?;
        self.pauses.at(super::pause::SAVE_CLONED);
        let landed = (|| {
            let mut h = Sha256::new();
            let n = io::copy(&mut File::open(&tmp)?, &mut h)?;
            let id: Id = h.finalize().into();
            self.land_blob_with(&id, n, &|dest| link_new(&tmp, dest))?;
            Ok((id, n))
        })();
        let _ = fs::remove_file(&tmp);
        landed
    }

    /// A clone of the held blob `id` as `name` in `dir`, when the blob is at least `CLONE_MIN` and hashed since start:
    /// an unhashed one answers None, and the `Load` reads and hashes it inline, so nothing unverified leaves the store.
    /// None too when it is not held; an error when the clone fails (gone to the reaper, another volume, off macOS).
    pub(crate) fn clone_out(&self, id: &Id, dir: &File, name: &str) -> io::Result<Option<u64>> {
        let len = {
            let st = lock(&self.state);
            match st.index.blobs.get(id) {
                Some(&n) if n >= CLONE_MIN && !st.unverified.contains(id) => n,
                _ => return Ok(None),
            }
        };
        clone_into(&self.dir.join(BLOBS).join(hex(id)), dir, name)?;
        Ok(Some(len))
    }
}

/// Whether `dir`'s volume clones (APFS, macOS), for the tests that hold only there.
#[cfg(test)]
pub fn clone_supported(dir: &std::path::Path) -> bool {
    let (a, b) = (dir.join(".clone-probe-a"), dir.join(".clone-probe-b"));
    let ok = fs::write(&a, b"x").is_ok() && File::open(&a).and_then(|f| clone_fd(&f, &b)).is_ok();
    let _ = (fs::remove_file(&a), fs::remove_file(&b));
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::scratch;

    /// The id is the hash of what the store keeps, the clone: the plugin rewriting its file after the clone (planted
    /// at `SAVE_CLONED`) reaches neither the bytes nor the id.
    #[test]
    fn a_save_hashes_its_clone_never_the_plugins_file() {
        let d = scratch("clone-hash");
        if !clone_supported(&d) {
            return; // off APFS `save_clone` errs and the service reads instead (tests::clone)
        }
        let store = Store::open(&d.join("store")).unwrap().0;
        let (first, later) = (vec![1u8; 70_000], vec![2u8; 70_000]);
        let file = d.join("temp-1-leaf.1.v1.lnk");
        fs::write(&file, &first).unwrap();
        let open = File::open(&file).unwrap();
        let (f, l) = (file.clone(), later.clone());
        store.plant_pause(
            super::super::pause::SAVE_CLONED,
            Box::new(move || fs::write(&f, &l).unwrap()),
        );
        let (id, n) = store.save_clone(&open).unwrap();
        assert_eq!((id, n), (<Id>::from(Sha256::digest(&first)), 70_000));
        assert_eq!(store.load(&id).unwrap(), Some(first));
        assert_eq!(
            fs::read(&file).unwrap(),
            later,
            "the plugin's file did change"
        );
    }

    fn held(name: &str, bytes: &[u8]) -> Option<(std::path::PathBuf, Store, Id)> {
        let d = scratch(name);
        if !clone_supported(&d) {
            return None;
        }
        let store = Store::open(&d.join("store")).unwrap().0;
        let id = store.save(bytes).unwrap();
        Some((d, store, id))
    }

    /// The plugin keeps blobs up to 65,535 bytes in its data pool, so those are never worth a clone and none is tried;
    /// from 65,536 one is, which off APFS fails (CI's Linux), and a second clone onto a name taken fails rather than
    /// answering a file it did not make.
    #[test]
    fn a_blob_is_cloned_out_from_64_kib_and_never_onto_a_name_taken() {
        let d = scratch("clone-out");
        let store = Store::open(&d.join("store")).unwrap().0;
        let small = store.save(&[4; 65_535]).unwrap();
        let big = store.save(&[5; 65_536]).unwrap();
        let dir = File::open(&d).unwrap();
        assert_eq!(store.clone_out(&small, &dir, "s").unwrap(), None);
        assert_eq!(
            store.clone_out(&[7; 32], &dir, "x").unwrap(),
            None,
            "not held"
        );
        let b = store.clone_out(&big, &dir, "b");
        if !clone_supported(&d) {
            assert!(b.is_err(), "off APFS the clone is tried and fails: {b:?}");
            return;
        }
        assert_eq!(b.unwrap(), Some(65_536));
        assert_eq!(fs::read(d.join("b")).unwrap(), vec![5; 65_536]);
        assert!(
            store.clone_out(&big, &dir, "b").is_err(),
            "the name is taken"
        );
    }

    /// A clone that lands where the blob's file already is (held, not hashed since start) keeps that file, which
    /// hashes right; a link that fails for another reason is an error, never a blob indexed with no file.
    #[test]
    fn a_save_by_clone_over_a_held_file_keeps_it_and_a_failed_link_is_an_error() {
        use std::os::unix::fs::PermissionsExt;
        let bytes = vec![6; 70_000];
        let Some((d, store, id)) = held("clone-held", &bytes) else {
            return;
        };
        drop(store);
        let store = Store::open(&d.join("store")).unwrap().0; // listed, not hashed
        let file = d.join("plugin-file");
        fs::write(&file, &bytes).unwrap();
        assert_eq!(
            store.save_clone(&File::open(&file).unwrap()).unwrap(),
            (id, 70_000)
        );
        assert_eq!(store.load(&id).unwrap(), Some(bytes));

        let other = d.join("other-file");
        fs::write(&other, [8; 70_000]).unwrap();
        let blobs = d.join("store").join(BLOBS);
        fs::set_permissions(&blobs, fs::Permissions::from_mode(0o500)).unwrap();
        let r = store.save_clone(&File::open(&other).unwrap());
        fs::set_permissions(&blobs, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(r.is_err(), "a read-only blobs folder: {r:?}");
        assert!(!store.has_blob(&Sha256::digest([8; 70_000]).into()));
    }
}
