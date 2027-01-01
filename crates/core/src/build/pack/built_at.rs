//! What a lane's kept tree was last built at: `draftvm-built-at-<xcode build>` beside the tree, the digest of its native
//! inputs on the first line and the container built (the project or workspace) after it. A hit of other native
//! inputs served to that container leaves the tree behind, and the fill behind the hit builds it (`fill.rs`). It is
//! written under the tree's lock: no digest before a build, so one that failed or was killed leaves the tree at none,
//! then what `after` says, or the fill's own once it ran. The digest and not the pack's key: a hit for another device,
//! scheme or variable over the same sources finds nothing to fill, and an agent that switches between two would start a
//! fill at every switch. It is advice about time alone: a wrong one costs a fill, or an edit the work a fill would have
//! done, and no pack or product is judged by it.

use super::times::{beside, write_atomic, LINE_MAX};
use crate::build::{BuildRequest, Container};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const BUILT_AT: &str = "draftvm-built-at";

/// The container as one spelling, since a caller may name it relative to its folder.
fn container(req: &BuildRequest) -> String {
    let (Container::Project(path) | Container::Workspace(path)) = &req.container;
    let real = fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
    real.to_string_lossy().into_owned()
}

/// Keeps that the tree is at the native inputs `native`, or with `None` at none a hit can match.
pub(super) fn keep(derived_data: &Path, req: &BuildRequest, native: Option<&str>) {
    let text = format!("{}\n{}\n", native.unwrap_or_default(), container(req));
    write_atomic(&beside(derived_data, BUILT_AT), &text);
}

/// After a build: the tree is at `native`, its key's native inputs, when it `left_built` one, at none when it failed or
/// cleaned it, and at unknown ones with no key (a `test`, passed or failed, or a build with no device), which no hit
/// fills: a test run between two hits would start a fill at each.
pub(super) fn after(derived: &Path, req: &BuildRequest, native: Option<&str>, left_built: bool) {
    match native {
        None => drop(fs::remove_file(beside(derived, BUILT_AT))),
        Some(native) => keep(derived, req, left_built.then_some(native)),
    }
}

/// Which write the kept line is, its inode and change time, or none: every build of the tree, passed or failed, writes it
/// by a rename before its xcodebuild and again, or removes it, after, so an equal mark says none ended in between (but one
/// that could not run at all, which costs a fill); one still running holds the tree's lock.
pub(super) fn mark(derived_data: &Path) -> Option<(u64, i64, i64)> {
    let kept = fs::symlink_metadata(beside(derived_data, BUILT_AT)).ok()?;
    Some((kept.ino(), kept.ctime(), kept.ctime_nsec()))
}

/// Whether the tree was last built from `req`'s own container at other native inputs than `native`. A tree built from another
/// checkout is not behind but another's: filling it would have two checkouts of one lane rebuild it whole in turn.
pub(super) fn behind(derived_data: &Path, req: &BuildRequest, native: &str) -> bool {
    let kept = crate::apppack::read_checked(&beside(derived_data, BUILT_AT), LINE_MAX);
    let text = kept.ok().and_then(|b| String::from_utf8(b).ok());
    text.as_deref()
        .and_then(|t| t.strip_suffix('\n')?.split_once('\n'))
        .is_some_and(|(at, from)| at != native && from == container(req))
}
