//! What a killed build leaves in `apps/`: a key's or a device's lock file (its kernel lock gone with the build), a
//! device's staging folder with a bundle half made, a device record's temp file; and the record of a device not used
//! for `DEVICE_AGE`, which is most likely gone (every session's device is a new one). Each is removed under its own
//! lock, taken without waiting, so nothing a running build holds is touched: a holder removes its lock file as it
//! leaves, and a waiter that then locks the removed file starts over (`flight::lock`).

use crate::apppack::flight;
use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// How many things one build removes at most: a killed build leaves at most three, so a few builds clear what a crash
/// storm left; every entry is looked at, so no number of device records keeps the sweep from a staging folder.
const SWEEP_MAX: usize = 256;

/// How long a device's record stays unused before it is taken for a device that is gone: knowing for sure would cost
/// a `simctl list` on every build. A device used again after it costs one install. A record is marked used on every
/// hit that trusts it (`Devices::start`). 30 days, in seconds.
const DEVICE_AGE: Duration = Duration::from_secs(2_592_000);

/// Removes what killed builds and gone devices left under `apps`; how many it removed.
pub(super) fn sweep(apps: &Path) -> usize {
    sweep_at(apps, SystemTime::now())
}

fn sweep_at(apps: &Path, now: SystemTime) -> usize {
    let mut removed = 0;
    let entries = ["locks", "devices"].into_iter().flat_map(|dir| {
        let dir = apps.join(dir);
        let names = fs::read_dir(&dir).into_iter().flatten().flatten();
        names.map(move |e| (dir.clone(), e.file_name()))
    });
    // Listed whole, lock files first: a temp file's or a staging folder's turn makes and removes its owner's lock
    // file, so a lock file listed after them would be gone uncounted, and the count would follow the folder's order
    // (APFS and ext4 differ). The list is as long as the two folders, which `DEVICE_AGE` bounds: a name per entry.
    let mut entries: Vec<_> = entries.collect();
    entries.sort_by_key(|(_, name)| Path::new(name).extension() != Some(OsStr::new("lock")));
    for (dir, name) in entries {
        if removed >= SWEEP_MAX {
            break;
        }
        let Some(name) = name.to_str() else {
            continue;
        };
        let (owner, kind) = name.rsplit_once('.').unwrap_or((name, ""));
        let lock = dir.join(format!("{owner}.lock"));
        let left = dir.join(name);
        let under_lock = |remove: &dyn Fn() -> bool| match flight::lock(&lock, Duration::ZERO) {
            Ok(Some(_turn)) => remove(),
            _ => false,
        };
        let gone = match kind {
            // Taken without O_CREAT and dropped (the drop removes the file): a live holder dropping its lock between
            // our directory read and open never causes a phantom lock to be created and counted.
            "lock" => matches!(flight::try_lock_existing(&lock), Ok(Some(_))),
            "staging" | "tmp" if dir.ends_with("devices") => {
                // Skip taking `<udid>.lock` if `Devices::recorded` already cleared the entry between listing and sweep.
                fs::symlink_metadata(&left).is_ok()
                    && under_lock(&|| match fs::symlink_metadata(&left) {
                        Ok(m) if m.is_dir() => fs::remove_dir_all(&left).is_ok(),
                        Ok(_) => fs::remove_file(&left).is_ok(),
                        Err(_) => false,
                    })
            }
            // A device's record, unused for long: most likely the device is gone.
            "" if dir.ends_with("devices") && unused_for(&left, now, DEVICE_AGE) => {
                under_lock(&|| unused_for(&left, now, DEVICE_AGE) && fs::remove_file(&left).is_ok())
            }
            _ => false,
        };
        removed += usize::from(gone);
    }
    removed
}

/// Whether the file at `path` was last written `age` or more before `now`.
fn unused_for(path: &Path, now: SystemTime, age: Duration) -> bool {
    let at = fs::symlink_metadata(path).and_then(|m| m.modified()).ok();
    at.is_some_and(|at| now.duration_since(at).is_ok_and(|d| d >= age))
}

#[cfg(test)]
mod tests;
