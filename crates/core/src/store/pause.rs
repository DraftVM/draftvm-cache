//! Pauses planted at named points of the store's code, for the tests that replay a race: a plain field rather than
//! `cfg(test)`, as `Fault` is, so the tests run the code the service runs. With none planted a point
//! costs one relaxed load.

use crate::lock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;

/// What a planted pause runs when its point is reached: typically "say so, then wait to be let go".
pub(crate) type Hook = Box<dyn FnOnce() + Send>;

/// The load read the index and the flag, and has not read the blob's bytes yet.
pub(crate) const LOAD_CHECKED: &str = "load: index and flag read";
/// The load found the bytes bad or the file gone, and has not taken `replacing` yet.
pub(crate) const LOAD_FAILED: &str = "load: bad or gone, before the lock";
/// The load read the file again under `replacing`, found it gone, and has not taken it out of the index yet.
pub(crate) const LOAD_GONE: &str = "load: gone again, before the index";
/// The eviction took its blobs out of the index, and has not scanned the keys or deleted a file yet.
pub(crate) const EVICT_UNINDEXED: &str = "evict: out of the index";
/// The eviction read every value file for the keys naming its blobs, and has dropped no key and deleted no blob yet.
pub(crate) const EVICT_SCANNED: &str = "evict: keys scanned";
/// The eviction dropped a key its scan found, and has nothing more of that key to delete.
pub(crate) const EVICT_KEY_DROPPED: &str = "evict: a key dropped";
/// `finish` scanned the keys, and has not taken `replacing` yet.
pub(crate) const FINISH_SCANNED: &str = "finish: keys scanned";
/// A Save's file is in place, and the blob is not indexed yet.
pub(crate) const SAVE_LANDED: &str = "save: file in place, before the index";
/// A save by clone made its clone in `tmp/`, and has not hashed it yet.
pub(crate) const SAVE_CLONED: &str = "save: cloned, before the hash";
/// A put landed a new value and found a blob it names not held, and has not taken `replacing` to refuse it yet.
pub(crate) const PUT_UNHELD: &str = "put: a blob not held, before the refusal";
/// A refused put checked its blobs again under `replacing`, found one still not held, and has not dropped its value.
pub(crate) const PUT_REFUSING: &str = "put: still not held, before the drop";
/// A put read the held value of a key it found held, and has not decided what to do with it yet.
pub(crate) const PUT_HELD: &str = "put: held value read";
/// A put found the held value torn, gone or naming a blob not held, and has not taken `replacing` to replace it yet.
pub(crate) const PUT_REPLACING: &str = "put: held value to replace, before the lock";
/// A put read the held value again under `replacing`, found it still to replace, and has not removed it yet.
pub(crate) const PUT_REPLACE_LOCKED: &str = "put: held value to replace, under the lock";
/// A put found its key new, and has not landed the value yet.
pub(crate) const PUT_NEW: &str = "put: key new, before the value";
/// A replacing put removed the old value, and has not landed its own yet.
pub(crate) const PUT_REPLACED: &str = "put: old value removed, before the value";

#[derive(Default)]
pub(crate) struct Pauses {
    armed: AtomicBool,
    planted: Mutex<Vec<(&'static str, Hook)>>,
}

impl Pauses {
    /// Runs `hook` the next time `point` is reached, once.
    #[cfg(test)]
    pub(crate) fn plant(&self, point: &'static str, hook: Hook) {
        lock(&self.planted).push((point, hook));
        self.armed.store(true, Relaxed);
    }

    pub(super) fn at(&self, point: &str) {
        if !self.armed.load(Relaxed) {
            return;
        }
        let hook = {
            let mut planted = lock(&self.planted);
            let i = planted.iter().position(|(p, _)| *p == point);
            i.map(|i| planted.remove(i).1)
        };
        if let Some(hook) = hook {
            hook();
        }
    }
}
