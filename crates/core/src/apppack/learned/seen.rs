//! A checkout's hashes of its installed files, kept in the store by the checkout's path (`apps/v1/seen/<sha256 of the
//! path>`), each with the stamp the file had while it was read, so a checkout reads each file once. A later lookup or
//! record takes a kept hash only for a file whose stamp is still that one: the trust the stamp check already gives a
//! file whose times are the record's (one more stat, no read), and what moves no time (a write through a shared
//! `mmap` with no `msync`) is missed by both. A stamp that cannot tell two writes in one second apart (both times on
//! a whole second, as a volume of whole-second times gives) is kept only once it is two seconds old (`keepable`): a
//! later write in its second would leave it as it was.
use super::during::THREADS;
use super::installed::{installed_bytes, parse_installed, Installed, Stamp};
use crate::apppack::store::read;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The most bytes a list may hold, read or written: about 180,000 rows of the bare React Native app's 185 bytes, for
/// a build that may read 100,000 (`CAPS.installed`). A list past it keeps only what this process asked.
const LIST_MAX: usize = 32 << 20;
/// The most checkouts' lists the store keeps; past it the least recently written go.
const LISTS_MAX: usize = 64;
/// How old a stamp on a whole second must be before its hash is kept: past one second, so no write in its second is
/// still to come, with a second's margin for a clock read a tick behind the file system's.
const SETTLED: Duration = Duration::from_secs(2);

/// One checkout's hashes, read from the store when first asked and written back when this process hashed a file.
pub(in crate::apppack) struct Seen {
    /// The store's folders of lists and of files on their way, or none in a test: every file read, nothing kept.
    dirs: Option<(PathBuf, PathBuf)>,
    /// The list's name: the SHA-256 of the checkout's path.
    name: String,
    rows: Option<BTreeMap<String, (Stamp, String)>>,
    /// The files this process asked about, all a list past `LIST_MAX` keeps.
    asked: BTreeSet<String>,
    /// Whether this process kept a hash the list does not hold, so `save` writes.
    added: bool,
}

impl Seen {
    /// The hashes of the checkout at `root`, kept in `dir`, written through `tmp` (the store's, which its reaper
    /// sweeps of what a killed build left).
    pub(in crate::apppack) fn of(dir: &Path, tmp: &Path, root: &Path) -> Seen {
        let name = format!("{:x}", Sha256::digest(root.as_os_str().as_encoded_bytes()));
        Seen {
            dirs: Some((dir.to_path_buf(), tmp.to_path_buf())),
            name,
            rows: None,
            asked: BTreeSet::new(),
            added: false,
        }
    }

    /// No list: every file asked is read.
    #[cfg(test)]
    pub(in crate::apppack) fn none() -> Seen {
        Seen {
            dirs: None,
            name: String::new(),
            rows: Some(BTreeMap::new()),
            asked: BTreeSet::new(),
            added: false,
        }
    }

    fn rows(&mut self) -> &mut BTreeMap<String, (Stamp, String)> {
        let (dirs, name) = (&self.dirs, &self.name);
        self.rows.get_or_insert_with(|| {
            // A list that is gone or does not read is no list: its files are read again.
            let listed = dirs
                .as_ref()
                .and_then(|(dir, _)| read::read(&dir.join(name), LIST_MAX as u64).ok())
                .and_then(|bytes| parse_installed(&bytes))
                .unwrap_or_default();
            listed
                .into_iter()
                .map(|i| (i.path, (i.stamp, i.sha256)))
                .collect()
        })
    }

    /// The SHA-256 of each file of `asked` (its path under `root`, its stamp now), in order: the kept hash for that
    /// path and stamp, else the bytes read through its links (`hash_all`); none for a file that cannot be
    /// read as a regular file, or whose stamp once read is not `asked`'s.
    pub(in crate::apppack) fn hashes(
        &mut self,
        root: &Path,
        asked: &[(&str, Stamp)],
    ) -> Vec<Option<String>> {
        // A lookup in the checkout that recorded the pack asks nothing: its list is not read.
        if asked.is_empty() {
            return Vec::new();
        }
        self.asked.extend(asked.iter().map(|(p, _)| p.to_string()));
        let rows = self.rows();
        let mut out: Vec<Option<String>> = asked
            .iter()
            .map(|(path, stamp)| match rows.get(*path) {
                Some((kept, sha256)) if kept == stamp => Some(sha256.clone()),
                _ => None,
            })
            .collect();
        let todo: Vec<(usize, PathBuf, Stamp)> = asked
            .iter()
            .enumerate()
            .filter(|(at, _)| out[*at].is_none())
            .map(|(at, (path, stamp))| (at, root.join(path), *stamp))
            .collect();
        let began = SystemTime::now();
        let mut added = false;
        for (at, sha256) in hash_all(&todo) {
            let (path, stamp) = asked[at];
            // Untested here: APFS stamps carry nanoseconds, so no test on it makes a whole-second one; the stale hit this
            // holds back was replayed on an HFS+ image.
            if let Some(sha256) = sha256.as_ref().filter(|_| keepable(stamp, began)) {
                rows.insert(path.to_string(), (stamp, sha256.clone()));
                added = true;
            }
            out[at] = sha256;
        }
        self.added |= added;
        out
    }

    /// Writes the list back when this process kept a hash: whole or not at all, written in the store's `tmp/` and
    /// renamed over the last. Every build's process is a writer and none takes a lock, so of two at once the later
    /// rename wins and the other's rows are lost; a row lost or a list not written costs the next lookup a read of its
    /// files, never a wrong answer, and nothing logs it.
    pub(in crate::apppack) fn save(self) {
        self.save_within(LIST_MAX);
    }

    /// `save`, of a list of at most `max` bytes.
    fn save_within(mut self, max: usize) {
        let Some((dir, tmp)) = self.dirs.take().filter(|_| self.added) else {
            return;
        };
        let rows = self.rows.take().unwrap_or_default();
        let bytes = |rows: &BTreeMap<String, (Stamp, String)>| {
            let list: Vec<Installed> = rows
                .iter()
                .map(|(path, (stamp, sha256))| Installed {
                    path: path.clone(),
                    stamp: *stamp,
                    clone: None,
                    sha256: sha256.clone(),
                })
                .collect();
            installed_bytes(&list)
        };
        let mut text = bytes(&rows);
        if text.len() > max {
            let asked = std::mem::take(&mut self.asked);
            text = bytes(
                &rows
                    .into_iter()
                    .filter(|(p, _)| asked.contains(p))
                    .collect(),
            );
        }
        if text.len() > max {
            return;
        }
        let tmp = tmp.join(format!("seen-{}-{}", self.name, std::process::id()));
        if fs::write(&tmp, text)
            .and_then(|()| fs::rename(&tmp, dir.join(&self.name)))
            .is_err()
        {
            let _ = fs::remove_file(&tmp);
        }
        prune(&dir);
    }
}

/// Whether a hash read at `began` may be kept for `stamp`: unless both its times are on a whole second, which on a
/// volume of whole-second times a later write in that second would leave as they are, and the later of them is under
/// `SETTLED` before `began`. APFS stamps in nanoseconds, so its stamps are kept at once.
pub(in crate::apppack) fn keepable(stamp: Stamp, began: SystemTime) -> bool {
    if stamp.nanos != 0 || stamp.changed_nanos != 0 {
        return true;
    }
    let latest = UNIX_EPOCH + Duration::from_secs(stamp.secs.max(stamp.changed_secs));
    latest + SETTLED < began
}

/// The SHA-256 of each file of `todo` (its place in the caller's list, its path, the stamp it must have), by up to
/// `THREADS` threads at once.
fn hash_all(todo: &[(usize, PathBuf, Stamp)]) -> Vec<(usize, Option<String>)> {
    let chunk = todo.len().div_ceil(THREADS).max(1);
    let in_part = |part: &[(usize, PathBuf, Stamp)]| -> Vec<(usize, Option<String>)> {
        part.iter()
            .map(|(at, path, stamp)| (*at, hash_at(path, *stamp)))
            .collect()
    };
    std::thread::scope(|s| {
        let parts: Vec<_> = todo
            .chunks(chunk)
            .map(|part| s.spawn(move || in_part(part)))
            .collect();
        // A thread that failed hashed nothing: its files read as unread, so changed.
        parts
            .into_iter()
            .flat_map(|part| part.join().unwrap_or_default())
            .collect()
    })
}

/// The SHA-256 of the file at `path`, read through its links, when its stamp on its own descriptor once the read is
/// done is `want`: another file put at the path, or one written while it was read, has another.
fn hash_at(path: &Path, want: Stamp) -> Option<String> {
    let file = read::open_followed(path, want.bytes).ok()?;
    let (sha256, _) = read::hash(&file).ok()?;
    let after = file.metadata().and_then(|m| Stamp::of(&m)).ok()?;
    (after == want).then_some(sha256)
}

/// Keeps at most `LISTS_MAX` lists in `dir`, the most recently written.
fn prune(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut lists: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if lists.len() <= LISTS_MAX {
        return;
    }
    lists.sort_unstable();
    for (_, path) in &lists[..lists.len() - LISTS_MAX] {
        // Gone already is the state wanted.
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests;
