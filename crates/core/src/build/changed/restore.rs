//! Before a build of a kept tree, cached or not: the files its last build read that were put back since with an older
//! time get a new one, and each build keeps its start for the next one's question (`mark_start`).

use super::super::recover::{checkout_of, with_roots};
use super::super::BuildRequest;
use super::{and_more, touch};
use crate::apppack::{restored_since_last, Roots};
use crate::buildcache::{BuildCache, Env};
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What the restore question before the build found (`restored`), in counts: the files whose times it moved to now
/// (or named as left), those still as the last build's database records them and left alone, and of the first those
/// with no record to read. The `--json` line has it only when the question named a file or left one by its record, so
/// a new Xcode whose database's layout moved shows as `unrecorded` on every build.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RestoreCounts {
    pub files: usize,
    pub same: usize,
    pub unrecorded: usize,
    /// Of `files`, those whose time stayed as it was (`touch`'s `Left`): each may still build stale, as the log says.
    pub left: usize,
}

/// Before a build of a kept tree: each file its last build read that changed since that build began with its
/// modification time left older than its start (`apppack::restored_since_last`: a restore, a `cp -p` of another
/// version, while it ran or after it, which an uncached build's lack of a question would miss) gets its time set to
/// now, so the Swift driver compiles again what imports it and clang's module cache, which takes a header by its size
/// and whole second, builds again a module made from it, ours and with the module cache in DerivedData alike, where
/// `touch` may set it, under the checkout `checkout` names, asked only when a file is such. The log's lines: the
/// files moved, and those `touch` left; none when no file is such or the tree has no last build. Only the time moves,
/// never the bytes.
pub(in crate::build) fn restored(
    roots: &Roots,
    checkout: impl FnOnce() -> Option<PathBuf>,
) -> Restore {
    restored_by(roots, checkout, || ())
}

/// `restored` with `asking` run just before the question reads anything, where a test puts a file back
/// (`restore/tests.rs`).
fn restored_by(
    roots: &Roots,
    checkout: impl FnOnce() -> Option<PathBuf>,
    asking: impl FnOnce(),
) -> Restore {
    // This build's boundary is taken first: a file put back while the question runs, or before xcodebuild starts,
    // then falls after it and is the next build's to name. A mark after now (a clock set back) is none, the
    // database's time then.
    let at = SystemTime::now();
    let mark = fs::metadata(roots.derived_data.join(STARTED))
        .and_then(|m| m.modified())
        .ok()
        .filter(|m| *m <= at);
    asking();
    let found = match restored_since_last(roots, mark) {
        Ok(found) => found,
        Err(why) => {
            let line = format!(
                "the files the last build read were not asked whether one was restored with an older time: {why}"
            );
            // The mark stays, so the next build asks this window again.
            return Restore {
                lines: vec![line],
                counts: None,
                at,
            };
        }
    };
    let (files, same, unrecorded) = (found.files, found.same, found.unrecorded);
    // Each file named gets its time before the mark moves: a runner stopped before the mark leaves the last build's,
    // and the next build asks the same window again, a file whose time moved no longer older. A file left keeps that
    // mark too.
    let touched = files
        .first()
        .map(|first| (first, touch(&files, checkout().as_deref())));
    if touched.as_ref().is_none_or(|(_, left)| left.count() == 0) {
        mark_start(roots.derived_data, at);
    }
    let Some((first, left)) = touched else {
        let counts = (same > 0).then_some(RestoreCounts {
            files: 0,
            same,
            unrecorded,
            left: 0,
        });
        return Restore {
            lines: Vec::new(),
            counts,
            at,
        };
    };
    let counts = Some(RestoreCounts {
        files: files.len(),
        same,
        unrecorded,
        left: left.count(),
    });
    let and = and_more(files.len() - 1, " it read");
    let mut lines = vec![format!(
        "{}{and} changed after the last build began, its modification time left older than that start, as a restore \
         or a copy that keeps times leaves it: a build would take it as unchanged, so each such file's time is set to \
         now and every task that read it runs again",
        first.display()
    )];
    lines.extend(left.lines());
    Restore { lines, counts, at }
}

/// `restored` of a build of `req` on `env`, asked where it runs as `build.db` names paths (`recover::with_roots`), a
/// time set only under its checkout (`recover::checkout_of`, `found` the pack's lookup's).
pub(in crate::build) fn before_build(
    req: &BuildRequest,
    env: &Env,
    cache: &BuildCache,
    found: Option<&Path>,
) -> Restore {
    with_roots(req, env, cache, |roots| {
        restored(roots, || checkout_of(req, cache, found))
    })
}

/// What `restored` did before a build: the log's lines, the counts, and when it began, which the next build's question
/// takes as this build's start and the pack's record judges changes from.
pub(in crate::build) struct Restore {
    pub(in crate::build) lines: Vec<String>,
    pub(in crate::build) counts: Option<RestoreCounts>,
    pub(in crate::build) at: SystemTime,
}

/// Where a build of a kept tree keeps its start for the next build's `restored`: the file's modification time is it.
pub(crate) const STARTED: &str = "draftvm-started";

/// Keeps `at` as the start of this build of the kept tree `derived_data`, for the next build's `restored`.
fn mark_start(derived_data: &Path, at: SystemTime) {
    let mark = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(derived_data.join(STARTED));
    // A mark that cannot be made or set leaves the next build an older start: an earlier build's mark, a wider window
    // and more files named (a cost), or with none the last build's end, its database's time, when a restore while that
    // build ran is not seen, which a cached build's own question still catches.
    let _unmarked = mark.and_then(|f| f.set_modified(at));
}

#[cfg(test)]
mod tests;
