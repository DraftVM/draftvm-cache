//! The lanes' module caches as `Stats` reports them: how many lanes hold one for this service's Xcode build,
//! `modules/<lane>/<xcode build>`, and the bytes of their files. The reaper's tick measures them, since a walk of
//! every lane's modules can outlast the one second `cas-stats` waits for `Stats`.

use super::{blocking, Service};
use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;

/// How many folders down a walk reads: clang's module cache is a context's folder, then its modules, so 4 is room to
/// spare and a link loop or a planted tree costs nothing past it.
const DEPTH: u32 = 4;

impl Service {
    /// Measures the module caches of this Xcode build under the cache root and keeps the counts for `Stats`.
    pub(super) async fn measure_modules(&self) {
        let (modules, xcode_build) = (
            self.plugin_root.with_file_name("modules"),
            self.xcode_build(),
        );
        if let Ok((lanes, bytes)) = blocking(move || measure(&modules, &xcode_build)).await {
            self.module_caches.store(lanes, Relaxed);
            self.module_cache_bytes.store(bytes, Relaxed);
        }
    }
}

/// The lanes with a `<lane>/<xcode build>` folder under `modules`, and the bytes of the files in them, never through
/// a link, at the lane or the Xcode build or below.
pub(super) fn measure(modules: &Path, xcode_build: &str) -> (u64, u64) {
    let Ok(lanes) = fs::read_dir(modules) else {
        return (0, 0);
    };
    lanes
        .flatten()
        .filter(|lane| lane.file_type().is_ok_and(|t| t.is_dir()))
        .map(|lane| lane.path().join(xcode_build))
        .filter(|dir| fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()))
        .fold((0, 0), |(n, bytes), dir| {
            (n + 1, bytes + tree_bytes(&dir, 0))
        })
}

/// The bytes of the regular files under `dir`, `DEPTH` folders down at most; a link is not followed, and an entry that
/// cannot be read counts nothing.
fn tree_bytes(dir: &Path, depth: u32) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() && depth < DEPTH => tree_bytes(&e.path(), depth + 1),
            Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two lanes of this Xcode build and one of another: two lanes, the bytes of this build's files at every depth
    /// within `DEPTH`, none past it, none through a link, none of the other build's.
    #[test]
    fn the_lanes_and_bytes_of_this_xcode_builds_module_caches() {
        let d = crate::tests::scratch("modules-measure");
        let m = d.join("modules");
        for (path, len) in [
            ("a/27B52/ctx/Foundation-1.pcm", 100),
            ("a/27B52/modules.timestamp", 0),
            ("b/27B52/ctx/UIKit-2.pcm", 30),
            ("b/27B52/1/2/3/4/5/deep.pcm", 7),
            ("b/27C10/ctx/Other.pcm", 1000),
        ] {
            let p = m.join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, vec![0u8; len]).unwrap();
        }
        std::os::unix::fs::symlink(m.join("b/27C10"), m.join("a/27B52/link")).unwrap();
        assert_eq!(measure(&m, "27B52"), (2, 130));
        assert_eq!(measure(&m, "27C10"), (1, 1000));
        assert_eq!(measure(&d.join("none"), "27B52"), (0, 0));
        // Never through a link: a lane folder or an Xcode build's that is one counts nothing.
        std::os::unix::fs::symlink(m.join("b"), m.join("c")).unwrap();
        fs::create_dir_all(m.join("e")).unwrap();
        std::os::unix::fs::symlink(m.join("b/27C10"), m.join("e/27B52")).unwrap();
        assert_eq!(measure(&m, "27B52"), (2, 130));
    }

    #[test]
    fn an_unreadable_lane_is_not_counted_and_an_unreadable_folder_counts_no_bytes() {
        use std::os::unix::fs::PermissionsExt;
        let d = crate::tests::scratch("modules-unreadable");
        let m = d.join("modules");
        for (path, len) in [
            ("a/27B52/F.pcm", 100),
            ("b/27B52/U.pcm", 30),
            ("c/27B52/V.pcm", 5),
        ] {
            let p = m.join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, vec![0u8; len]).unwrap();
        }
        let mode = |p: &str, mode: u32| {
            fs::set_permissions(m.join(p), fs::Permissions::from_mode(mode)).unwrap()
        };
        mode("a", 0o000);
        mode("c/27B52", 0o000);
        let seen = measure(&m, "27B52");
        mode("a", 0o700);
        mode("c/27B52", 0o700);
        assert_eq!(seen, (2, 30));
    }
}
