//! The crash memory: a compiler that crashed in a lane's cached build, whose uncached rerun passed, is remembered
//! beside the kept tree for `TTL`, so the lane's next builds of the same build run uncached at once instead of
//! crashing first. Each such build otherwise paid a cached attempt and a rerun, and the kept tree, flipped between
//! the cached and the uncached settings, was rebuilt by both.
//!
//! "The same build" is the same lane, app and Xcode build (the file's place and name) and the same digest: the cached
//! build's settings with the checkout's map as its template, the agent's arguments, the scheme, the configuration and
//! the destination; the container is the kept tree's already. It ends with another Xcode build, another digest, the
//! hour, or the file deleted (the agent's retry). A cached build that passes forgets it too, but a cached build of
//! the same build never runs while it holds: only a build of another digest, or one after the hour, passes cached and
//! forgets. A memory that does not read, or one dated after now, is none.

use super::{line, BuildRequest};
use crate::buildcache::{checkout_templated, Env, Reason};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long a crash holds: at most one cached attempt that crashes, about a cached attempt's time lost, per lane and
/// hour, against a cache that comes back within the hour of a fixed pod or Xcode.
const TTL: Duration = Duration::from_secs(3600);

/// The most the file may hold: a few hundred bytes of JSON.
const MEMORY_MAX: u64 = 4096;

/// What is kept of the crash.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Memory {
    at_unix_ms: u64,
    /// `digest` of the cached build's settings and the agent's arguments.
    digest: String,
    /// The compiler that crashed, as its crash report names it.
    program: String,
}

/// A crash still remembered for this build: how long ago, and the file that holds it.
pub(super) struct Remembered {
    age: Duration,
    program: String,
    path: PathBuf,
}

impl Remembered {
    /// The build log's line: how old the crash is, how long it still holds, and how to end it sooner.
    pub(super) fn note(&self) -> String {
        format!(
            "{} crashed in this lane's cached build {} min ago: this build ran without the cache, off \
             (compiler_crashed), and so will the next for {} min more; delete {} to try the cache sooner",
            self.program,
            self.age.as_secs() / 60,
            TTL.saturating_sub(self.age).as_secs().div_ceil(60),
            self.path.display()
        )
    }
}

/// `derived/<lane>/<app>/draftvm-crashed-<xcode build>.json` for the kept tree `derived/<lane>/<app>/<xcode build>/`:
/// beside the times file (`line::times_file`), so another Xcode reads another.
fn path(derived_data: &Path) -> PathBuf {
    let times = line::times_file(derived_data);
    let name = times.file_name().unwrap_or_default().to_string_lossy();
    times.with_file_name(name.replacen("draftvm-times-", "draftvm-crashed-", 1))
}

/// The SHA-256, hex, of the cached build's `settings` and of `req`'s scheme, configuration, destination and agent's
/// arguments, one per line.
fn digest(settings: &[(String, String)], req: &BuildRequest) -> String {
    let mut h = Sha256::new();
    for (k, v) in settings {
        h.update(format!("{k}={v}\n"));
    }
    h.update("\0\n");
    for field in [&req.scheme, &req.configuration, &req.destination] {
        h.update(format!("{field}\n"));
    }
    h.update("\0\n");
    for a in &req.agent_args {
        h.update(format!("{a}\n"));
    }
    format!("{:x}", h.finalize())
}

/// What the crash memory says to `req` on `env`, the cached build's table, which nothing else runs uncached already
/// (`off`): the digest, kept for a rerun, and the crash when one holds.
pub(super) fn ask(
    env: &Env,
    req: &BuildRequest,
    off: Option<Reason>,
) -> (Option<String>, Option<Remembered>) {
    let digest = env
        .socket
        .is_some()
        .then(|| digest(&checkout_templated(&env.settings), req));
    let remembered = match (&digest, off) {
        (Some(d), None) => recent(&env.derived_data, d, SystemTime::now()),
        _ => None,
    };
    (digest, remembered)
}

/// After a rerun that passed without the cache, of a cached build of `digest` whose log `crashed` holds a compiler's
/// crash: the crash remembered, or a line in the build's `log` saying why not. An uncached build has no digest.
pub(super) fn remember(
    log: &Path,
    derived_data: &Path,
    digest: Option<&str>,
    crashed: &str,
) -> io::Result<()> {
    let Some(digest) = digest else {
        return Ok(());
    };
    let program = super::crashed_compiler(crashed).unwrap_or("a compiler");
    match keep(derived_data, digest, program, SystemTime::now()) {
        Ok(()) => Ok(()),
        Err(e) => super::log::note(
            log,
            &format!("the compiler's crash was not remembered: {e}"),
        ),
    }
}

/// The crash remembered for the kept tree `derived_data` and `digest` at `now`, if it holds; read through the
/// store's one read protocol (never a link, never blocking on a FIFO, within a bound).
fn recent(derived_data: &Path, digest: &str, now: SystemTime) -> Option<Remembered> {
    let path = path(derived_data);
    let bytes = crate::apppack::read_checked(&path, MEMORY_MAX).ok()?;
    let memory: Memory = serde_json::from_slice(&bytes).ok()?;
    let at = UNIX_EPOCH.checked_add(Duration::from_millis(memory.at_unix_ms))?;
    // A crash dated after now (a clock set back, a hand-written file) is none: it would hold until then and an hour.
    let age = now.duration_since(at).ok()?;
    (memory.digest == digest && age < TTL).then_some(Remembered {
        age,
        program: memory.program,
        path,
    })
}

/// Remembers that `program` crashed at `now` in a cached build of `digest`: written whole, beside it and renamed over.
fn keep(derived_data: &Path, digest: &str, program: &str, now: SystemTime) -> io::Result<()> {
    let memory = Memory {
        at_unix_ms: now
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64),
        digest: digest.to_string(),
        program: program.to_string(),
    };
    let path = path(derived_data);
    let tmp = half_written(&path);
    fs::write(&tmp, serde_json::to_vec(&memory)?)?;
    fs::rename(&tmp, &path)
}

/// Where the memory is written before it is renamed into place: one name, so a build killed in between leaves one
/// file, which the next memory or forget replaces or removes.
fn half_written(path: &Path) -> PathBuf {
    path.with_extension("json.tmp")
}

/// Forgets the crash after a cached build that passed, and what a killed build left half-written; none there, or
/// one that will not go, changes nothing.
pub(super) fn forget(derived_data: &Path) {
    let path = path(derived_data);
    // Their errors are no answer: a memory that stays is one of another digest, which no build of this one reads.
    let _ = fs::remove_file(half_written(&path));
    let _ = fs::remove_file(path);
}

#[cfg(test)]
mod tests;
