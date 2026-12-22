//! A miss's wait for another build of its key, said as the kept tree's wait is: on stdout before it begins, and in
//! the build's log after it, so a build that waited out `Wanted::join` and built beside is told from one that never
//! waited.

use super::Why;
use crate::apppack::flight::{self, Flight};
use crate::apppack::Miss;
use std::path::Path;
use std::time::{Duration, Instant};

/// The flight of `key` under `locks`, waiting up to `wait` for another build of it, and how long this waited when
/// another held it. A lock that cannot be taken costs the single-flight, never the build, and says nothing.
pub(super) fn enter(
    locks: &Path,
    key: &str,
    wait: Duration,
    echo: bool,
) -> (Option<Flight>, Option<Duration>) {
    match flight::enter(locks, key, Duration::ZERO) {
        Ok(Some(free)) => return (Some(free), None),
        Ok(None) => {}
        Err(_) => return (None, None),
    }
    if echo {
        println!(
            "draftvm: another build of this key runs; waiting up to {} s for its pack",
            wait.as_secs()
        );
    }
    let t0 = Instant::now();
    let held = flight::enter(locks, key, wait).ok().flatten();
    (held, Some(t0.elapsed()))
}

/// How the wait for another build of the key ended, when this build then builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Joined {
    /// That build ended and left no pack to serve.
    Ended,
    /// It still ran at the end of the wait.
    StillRan,
    /// A pack is held that this checkout cannot be served: a file the build read outside the key, an installed file
    /// among them, holds other bytes here. No build that ends can cure that, so the key is let go.
    Unservable,
}

impl Joined {
    /// What a lookup under the key's flight that found no pack to serve says of the wait.
    pub(super) fn after(why: &Why) -> Joined {
        match why {
            Why::Missed(Miss::LearnedChanged { .. }) => Joined::Unservable,
            _ => Joined::Ended,
        }
    }
}

/// The log's line for a build that waited `waited` for another build of `key` and then built.
pub(super) fn said(key: &str, waited: Duration, joined: Joined) -> String {
    let waited = format!(
        "waited {:.1} s for another build of the key {key}",
        waited.as_secs_f64()
    );
    match joined {
        Joined::Ended => format!("{waited}; it left no pack to serve, so this build ran"),
        Joined::StillRan => format!(
            "{waited}, the most a miss waits; it still ran, so this build ran beside it (the first to store keeps its \
             pack)"
        ),
        Joined::Unservable => format!(
            "{waited}; the pack it holds cannot be served in this checkout, so this build let go of the key and ran \
             beside any other"
        ),
    }
}
