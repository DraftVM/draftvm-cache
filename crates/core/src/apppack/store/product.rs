//! A product, the built `.app`, in and out of the store: its files landed as blobs with what else the bundle holds
//! (links, empty folders), and a pack's entries cloned back into a bundle.

use super::Store;
use crate::apppack::manifest::join;
use crate::fs_at::{c_path, clone_at};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The most entries a product may hold: a React Native host has a few hundred files, a large app a few thousand.
pub(in crate::apppack) const ENTRIES_MAX: usize = 100_000;

/// One thing in a bundle, at a path relative to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, tag = "kind")]
pub(in crate::apppack) enum Entry {
    File {
        path: String,
        sha256: String,
        bytes: u64,
        exec: bool,
    },
    /// A symlink and its target, as written.
    Link { path: String, to: String },
    /// A folder with nothing in it; every other folder is implied by what it holds.
    Dir { path: String },
}

impl Entry {
    pub(in crate::apppack) fn path(&self) -> &str {
        match self {
            Entry::File { path, .. } | Entry::Link { path, .. } | Entry::Dir { path } => path,
        }
    }
}

/// The id of a product: the SHA-256 over its entries, sorted by path, so equal bytes are one product under any key.
pub(in crate::apppack) fn product_id(entries: &[Entry]) -> String {
    let mut h = Sha256::new();
    for entry in entries {
        let line = match entry {
            Entry::File {
                path, sha256, exec, ..
            } => format!("{path}\0{sha256}\0{}\n", u8::from(*exec)),
            Entry::Link { path, to } => format!("{path}\0{to}\0l\n"),
            Entry::Dir { path } => format!("{path}\0\0d\n"),
        };
        h.update(line);
    }
    format!("{:x}", h.finalize())
}

/// A relative path whose every component is a name: what a record may place under a bundle.
pub(in crate::apppack) fn safe_rel(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\0')
        && path.split('/').all(|c| !matches!(c, "" | "." | ".."))
}

/// A link target the store keeps: relative and never upward, so no link of a materialised bundle points outside it.
/// A product holding any other link is not recorded (frameworks of an iOS product hold none).
pub(in crate::apppack) fn safe_link(to: &str) -> bool {
    !to.is_empty() && !to.starts_with('/') && !to.contains('\0') && to.split('/').all(|c| c != "..")
}

/// What a walk of a bundle found at a path, before any file is read.
enum Found {
    File { exec: bool },
    Link { to: String },
    EmptyDir,
}

/// Every entry of the bundle at `app`, unsorted, or why the store does not keep it. Nothing is read or landed: a
/// bundle refused for its last entry leaves no blob behind.
fn walk(app: &Path, max: usize) -> io::Result<Result<Vec<(String, Found)>, String>> {
    let mut found = Vec::new();
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        let names = fs::read_dir(app.join(&folder))?.collect::<io::Result<Vec<_>>>()?;
        if names.is_empty() && !folder.is_empty() {
            found.push((folder.clone(), Found::EmptyDir));
        }
        for name in names {
            let Some(name) = name.file_name().to_str().map(str::to_string) else {
                return Ok(Err(format!("a name under {folder:?} is not UTF-8")));
            };
            let path = join(&folder, &name);
            let meta = fs::symlink_metadata(app.join(&path))?;
            if meta.is_dir() {
                folders.push(path);
            } else if meta.is_symlink() {
                match fs::read_link(app.join(&path))?.to_str() {
                    Some(to) if safe_link(to) => {
                        found.push((path, Found::Link { to: to.to_string() }))
                    }
                    _ => return Ok(Err(format!("{path} is a link the store does not keep"))),
                }
            } else if meta.is_file() {
                found.push((
                    path,
                    Found::File {
                        exec: meta.permissions().mode() & 0o100 != 0,
                    },
                ));
            } else {
                return Ok(Err(format!(
                    "{path} is neither a file, a link nor a folder"
                )));
            }
            if found.len() > max {
                return Ok(Err(format!("the product holds more than {max} entries")));
            }
        }
    }
    Ok(Ok(found))
}

/// A bundle's entries as one walk found them, before any file is read: what `record` judges is what it stores.
pub(in crate::apppack) struct Walked(Vec<(String, Found)>);

impl Walked {
    /// The walk of the bundle at `app`, or why the store does not keep it; nothing is read.
    pub(in crate::apppack) fn of(app: &Path) -> io::Result<Result<Walked, String>> {
        Ok(walk(app, ENTRIES_MAX)?.map(Walked))
    }
}

impl Store {
    /// The walked bundle's entries, sorted by path, each file put into the store as a blob (`land_file`).
    pub(in crate::apppack) fn read_product(
        &self,
        app: &Path,
        walked: Walked,
    ) -> io::Result<Vec<Entry>> {
        let mut entries = Vec::with_capacity(walked.0.len());
        for (path, found) in walked.0 {
            entries.push(match found {
                Found::File { exec } => {
                    let full = app.join(&path);
                    let (sha256, bytes) = self.land_file(&full)?;
                    Entry::File {
                        path,
                        sha256,
                        bytes,
                        exec,
                    }
                }
                Found::Link { to } => Entry::Link { path, to },
                Found::EmptyDir => Entry::Dir { path },
            });
        }
        entries.sort_by(|a, b| a.path().cmp(b.path()));
        Ok(entries)
    }

    /// The entries as a bundle at `dest`, which must not exist: each file a clone of its blob (a copy off APFS) with
    /// its mode. An error leaves nothing at `dest`.
    pub(in crate::apppack) fn materialize(&self, entries: &[Entry], dest: &Path) -> io::Result<()> {
        fs::create_dir(dest)?;
        let made = entries.iter().try_for_each(|entry| self.place(entry, dest));
        if made.is_err() {
            // The placing's own error is the answer; what could not be removed is in the caller's folder to see.
            let _ = fs::remove_dir_all(dest);
        }
        made
    }

    fn place(&self, entry: &Entry, dest: &Path) -> io::Result<()> {
        let at: PathBuf = dest.join(entry.path());
        if let Some(parent) = at.parent() {
            fs::create_dir_all(parent)?;
        }
        match entry {
            Entry::File {
                sha256,
                bytes,
                exec,
                ..
            } => {
                // Through the one descriptor the protocol checked, never the path again; and what landed in the
                // bundle is hashed, so the bundle holds only bytes that hash to the record's (the audit's row 6).
                let blob = super::read::open(&self.blob(sha256), *bytes)?;
                clone_at(&blob, None, &c_path(&at)?)?;
                let (got, len) = super::read::hash(super::read::open(&at, *bytes)?)?;
                if got != *sha256 || len != *bytes {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("{} does not hash to {sha256}", entry.path()),
                    ));
                }
                fs::set_permissions(
                    &at,
                    fs::Permissions::from_mode(if *exec { 0o755 } else { 0o644 }),
                )
            }
            Entry::Link { to, .. } => std::os::unix::fs::symlink(to, &at),
            Entry::Dir { .. } => fs::create_dir_all(&at),
        }
    }
}

#[cfg(test)]
mod tests;
