//! A cached build that read a file changed while it ran: a script phase rewrote a header that an earlier compile of
//! the same build had read, and the later compile still got the old bytes (likely from the dependency scanner's file
//! cache, one per build service); the next build of the same tree passed, and uncached builds never saw it. When the
//! old bytes no longer compile the build fails on a line the file no longer has (`during`); when they still do it
//! passes, built from them (`passed`). Either way the build runs once more with the same settings (`recover.rs`),
//! after a pass with the changed files' times moved to now first (`Passed::touch`), and then what moved listed for
//! the next build (`list.rs`); after that run, the files that changed during it have their times moved too, and
//! nothing runs again. A fill that passed runs once: it moves the times and lists the files, and the lane's next
//! build compiles them. Before any build, cached or not, a file put back since the last one with an older time gets a
//! new time too (`restore.rs`); both touches set a time only where `touch.rs` lets them.

mod list;
mod restore;
mod touch;

use crate::apppack::written_by_the_build;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(super) use list::Before;
#[cfg(test)]
pub(super) use list::LIST;
#[cfg(test)]
pub(crate) use restore::STARTED;
pub(super) use restore::{before_build, RestoreCounts};
pub(super) use touch::{touch, Left};

/// The most distinct files read from one log's diagnostics: a build failing in more is failing for itself.
const FILES_MAX: usize = 64;

/// The file a failed cached build runs once more for, the rule in one place: the first of the first `FILES_MAX` files
/// that a compiler's error in `log` names, or a note that belongs to an error, which was modified at or after
/// `started` and which the build did not write itself (`written_by_the_build`, `kept_tree` canonical). Read where the
/// line puts it: the error may be about bytes the file no longer has. An error's note counts, since clang puts the
/// error about a stale declaration in the includer and names the header only in its note (`/p/c.c:2:27: error: too
/// many arguments...`, then `/p/h.h:1:5: note: 'f' declared here`); a note belongs to the error or warning printed
/// last before it, so a warning's notes and a remark's name nothing. Both left out are the build's own failure, never
/// a stale read: the bare React Native app's first cached build on Xcode 26.6 failed on its own (an uncached build
/// fails the same way), and `main` ran it twice for a header the build had copied into its products, named by a
/// warning's note. A file that does not stat is none; nothing is read of it. Left as they are: a real error in a file
/// some script phase rewrites in every build, and a file dated after now (an archive's times, a clock set back), each
/// costing a failing build one more run; an error's notes that run on into the next task's output, a note printed
/// first there counting (none in four real logs). A failed build also asks the passing case's question (`recover.rs`'
/// `after_a_failure`), which alone finds the file when this names nothing (an error in the includer alone, a copy the
/// build made, a header reached only through `In file included from`, Swift's notes before the first error), at its
/// cost (56 ms on the bare React Native app's 9,607 files read, `apppack/learned/during.rs`). A second run that does
/// not repeat the build's own failure is reported as a pass, `retried` naming the file that set it off, as on
/// `main`'s retry: it needs a file the build read to have changed during the run (an agent's save, a script's
/// rewrite); a failure the second run repeats costs that run only.
pub(super) fn during(log: &str, started: SystemTime, kept_tree: &Path) -> Option<PathBuf> {
    let mut named: Vec<&str> = Vec::new();
    let mut in_error = false;
    for (path, said) in log.lines().filter_map(diagnostic) {
        in_error = match said {
            Said::Error => true,
            Said::Note => in_error,
            Said::Other => false,
        };
        // The build's own files are left out before the cap, which bounds the files asked.
        if !in_error || named.contains(&path) || written_by_the_build(path, kept_tree) {
            continue;
        }
        if named.len() == FILES_MAX {
            break;
        }
        named.push(path);
    }
    let modified = |f: &Path| fs::metadata(f).and_then(|m| m.modified());
    named
        .into_iter()
        .map(Path::new)
        .find(|f| modified(f).is_ok_and(|t| t >= started))
        .map(Path::to_path_buf)
}

/// The log's line for a failed build's file, before it runs once more: named by an error (`by_error`) or found by the
/// question alone, and how many more files it read changed.
pub(super) fn note(file: &Path, more: usize, by_error: bool) -> String {
    let and = and_more(more, " it read");
    let how = if by_error {
        "and the build failed on an error in it"
    } else {
        "and the build, which read it, failed on an error that names no file that changed"
    };
    format!(
        "{}{and} changed while this cached build ran, {how}: a cached build can compile a file from the bytes it had \
         before the change, so each such file's time is set to now and the build runs once more, same settings",
        file.display()
    )
}

/// How a log line names the files after its first: `more` of them, then `what` with its leading space (`" it read"`),
/// none for none.
pub(super) fn and_more(more: usize, what: &str) -> String {
    match more {
        0 => String::new(),
        1 => format!(" (and 1 more file{what})"),
        n => format!(" (and {n} more files{what})"),
    }
}

/// `p` by its real path, or as it is when it has none.
pub(super) fn real(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// What a passing cached build's question found.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Passed {
    /// No file it read holds other bytes than at its start.
    Unchanged,
    /// The files it read that changed while it ran, by path: the first is named.
    Changed { first: PathBuf, more: Vec<PathBuf> },
    /// No answer (`apppack::changed_during`), and why: the build's result stands as it is.
    Unasked(String),
}

impl Passed {
    /// The log's line, a fill's (`fill`) saying it runs once, and the file to run once more for.
    pub(super) fn said(&self, fill: bool) -> Option<(String, Option<&Path>)> {
        match self {
            Passed::Unchanged => None,
            Passed::Changed { first, more } => {
                let and = and_more(more.len(), " it read");
                let then = if fill {
                    "so each such file's time is set to now and the lane's next build runs every task that read \
                     it; a fill that passed runs once"
                } else {
                    "so the build runs once more, same settings, each such file's time set to now so that every \
                     task that read it runs again"
                };
                let line = format!(
                    "{}{and} changed while this cached build ran, and the build passed: a cached build can compile \
                     a file from the bytes it had before the change, {then}",
                    first.display()
                );
                Some((line, Some(first.as_path())))
            }
            Passed::Unasked(why) => {
                let line = format!(
                    "the files this cached build read were not asked whether they changed while it ran: {why}"
                );
                Some((line, None))
            }
        }
    }

    /// The same answer for a failed build whose error named `file` (`during`): it leads, and the other changed files
    /// follow, each once, by its real path; an answer naming none, or no answer, leaves `file` alone.
    pub(super) fn led_by(self, file: PathBuf) -> Passed {
        let named = real(&file);
        let more = match self {
            Passed::Changed { first, more } => std::iter::once(first)
                .chain(more)
                .filter(|f| real(f) != named)
                .collect(),
            Passed::Unchanged | Passed::Unasked(_) => Vec::new(),
        };
        Passed::Changed { first: file, more }
    }

    /// Before the build runs once more: each changed file's modification time set to now. A task that read it after
    /// it changed recorded its new signature and would not run again (llbuild compares a file's stat with the one it
    /// kept), so its output built from the old bytes would stand when the script that rewrote it writes nothing the
    /// second time (one that patches a header once); with the time moved every task that read it runs again, and in
    /// the new build service the scan reads the bytes on disk. Without it the second run compiled nothing in 8 of 18
    /// runs of a header patched once while its first reader was being scanned, and the product kept the old bytes in
    /// 2; with it none of 18. Only the time moves, never the bytes, and only where `touch` may move it, under the
    /// checkout `checkout` names, asked only when a file changed. Returns what it left, none when no file changed.
    pub(super) fn touch(&self, checkout: impl FnOnce() -> Option<PathBuf>) -> Option<Left> {
        let Passed::Changed { first, more } = self else {
            return None;
        };
        let files: Vec<PathBuf> = std::iter::once(first).chain(more).cloned().collect();
        Some(touch(&files, checkout().as_deref()))
    }
}

/// Whether a cached build that passed read a file that changed while it ran: one of `moved`, the files it read whose
/// times moved at or after its start (`apppack::changed_during`, the pack's rule, or no answer and why), that does not
/// hold the bytes `before` hashed just before it (a file the build writes again with the same bytes, as a maps
/// library's script phase does on every build).
pub(super) fn passed(moved: Result<&[PathBuf], &str>, before: &Before) -> Passed {
    let moved = match moved {
        Ok(moved) => moved,
        Err(why) => return Passed::Unasked(why.to_string()),
    };
    let mut changed = moved.iter().filter(|f| !before.same(f)).cloned();
    match changed.next() {
        None => Passed::Unchanged,
        Some(first) => Passed::Changed {
            first,
            more: changed.collect(),
        },
    }
}

/// What a compiler's diagnostic says.
#[derive(Clone, Copy)]
enum Said {
    Error,
    Note,
    /// A warning or a remark.
    Other,
}

/// The file of a compiler's diagnostic line and what it says, `<absolute path>:<line>:<column>: ` then `error: `,
/// `fatal error: `, `warning: `, `remark: ` or `note: `, as clang and Swift print one, the first of them in the line
/// counting (a warning's text may hold `error: `); any other shape is none and leaves the notes after it to the
/// diagnostic before it (a relative path, no column, an error with no place such as a linker's).
///
/// Designed out: a mapped path mapped back to the lane's: a path under a prefix map's root (`/^...`) names no file on
/// disk and is skipped, and no compiler prints one for a source, since Swift's sources stay unmapped where 6.3
/// printed them.
fn diagnostic(line: &str) -> Option<(&str, Said)> {
    const SAID: [(&str, Said); 5] = [
        (": error: ", Said::Error),
        (": fatal error: ", Said::Error),
        (": warning: ", Said::Other),
        (": remark: ", Said::Other),
        (": note: ", Said::Note),
    ];
    // The path is where the line starts, so it is asked first: most of a build log's lines are no diagnostic, and
    // each mark searched for costs a pass over the line. The bare React Native app's failed first run (37 MB) is read
    // in 6 ms, against 47 ms for the three marks without this.
    if !line.starts_with('/') {
        return None;
    }
    let (at, said) = SAID
        .iter()
        .filter_map(|&(mark, said)| line.find(mark).map(|at| (at, said)))
        .min_by_key(|&(at, _)| at)?;
    let mut parts = line[..at].rsplitn(3, ':');
    let (column, row, path) = (parts.next()?, parts.next()?, parts.next()?);
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (number(column) && number(row)).then_some((path, said))
}
