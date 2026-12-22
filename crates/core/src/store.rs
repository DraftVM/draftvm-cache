//! The compilation-cache service's store: files only, under `store/<xcode build>/` on the cache root. Every blob and
//! value lands by a temporary file in `tmp/` and a hard link, which fails when the name exists, so an entry is absent
//! or complete and nothing is ever overwritten.
//! The in-memory index is rebuilt from the directory at start, from the names alone; each blob is hashed at its first
//! `Load` or by the sweep the service runs after start, and one that fails goes with every key naming it, so nothing
//! unverified is served. There is no database.

mod clone;
mod files;
mod held;
mod named;
pub(crate) mod namespace;
pub(crate) mod pause;
mod put;
mod reap;
mod rebuilt;
mod verify;

use crate::lock;
#[cfg(test)]
pub use clone::clone_supported;
#[cfg(test)]
pub(crate) use clone::CLONE_MIN;
pub(crate) use files::hex;
pub(crate) use files::{entries, hashes_to, read_if_present, remove_if_present, whole};
use files::{link_new, name_bytes, verified_blob};
pub(crate) use held::Held;
pub use named::named;
use pause::Pauses;
pub(crate) use reap::{oldest_first, Evicted};
pub(crate) use rebuilt::{
    lines, Dropped, Rebuilt, BAD_HASH, BAD_NAME, DROP_LINES, NAMES_BAD_BLOB, TORN,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
pub(crate) use verify::Checked;

/// A blob's id: the SHA-256 of its bytes, which is what `Save` answers and `Load` asks for.
pub(crate) type Id = [u8; 32];

/// The longest key whose hex name fits APFS's and ext4's 255-byte file name.
pub(crate) const MAX_KEY: usize = 127;

/// The store's folder on the cache root `root`, `store/<xcode build>/`, one per installed Xcode build. Every caller
/// joins it here, so the layout has one owner.
pub(crate) fn store_dir(root: &Path, xcode_build: &str) -> PathBuf {
    stores_dir(root).join(xcode_build)
}

/// `store/` on the cache root `root`, whose folders are its stores: one per Xcode build and Gradle's (`store_dir`).
pub(crate) fn stores_dir(root: &Path) -> PathBuf {
    root.join("store")
}

/// True when `dir` is a store a service opened: `Store::open` makes its `blobs/`, which nothing else makes.
pub(crate) fn opened(dir: &Path) -> bool {
    dir.join(BLOBS).is_dir()
}

pub(crate) const BLOBS: &str = "blobs";
pub(crate) const KEYS: &str = "keys";
const TMP: &str = "tmp";

/// What the store holds, as the directory says: each blob's size by id, and the keys.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Index {
    pub blobs: BTreeMap<Id, u64>,
    pub keys: BTreeSet<Vec<u8>>,
}

/// How `put_value` ended: a new value, the held one again, a different one dropped (first writer wins), or one refused
/// because a blob it names is not held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Put {
    New,
    Same,
    Dropped,
    /// A blob the value names left the index since its Save (the reaper evicted it, or it was found bad), or was
    /// never saved: kept, the value would name a blob nobody holds, so it goes, and the key's
    /// next miss compiles it again and puts it with its blobs.
    Refused,
}

/// A plain field rather than `cfg(test)`, so the tests run exactly the code the service runs.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy)]
pub(crate) enum Fault {
    /// The process dies after `after` bytes: the temporary file stays, nothing is linked, nothing is cleaned.
    Crash { after: usize },
    /// The volume fills after `after` bytes: the write fails with `ENOSPC` and the store's own error path runs.
    NoSpace { after: usize },
}

/// The error a planted `Fault::Crash` returns, recognised so the error path leaves the temporary file as a crash would.
#[derive(Debug)]
struct Crashed;

impl std::fmt::Display for Crashed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("planted crash")
    }
}

impl std::error::Error for Crashed {}

/// True for the error a planted `Fault::Crash` returns: a crash cleans nothing, so its error path leaves what it made.
fn crashed(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|r| r.is::<Crashed>())
}

/// The index and the blobs not hashed since start, under one lock, so "held, and checked?" is one read and taking a
/// blob out is one write.
#[derive(Default)]
struct State {
    /// Written after each landed file, read on every lookup, so a miss (the cold build's common answer) opens no file.
    index: Index,
    unverified: BTreeSet<Id>,
}

pub(crate) struct Store {
    dir: PathBuf,
    state: Mutex<State>,
    /// Held while a bad file, a blob or a torn value, or a value naming a blob not held, is replaced (a Save, a put)
    /// or deleted (`finish`), while a blob
    /// is found bad or gone (`load_checked`), while a Save that found its file at the name indexes it (`land_blob`),
    /// while the reaper deletes a file it took out of the index (`evict`), and while a refused put checks its blobs
    /// again and deletes its own value (`put`). Each reads the file or the index again under it, so nothing right or
    /// whole is deleted or overwritten. A Save that lands a new file never takes it, and the scans of every value file
    /// (`finish`, `evict`) run before it is taken. It is taken before `state`, never after.
    replacing: Mutex<()>,
    next_tmp: AtomicU64,
    fault: Mutex<Option<Fault>>,
    pauses: Pauses,
}

impl Store {
    /// Opens `store/<xcode build>/`, creating its directories, sweeping `tmp/`, and rebuilding the index from the
    /// names alone: each blob is listed by its file's size and left unverified for `load_checked` and `sweep`; a
    /// value is checked whole where it is read; a file with a name the store never writes, is deleted. It reads no file. Running it twice ends the same.
    pub(crate) fn open(dir: &Path) -> io::Result<(Store, Rebuilt)> {
        for sub in [BLOBS, KEYS, TMP] {
            fs::create_dir_all(dir.join(sub))?;
        }
        let mut rebuilt = Rebuilt::default();
        for path in entries(&dir.join(TMP))? {
            fs::remove_file(path)?;
            rebuilt.swept_tmp += 1;
        }
        let (mut index, mut unverified, mut bad) = (Index::default(), BTreeSet::new(), Vec::new());
        for path in entries(&dir.join(BLOBS))? {
            match name_bytes(&path).and_then(|b| Id::try_from(b).ok()) {
                Some(id) => {
                    index.blobs.insert(id, fs::metadata(&path)?.len());
                    unverified.insert(id);
                }
                None => bad.push(Dropped {
                    path,
                    reason: BAD_NAME,
                }),
            }
        }
        for path in entries(&dir.join(KEYS))? {
            match name_bytes(&path).filter(|k| k.len() <= MAX_KEY) {
                Some(key) => {
                    index.keys.insert(key);
                }
                None => bad.push(Dropped {
                    path,
                    reason: BAD_NAME,
                }),
            }
        }
        for d in bad {
            fs::remove_file(&d.path)?;
            rebuilt.dropped.push(d);
        }
        let store = Store {
            dir: dir.to_path_buf(),
            state: Mutex::new(State { index, unverified }),
            replacing: Mutex::new(()),
            next_tmp: AtomicU64::new(0),
            fault: Mutex::new(None),
            pauses: Pauses::default(),
        };
        Ok((store, rebuilt))
    }

    /// Stores a blob under the SHA-256 of its bytes and answers the id. A held id is a no-op: nothing is written.
    pub(crate) fn save(&self, blob: &[u8]) -> io::Result<Id> {
        let id: Id = Sha256::digest(blob).into();
        self.land_blob(&id, blob)?;
        Ok(id)
    }

    pub(crate) fn has_blob(&self, id: &Id) -> bool {
        lock(&self.state).index.blobs.contains_key(id)
    }

    /// `store/<xcode build>/`.
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    fn land_blob(&self, id: &Id, blob: &[u8]) -> io::Result<()> {
        self.land_blob_with(id, blob.len() as u64, &|dest| self.land(dest, blob))
    }

    /// Lands a blob of `len` bytes under `id`, `place` putting its file at a path (true when it made it, false when
    /// the path was there): by bytes through a temporary file (`land`), or a clone already hashed (`save_clone`).
    fn land_blob_with(
        &self,
        id: &Id,
        len: u64,
        place: &dyn Fn(&Path) -> io::Result<bool>,
    ) -> io::Result<()> {
        {
            let st = lock(&self.state);
            if st.index.blobs.contains_key(id) && !st.unverified.contains(id) {
                return Ok(());
            }
        }
        let dest = self.dir.join(BLOBS).join(hex(id));
        // A file already there that the index lacks, or that is not hashed since start: kept only when its bytes are
        // right, else replaced, under `replacing`. The keys naming the id stay either way: its bytes are right after.
        // `replacing` is held until the index has it, so an eviction that took the id out and has its file still to
        // delete sees it held again and keeps it (`evict`).
        let placed = place(&dest)?;
        let _replacing = (!placed).then(|| lock(&self.replacing));
        if !placed && verified_blob(&dest)?.is_none() {
            remove_if_present(&dest)?;
            place(&dest)?;
        }
        self.pauses.at(pause::SAVE_LANDED);
        let mut st = lock(&self.state);
        st.index.blobs.insert(*id, len);
        st.unverified.remove(id);
        Ok(())
    }

    /// A held blob's bytes, or None, for the tests: the service reads by `load_checked` and finishes what it finds bad.
    #[cfg(test)]
    pub(crate) fn load(&self, id: &Id) -> io::Result<Option<Vec<u8>>> {
        Ok(self.load_checked(id)?.found)
    }

    /// A held key's value bytes as on disk, or None, for the store's own reads and the tests; the service serves a
    /// value by `get_value_checked`.
    pub(crate) fn get_value(&self, key: &[u8]) -> io::Result<Option<Vec<u8>>> {
        if !lock(&self.state).index.keys.contains(key) {
            return Ok(None);
        }
        read_if_present(&self.dir.join(KEYS).join(hex(key)))
    }

    /// The bytes of every held blob, for the reaper.
    pub(crate) fn blob_bytes(&self) -> u64 {
        lock(&self.state).index.blobs.values().sum()
    }

    /// A copy of the index, as the tests and the start line read it.
    pub(crate) fn index(&self) -> Index {
        lock(&self.state).index.clone()
    }

    /// Plants a pause at `point` (`pause::*`), once (tests only).
    #[cfg(test)]
    pub(crate) fn plant_pause(&self, point: &'static str, hook: pause::Hook) {
        self.pauses.plant(point, hook);
    }

    /// Plants a failure in the next temporary-file write (tests only).
    #[cfg(test)]
    pub(crate) fn fail_next_write(&self, f: Fault) {
        *lock(&self.fault) = Some(f);
    }

    /// Writes `data` to a new temporary file and links it at `dest`. True when this call landed the file, false when
    /// `dest` already existed (another writer won; the bytes there are complete). The temporary file is always removed,
    /// except after a planted crash.
    fn land(&self, dest: &Path, data: &[u8]) -> io::Result<bool> {
        let tmp = self.tmp_path();
        if let Err(e) = self.write_new(&tmp, data) {
            if !crashed(&e) {
                let _ = fs::remove_file(&tmp); // the write's error is the one worth answering
            }
            return Err(e);
        }
        let linked = link_new(&tmp, dest);
        fs::remove_file(&tmp)?;
        linked
    }

    /// A new name in `tmp/`, this process's and never used before.
    fn tmp_path(&self) -> PathBuf {
        let n = self.next_tmp.fetch_add(1, Ordering::Relaxed);
        self.dir
            .join(TMP)
            .join(format!("{}-{n}", std::process::id()))
    }

    fn write_new(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
        match lock(&self.fault).take() {
            None => f.write_all(data),
            Some(Fault::Crash { after }) => {
                f.write_all(&data[..after.min(data.len())])?;
                Err(io::Error::other(Crashed))
            }
            Some(Fault::NoSpace { after }) => {
                f.write_all(&data[..after.min(data.len())])?;
                Err(io::Error::from_raw_os_error(libc::ENOSPC))
            }
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_age;
#[cfg(test)]
mod tests_evict;
#[cfg(test)]
mod tests_heal;
#[cfg(test)]
mod tests_put;
#[cfg(test)]
pub(crate) mod tests_races;
#[cfg(test)]
mod tests_verify;
