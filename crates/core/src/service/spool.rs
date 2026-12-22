//! A `Load` answered by a clone: when `write_to_disk` asks for a blob from 64 KiB, the service clones it into
//! `<root>/spool/<uid>/`, which `prepare` makes as the lane's own, and answers the path. Xcode's plugin clones the
//! file into its store and deletes ours, so the bytes neither cross the socket nor land a second time. The directory
//! is opened without following a link and must be the peer's own, so a lane can steer a clone only into a folder it
//! owns; whatever fails is a fallback to inline bytes, counted, the first of each kind logged.

use super::{blocking, Service};
use crate::rpc::cas::{cas_bytes, cas_load_response, CasBlob, CasBytes, CasLoadResponse};
use crate::store::{hex, Id};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The spool's folder on the cache root.
pub(super) const SPOOL: &str = "spool";

/// The spool and what moved as clones since start, for `Stats`: `Load`s answered by a spool path, `Save`s by
/// `file_path` landed by clone, and the clones that failed, each sent as bytes instead.
pub(super) struct Clones {
    root: PathBuf,
    /// The next spool file's number, so two `Load`s of one blob never name one file.
    seq: AtomicU64,
    pub loads: AtomicU64,
    pub saves: AtomicU64,
    pub fallbacks: AtomicU64,
}

impl Clones {
    pub(super) fn new(cache_root: &Path) -> Clones {
        Clones {
            root: cache_root.join(SPOOL),
            seq: AtomicU64::new(0),
            loads: AtomicU64::new(0),
            saves: AtomicU64::new(0),
            fallbacks: AtomicU64::new(0),
        }
    }
}

impl Service {
    /// The reply for a clone of blob `id` in `uid`'s spool; None when the blob is small, unhashed or not held, or the
    /// clone failed, and the caller answers by bytes.
    pub(super) async fn load_by_clone(
        &self,
        uid: Option<u32>,
        id: &[u8],
    ) -> Option<CasLoadResponse> {
        let (uid, id) = (uid?, Id::try_from(id).ok()?);
        let dir = self.clones.root.join(uid.to_string());
        let name = format!(
            "{}.{}.{}",
            hex(&id),
            std::process::id(),
            self.clones.seq.fetch_add(1, Relaxed)
        );
        let (store, d, n) = (self.store.clone(), dir.clone(), name.clone());
        let cloned = blocking(move || store.clone_out(&id, &open_spool(&d, uid)?, &n))
            .await
            .unwrap_or_else(|s| Err(io::Error::other(s.message().to_string())));
        match cloned {
            Ok(Some(len)) => {
                self.clones.loads.fetch_add(1, Relaxed);
                self.count_out(Some(uid), len);
                let path = dir.join(name).display().to_string();
                let blob = CasBytes {
                    contents: Some(cas_bytes::Contents::FilePath(path)),
                };
                Some(CasLoadResponse {
                    outcome: cas_load_response::Outcome::Success as i32,
                    contents: Some(cas_load_response::Contents::Data(CasBlob {
                        blob: Some(blob),
                    })),
                })
            }
            Ok(None) => None,
            Err(e) => {
                self.clone_failed("Load", &e);
                None
            }
        }
    }

    /// One clone that failed: counted, and logged when it is the first since start.
    pub(super) fn clone_failed(&self, rpc: &str, e: &io::Error) {
        if self.clones.fallbacks.fetch_add(1, Relaxed) == 0 {
            self.log(&format!(
                "{rpc}: a clone failed, answered by bytes (only the first is logged): {e}"
            ));
        }
    }

    /// A blob of `n` bytes a `Load` answered, inline or as a clone: one sum for both, so the tests of the first,
    /// which run everywhere, pin the second, which runs only on APFS.
    pub(super) fn count_out(&self, uid: Option<u32>, n: u64) {
        self.count(uid, |c| c.bytes_out += n);
    }
}

/// `dir` opened as a directory, a link not followed, and only when `uid` owns it.
fn open_spool(dir: &Path, uid: u32) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)?;
    if f.metadata()?.uid() != uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is not uid {uid}'s", dir.display()),
        ));
    }
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{scratch, uid};
    use std::fs;
    use std::os::unix::fs::symlink;

    /// A lane steers a clone only into a folder it owns: its spool opens as that folder, and never through a link
    /// (even to the lane's own folder), as a file, or when another uid owns it. Here, not through a `Load`: off APFS
    /// (CI's Linux) every clone fails, so a refused spool and a followed one both answer bytes.
    #[test]
    fn the_spool_opens_only_as_the_peers_own_folder() {
        let d = scratch("spool-open");
        let (own, link, file) = (d.join("own"), d.join("link"), d.join("file"));
        fs::create_dir(&own).unwrap();
        symlink(&own, &link).unwrap();
        fs::write(&file, b"").unwrap();
        assert!(open_spool(&own, uid()).is_ok());
        assert!(open_spool(&link, uid()).is_err(), "a link is not followed");
        assert!(open_spool(&file, uid()).is_err(), "a file is not a folder");
        assert_eq!(
            open_spool(&own, uid() + 1).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}
