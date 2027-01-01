//! The result line, written for an agent: the status, the counts, the time, what the next build is, and what a clean
//! would cost, so the next clean is not run. And the two times it quotes.

use super::changed;
use super::changed::RestoreCounts;
use super::log::read_from;
use super::{LOG, XCCONFIG};
use crate::apppack::memo::{diagnostics, Failure};
use crate::buildcache::{CacheReport, Reason, Status};
use serde_json::{json, Value};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The times file's name before its Xcode build: `draftvm-times-<xcode build>.json`. The `Cache hit` and `Cache miss`
/// remarks in a passing build's log, when the caller passed `REMARKS=YES`: The result's hits and misses are always
/// the service's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Remarks {
    pub hits: u32,
    pub misses: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct BuildResult {
    pub(crate) ok: bool,
    /// Whether xcodebuild ran. Invariant: false only from `refuse`, and then `ok` is false, `seconds` 0 and the
    /// reason `args_refused`, `xcconfig_refused` or `envfile_refused`; true from `run`, which never gives the first
    /// two. Every literal keeps it, since `result_line` reads "no xcodebuild ran" from it alone: `envfile_refused`
    /// comes from either side of xcodebuild.
    pub(crate) ran: bool,
    pub(crate) seconds: f64,
    pub(crate) cache: CacheReport,
    pub(crate) overridden: Vec<String>,
    pub(crate) log: PathBuf,
    /// Where the last xcodebuild run's part of `log` begins: a retry or an uncached rebuild appends to the first run's,
    /// and the line's `errors` are the last run's alone (`recover.rs` reads each run's failure from its own part).
    pub(crate) log_from: u64,
    pub(crate) remarks: Option<Remarks>,
    /// The file the build ran once more for, when it did: one the cached build read that changed while it ran, which
    /// failed on a diagnostic naming it or passed (`changed.rs`). In the `--json` line, never in the result line.
    pub(crate) retried: Option<PathBuf>,
    pub(crate) restored: Option<changed::RestoreCounts>,
    /// A file was at `/tmp/envfile` while it ran: what it chose is in no key, so the product is no pack.
    pub(crate) envfile_read: bool,
    /// Xcode chose its Swift packages' versions (`packages`): no key holds them, so the product is no pack.
    pub(crate) unpinned: bool,
    /// When the restore question began, before its touch and xcodebuild: what the pack's record judges changes from.
    pub(crate) boundary: SystemTime,
}

const TIMES: &str = "draftvm-times";
/// The longest `errors` entry, in characters: 20 of them stay far under the 64 KiB a reader takes of a line (`cli/build.go`'s
/// `maxLine`), while a swiftc error is about 0.3 to 1.5 KB; the full line is in the log.
const ERROR_CHARS: usize = 400;

/// The last cached build into an empty kept tree and the last uncached one into an empty kept tree, for this lane,
/// repo and Xcode.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Times {
    pub(crate) cached_clean: Option<f64>,
    pub(crate) uncached: Option<f64>,
}

/// `cache: <status>, <hits> of <hits+misses>, <s> s; <next>; [a clean costs about <X> s, not <Y> s;
/// ]keep DerivedData`. `<next>` is the next build, incremental in the kept tree, except: a build refused before
/// xcodebuild ran says so; one whose envfile check failed after xcodebuild ran, a file there or a path that could not
/// be read (`envfile::Watch`), says that, in words true of both; a failed build whose counts were not read says
/// that; and any other failed build the cache counted no task for, cached or not, whose tree may hold nothing to be
/// incremental in, says it failed first. The clean clause comes only when both times are known.
pub(crate) fn result_line(r: &BuildResult, t: &Times) -> String {
    let clean = match (t.cached_clean, t.uncached) {
        (Some(x), Some(y)) => format!("a clean costs about {x:.0} s, not {y:.0} s; "),
        _ => String::new(),
    };
    let c = &r.cache;
    let off = |reason| c.status == Status::Off { reason };
    let counted = u64::from(c.hits) + u64::from(c.misses);
    let next = match (r.ran, off(Reason::EnvfileRefused), off(Reason::CountsUnavailable), r.ok, counted) {
        (false, ..) => "no xcodebuild ran",
        (_, true, ..) => {
            "xcodebuild ran, then the envfile check failed: no pass, and the next build is refused while it fails"
        }
        (_, _, true, false, _) => "the build failed and the cache's counts were not read",
        (_, _, _, false, 0) => "the build failed before the cache counted any task",
        _ => "the next build is incremental in the kept tree",
    };
    format!(
        "cache: {}, {} of {}, {:.1} s; {next}; {clean}keep DerivedData",
        c.status.label(),
        c.hits,
        counted,
        r.seconds,
    )
}

/// The times kept beside the kept tree `derived_data`; a missing or unreadable file knows none.
pub(crate) fn times(derived_data: &Path) -> Times {
    let v: Value = fs::read(times_file(derived_data))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    Times {
        cached_clean: v["cachedCleanSeconds"].as_f64(),
        uncached: v["uncachedSeconds"].as_f64(),
    }
}

/// True when the kept tree holds nothing but the last build's log and xcconfig: the next build is a clean one.
pub(super) fn kept_tree_is_empty(dir: &Path) -> io::Result<bool> {
    match fs::read_dir(dir) {
        Ok(entries) => {
            for e in entries {
                let name = e?.file_name();
                if name != LOG && name != XCCONFIG {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

/// Records a passing build into an empty kept tree: the cached clean time, or the uncached one.
pub(super) fn keep_time(derived_data: &Path, cached: bool, seconds: f64) -> io::Result<()> {
    let mut t = times(derived_data);
    *(if cached {
        &mut t.cached_clean
    } else {
        &mut t.uncached
    }) = Some(seconds);
    let mut v = serde_json::Map::new();
    for (k, x) in [
        ("cachedCleanSeconds", t.cached_clean),
        ("uncachedSeconds", t.uncached),
    ] {
        if let Some(x) = x {
            v.insert(k.into(), json!(x));
        }
    }
    fs::write(times_file(derived_data), Value::Object(v).to_string())
}

/// `derived/<lane>/<repo>/draftvm-times-<xcode build>.json` for the kept tree `derived/<lane>/<repo>/<xcode build>/`:
/// one file per Xcode, as the tree is, since a clean on another Xcode costs another time; beside the tree, not in it,
/// so a tree the agent deletes keeps its times and a kept tree holding only its log still counts as empty.
pub(super) fn times_file(derived_data: &Path) -> PathBuf {
    let xcode_build = derived_data.file_name().unwrap_or_default();
    derived_data
        .parent()
        .unwrap_or(derived_data)
        .join(format!("{TIMES}-{}.json", xcode_build.to_string_lossy()))
}

impl BuildResult {
    /// The `--json` line the Mac drivers read: flat keys, `status` as the result line spells it, `log` the absolute
    /// path in the kept tree, so its folder is the kept tree; `remarks` only when counted, `retried` only when the
    /// build ran once more for a file, `restored` only when the question before it found a file, and `errors` only on
    /// a failed build whose log holds located compiler errors: `count` of the distinct ones and `first`, up to 20
    /// (`memo`'s `ERRORS_MAX`) of them as the compiler printed them, so the agent need not open the log.
    pub(crate) fn to_json(&self) -> Value {
        let c = &self.cache;
        let mut v = json!({
            "ok": self.ok, "seconds": self.seconds, "status": c.status.label(), "hits": c.hits, "misses": c.misses,
            "overridden": self.overridden, "log": self.log.display().to_string(),
        });
        if let Some(Remarks { hits, misses }) = self.remarks {
            v["remarks"] = json!({"hits": hits, "misses": misses});
        }
        if let Some(Failure { errors, count }) = self.errors() {
            v["errors"] = json!({"count": count, "first": errors});
        }
        if let Some(file) = &self.retried {
            v["retried"] = json!(file.display().to_string());
        }
        if let Some(RestoreCounts {
            files,
            same,
            unrecorded,
            left,
        }) = self.restored
        {
            v["restored"] =
                json!({"files": files, "same": same, "unrecorded": unrecorded, "left": left});
        }
        v
    }

    /// The compiler errors of a failed build, read from its last run's part of its log, each cut at `ERROR_CHARS`; none for a pass, an unreadable log, or a failure
    /// the log names no located error for (`diagnostics`).
    fn errors(&self) -> Option<Failure> {
        if self.ok {
            return None;
        }
        let mut f = diagnostics(&read_from(&self.log, self.log_from).ok()?)?;
        for e in &mut f.errors {
            if let Some((i, _)) = e.char_indices().nth(ERROR_CHARS) {
                e.truncate(i);
                e.push('…');
            }
        }
        Some(f)
    }
}

#[cfg(test)]
#[path = "line_tests.rs"]
mod tests;
