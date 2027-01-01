//! Pauses planted at named points of a build with its pack, for the tests that replay a race between two builds
//! (`tests/after_launch.rs`): a plain static rather than `cfg(test)`, as the store's `store/pause.rs` is, so the
//! tests run the code a build runs. With none planted a point costs one relaxed load. Keyed by the kept
//! tree as well, so tests that run at once never reach each other's.

use crate::lock;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;

/// The app is launched and watched, and the record's reads and clean-up are done (beside the launch, or after the
/// start when it ended before one) but its write has not begun (`keep.rs`).
pub(super) const LAUNCHED: &str = "keep: launched, before the record";

/// What a planted pause runs when its point is reached: typically "say so, then wait to be let go".
pub(super) type Hook = Box<dyn FnOnce() + Send>;

static ARMED: AtomicBool = AtomicBool::new(false);
static PLANTED: Mutex<Vec<(&'static str, PathBuf, Hook)>> = Mutex::new(Vec::new());

/// Runs `hook` the next time a build of the kept tree at `tree` reaches `point`, once.
#[cfg(test)]
pub(super) fn plant(point: &'static str, tree: &Path, hook: Hook) {
    lock(&PLANTED).push((point, tree.to_path_buf(), hook));
    ARMED.store(true, Relaxed);
}

/// A build of the kept tree at `tree` reaches `point`.
pub(super) fn at(point: &str, tree: &Path) {
    if !ARMED.load(Relaxed) {
        return;
    }
    let hook = {
        let mut planted = lock(&PLANTED);
        let i = planted
            .iter()
            .position(|(p, t, _)| *p == point && t == tree);
        i.map(|i| planted.remove(i).2)
    };
    if let Some(hook) = hook {
        hook();
    }
}
