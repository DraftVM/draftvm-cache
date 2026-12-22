//! The app store, `apps/` on the cache root: a product's files as blobs named by the SHA-256 of their bytes, and one
//! record per app pack key naming them. An entry is absent or complete and verified: a blob is cloned to `tmp/`,
//! hashed from the clone and hard-linked under its hash; a record is written to `tmp/` and hard-linked under its key,
//! so the first writer wins and nothing is ever overwritten. Every process is a writer (each `draftvm-cache build`
//! is one), and none takes a lock: a link either makes the name or finds it made. The reaper (`store/reap.rs`) is the
//! one deleter beside a corrupt blob's drop.

mod product;
pub(super) mod read;
mod reap;
mod record;

use super::manifest::Row;
pub(super) use product::{product_id, safe_rel, Entry, Walked};
pub(super) use reap::REAP_GRACE;
pub(super) use record::{is_sha256, parse_inputs, Head, Record, FACTS_MAX};
use sha2::{Digest, Sha256};
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

pub(super) const KEYS: &str = "keys";
pub(super) const BLOBS: &str = "blobs";
pub(super) const TMP: &str = "tmp";
/// Each checkout's hashes of its installed files (`learned/content.rs`).
pub(super) const SEEN: &str = "seen";

pub(super) struct Store {
    pub dir: PathBuf,
}

/// What is under a key: a record that reads back, a file that did not and was deleted, or nothing.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Held {
    Whole(Box<Record>),
    Torn,
    Absent,
}

/// Whether this call made the name or found it made.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Landed {
    New,
    Held,
}

impl Store {
    /// The store at `dir`, its folders made if missing, refused unless each is one this user can trust (`trusted`).
    pub(super) fn open(dir: PathBuf) -> io::Result<Store> {
        trusted(&dir)?;
        for folder in [KEYS, BLOBS, TMP, SEEN] {
            trusted(&dir.join(folder))?;
        }
        Ok(Store { dir })
    }

    pub(super) fn blob(&self, id: &str) -> PathBuf {
        self.dir.join(BLOBS).join(id)
    }

    pub(super) fn key(&self, key: &str) -> PathBuf {
        self.dir.join(KEYS).join(key)
    }

    /// The installed files' hashes of the checkout at `root`, kept in `seen/`.
    pub(super) fn seen(&self, root: &Path) -> crate::apppack::learned::Seen {
        crate::apppack::learned::Seen::of(&self.dir.join(SEEN), &self.dir.join(TMP), root)
    }

    /// A name under `tmp/` no other thread of this process uses. A build killed under this pid left one, read-only:
    /// it is removed first, or the copy onto it fails for as many records as there are leftovers.
    fn tmp(&self) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        self.tmp_numbered(N.fetch_add(1, Ordering::Relaxed))
    }

    fn tmp_numbered(&self, n: u64) -> PathBuf {
        let tmp = self
            .dir
            .join(TMP)
            .join(format!("{}-{n}", std::process::id()));
        // Absent is the usual state.
        let _ = fs::remove_file(&tmp);
        tmp
    }

    /// What `with` answers for a temporary file's name, the file removed after it whatever the answer: by then a
    /// link to it is what counts, and one that stays is the reaper's.
    fn with_tmp<T>(&self, with: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
        let tmp = self.tmp();
        let answer = with(&tmp);
        let _ = fs::remove_file(&tmp);
        answer
    }

    /// `tmp` linked at `dest`: `New` when this call made `dest`, `Held` when it was there.
    fn link(tmp: &Path, dest: &Path) -> io::Result<Landed> {
        match fs::hard_link(tmp, dest) {
            Ok(()) => Ok(Landed::New),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(Landed::Held),
            Err(e) => Err(e),
        }
    }

    /// Lands the file at `src` as a blob: its hash and length. The clone is what is hashed and kept, so a write to
    /// `src` after this call began cannot reach the store. A blob already held is touched instead, so the reaper
    /// sees it as in use while the record that names it is on its way.
    pub(super) fn land_file(&self, src: &Path) -> io::Result<(String, u64)> {
        self.with_tmp(|tmp| {
            // std's copy is `fclonefileat` on APFS and bytes elsewhere.
            fs::copy(src, tmp)?;
            // A clone keeps the source's time, and a product file Xcode copied unchanged is old: a blob new to the
            // store would look past the grace to a reaper before its record lands.
            read::open(tmp, u64::MAX)?.set_modified(SystemTime::now())?;
            fs::set_permissions(tmp, fs::Permissions::from_mode(0o444))?;
            let (id, bytes) = hash_file(tmp)?;
            self.land(tmp, &id)?;
            Ok((id, bytes))
        })
    }

    /// Each file entry's blob touched, so no reaper takes it before the record that names it lands, or landed again
    /// from the product's copy at `app` when it is gone already, its hash checked: `None` when every one is held, else
    /// why the record cannot be stored (the copy's file is gone too, or holds other bytes now).
    pub(super) fn keep_landed(&self, app: &Path, entries: &[Entry]) -> io::Result<Option<String>> {
        for entry in entries {
            let Entry::File { path, sha256, .. } = entry else {
                continue;
            };
            let touched = read::open(&self.blob(sha256), u64::MAX)
                .and_then(|f| f.set_modified(SystemTime::now()));
            if touched.is_ok() {
                continue;
            }
            match self.land_file(&app.join(path)) {
                Ok((id, _)) if id == *sha256 => {}
                Ok(_) => return Ok(Some(format!("{path} holds other bytes than when it landed"))),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    return Ok(Some(format!("the blob of {path} was reaped before the record, and the product's copy is gone")))
                }
                Err(e) => return Err(e),
            }
        }
        Ok(None)
    }

    /// Lands `bytes` as a blob: its hash.
    pub(super) fn land_bytes(&self, bytes: &[u8]) -> io::Result<String> {
        let id = format!("{:x}", Sha256::digest(bytes));
        self.with_tmp(|tmp| fs::write(tmp, bytes).and_then(|()| self.land(tmp, &id)))?;
        Ok(id)
    }

    /// Links the hashed `tmp` under `id`. A name already there is trusted only when it is a blob whose bytes hash
    /// to it: anything else (a torn file, a folder) is removed and the link made again, so a bad name under
    /// `blobs/` converges instead of making every pack that names it corrupt for ever.
    fn land(&self, tmp: &Path, id: &str) -> io::Result<Landed> {
        let dest = self.blob(id);
        if Store::link(tmp, &dest)? == Landed::New {
            return Ok(Landed::New);
        }
        if self.hashed(id).is_some() {
            read::open(&dest, u64::MAX)?.set_modified(SystemTime::now())?;
            return Ok(Landed::Held);
        }
        fs::remove_file(&dest).or_else(|_| fs::remove_dir_all(&dest))?;
        fs::hard_link(tmp, &dest).map(|()| Landed::New)
    }

    /// The length of the blob `id` when it is held and its bytes hash to its name.
    fn hashed(&self, id: &str) -> Option<u64> {
        let (hash, len) = hash_file(&self.blob(id)).ok()?;
        (hash == id).then_some(len)
    }

    /// Whether the blob `id` is for sure not whole: gone, no regular file, a link, unreadable for good, or other bytes.
    /// An error that may pass (an I/O error, an interrupt, too many open files, no memory) is no verdict, so a pack
    /// is never deleted for it.
    pub(super) fn bad(&self, id: &str) -> bool {
        match read::open(&self.blob(id), u64::MAX).and_then(read::hash) {
            Ok((hash, _)) => hash != id,
            Err(e) => !may_pass(&e),
        }
    }

    /// True when the blob is held and its bytes hash to its name and are `bytes` long.
    pub(super) fn blob_whole(&self, id: &str, bytes: u64) -> bool {
        self.hashed(id) == Some(bytes)
    }

    /// A blob's bytes when they hash to its name, at most `max` of them.
    pub(super) fn read_blob(&self, id: &str, max: u64) -> Option<Vec<u8>> {
        let bytes = read::read(&self.blob(id), max).ok()?;
        (format!("{:x}", Sha256::digest(&bytes)) == id).then_some(bytes)
    }

    /// What is under `key`. A torn or foreign file under the name is deleted: it would else win over every later
    /// record of its key.
    pub(super) fn get(&self, key: &str) -> Held {
        let path = self.key(key);
        let bytes = match read::read(&path, read::RECORD_MAX) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Held::Absent,
            // A FIFO, a link or a record past the bound under the key is no record of ours.
            Err(_) => Vec::new(),
        };
        match Record::parse(&bytes, key) {
            Some(record) => Held::Whole(Box::new(record)),
            None => {
                // Gone already (another lookup deleted it) is the state wanted.
                let _ = fs::remove_file(&path);
                Held::Torn
            }
        }
    }

    /// Writes the record under its key, first writer wins. A record a lookup would not read back is an error and
    /// writes nothing: what is stored is what `get` answers.
    pub(super) fn put(&self, record: &Record) -> io::Result<Landed> {
        let bytes = record.to_bytes();
        if Record::parse(&bytes, &record.head.key).as_ref() != Some(record) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a pack record that does not read back",
            ));
        }
        let dest = self.key(&record.head.key);
        self.with_tmp(|tmp| fs::write(tmp, bytes).and_then(|()| Store::link(tmp, &dest)))
    }

    /// Marks the pack as used now: the reaper evicts by last hit.
    pub(super) fn touch(&self, key: &str) {
        // A touch that fails costs the pack its place in the reaper's order, never a wrong answer.
        let _ = read::open(&self.key(key), read::RECORD_MAX)
            .and_then(|f| f.set_modified(SystemTime::now()));
    }

    /// The newest record's head among this target's packs: what a miss is measured against.
    pub(super) fn newest_of(&self, target: &str) -> Option<Head> {
        let heads = crate::store::entries(&self.dir.join(KEYS))
            .ok()?
            .into_iter()
            .filter_map(|p| Head::read(&p));
        newest(heads.filter(|h| h.target == target))
    }

    /// Deletes a blob that failed its hash or went missing, with every record naming it, the records first: a record
    /// never outlives a blob it names by more than this call. Answers the keys of the records it deleted, for the
    /// build's log.
    pub(super) fn drop_blob(&self, id: &str) -> Vec<String> {
        let mut dropped = Vec::new();
        // Read again, now: the lookup that found it bad may have raced a record that has since landed it whole,
        // and dropping then would delete that build's fresh record (a check-then-act race).
        if id.is_empty() || !self.bad(id) {
            return dropped;
        }
        for path in crate::store::entries(&self.dir.join(KEYS)).unwrap_or_default() {
            let names = read::read(&path, read::RECORD_MAX)
                .is_ok_and(|bytes| bytes.windows(id.len()).any(|w| w == id.as_bytes()));
            // A record another drop deleted first is counted by that one.
            if names && crate::store::remove_if_present(&path).unwrap_or(false) {
                dropped.extend(path.file_name().map(|n| n.to_string_lossy().into_owned()));
            }
        }
        // Gone already is the state wanted.
        let _ = fs::remove_file(self.blob(id));
        dropped.sort();
        dropped
    }
}

/// Makes the folder at `path` (0700, in a folder that exists) unless it is there, and refuses one this user cannot
/// trust: what is in the app store is installed and run, and a record's hash proves only that it is whole, so the
/// store must be a real folder, not a link, owned by this user, that no group or other user can write. An error of kind `PermissionDenied` says which and why: `off (store_untrusted)`;
/// a file where a folder goes is any other error: `off (no_store)`.
pub(super) fn trusted(path: &Path) -> io::Result<()> {
    if let Err(e) = fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
    {
        if e.kind() != io::ErrorKind::AlreadyExists {
            return Err(e);
        }
    }
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() && !meta.file_type().is_symlink() {
        return Err(io::Error::other(format!("{} is no folder", path.display())));
    }
    let why = if meta.file_type().is_symlink() {
        "a link"
    } else if meta.uid() != crate::buildcache::this_uid() {
        "owned by another user"
    } else if meta.mode() & 0o022 != 0 {
        "writable by its group or others"
    } else {
        return Ok(());
    };
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "{} is {why}, so the app store is not trusted",
            path.display()
        ),
    ))
}

/// Whether a read that failed with `e` may succeed if tried again: no verdict on the file.
fn may_pass(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::Interrupted
        || matches!(
            e.raw_os_error(),
            Some(
                libc::EIO
                    | libc::EINTR
                    | libc::EMFILE
                    | libc::ENFILE
                    | libc::EAGAIN
                    | libc::ENOMEM
                    | libc::ENOBUFS
            )
        )
}

/// The newest of these heads, and of those recorded in one millisecond the one of the greatest key: the answer is
/// the same in whatever order a folder lists its records.
fn newest(heads: impl Iterator<Item = Head>) -> Option<Head> {
    heads.max_by(|a, b| (a.at_unix_ms, &a.key).cmp(&(b.at_unix_ms, &b.key)))
}

/// The SHA-256 and length of a file, read in pieces: a product's binary is hundreds of megabytes.
pub(super) fn hash_file(path: &Path) -> io::Result<(String, u64)> {
    read::hash(read::open(path, u64::MAX)?)
}

/// A pack's input list as a blob's bytes: `<kind>\t<id>\t<path>\n` per row, the path last since it alone may hold a
/// tab. What `parse_inputs` reads back.
pub(super) fn inputs_bytes(rows: &[Row]) -> Vec<u8> {
    rows.iter()
        .flat_map(|r| format!("{}\t{}\t{}\n", r.mode.kind(), r.id, r.path).into_bytes())
        .collect()
}

#[cfg(test)]
mod tests;
