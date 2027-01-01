//! The store's file names and the file operations every part of it shares: hex names, a whole value, a blob that
//! hashes to its name, a read or a delete that treats a missing file as an answer rather than an error, and a link
//! that treats a name taken the same way.

use super::Id;
use sha2::{Digest, Sha256};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Lowercase hex, two digits a byte: the store's file names.
pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The bytes a store file name spells, or None for a name the store never writes (odd length, uppercase, not hex).
pub(crate) fn unhex(s: &str) -> Option<Vec<u8>> {
    // Each byte looked at: `from_str_radix` takes a sign, so `+f` would read as `0f`.
    let digit = |c| matches!(c, b'0'..=b'9' | b'a'..=b'f');
    if s.is_empty() || !s.len().is_multiple_of(2) || !s.bytes().all(digit) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// True when a value file holds a whole `Value` with an entry. Nothing is fsynced, so a power loss can leave a linked
/// value empty or cut; a value has no id to check, and a kept torn one would win over every later put of its key.
pub(crate) fn whole(value: &[u8]) -> bool {
    use prost::Message;
    crate::rpc::kv::Value::decode(value).is_ok_and(|v| !v.entries.is_empty())
}

/// A blob file's id and size when its bytes hash to its name, else None.
pub(super) fn verified_blob(path: &Path) -> io::Result<Option<(Id, u64)>> {
    let Some(id) = name_bytes(path).and_then(|b| Id::try_from(b).ok()) else {
        return Ok(None);
    };
    // Gone is not an error: a `finish` may have deleted it between a Save's failed link and this read.
    let Some(bytes) = read_if_present(path)? else {
        return Ok(None);
    };
    Ok(hashes_to(&bytes, &id).then_some((id, bytes.len() as u64)))
}

/// True when `bytes` hash to `id`: the one check behind "absent or complete and verified".
pub(crate) fn hashes_to(bytes: &[u8], id: &Id) -> bool {
    <Id>::from(Sha256::digest(bytes)) == *id
}

pub(super) fn name_bytes(path: &Path) -> Option<Vec<u8>> {
    unhex(path.file_name()?.to_str()?)
}

pub(crate) fn entries(dir: &Path) -> io::Result<Vec<PathBuf>> {
    fs::read_dir(dir)?.map(|e| e.map(|e| e.path())).collect()
}

/// Deletes `path`: true when this call deleted it, false when it was gone already (another drop or the reaper first).
pub(crate) fn remove_if_present(path: &Path) -> io::Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// `tmp` linked at `dest`: true when this call made `dest`, false when it was there (another writer won; the bytes
/// there are complete). One function for a blob or value landed by bytes (`land`) and a blob landed by clone
/// (`save_clone`), so the tests of the first, which run everywhere, pin the second, which runs only on APFS.
pub(super) fn link_new(tmp: &Path, dest: &Path) -> io::Result<bool> {
    match fs::hard_link(tmp, dest) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

pub(crate) fn read_if_present(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
