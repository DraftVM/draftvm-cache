//! A process test's folder under the temp folder, gone with the test: one left per run reached 79 GB on a Mac.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A test's folder, removed when dropped, a failed test's too.
pub struct Root(PathBuf);

impl std::ops::Deref for Root {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.0).is_err() {
            // A test, or the script its build ran, may have closed a folder against deletion.
            let _ = Command::new("chmod")
                .args(["-R", "u+rwx"])
                .arg(&self.0)
                .status();
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// A fresh folder under the temp folder, named `name` and this process.
pub fn root(name: &str) -> Root {
    let root = std::env::temp_dir().join(format!("dvw-{name}-{}", std::process::id()));
    // A killed run of the same pid may have left it; none is fine.
    let _cleared = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    Root(root)
}
