//! Installed files a build rewrites with the same bytes. A dependency's script phase can write a small header under
//! `node_modules/` on every build, with the same bytes, and the build then reads it: its times move during every
//! build, so the change-time rule refused every record and such an app was never packed. Seen on a real React Native
//! app with a maps library; CocoaPods' first build after an install rewrites pods' headers the same way, once.
//!
//! A build that is refused for installed files whose own times moved leaves their paths in its kept tree (`LIST`).
//! The next build of that tree hashes each listed file just before xcodebuild starts (`Rewritten::before`, under the
//! kept tree's lock), and `record` hashes it again: the same bytes before and after the build are the bytes it read,
//! and the file is kept by that hash, which a lookup checks, since its times move on every build. Other bytes, a file
//! not listed, or one that cannot be hashed (gone, a link, no regular file, over `kept_list::FILE_MAX`) are refused as
//! before, and the files whose times moved make the next list. So such an app is packed from its second build.
//!
//! The list is a `kept_list`: advice, never trust. One that is missing, over its bound, not a regular file of ours or
//! not every line a relative path reads as no list. Each listed file is hashed twice a build and once a lookup. It is
//! per kept tree, not per key: the files are the tree's builds' (every key of the app runs the same script phases, and
//! a native edit is a new key), and one build at a time holds the tree, so the list is read before a build and written
//! at its record with no other writer.

use super::kept_list::{self, FILES_MAX};
use std::collections::BTreeMap;
use std::path::Path;

/// The list's name in the kept tree, beside the build's log.
pub(in crate::apppack) const LIST: &str = "draftvm-rewritten";

/// The listed files' hashes taken before a build, by path under the checkout.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::apppack) struct Rewritten(BTreeMap<String, String>);

impl Rewritten {
    /// The files the kept tree at `derived_data` lists, each hashed under the checkout `root` now; a file that
    /// cannot be hashed is left out, so its change is refused as before.
    pub(in crate::apppack) fn before(derived_data: &Path, root: &Path) -> Rewritten {
        let hashed = listed(derived_data)
            .into_iter()
            .filter_map(|rel| Some((kept_list::hash(&root.join(&rel))?, rel)))
            .map(|(sha256, rel)| (rel, sha256));
        Rewritten(hashed.collect())
    }

    /// The hash of `rel` under `root` when it is listed and holds now the bytes it held before the build.
    pub(in crate::apppack) fn same(&self, root: &Path, rel: &str) -> Option<String> {
        let before = self.0.get(rel)?;
        kept_list::hash(&root.join(rel)).filter(|now| now == before)
    }
}

/// The paths the kept tree lists: none unless every line is a relative path and there are at most `FILES_MAX`.
pub(in crate::apppack) fn listed(derived_data: &Path) -> Vec<String> {
    kept_list::listed(&derived_data.join(LIST), kept_list::relative)
}

/// Writes the list of the installed files whose times moved during this build, replacing the last; none, or more
/// than `FILES_MAX` (a build that rewrites more is refused as before), leaves no list.
pub(in crate::apppack) fn write(derived_data: &Path, moved: &[String]) {
    let lines: &[String] = if moved.len() > FILES_MAX { &[] } else { moved };
    kept_list::write(derived_data, LIST, lines);
}
