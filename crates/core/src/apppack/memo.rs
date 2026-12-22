//! The failure memo: a key that failed with compiler diagnostics answers the same failure again for `FAIL_TTL`
//! without a build; an infrastructure failure is never kept.
//!
//! `diagnostics` is wired: a failed build's `--json` line carries its errors (`build/line.rs`).

use crate::build::{compiler_crashed, CRASHED, REBUILD_ON};
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// How long a failure answers for its key.
pub const FAIL_TTL: Duration = Duration::from_secs(600);

/// The most keys remembered: one failing key per lane of a Mac is tens; the oldest goes first.
const KEYS_MAX: usize = 64;

/// The most diagnostics kept of one failure; the agent's line shows the first few and the count.
const ERRORS_MAX: usize = 20;

/// What in a failed build's log means the host failed it, not the code, beside the cache's failures and the build
/// service's crash, which are `build.rs`'s strings (it rebuilds on them): a full disk. A build stopped or timed out
/// never gets here: the runner answers an error for it, not a result.
const DISK_FULL: &str = "No space left on device";

/// Whether `log` names an infrastructure failure.
fn infrastructure(log: &str) -> bool {
    let cache_failed = REBUILD_ON.iter().any(|(s, _)| log.contains(s));
    cache_failed || log.contains(CRASHED) || compiler_crashed(log) || log.contains(DISK_FULL)
}

/// A build's compiler diagnostics: what a replay answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// The first `ERRORS_MAX` distinct diagnostics, as the compiler printed them.
    pub errors: Vec<String>,
    /// How many distinct diagnostics the build had.
    pub count: usize,
}

/// The failure worth keeping in a failed build's `log`: its source-located `error:` lines
/// (`<file>:<line>[:<column>]: error: ...`, clang's and swiftc's form), each once. `None` when the log names an
/// infrastructure failure or has no such line (a script phase, a package resolution, `xcodebuild: error:`): those
/// may pass on a retry, so they are never replayed.
pub fn diagnostics(log: &str) -> Option<Failure> {
    if infrastructure(log) {
        return None;
    }
    let mut seen = HashSet::new();
    let mut errors = Vec::new();
    for line in log.lines().filter(|l| located_error(l)) {
        if seen.insert(line) && errors.len() < ERRORS_MAX {
            errors.push(line.to_string());
        }
    }
    let count = seen.len();
    (count > 0).then_some(Failure { errors, count })
}

/// Whether `line` is a diagnostic at a place in a source file: `<file>:<line>: error: ` or with a column.
fn located_error(line: &str) -> bool {
    let Some((place, _)) = line.split_once(": error: ") else {
        return false;
    };
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut parts = place.rsplit(':');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(col), Some(row), Some(file)) if number(col) && number(row) => !file.is_empty(),
        (Some(row), Some(file), _) if number(row) => !file.is_empty(),
        _ => false,
    }
}

/// The failures of the last `FAIL_TTL`, at most `KEYS_MAX`, newest last.
#[derive(Debug, Default)]
pub struct FailureMemo {
    kept: Vec<(String, Instant, Failure)>,
}

impl FailureMemo {
    /// Keeps `failure` for `key` from `now`, in place of an older one of the key; drops what has aged out and, past
    /// `KEYS_MAX`, the oldest.
    pub fn keep(&mut self, key: &str, failure: Failure, now: Instant) {
        self.kept
            .retain(|(k, at, _)| k != key && now.duration_since(*at) < FAIL_TTL);
        if self.kept.len() == KEYS_MAX {
            self.kept.remove(0);
        }
        self.kept.push((key.to_string(), now, failure));
    }

    /// The failure of `key` and its age, when it is younger than `FAIL_TTL` at `now`.
    pub fn replay(&self, key: &str, now: Instant) -> Option<(&Failure, Duration)> {
        let (_, at, failure) = self.kept.iter().find(|(k, _, _)| k == key)?;
        let age = now.duration_since(*at);
        (age < FAIL_TTL).then_some((failure, age))
    }
}

#[cfg(test)]
mod tests;
