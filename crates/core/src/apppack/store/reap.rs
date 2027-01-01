//! The app store's reaper: the store kept within a bound, by last hit. It deletes records oldest first, then the
//! blobs no record names, and never anything younger than the grace: a record lands its blobs before its key and
//! touches the ones it found held, and a hit touches its record, so whatever a record or a hit in flight holds is
//! young. Every `build` may run one; two at once delete the same files and each counts what its own call removed.

use super::{Record, Store, BLOBS, KEYS, TMP};
use crate::apppack::device::Hashes;
use crate::apppack::snapshot::Snapshot;
use crate::apppack::{AppPacks, PackKey, Reaped};
use crate::store::{entries, remove_if_present};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// What the layout before versions put directly in `apps/`, removed by the reaper.
const OLD_LAYOUT: [&str; 3] = ["keys", "blobs", "tmp"];

/// Entries this build's own reaper leaves alone when it runs beside the launch, before the record and its replace
/// (`build/pack/keep.rs`): this build's snapshot in `tmp/`, any pack held under its `key` in `keys/`, and the blobs it
/// landed in `blobs/`.
#[derive(Default)]
struct Spare<'a> {
    tmp: Option<&'a OsStr>,
    key: Option<&'a str>,
    blobs: BTreeSet<&'a str>,
}

/// How long a blob with no record, a temporary file or a just-used record is left alone: a record takes seconds. A
/// build's blobs land before its install and launch, and its record touches each again before it names them.
pub(in crate::apppack) const REAP_GRACE: Duration = Duration::from_secs(600);

// A build lands its product's blobs before the install and names them in a record only after the launch.
// `Devices::start` at the real tool's limits (another build's turn on the device waited out, `device.rs`' `turn`, the
// container asked, an install, the container asked again, a launch and its watch: 420.5 s) stays under the grace, so
// another build's reaper rarely takes such a blob first. The record's own git and sqlite runs can take the span past
// it (six git runs and a query of 30 s each, 631 s in all); the record then lands again from the product's copy what
// went (`Store::keep_landed`), which is what keeps a pack whole, not this bound.
const _: () = {
    let l = crate::apppack::device::simctl::Limits::REAL;
    let turn = l.install.as_millis() + l.launch.as_millis() + l.slack.as_millis();
    let start = turn
        + 2 * l.list.as_millis()
        + l.install.as_millis()
        + l.launch.as_millis()
        + l.launch_watch.as_millis();
    assert!(start < REAP_GRACE.as_millis());
};
/// The most records kept, so a miss's scan of their heads stays milliseconds: a native app adds one per edit built.
pub(in crate::apppack) const KEYS_MAX: usize = 512;

fn old(path: &Path, now: SystemTime, grace: Duration) -> bool {
    let modified = fs::symlink_metadata(path).and_then(|m| m.modified()).ok();
    modified.is_some_and(|at| now.duration_since(at).is_ok_and(|age| age >= grace))
}

/// Deletes what is at `path`, a folder with all it holds: true when this call deleted it. What a folder under the
/// store's folders is (a blob turned into one, a killed build's snapshot) is no write in flight once old.
fn remove(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path).map(|()| true),
        Ok(_) => remove_if_present(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

impl Store {
    /// One pass over the store: old temporary files and folders, records past the bound by last hit, then the blobs
    /// no record names. An entry that cannot be read or deleted is counted (`Reaped::skipped`) and passed over, so
    /// one bad name never stops a pass and the store stays within its bound but for it; lengths a record states add
    /// up saturating, so no record can wrap the bound or stop the pass.
    #[cfg(test)]
    pub(in crate::apppack) fn reap(
        &self,
        max_bytes: u64,
        now: SystemTime,
        grace: Duration,
    ) -> io::Result<Reaped> {
        self.reap_sparing(max_bytes, now, grace, &Spare::default())
    }

    /// `reap`, leaving `spare`'s entries alone even when older than `grace` or past the bound (`AppPacks::reap_for_build`).
    fn reap_sparing(
        &self,
        max_bytes: u64,
        now: SystemTime,
        grace: Duration,
        spare: &Spare<'_>,
    ) -> io::Result<Reaped> {
        let mut reaped = Reaped::default();
        let gone = |path: &Path, reaped: &mut Reaped| match remove(path) {
            Ok(done) => done,
            Err(_) => {
                reaped.skipped += 1;
                false
            }
        };
        for tmp in entries(&self.dir.join(TMP))?.iter().filter(|p| {
            spare.tmp.is_none_or(|keep| p.file_name() != Some(keep)) && old(p, now, grace)
        }) {
            gone(tmp, &mut reaped);
        }
        // Newest hit first; a record that does not parse is torn or foreign, and old enough it is no write in flight.
        let mut keys: Vec<_> = entries(&self.dir.join(KEYS))?
            .into_iter()
            .filter_map(|p| Some((fs::symlink_metadata(&p).ok()?.modified().ok()?, p)))
            .collect();
        keys.sort_by(|a, b| b.cmp(a));
        let (mut kept, mut bytes, mut count) = (BTreeSet::new(), 0u64, 0usize);
        for (_, path) in &keys {
            let name = path.file_name().and_then(|n| n.to_str());
            let record = name.and_then(|n| {
                Record::parse(&super::read::read(path, super::read::RECORD_MAX).ok()?, n)
            });
            // Never spare a hostile directory, link or FIFO planted at `keys/<spare.key>`: only regular files stay protected.
            let spared = spare.key.is_some_and(|keep| name == Some(keep))
                && fs::symlink_metadata(path).is_ok_and(|m| m.is_file());
            let keep = spared || !old(path, now, grace);
            let Some(record) = record else {
                if !keep && gone(path, &mut reaped) {
                    reaped.keys += 1;
                }
                continue;
            };
            let blobs = record.blobs();
            let len = |id: &str, known: Option<u64>| {
                known.or_else(|| Some(fs::symlink_metadata(self.blob(id)).ok()?.len()))
            };
            let new = blobs.iter().filter(|(id, _)| !kept.contains(*id));
            let cost = new
                .filter_map(|(id, known)| len(id, *known))
                .fold(0u64, u64::saturating_add);
            if keep || (count < KEYS_MAX && bytes.saturating_add(cost) <= max_bytes) {
                bytes = bytes.saturating_add(cost);
                count += 1;
                kept.extend(blobs.into_iter().map(|(id, _)| id.to_string()));
            } else if gone(path, &mut reaped) {
                reaped.keys += 1;
            }
        }
        for blob in entries(&self.dir.join(BLOBS))? {
            let named = blob
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| kept.contains(n) || spare.blobs.contains(n));
            if !named && old(&blob, now, grace) {
                let len = fs::symlink_metadata(&blob).map(|m| m.len()).unwrap_or(0);
                if gone(&blob, &mut reaped) {
                    reaped.blobs += 1;
                    reaped.bytes = reaped.bytes.saturating_add(len);
                }
            }
        }
        Ok(reaped)
    }
}

impl AppPacks {
    /// Evicts packs by last hit, oldest first, until the store is within `max_bytes`, then the blobs no pack names;
    /// never anything a record or a hit in flight could hold (`store/reap.rs`).
    #[cfg(test)]
    pub(crate) fn reap(&self, max_bytes: u64) -> io::Result<Reaped> {
        self.reap_with(max_bytes, &Spare::default())
    }

    /// `reap`, sparing what this build still holds before its record and replace run (`build/pack/keep.rs`): its
    /// snapshot in `tmp/`, any pack held under `key` in `keys/`, and the blobs `hashes` names in `blobs/`. Because
    /// this pass runs before `write_record`, a newly stored pack can sit at most one record past `KEYS_MAX` or
    /// `APPS_BYTES` until the next miss's pass.
    pub(crate) fn reap_for_build(
        &self,
        max_bytes: u64,
        key: &PackKey,
        snapshot: &Snapshot,
        hashes: Option<&Hashes>,
    ) -> io::Result<Reaped> {
        let spare = Spare {
            tmp: snapshot.dir_name(),
            key: Some(key.as_str()),
            blobs: hashes.map(|h| h.blobs().collect()).unwrap_or_default(),
        };
        self.reap_with(max_bytes, &spare)
    }

    fn reap_with(&self, max_bytes: u64, spare: &Spare<'_>) -> io::Result<Reaped> {
        // The layout before versions, which no binary of a layout reads: a one-time miss for whoever used it.
        for old in OLD_LAYOUT {
            let _ = fs::remove_dir_all(self.shared.join(old));
        }
        self.store
            .reap_sparing(max_bytes, SystemTime::now(), REAP_GRACE, spare)
    }
}

#[cfg(test)]
mod tests;
