//! The folders React Native's codegen writes in, an iOS folder's `build/generated`, before and after a build.
//! On Node 24 and 26 codegen's copy (`fs.cpSync` with `preserveTimestamps`) gives every folder it copies
//! into its temporary twin's modification time, to the millisecond, and writes no file (React
//! Native 0.89.0, Node 26.15.1, 24.24.0 and 26.13.0; none on 22.21.1), so a new time alone says
//! nothing there. The lookup lists the whole folder (`Listing::of`) and the record lists it again: only when every
//! file, link and folder is the one it was are its folders' new times excused, and of those only a time that was set
//! (`excused`). Anything else there leaves every folder to its times, as any folder on the way to a learned input alone
//! is: the names no question of the record's reaches (a source a script phase rewrote, a header deleted once it was
//! compiled) show in those alone.

use super::since::{changed, modified, Identity};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The most entries one listing holds, about 170 times the 96 files in 21 folders of the Reanimated example's
/// `build/generated`.
const MAX: usize = 20_000;

/// What one entry is: a file or a link with its size and two times, a folder with none, since codegen sets those.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Held(Identity, Option<(u64, SystemTime, SystemTime)>);

/// Everything under one folder codegen writes in, and the modification time of each folder there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Listing {
    top: PathBuf,
    held: BTreeMap<PathBuf, Held>,
    dated: HashMap<PathBuf, SystemTime>,
}

impl Listing {
    /// What is under `top` (absolute, itself left out), one `lstat` each, no link followed. `None` when a part of it
    /// cannot be read or it holds more than `MAX`: its folders are then asked by their times.
    pub(super) fn of(top: &Path) -> Option<Listing> {
        Listing::within(top, MAX)
    }

    fn within(top: &Path, max: usize) -> Option<Listing> {
        let (mut held, mut dated) = (BTreeMap::new(), HashMap::new());
        let mut todo = vec![top.to_path_buf()];
        while let Some(folder) = todo.pop() {
            for entry in fs::read_dir(&folder).ok()? {
                let entry = entry.ok()?;
                // Of the entry itself, no link followed.
                let meta = entry.metadata().ok()?;
                let stamp = (!meta.is_dir()).then(|| (meta.len(), modified(&meta), changed(&meta)));
                if meta.is_dir() {
                    dated.insert(entry.path(), modified(&meta));
                    todo.push(entry.path());
                }
                held.insert(entry.path(), Held(Identity::of(&meta, None), stamp));
                if held.len() > max {
                    return None;
                }
            }
        }
        let top = top.to_path_buf();
        Some(Listing { top, held, dated })
    }

    /// The folders' modification times from the lookup, when all that is there now is what was there then.
    pub(super) fn unmoved(&self) -> Option<&HashMap<PathBuf, SystemTime>> {
        let now = Listing::of(&self.top)?;
        (now.held == self.held).then_some(&self.dated)
    }
}

/// Whether the times of a folder of an unmoved listing, `before` its modification time at the lookup, were set and
/// nothing else: its change time is another than its modification time, which is another than the lookup's. A child
/// added or removed moves the two to one value, and a folder renamed away and back keeps its modification time.
pub(super) fn excused(meta: &fs::Metadata, before: SystemTime) -> bool {
    changed(meta) != modified(meta) && modified(meta) != before
}

#[cfg(test)]
mod tests;
