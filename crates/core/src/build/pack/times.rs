//! Build times kept beside a lane's kept tree: `draftvm-last-build-<xcode build>` (the lane's last passing build,
//! which bounds a pack pull in `pull.rs`), `draftvm-last-edit-<xcode build>` (the lane's last passing incremental
//! cached build that compiled something, which a pack hit quotes in `report.rs`), and `draftvm-built` inside the tree
//! (whether a passing build left the tree built, removed on `clean` and on any wipe of the tree).

use crate::build::BuildResult;
use crate::buildcache::{AgentArgs, Status};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// The most of a kept-time or failure-memory line read back.
pub(super) const LINE_MAX: u64 = 4096;

const LAST_BUILD: &str = "draftvm-last-build";
const LAST_EDIT: &str = "draftvm-last-edit";
const BUILT: &str = "draftvm-built";

fn beside(derived_data: &Path, name: &str) -> PathBuf {
    let xcode_build = derived_data.file_name().unwrap_or_default();
    derived_data
        .parent()
        .unwrap_or(derived_data)
        .join(format!("{name}-{}", xcode_build.to_string_lossy()))
}

/// Writes `text` beside `file` and renames it into place so concurrent readers (`Lane::look`, `pull::bound`) never
/// see a truncated or half-written file and `ENOSPC` keeps the previous value.
pub(super) fn write_atomic(file: &Path, text: &str) {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let Some(name) = file.file_name() else {
        return;
    };
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = file.with_file_name(format!(
        ".{}.{}.{seq:x}",
        name.to_string_lossy(),
        std::process::id()
    ));
    // A time or pull memory is advisory, never a build failure: what cannot be written changes no result.
    if fs::write(&tmp, text)
        .and_then(|()| fs::rename(&tmp, file))
        .is_err()
    {
        let _ = fs::remove_file(&tmp);
    }
}

pub(super) fn keep_last_build(derived_data: &Path, seconds: f64) {
    write_atomic(&beside(derived_data, LAST_BUILD), &format!("{seconds}\n"));
}

pub(super) fn keep_last_edit(derived_data: &Path, seconds: f64) {
    write_atomic(&beside(derived_data, LAST_EDIT), &format!("{seconds}\n"));
}

/// Before a build runs: clears the built marker on `clean` and remembers whether its duration is skipped, kept as a
/// whole build, or eligible for the incremental quote.
pub(super) enum Prepared {
    Skip,
    Whole,
    Incremental,
}

/// Whether `agent`'s actions build the kept tree and leave it built (default build, `build`, `clean build`; never
/// bare `clean`, `build clean`, `test`, or `archive`).
pub(super) fn builds_tree(agent: &AgentArgs) -> bool {
    agent.actions().all(|a| a == "build" || a == "clean")
        && matches!(agent.actions().last(), None | Some("build"))
}

pub(super) fn prepare(derived_data: &Path, agent: Option<&AgentArgs>) -> Prepared {
    let Some(agent) = agent else {
        return Prepared::Skip;
    };
    if agent.actions().any(|a| a == "clean") {
        mark_clean(derived_data);
    }
    if !builds_tree(agent) {
        return Prepared::Skip;
    }
    if agent.actions().all(|a| a == "build") && left_built(derived_data) {
        Prepared::Incremental
    } else {
        Prepared::Whole
    }
}

impl Prepared {
    pub(super) fn keep(self, derived_data: &Path, build: &BuildResult) {
        match self {
            Prepared::Skip => {}
            Prepared::Whole => keep_build(derived_data, build),
            Prepared::Incremental => {
                keep_build(derived_data, build);
                if quotes(build) {
                    keep_last_edit(derived_data, build.seconds);
                }
            }
        }
    }
}

fn mark_clean(derived_data: &Path) {
    // Advisory marker: a missing file or unwritable tree changes no build result.
    let _ = fs::remove_file(derived_data.join(BUILT));
}

fn mark_built(derived_data: &Path) {
    write_atomic(&derived_data.join(BUILT), "1\n");
}

/// Records a whole build (such as a fill) that leaves the tree built, without quoting it as an edit.
pub(super) fn keep_build(derived_data: &Path, build: &BuildResult) {
    if build.ok {
        keep_last_build(derived_data, build.seconds);
        mark_built(derived_data);
    }
}

fn left_built(derived_data: &Path) -> bool {
    fs::symlink_metadata(derived_data.join(BUILT)).is_ok_and(|m| m.is_file())
}

pub(super) fn quotes(build: &BuildResult) -> bool {
    let counted = build.cache.hits > 0 || build.cache.misses > 0;
    let cached = !matches!(build.cache.status, Status::Off { .. });
    build.ok && build.retried.is_none() && cached && counted
}

#[cfg(test)]
pub(super) fn last_build(derived_data: &Path) -> Option<Duration> {
    seconds(&beside(derived_data, LAST_BUILD))
}

pub(super) fn last_edit(derived_data: &Path) -> Option<Duration> {
    seconds(&beside(derived_data, LAST_EDIT))
}

fn seconds(file: &Path) -> Option<Duration> {
    crate::apppack::read_checked(file, LINE_MAX)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s > 0.0)
        // `try_`: a time too large for a Duration (a corrupt file's 1e300) would panic before the pull's catch_unwind.
        .and_then(|s| Duration::try_from_secs_f64(s).ok())
}
