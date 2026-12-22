//! Verifying the store after start: `open` lists names only; a blob is hashed when a `GetValue` names it, at its
//! first `Load` or by the sweep, and a value is checked whole where it is read. A bad blob leaves the index at once,
//! so no read serves it; `finish` deletes bad blobs and torn values with what names them, off the RPC, in batches.

use super::{
    hashes_to, hex, named, pause, read_if_present, remove_if_present, whole, Dropped, Id, Store,
    BAD_HASH, BLOBS, KEYS, NAMES_BAD_BLOB, TORN,
};
use crate::lock;
use std::collections::BTreeSet;
use std::io;
use std::path::Path;

/// What a checked read found: the bytes when whole and verified, and what `finish` is to delete: the bad blobs it took
/// out of the index, the keys whose values it found torn.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Checked {
    pub found: Option<Vec<u8>>,
    pub bad: Vec<Id>,
    pub torn: Vec<Vec<u8>>,
}

/// What a sweep hashed, deleted and could not read, for the service's line when it ends.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Swept {
    pub(crate) blobs: u64,
    pub(crate) bytes: u64,
    pub(crate) dropped: Vec<Dropped>,
    /// Each blob it could not read or delete, as `<path>: <error>`; each is tried again at its first `Load`.
    pub(crate) failed: Vec<String>,
}

impl Store {
    /// A held blob's bytes, hashed first when they are not yet since start. A blob that fails, or whose file is gone,
    /// is looked at again under `replacing` (a Save may be landing its right bytes), then leaves the index; a bad one
    /// comes back in `bad`.
    pub(crate) fn load_checked(&self, id: &Id) -> io::Result<Checked> {
        let unverified = {
            let st = lock(&self.state);
            if !st.index.blobs.contains_key(id) {
                return Ok(Checked::default());
            }
            st.unverified.contains(id)
        };
        self.pauses.at(pause::LOAD_CHECKED);
        // A checked blob's file is never replaced, so bytes read after the check are good; unchecked ones are hashed.
        let path = self.dir.join(BLOBS).join(hex(id));
        if let Some(bytes) = read_if_present(&path)? {
            if !unverified || hashes_to(&bytes, id) {
                lock(&self.state).unverified.remove(id);
                return Ok(found(bytes));
            }
        }
        self.pauses.at(pause::LOAD_FAILED);
        let _replacing = lock(&self.replacing);
        match read_if_present(&path)? {
            Some(bytes) if hashes_to(&bytes, id) => {
                lock(&self.state).unverified.remove(id);
                Ok(found(bytes))
            }
            Some(_) => {
                self.forget(id);
                Ok(Checked {
                    bad: vec![*id],
                    ..Checked::default()
                })
            }
            None => {
                self.pauses.at(pause::LOAD_GONE);
                self.forget_if_gone(id, &path);
                Ok(Checked::default())
            }
        }
    }

    /// A held key's value, so a hit is never followed by a `Load` that fails: a torn value misses and comes back in
    /// `torn`; the unverified blobs a value names are hashed; a value naming a blob not held (found bad, or gone from
    /// disk since its put) is not served, and that key stays: a hit again once the blob is saved, unless a put of the
    /// key with other bytes replaces it first (`Store::put`).
    pub(crate) fn get_value_checked(&self, key: &[u8]) -> io::Result<Checked> {
        let Some(value) = self.get_value(key)? else {
            return Ok(Checked::default());
        };
        if !whole(&value) {
            return Ok(Checked {
                torn: vec![key.to_vec()],
                ..Checked::default()
            });
        }
        let ids = named(&value);
        let unverified: Vec<Id> = {
            let st = lock(&self.state);
            ids.iter()
                .filter(|id| st.unverified.contains(*id))
                .copied()
                .collect()
        };
        let mut bad = Vec::new();
        for id in unverified {
            bad.extend(self.load_checked(&id)?.bad);
        }
        let served = self.holds_all(&ids);
        Ok(Checked {
            found: served.then_some(value),
            bad,
            ..Checked::default()
        })
    }

    /// Hashes every blob `open` listed and no read hashed since, then deletes the bad ones in one `finish`; the
    /// service runs it once after start at background QoS, so the first answer never waits for the store. Twice ends
    /// the same.
    pub(crate) fn sweep(&self) -> Swept {
        let ids: Vec<Id> = lock(&self.state).unverified.iter().copied().collect();
        let mut out = Swept::default();
        let mut bad = BTreeSet::new();
        for id in ids {
            match self.load_checked(&id) {
                Ok(c) => {
                    if let Some(b) = c.found {
                        out.blobs += 1;
                        out.bytes += b.len() as u64;
                    }
                    bad.extend(c.bad);
                }
                Err(e) => out.failed.push(format!(
                    "{}: {e}",
                    self.dir.join(BLOBS).join(hex(&id)).display()
                )),
            }
        }
        match self.finish(&bad, &BTreeSet::new()) {
            Ok(d) => out.dropped = d,
            Err(e) => out
                .failed
                .push(format!("deleting {} bad blobs: {e}", bad.len())),
        }
        out
    }

    /// The held blobs not hashed since start, for `Stats`: 0 once the sweep has hashed them all.
    pub(crate) fn unverified(&self) -> usize {
        lock(&self.state).unverified.len()
    }

    /// Deletes the bad blobs `ids` with every key naming them and the torn values `torn`,
    /// keys before blobs (the reaper's order, so a cut leaves a blob the next start finds bad again, never a key naming
    /// nothing). The scan of every value file runs first, outside `replacing`; under it each file is
    /// read again, so a blob a Save has landed right since, or a value a put has replaced, is kept. Twice ends the same.
    pub(crate) fn finish(
        &self,
        ids: &BTreeSet<Id>,
        torn: &BTreeSet<Vec<u8>>,
    ) -> io::Result<Vec<Dropped>> {
        if ids.is_empty() && torn.is_empty() {
            return Ok(Vec::new());
        }
        let naming = if ids.is_empty() {
            Vec::new()
        } else {
            self.keys_naming(ids)?
        };
        self.pauses.at(pause::FINISH_SCANNED);
        let mut dropped = Vec::new();
        for id in ids {
            let path = self.dir.join(BLOBS).join(hex(id));
            let _replacing = lock(&self.replacing);
            if !read_if_present(&path)?.is_some_and(|b| !hashes_to(&b, id)) {
                continue; // right bytes again, or gone (evicted, or finished already)
            }
            for k in naming.iter().filter(|k| k.ids.contains(id)) {
                if self.drop_naming(k, &BTreeSet::from([*id]))? {
                    dropped.push(Dropped {
                        path: k.path.clone(),
                        reason: NAMES_BAD_BLOB,
                    });
                }
            }
            remove_if_present(&path)?;
            dropped.push(Dropped {
                path,
                reason: BAD_HASH,
            });
        }
        for key in torn {
            let path = self.dir.join(KEYS).join(hex(key));
            let _replacing = lock(&self.replacing);
            if !read_if_present(&path)?.is_some_and(|v| !whole(&v)) {
                continue; // a put replaced it, or it is gone
            }
            if self.drop_key(key, &path)? {
                dropped.push(Dropped { path, reason: TORN });
            }
        }
        Ok(dropped)
    }

    /// Takes a blob out of the index and the unverified set in one write, so no read serves it and the next Save lands
    /// it.
    fn forget(&self, id: &Id) {
        let mut st = lock(&self.state);
        st.index.blobs.remove(id);
        st.unverified.remove(id);
    }

    /// `forget` for a blob whose file was found gone, only while it still is, checked under the state lock: a Save
    /// lands a new file without `replacing`, then indexes it, so a file there now is the Save's, whose index entry
    /// this must not undo.
    fn forget_if_gone(&self, id: &Id, path: &Path) {
        let mut st = lock(&self.state);
        if !path.exists() {
            st.index.blobs.remove(id);
            st.unverified.remove(id);
        }
    }
}

fn found(bytes: Vec<u8>) -> Checked {
    Checked {
        found: Some(bytes),
        ..Checked::default()
    }
}
