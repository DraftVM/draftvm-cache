//! What the last build's llbuild database keeps of each file it read, for the restore question (`during.rs`'
//! `restored_since_last`): a file whose size and modification time, to the nanosecond, are still the record's is what
//! that build read, whatever its change time says (a remade link, a re-placed or re-cloned file, a mode change). The
//! record is `rule_results.value`, llbuild's `BuildValue` for an existing input holding one `FileInfo`; its layout is
//! not published, and reads the same on Xcode 26.6 and 27.2: the kind at byte 0 (2, an existing input), the count of
//! `FileInfo`s as a `u32` at 1 (1), then each field a `u64`, little-endian: the device at 5 and the inode at 13 (both
//! written 0), the mode at 21, the size at 29, the modification time's seconds at 37 and its nanoseconds at 45, then
//! a checksum. A value that does not read so is no record, and a file with none is asked by the change-time rule
//! alone, so a layout another Xcode moves costs builds time, never a stale build.

use super::{normal, unhex, unhex_line, FILE_NODES};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// An existing input's kind.
const EXISTING_INPUT: u8 = 2;
/// The bytes of a value read: the kind, the count and the `FileInfo` up to its nanoseconds.
const VALUE_PREFIX: usize = 53;
/// A mode's file type, and a regular file's (`<sys/stat.h>`'s `S_IFMT` and `S_IFREG`).
const S_IFMT: u64 = 0o170_000;
const S_IFREG: u64 = 0o100_000;

/// What a record holds of a regular file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FileInfo {
    size: u64,
    secs: u64,
    nanos: u64,
}

impl FileInfo {
    /// The record the value's first bytes `value` hold, or none: too short, not an existing input's, not one
    /// `FileInfo`, a device or inode this layout never writes, a mode no regular file has, or a time on a whole second.
    /// Archives with fixed times (a reproducible build's zip, a tarball's whole seconds) give every version of a file
    /// the same whole-second time, so a same-size change would read as the file recorded; APFS writes nanoseconds, so a
    /// time a tool wrote tells versions apart (as `seen.rs`' `keepable` takes a stamp). A record at a whole second is
    /// then counted with the files no record covers, and a new Xcode that wrote none would show there too.
    pub(super) fn decode(value: &[u8]) -> Option<FileInfo> {
        let field = |at: usize| Some(u64::from_le_bytes(value.get(at..at + 8)?.try_into().ok()?));
        let count = u32::from_le_bytes(value.get(1..5)?.try_into().ok()?);
        let regular = field(21)? & S_IFMT == S_IFREG;
        let layout = value.first() == Some(&EXISTING_INPUT)
            && count == 1
            && field(5)? == 0
            && field(13)? == 0;
        let nanos = field(45)?;
        (layout && regular && nanos != 0).then_some(FileInfo {
            size: field(29)?,
            secs: field(37)?,
            nanos,
        })
    }

    /// Whether the file `meta` describes is the one recorded: its size, seconds and nanoseconds all the record's.
    pub(super) fn holds(&self, meta: &fs::Metadata) -> bool {
        let (secs, nanos) = (
            u64::try_from(meta.mtime()),
            u64::try_from(meta.mtime_nsec()),
        );
        meta.len() == self.size && secs == Ok(self.secs) && nanos == Ok(self.nanos)
    }
}

/// The record of each file node the database at `db` names (`FILE_NODES`), by its path as `read` names it (`normal`,
/// a trailing `/` folded); `None` for a path whose records do not read as one, or disagree (two nodes `normal` takes
/// to one path). No answer past `max` rows, as `read` has none, or for a query that fails: then no file has a record,
/// and the question names each by the change-time rule alone.
pub(super) fn records(db: &Path, max: usize) -> Option<HashMap<String, Option<FileInfo>>> {
    let query = format!(
        "select hex(substr(key, 2)), hex(substr(value, 1, {VALUE_PREFIX})) from key_names join rule_results \
         on key_id = id where {FILE_NODES} limit {}",
        max.saturating_add(1)
    );
    parse(&super::query(db, &query).ok()?, max)
}

/// `records` of the query's output `out`: one `<key hex>|<value hex>` line per node.
pub(super) fn parse(out: &[u8], max: usize) -> Option<HashMap<String, Option<FileInfo>>> {
    let text = std::str::from_utf8(out).ok()?;
    let mut records: HashMap<String, Option<FileInfo>> = HashMap::new();
    for (n, line) in text.lines().enumerate() {
        if n >= max {
            return None;
        }
        let (key, value) = line.split_once('|')?;
        let Some(mut path) = unhex_line(key).and_then(|k| normal(&k)) else {
            continue;
        };
        if path.ends_with('/') {
            path.pop();
        }
        let info = unhex(value).and_then(|v| FileInfo::decode(&v));
        records
            .entry(path)
            .and_modify(|had| {
                if *had != info {
                    *had = None;
                }
            })
            .or_insert(info);
    }
    Some(records)
}

#[cfg(test)]
mod tests;
