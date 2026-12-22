//! What a pack's learned inputs may hold and still be worth a lookup's checks: the caps a build's record is held to,
//! and the one check a build's record passes, so a pack costs a lookup no more
//! than one this Mac recorded.

use super::Learned;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// The most hashed learned inputs a pack keeps, and the most bytes they add up to, since every lookup hashes each of
/// them; and the most installed files it keeps, since every lookup stats each. A build past any is not recorded. The
/// bare React Native app's builds read three files outside the recipe and 10,071 installed ones.
pub(super) const CAPS: Caps = Caps {
    hashed: 2048,
    bytes: 256 << 20,
    installed: 100_000,
};
/// What a recorded build may have read and still be worth a lookup's checks.
pub(super) struct Caps {
    pub hashed: usize,
    pub bytes: u64,
    pub installed: usize,
}

impl Caps {
    /// A build past a cap is not recorded: its pack's every lookup would cost more than the cap's work.
    pub(super) fn hold(&self, hashed: usize, bytes: u64, installed: usize) -> Result<(), String> {
        if hashed > self.hashed || bytes > self.bytes {
            return Err(format!(
                "the build read more than {} files or {} bytes outside the recipe",
                self.hashed, self.bytes
            ));
        }
        if installed > self.installed {
            return Err(format!(
                "the build read more than {} installed files",
                self.installed
            ));
        }
        Ok(())
    }
}

/// Whether a record's hashed learned inputs and its installed rows are within `CAPS`, each hashed input sized where it
/// is now under the checkout at `root` (one `stat` each, through links as `hash_learned` reads it, after the count
/// holds; a file gone or not a regular file counts nothing, and the lookup then finds it changed), and none listed
/// twice, which no build writes.
pub(in crate::apppack) fn admit(
    hashed: &[Learned],
    installed: usize,
    root: &Path,
) -> Result<(), String> {
    let mut names = BTreeSet::new();
    if let Some(twice) = hashed.iter().find(|l| !names.insert(l.name())) {
        return Err(format!(
            "the learned input {} is listed twice",
            twice.name()
        ));
    }
    CAPS.hold(hashed.len(), 0, installed)?;
    let bytes = hashed
        .iter()
        .map(|l| {
            fs::metadata(l.file(root))
                .ok()
                .filter(|m| m.is_file())
                .map_or(0, |m| m.len())
        })
        .fold(0u64, u64::saturating_add);
    CAPS.hold(hashed.len(), bytes, installed)
}
