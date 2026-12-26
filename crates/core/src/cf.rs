//! In-process macOS CoreFoundation readers for property lists (`apppack::checks`) and user preferences
//! (`buildcache::args::defaults`), avoiding `defaults` and `plutil` subprocess spawns per build. Off macOS the stubs
//! return `None` so callers keep their subprocess paths.

/// What a CoreFoundation preference or plist dictionary lookup found for one key.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Pref {
    Missing,
    String(String),
    NonString,
}

#[cfg(target_os = "macos")]
mod mac_cf;

#[cfg(target_os = "macos")]
pub(crate) use mac_cf::{read_lane_defaults, read_plist_key, read_plist_keys};
#[cfg(not(target_os = "macos"))]
pub(crate) use no_cf::{read_lane_defaults, read_plist_key, read_plist_keys};

#[cfg(not(target_os = "macos"))]
mod no_cf {
    use crate::buildcache::args::defaults::Route;
    use crate::buildcache::StoredDefault;
    use std::error::Error;
    use std::io;
    use std::path::Path;
    use std::time::Duration;

    pub(crate) fn read_plist_key(_: &Path, _: &Path, _: &str) -> Option<io::Result<String>> {
        None
    }

    pub(crate) fn read_plist_keys<const N: usize>(
        _: &Path,
        _: &Path,
        _: &[&str; N],
    ) -> Option<io::Result<[String; N]>> {
        None
    }

    pub(crate) fn read_lane_defaults(
        _: &Path,
        _: &[Route],
        _: Duration,
    ) -> Option<Result<Option<StoredDefault>, Box<dyn Error>>> {
        None
    }
}

#[cfg(test)]
mod tests;
