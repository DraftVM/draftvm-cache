//! The files whose times moved during a kept tree's last builds, so the next build can tell a file rewritten with the
//! same bytes (a dependency's script phase that writes its header again on every build, a file changed and changed
//! back) from one that changed: The list is `<kept tree>/draftvm-read-changed`, an `apppack::kept_list`, written
//! after a cached build that passed, on its first run or on the run once more after an error (`recover.rs`); each
//! listed file is hashed just before the next build (`Before::take`, under the kept tree's lock, as `run_packed`
//! holds it), and a file whose times moved during that build and that holds the same bytes after it is no change
//! (`Before::same`).
//!
//! A file under the checkout is listed by its path from the checkout's root, and hashed under the root of the build
//! that reads the list; a file outside it by its absolute path. The root is the one the pack's lookup found (git's top
//! level, `AppPacks::before_build`), else the container's folder. Every clone of a repo in a lane builds in one kept
//! tree (the app key names the repo, not its path), so a file at the same place in each costs one more run on the kept
//! tree's first build only, whichever checkout builds next. The list keeps the lines of earlier builds after this
//! build's, up to `FILES_MAX` (64: `kept_list::FILES_MAX` says why): a file outside the checkout, one only some
//! checkouts hold, or, with no lookup, one outside the container's folder (a repo's `node_modules/` beside `ios/`) is
//! then still listed when two checkouts build in turn.
//!
//! The list is advice, never trust: it only makes a file eligible for the comparison of two hashes this process takes.
//! One that is missing, a link, no regular file, over its bound, or with a line that is neither an absolute path nor a
//! path of names is no list. Its cost: at most `FILES_MAX` hashes of at most `FILE_MAX` bytes before each cached build,
//! and as many after one.

use crate::apppack::kept_list::{self, FILES_MAX};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// The list's name in the kept tree, beside the build's log.
pub(in crate::build) const LIST: &str = "draftvm-read-changed";

/// The list as a build found it just before it ran, and the hashes of the listed files that could be hashed.
#[derive(Debug, Default)]
pub(in crate::build) struct Before {
    /// The checkout's root, canonical: a listed path of names is a file under it, and a moved file under it is listed
    /// from it.
    root: PathBuf,
    /// The lines as listed.
    listed: Vec<String>,
    /// By absolute path.
    hashes: BTreeMap<PathBuf, String>,
}

impl Before {
    /// The kept tree at `derived_data`'s list, each file hashed now, a path of names under the checkout's root
    /// `checkout`; one that cannot be hashed (gone, no regular file, over `FILE_MAX`) is left out, so its change
    /// counts.
    pub(in crate::build) fn take(derived_data: &Path, checkout: &Path) -> Before {
        let root = fs::canonicalize(checkout).unwrap_or_else(|_| checkout.to_path_buf());
        let line_ok = |l: &str| l.starts_with('/') || kept_list::relative(l);
        let listed = kept_list::listed(&derived_data.join(LIST), line_ok);
        let hashes = listed
            .iter()
            .map(|l| root.join(l))
            .filter_map(|f| Some((hash(&f)?, f)))
            .map(|(sha256, f)| (f, sha256))
            .collect();
        Before {
            root,
            listed,
            hashes,
        }
    }

    /// Whether `file` holds now the bytes it held before the build.
    pub(in crate::build) fn same(&self, file: &Path) -> bool {
        self.hashes
            .get(file)
            .is_some_and(|before| hash(file).as_ref() == Some(before))
    }

    /// Replaces the kept tree's list with `moved`, the files whose times moved during this build, then the files
    /// listed before that are not among them, up to `FILES_MAX`; none leaves no list. Each file once, told by where it
    /// is (a line listed by its absolute path is the file its path from the root names), and written by its path from
    /// the root when under it. A path holding a line break is left out: it would read back as other lines.
    pub(in crate::build) fn list(&self, derived_data: &Path, moved: &[PathBuf]) {
        let earlier = self.listed.iter().map(|l| self.root.join(l));
        let mut seen = BTreeSet::new();
        let lines: Vec<String> = moved
            .iter()
            .cloned()
            .chain(earlier)
            .filter(|f| seen.insert(f.clone()))
            .filter_map(|f| {
                Some(
                    f.strip_prefix(&self.root)
                        .unwrap_or(&f)
                        .to_str()?
                        .to_string(),
                )
            })
            .filter(|l| !l.contains(['\n', '\r']))
            .take(FILES_MAX)
            .collect();
        kept_list::write(derived_data, LIST, &lines);
    }
}

/// The SHA-256 of what `file` leads to, a regular file of at most `FILE_MAX` bytes (`kept_list::hash`): a header the
/// build reads through a link (CocoaPods' public headers, pnpm's `node_modules`) is hashed where it is.
fn hash(file: &Path) -> Option<String> {
    kept_list::hash(&fs::canonicalize(file).ok()?)
}

#[cfg(test)]
mod tests;
