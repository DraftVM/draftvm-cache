//! The install's stamps: each file of a bundle about to be installed gets a modification time drawn from its bytes, so
//! `simctl install` over an installed app never keeps an older file of the same size and second.

use super::Hashes;
use crate::apppack::store::read;
use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

/// The first second of 2001 and how many seconds after it a stamp falls in (8.5 years): never a time a build writes.
const STAMP_BASE: u64 = 978_307_200;
const STAMP_SPAN: u64 = 1 << 28;

/// Gives each file of the bundle at `app`, ours to change (a pack's bundle in staging, a build's snapshot, never the
/// kept tree), a modification time in whole seconds drawn from its bytes' SHA-256: the one `hashes` names, which the
/// caller read already (a pack's entries, `record`'s read of the product), else the file's own. Other bytes get
/// another second (two meet in one 1 in 2^28); the same bytes the same stamp, so the install still skips them. A path
/// that names nothing is `simctl`'s to refuse.
pub(super) fn stamp(app: &Path, hashes: Option<&Hashes>) -> io::Result<()> {
    let mut folders = vec![app.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let entries = match fs::read_dir(&folder) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && folder == app => return Ok(()),
            read => read?,
        };
        for entry in entries {
            let path = entry?.path();
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_dir() {
                folders.push(path);
            } else if meta.is_file() {
                stamp_file(app, &path, hashes)?;
            }
        }
    }
    Ok(())
}

/// One file of `stamp`'s, through the store's one read protocol (never a link, never a FIFO), as its touch sets a
/// time.
fn stamp_file(app: &Path, path: &Path, hashes: Option<&Hashes>) -> io::Result<()> {
    let rel = path.strip_prefix(app).unwrap_or(path).to_string_lossy();
    let file = read::open(path, u64::MAX)?;
    let sha = match hashes.and_then(|h| h.0.get(rel.as_ref())) {
        Some(known) => known.clone(),
        None => read::hash(file.try_clone()?)?.0,
    };
    let drawn = sha
        .get(..16)
        .and_then(|hex| u64::from_str_radix(hex, 16).ok())
        .unwrap_or(0);
    let at = std::time::UNIX_EPOCH + Duration::from_secs(STAMP_BASE + drawn % STAMP_SPAN);
    file.set_modified(at)
}
