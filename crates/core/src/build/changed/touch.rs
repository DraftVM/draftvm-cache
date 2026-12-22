//! Where the runner may set the time of a file a build read, and how (`touch`): for the restore's touch before a build
//! (`restored`) and the retry's after a cached one (`Passed::touch`).

mod place;

use crate::apppack::flight::locked_by;
use place::Place;
use std::fs::{self, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// What `touch` left as it was, each file by the path it was asked by.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::build) struct Left {
    /// The checkout it was asked of, by its real path; none when every checkout found holds the home.
    pub(in crate::build) checkout: Option<PathBuf>,
    /// Whose time could not be set: one gone or that does not open, no regular file now, or another runner's past
    /// `LOCK_WAIT`.
    pub(in crate::build) unset: Vec<PathBuf>,
    /// That share their file with another name, and of which no copy of their own could be made beside them.
    pub(in crate::build) shared: Vec<PathBuf>,
    /// Whose real path is outside the checkout: a package store's, another checkout's or the system's file.
    pub(in crate::build) outside: Vec<PathBuf>,
}

impl Left {
    /// How many files were left, every way.
    pub(in crate::build) fn count(&self) -> usize {
        self.unset.len() + self.shared.len() + self.outside.len()
    }

    /// The log's lines, one for each way a file was left: none when every file got its time.
    pub(in crate::build) fn lines(&self) -> Vec<String> {
        // the first file and how many more, as the restore's own line names them: a store's whole tree can be left
        let names = |files: &[PathBuf]| {
            let first = files
                .first()
                .map(|f| f.display().to_string())
                .unwrap_or_default();
            format!(
                "{first}{}",
                super::and_more(files.len().saturating_sub(1), "")
            )
        };
        let mut lines = Vec::new();
        if !self.unset.is_empty() {
            lines.push(format!(
                "the modification time of {} could not be set to now: {MAY_NOT}",
                names(&self.unset)
            ));
        }
        if !self.shared.is_empty() {
            lines.push(format!(
                "the modification time of {} was left as it was: each shares its file with another name (a package \
                 store's hard link), whose time would move too, and no copy of its own could be made beside it: \
                 {MAY_NOT}",
                names(&self.shared)
            ));
        }
        if !self.outside.is_empty() {
            let checkout = match &self.checkout {
                Some(c) => format!(
                    "outside the checkout {} (a package store's, another checkout's or the system's file, which other \
                     builds read too)",
                    c.display()
                ),
                None => "under no checkout: every checkout named holds the home, and so other builds' files"
                    .to_string(),
            };
            lines.push(format!(
                "the modification time of {} was left as it was: each is {checkout}: {MAY_NOT}",
                names(&self.outside)
            ));
        }
        lines
    }
}

/// What a file whose time stays as it was costs: every line of `Left::lines` ends so.
const MAY_NOT: &str = "the next run may not compile again what read it";

/// Sets the modification time of each of `files` to now, where the runner may: only a file whose real path, through
/// any link, is under `checkout` (by its real path too), never a package store's, another checkout's or the system's,
/// which other builds read too, and none with no checkout; and a file that shares its file with another name (a
/// package store's hard link, `st_nlink` over 1) is first made its own, cloned beside itself and the clone renamed
/// over it, so that only this checkout's name gets the new time. Only the time moves, never the bytes, and to a whole
/// second later than the touch began in, waited for only when a file is under the checkout (`next_second`). Returns
/// what it left.
pub(in crate::build) fn touch(files: &[PathBuf], checkout: Option<&Path>) -> Left {
    touch_by(files, checkout, LOCK_WAIT)
}

/// `touch` with `wait` for other runners' locks, all its files together, where a test pins that the budget is shared.
fn touch_by(files: &[PathBuf], checkout: Option<&Path>, wait: Duration) -> Left {
    // Real paths are compared, so the checkout's is taken here, whoever names it.
    let checkout = checkout.map(super::real);
    let mut left = Left {
        checkout,
        unset: Vec::new(),
        shared: Vec::new(),
        outside: Vec::new(),
    };
    let mut under = Vec::new();
    for file in files {
        match fs::canonicalize(file) {
            Err(_) => left.unset.push(file.clone()),
            Ok(real)
                if left
                    .checkout
                    .as_deref()
                    .is_some_and(|c| real.starts_with(c)) =>
            {
                under.push((file, real))
            }
            Ok(_) => left.outside.push(file.clone()),
        }
    }
    if under.is_empty() {
        return left;
    }
    let now = next_second();
    let until = Instant::now() + wait;
    for (file, real) in under {
        match touch_one(&real, now, until) {
            Ok(()) => {}
            Err(Untouched::Unset) => left.unset.push(file.clone()),
            Err(Untouched::Shared) => left.shared.push(file.clone()),
        }
    }
    left
}

/// Now, once the whole second after the one it was called in has begun.
fn next_second() -> SystemTime {
    let now = SystemTime::now();
    let Ok(since) = now.duration_since(UNIX_EPOCH) else {
        return now;
    };
    thread::sleep(Duration::from_secs(since.as_secs() + 1).saturating_sub(since));
    SystemTime::now()
}

/// Why `touch` left a file's time as it was.
enum Untouched {
    Unset,
    Shared,
}

/// How many times `touch_one_by` opens a file whose name moved on to another file while it waited for its lock: the
/// second is another runner's clone (`Place::own`), which has one name, so no runner moves it on again; a name that
/// moves on once more is something replacing the file, which is left named.
const TRIES: usize = 2;

/// How long one `touch` waits for other runners' locks, all its files together, once its wait for the next second is
/// over, before it leaves each file still held named: a clone and a rename take milliseconds, and a runner that holds
/// a lock longer is stopped (a debugger, `SIGSTOP`), so a build pays at most this, never a hang.
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// `touch` of one file by its real path, under the checkout: opened without following a link put there since and
/// without blocking (a FIFO in its place is no regular file, never a hang), locked by `until`, made its own when
/// shared, then its time set to `now`.
fn touch_one(real: &Path, now: SystemTime, until: Instant) -> Result<(), Untouched> {
    touch_one_by(real, now, until, || (), || ())
}

/// `touch_one` with `locked` run once the file it first opened is locked, where a test lets another runner in, and
/// `checked` once its path is checked, where a test swaps a folder on it.
fn touch_one_by(
    real: &Path,
    now: SystemTime,
    until: Instant,
    locked: impl FnOnce(),
    checked: impl FnOnce(),
) -> Result<(), Untouched> {
    let (mut locked, mut checked) = (Some(locked), Some(checked));
    for _ in 0..TRIES {
        let opened = open(real).map_err(|_| Untouched::Unset)?;
        // Held until this try ends: a runner of another kept tree of the checkout making the same shared file its own
        // waits here, then finds the name moved on to that clone and starts over, where it removed the other's clone
        // or set the store's time. A volume that refuses the lock leaves that race.
        if !locked_by(&opened, until) {
            return Err(Untouched::Unset);
        }
        if let Some(hook) = locked.take() {
            hook();
        }
        let meta = opened.metadata().map_err(|_| Untouched::Unset)?;
        if !meta.is_file() {
            return Err(Untouched::Unset);
        }
        // Its folder still at its real path's folder and its name there still the file opened: a link put at its last
        // name or at a folder on its way while it waited (a package manager placing a folder again) would lead to the
        // store's file, and another runner's clone renamed over it is started over on. Its folder is then held, so a
        // swap after this check moves nothing the touch makes (`place`).
        let Some(place) = Place::checked(real, &meta) else {
            continue;
        };
        if let Some(hook) = checked.take() {
            hook();
        }
        let set = |f: &fs::File| f.set_modified(now).map_err(|_| Untouched::Unset);
        if meta.nlink() == 1 {
            return set(&opened);
        }
        return set(&place.own(&opened, &meta).map_err(|_| Untouched::Shared)?);
    }
    Err(Untouched::Unset)
}

/// The file at `real` opened to read, without following a last link or waiting for a FIFO's writer.
fn open(real: &Path) -> io::Result<fs::File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(real)
}

#[cfg(test)]
mod tests;
