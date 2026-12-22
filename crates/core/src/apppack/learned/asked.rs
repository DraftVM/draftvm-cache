//! What a record asks of each file the build read, once the last is read: whether it changed since the build's start
//! (`since.rs`), and, for an installed file whose own times alone moved, whether it holds the bytes it held before
//! the build: then it is kept by that hash instead of its times.

use super::{Caps, Learned, Learnt, Rewritten, Since, Written};
use std::path::{Path, PathBuf};

/// A file the build read, to be asked about once the last is read: its absolute path, its name, and whether it is
/// installed.
pub(super) type Read = (PathBuf, String, bool);

/// What the record asked of the files the build read.
pub(super) struct Asked {
    /// The first reason not to record.
    pub refused: Option<String>,
    /// The installed files whose own times moved, in the order read.
    pub moved: Vec<String>,
    /// Those of them that hold the bytes they held before the build, with that hash.
    pub same: Vec<(String, String)>,
}

/// Whether each file `read` names (absolute, its name, installed or not) changed since the start: an installed file
/// whose own times alone moved is kept by its hash when it holds the bytes it held before the build.
pub(super) fn ask(since: &mut Since, read: &[Read], rewritten: &Rewritten, root: &Path) -> Asked {
    let mut asked = Asked {
        refused: None,
        moved: Vec::new(),
        same: Vec::new(),
    };
    for (file, name, installed) in read {
        let refused = match since.written(file) {
            None => None,
            Some(Written::Itself) if *installed => {
                asked.moved.push(name.clone());
                match rewritten.same(root, name) {
                    Some(sha256) => {
                        asked.same.push((name.clone(), sha256));
                        None
                    }
                    None => Some(Written::Itself.why(name)),
                }
            }
            Some(written) => Some(written.why(name)),
        };
        if asked.refused.is_none() {
            asked.refused = refused;
        }
    }
    asked
}

/// The installed files in `same` moved from the list checked by times to the one checked by hash, within `caps`.
pub(super) fn keep_by_hash(
    learnt: &mut Learnt,
    mut bytes: u64,
    same: Vec<(String, String)>,
    caps: &Caps,
) -> Result<(), String> {
    for (path, sha256) in same {
        if let Some(at) = learnt.installed.iter().position(|i| i.path == path) {
            bytes += learnt.installed.remove(at).stamp.bytes;
            learnt.hashed.push(Learned::Workspace { path, sha256 });
        }
    }
    caps.hold(learnt.hashed.len(), bytes, learnt.installed.len())
}

#[cfg(test)]
mod tests;
