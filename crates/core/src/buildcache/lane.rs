//! What is one lane's on the cache root: its folders.

use super::env::canonical;
use super::BuildCache;
use std::path::PathBuf;

/// The lanes' Swift packages, on the cache root.
pub(super) const SPM: &str = "spm";

impl BuildCache {
    /// The lane's Swift packages, on the cache root, and its repos' own entries, a folder each: every lane's
    /// its own, since what a build script leaves there the next build runs.
    pub(crate) fn packages(&self) -> PathBuf {
        canonical(&self.root).join(SPM).join(&self.lane)
    }

    pub(crate) fn repo(&self) -> PathBuf {
        canonical(&self.root).join("repo").join(&self.lane)
    }

    /// Xcode's own plugin store for this lane and Xcode, `plugin/<lane>/<xcode build>` on the cache root: the same
    /// string for a lane on every Mac, since the path enters a bridging header's PCH key.
    pub(crate) fn plugin_store(&self) -> PathBuf {
        canonical(&self.root)
            .join("plugin")
            .join(&self.lane)
            .join(&self.xcode_build)
    }

    /// The lane's module cache for this Xcode, `modules/<lane>/<xcode build>` on the cache root, beside its plugin store
    /// (`DEFAULTS`).
    pub(crate) fn module_cache(&self) -> PathBuf {
        canonical(&self.root)
            .join("modules")
            .join(&self.lane)
            .join(&self.xcode_build)
    }
}
