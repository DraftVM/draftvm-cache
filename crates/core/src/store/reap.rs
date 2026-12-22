//! The store's half of the reaper: the blobs by age, and the eviction itself. When to
//! reap is the service's (`service::reap`).

use super::{
    entries, hex, name_bytes, named, pause, read_if_present, remove_if_present, Id, Store, BLOBS,
    KEYS,
};
use crate::lock;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What one eviction deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Evicted {
    pub blobs: u64,
    pub bytes: u64,
    pub keys: u64,
}

impl Store {
    pub(crate) fn blobs_by_age(&self) -> io::Result<Vec<(Id, u64)>> {
        let held = lock(&self.state).index.blobs.clone();
        let mut aged: Vec<(SystemTime, Id, u64)> = Vec::with_capacity(held.len());
        for (id, size) in held {
            match fs::metadata(self.dir.join(BLOBS).join(hex(&id))) {
                Ok(m) => aged.push((m.modified()?, id, size)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        aged.sort();
        Ok(aged.into_iter().map(|(_, id, size)| (id, size)).collect())
    }

    /// Deletes every key whose value names one of `ids`, then the blobs: no value is left
    /// naming a deleted blob, and a cut in between leaves only blobs no key names. The blobs leave the index first, so
    /// from then on a lookup answers not found and a put naming one is refused (`put`), and a value put before is one
    /// the scan reads; a blob a Save indexes again meanwhile is kept. An error part way puts back each blob whose file
    /// is still the one taken, unverified, so the index says what the directory holds without a restart.
    pub(crate) fn evict(&self, ids: &BTreeSet<Id>) -> io::Result<Evicted> {
        let taken: Vec<(Id, u64)> = {
            let mut st = lock(&self.state);
            ids.iter()
                .filter_map(|id| {
                    st.unverified.remove(id);
                    st.index.blobs.remove(id).map(|size| (*id, size))
                })
                .collect()
        };
        // Each file as it left the index, outside the state lock every lookup takes: only that file is deleted below.
        let taken: Vec<Taken> = taken
            .into_iter()
            .map(|(id, size)| Taken {
                id,
                size,
                file: FileId::of(&self.dir.join(BLOBS).join(hex(&id))),
            })
            .collect();
        self.pauses.at(pause::EVICT_UNINDEXED);
        self.evict_taken(&taken).map_err(|e| {
            let back = self.put_back(&taken);
            io::Error::new(e.kind(), format!("{e}; {back} blobs put back, unverified"))
        })
    }

    /// `evict` once its blobs are out of the index: the keys naming them with their entries, then the files.
    fn evict_taken(&self, taken: &[Taken]) -> io::Result<Evicted> {
        let mut out = Evicted::default();
        if taken.is_empty() {
            return Ok(out);
        }
        let ids: BTreeSet<Id> = taken.iter().map(|t| t.id).collect();
        let naming = self.keys_naming(&ids)?;
        self.pauses.at(pause::EVICT_SCANNED);
        for k in naming {
            let dropped = {
                let _replacing = lock(&self.replacing);
                self.drop_naming(&k, &ids)?
            };
            if dropped {
                self.pauses.at(pause::EVICT_KEY_DROPPED);
                out.keys += 1;
            }
        }
        for t in taken {
            let path = self.dir.join(BLOBS).join(hex(&t.id));
            // Only the file taken out of the index goes. One a Save found and indexed again stays: `land_blob` holds
            // `replacing` until its index entry is in. One gone since is left, and so is another file at the name: a
            // Save's new one, landed after a `finish` deleted the bad bytes, which the Save is about to index.
            let _replacing = lock(&self.replacing);
            if self.has_blob(&t.id) || FileId::of(&path) != t.file {
                continue;
            }
            if remove_if_present(&path)? {
                out.blobs += 1;
                out.bytes += t.size;
            }
        }
        Ok(out)
    }

    /// Indexes again each taken blob whose file is still the one taken, unverified, so it is hashed before it is
    /// served; one a Save indexed meanwhile keeps its entry. Under `replacing`, as the eviction's deletes are. Answers
    /// how many went back.
    fn put_back(&self, taken: &[Taken]) -> usize {
        let _replacing = lock(&self.replacing);
        let mut back = 0;
        for t in taken {
            if t.file.is_some() && FileId::of(&self.dir.join(BLOBS).join(hex(&t.id))) == t.file {
                let mut st = lock(&self.state);
                if st.index.blobs.insert(t.id, t.size).is_none() {
                    st.unverified.insert(t.id);
                    back += 1;
                }
            }
        }
        back
    }
}

/// A blob an eviction took out of the index: its id, its size, and its file as it was then (None: gone already).
#[derive(Debug, Clone, Copy)]
struct Taken {
    id: Id,
    size: u64,
    file: Option<FileId>,
}

/// A file's identity, its device and inode: under `replacing` an eviction deletes only the file it took out of the
/// index. APFS numbers each new file from its volume's next-object counter (Apple File System Reference,
/// `apfs_superblock_t.apfs_next_obj_id`), so a number names one file short of 2^64 of them; a file system that
/// reuses a freed number at once (ext4) would take a Save's new file for the one taken, so its change time counts too.
/// `rename` and `link` move that time on a file still in place: an eviction then leaves the file, which the next listing
/// of the store finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileId {
    dev: u64,
    ino: u64,
    #[cfg(not(target_os = "macos"))]
    changed: (i64, i64),
}

impl FileId {
    /// The file at `path`, or None when it is gone or unreadable (an eviction then leaves it).
    fn of(path: &Path) -> Option<FileId> {
        fs::symlink_metadata(path).ok().map(|m| FileId {
            dev: m.dev(),
            ino: m.ino(),
            #[cfg(not(target_os = "macos"))]
            changed: (m.ctime(), m.ctime_nsec()),
        })
    }
}

/// A key whose value names some of the ids asked about, as `keys_naming` found it.
pub(super) struct Naming {
    pub key: Vec<u8>,
    pub path: PathBuf,
    /// Which of the ids asked about its value names.
    pub ids: BTreeSet<Id>,
}

impl Store {
    /// Every key whose value names one of `ids`. It reads every value file and changes nothing, so `finish` runs it
    /// outside `replacing`.
    pub(super) fn keys_naming(&self, ids: &BTreeSet<Id>) -> io::Result<Vec<Naming>> {
        let mut out = Vec::new();
        for path in entries(&self.dir.join(KEYS))? {
            let (Some(key), Some(value)) = (name_bytes(&path), read_if_present(&path)?) else {
                continue;
            };
            let hit: BTreeSet<Id> = named(&value).intersection(ids).copied().collect();
            if !hit.is_empty() {
                out.push(Naming {
                    key,
                    path,
                    ids: hit,
                });
            }
        }
        Ok(out)
    }

    /// Deletes a key, out of the index before its file goes: true when this call deleted the file.
    pub(super) fn drop_key(&self, key: &[u8], path: &Path) -> io::Result<bool> {
        lock(&self.state).index.keys.remove(key);
        remove_if_present(path)
    }

    /// Drops a key a scan found, only if its value, read again now, still names one of `ids`: a whole value a put
    /// landed over a torn one since the scan names other blobs and stays. The caller holds `replacing`, which such a
    /// put takes. True when this call deleted the key's file.
    pub(super) fn drop_naming(&self, k: &Naming, ids: &BTreeSet<Id>) -> io::Result<bool> {
        let names = read_if_present(&k.path)?.is_some_and(|v| !named(&v).is_disjoint(ids));
        Ok(names && self.drop_key(&k.key, &k.path)?)
    }
}

/// The blobs to evict from `by_age` (oldest first), until the `held` bytes fall to `to`.
pub(crate) fn oldest_first(by_age: &[(Id, u64)], held: u64, to: u64) -> BTreeSet<Id> {
    let mut left = held;
    by_age
        .iter()
        .take_while(|(_, size)| {
            let go = left > to;
            left = left.saturating_sub(*size);
            go
        })
        .map(|(id, _)| *id)
        .collect()
}
