//! What a build read that changed while it ran, for the runner's question after a passing cached build
//! (`build/changed.rs`): under the compile cache a header a script phase rewrote mid-build can be compiled from the
//! bytes it had before, and the build passes on them. CocoaPods' resource list in `Pods/`). The same files are asked
//! once more before the next build: which were put back since with an older time (`restored_since_last`, less what
//! llbuild's record shows unchanged, `file_info.rs`).

use super::since::changed_at;
use super::{file_info, keep, normal, rows, Roots, BUILD_DB};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The most rows of the database one question reads (file nodes outside any `Build/` folder of a kept tree and the
/// mapped roots, `FILE_NODES`): the pack's own bound on the installed files a record keeps, each of which every
/// lookup stats. So a build of today's size pays 30 to 60 ms, and one at the bound about 0.3 s, a small part of a
/// build that reads that much.
const ROWS_MAX: usize = 100_000;

/// The most threads that stat the files: a stat is a metadata read from memory once warm, and 100,000 of them take
/// about 40 ms on eight.
pub(super) const THREADS: usize = 8;

/// The files the build of the kept tree `roots.derived_data`, begun at `started`, read and that changed at or after
/// it, sorted. `Err` is no answer, and says why: no database this build wrote (an archive keeps its own elsewhere, and
/// one left by an earlier build names that build's reads), a query that failed, or more than `ROWS_MAX` rows. A file
/// that is not there now, or cannot be asked, is no change: the build that read it ran as this user, and a second run
/// would find it the same.
pub(crate) fn changed_during(roots: &Roots, started: SystemTime) -> Result<Vec<PathBuf>, String> {
    changed_within(roots, started, ROWS_MAX)
}

/// The files the last build of the kept tree `roots.derived_data` read that changed after it began while their
/// modification time stayed older than that start: a restore, a `cp -p` or an archive's extract of another version,
/// while it ran or after it, and a mode or link-count change, which no time tells from one. The Swift driver takes
/// such a file as current (its time before the last build's start) and clang's module cache as the module's (its size
/// and whole second), so the next build compiles the old bytes, ours and Xcode alone; the runner moves their times to
/// now before it (`build/changed/restore.rs`). Of those, a file whose size and modification time are still what the
/// last build's database records for it (`file_info.rs`) is what that build read and is left out, counted; a file
/// with no record to read is kept, counted too. `started` is the last build's start as the runner kept it; with none,
/// the database's modification time, the last build's end, so a restore while it ran is not seen. A kept tree with no
/// database has no last build and names nothing. `Err` is no answer and why, as for `changed_during`.
pub(crate) fn restored_since_last(
    roots: &Roots,
    started: Option<SystemTime>,
) -> Result<Restored, String> {
    restored_within(roots, started, ROWS_MAX)
}

/// What `restored_since_last` found.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Restored {
    /// The files whose times are to move: those the change-time rule names, less those still as recorded; sorted.
    pub(crate) files: Vec<PathBuf>,
    /// The rule's files whose size and modification time are still the last build's record of them, left out.
    pub(crate) same: usize,
    /// Of `files`, those named by the rule alone: no record to read (none, another kind, a layout `file_info.rs` does not
    /// read, a time on a whole second), or a change inside the last build's window, which no record covers. On a new
    /// Xcode, a count that every build pays says its database's layout moved; one now and then is a restore or a
    /// fixed-time archive.
    pub(crate) unrecorded: usize,
}

/// `restored_since_last`, with no answer past `max` rows.
fn restored_within(
    roots: &Roots,
    started: Option<SystemTime>,
    max: usize,
) -> Result<Restored, String> {
    let db = roots.derived_data.join(BUILD_DB);
    let ended = match fs::metadata(&db).and_then(|m| m.modified()) {
        Ok(ended) => ended,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Restored::default()),
        Err(e) => return Err(format!("the build database at {}: {e}", db.display())),
    };
    let since = started.unwrap_or(ended);
    let files = read(&db, roots, max)?;
    let named = asked(&files, |f| restored(f, since))?;
    if named.is_empty() {
        return Ok(Restored::default());
    }
    // Asked only when the rule names a file, so most builds pay nothing for it; no answer is no record for any file.
    let records = file_info::records(&db, max).unwrap_or_default();
    let mut found = Restored::default();
    for file in named {
        let record = file
            .to_str()
            .and_then(|f| records.get(f))
            .copied()
            .flatten()
            .filter(|_| outside_the_window(&file, since, ended));
        match record {
            Some(r) if fs::metadata(&file).is_ok_and(|m| r.holds(&m)) => found.same += 1,
            Some(_) => found.files.push(file),
            None => {
                found.unrecorded += 1;
                found.files.push(file);
            }
        }
    }
    Ok(found)
}

/// Whether nothing on the way to `file`, the link that is its last name or what it leads to, changed inside the last
/// build's window, after its start `since` and up to the database's last write `ended`: only then is llbuild's record
/// of it from before the change. A change inside it (a restore while an uncached build ran) may have come before
/// llbuild recorded the file, while the Swift driver had already skipped its compile, so the record proves nothing of
/// what that build compiled and the file is the change-time rule's.
fn outside_the_window(file: &Path, since: SystemTime, ended: SystemTime) -> bool {
    let outside = |m: &fs::Metadata| {
        let at = changed_at(m);
        at <= since || at > ended
    };
    fs::symlink_metadata(file).is_ok_and(|l| outside(&l))
        && fs::metadata(file).is_ok_and(|m| outside(&m))
}

/// Whether the build wrote the file at `path` itself: anything in a build folder's products or intermediates, the
/// kept tree's or another lane's (a cache hit's dependencies name the lane that filled it), or elsewhere in the kept
/// tree `derived_data`, the package checkouts it resolves there among them; products an agent's `SYMROOT` or
/// `CONFIGURATION_BUILD_DIR` moved elsewhere (`product::MOVERS`) are not. Such a file is no input, and a change to it
/// during the build is the build's own write: the passing build's question leaves it out (`keep`), and a failed
/// build's diagnostic naming it is that build's own failure (`build/changed.rs`'s `during`).
pub(crate) fn written_by_the_build(path: &str, derived_data: &Path) -> bool {
    path.contains("/Build/Intermediates.noindex/")
        || path.contains("/Build/Products/")
        || Path::new(path).starts_with(derived_data)
        || unprefixed(derived_data).is_some_and(|tree| Path::new(path).starts_with(tree))
}

/// `/private/tmp/x` as Xcode names it, `/tmp/x`: it drops `/private` where the system's own links lead back to it. None
/// for any other path.
fn unprefixed(path: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix("/private").ok()?;
    ["tmp", "var", "etc"]
        .iter()
        .any(|link| rest.starts_with(link))
        .then(|| Path::new("/").join(rest))
}

/// `changed_during`, with no answer past `max` rows.
fn changed_within(roots: &Roots, started: SystemTime, max: usize) -> Result<Vec<PathBuf>, String> {
    let db = roots.derived_data.join(BUILD_DB);
    match fs::metadata(&db) {
        Ok(meta) if changed_at(&meta) >= started => {}
        Ok(_) => return Err("the kept tree's build database is an earlier build's".into()),
        Err(e) => return Err(format!("no build database at {}: {e}", db.display())),
    }
    let files = read(&db, roots, max)?;
    asked(&files, |f| moved(f, started))
}

/// The files the database at `db` names that the filter keeps, each once, by its absolute path, in byte order (a kept
/// node is the path the build read, its trailing `/` folded as `keep` folds it); none past `max` rows as the query
/// prints them, a row `normal` then drops counted too, so no database past the bound passes as one within it.
fn read(db: &Path, roots: &Roots, max: usize) -> Result<Vec<String>, String> {
    let printed = rows(db, Some(max.saturating_add(1)))?;
    if printed.len() > max {
        return Err(format!(
            "its build database names more than {max} files outside the build folders"
        ));
    }
    let none = BTreeSet::new();
    let mut files: Vec<String> = printed
        .iter()
        .filter_map(|r| normal(r))
        .filter(|n| keep(n, roots, &none).is_some())
        .map(|mut n| {
            if n.ends_with('/') {
                n.pop();
            }
            n
        })
        .collect();
    files.sort_unstable();
    files.dedup();
    Ok(files)
}

/// Those of `files` (sorted) that `is` holds for, in their order, asked by up to `THREADS` threads at once.
fn asked(files: &[String], is: impl Fn(&Path) -> bool + Sync) -> Result<Vec<PathBuf>, String> {
    let chunk = files.len().div_ceil(THREADS).max(1);
    let is = &is;
    let in_part = |part: &[String]| -> Vec<PathBuf> {
        part.iter()
            .map(Path::new)
            .filter(|f| is(f))
            .map(Path::to_path_buf)
            .collect()
    };
    std::thread::scope(|s| {
        let parts: Vec<_> = files
            .chunks(chunk)
            .map(|part| s.spawn(move || in_part(part)))
            .collect();
        let mut all = Vec::new();
        for part in parts {
            all.extend(
                part.join()
                    .map_err(|_| "a thread asking the files failed")?,
            );
        }
        Ok(all)
    })
}

/// Whether the file at `path` changed at or after `started`, or a link that is its last name did: one `lstat`, and a
/// `stat` of what a link leads to.
fn moved(path: &Path, started: SystemTime) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_symlink() {
        return meta.is_file() && changed_at(&meta) >= started;
    }
    let late = changed_at(&meta) >= started;
    fs::metadata(path).is_ok_and(|to| to.is_file() && (late || changed_at(&to) >= started))
}

/// Whether the file at `path`, or a link that is its last name, changed after `since` while the file's modification
/// time stayed before it: one `lstat`, and a `stat` of what a link leads to.
fn restored(path: &Path, since: SystemTime) -> bool {
    let older = |m: &fs::Metadata| m.modified().is_ok_and(|t| t < since);
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_symlink() {
        return meta.is_file() && older(&meta) && changed_at(&meta) > since;
    }
    let remade = changed_at(&meta) > since;
    fs::metadata(path)
        .is_ok_and(|to| to.is_file() && older(&to) && (remade || changed_at(&to) > since))
}

#[cfg(test)]
mod tests;
