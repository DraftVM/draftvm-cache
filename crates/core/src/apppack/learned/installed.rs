//! An installed file the build read: one under `node_modules/` or `Pods/`, kept with its size, its modification time,
//! its inode's change time, the data stream it holds and the SHA-256 of its bytes, and checked on every lookup by its
//! size and times first: a stat of each of the bare React Native app's ten thousand is milliseconds. A file whose
//! size and times are the record's is as it was; one of another size has changed; one of the same size whose times
//! moved is judged by its stream or its bytes: a copy of the checkout, a `chmod`, a rename or a reinstall of the same
//! bytes are the same input.

use super::clone::CloneId;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// What a stat says of an installed file: its length, and when its bytes (`secs`, `nanos`) and its inode
/// (`changed_secs`, `changed_nanos`) were last written, in seconds and nanoseconds since 1970.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::apppack) struct Stamp {
    pub bytes: u64,
    pub secs: u64,
    pub nanos: u32,
    pub changed_secs: u64,
    pub changed_nanos: u32,
}

/// One installed file: its path under the checkout, its stamp, the data stream it held (`clone.rs`; none where the
/// volume tracks no clones) and the SHA-256 of its bytes when the build was recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::apppack) struct Installed {
    pub path: String,
    pub stamp: Stamp,
    pub clone: Option<CloneId>,
    pub sha256: String,
}

/// A change time as the list holds it; one before 1970 or out of range, which no file system gives, is 1970.
pub(super) fn stamp(secs: i64, nanos: i64) -> (u64, u32) {
    match (u64::try_from(secs), u32::try_from(nanos)) {
        (Ok(secs), Ok(nanos)) if nanos < 1_000_000_000 => (secs, nanos),
        _ => (0, 0),
    }
}

impl Stamp {
    /// The file at `path` as it is now; a link is followed, as the compiler follows it.
    pub(super) fn read(path: &Path) -> io::Result<Stamp> {
        Stamp::of(&fs::metadata(path)?)
    }

    /// The stamp `meta` describes.
    pub(super) fn of(meta: &fs::Metadata) -> io::Result<Stamp> {
        let at = meta
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?;
        let (changed_secs, changed_nanos) = stamp(meta.ctime(), meta.ctime_nsec());
        Ok(Stamp {
            bytes: meta.len(),
            secs: at.as_secs(),
            nanos: at.subsec_nanos(),
            changed_secs,
            changed_nanos,
        })
    }
}

/// Installed files as a blob's bytes: `<bytes>\t<secs>\t<nanos>\t<changed secs>\t<changed nanos>\t<clone>\t<sha256>\t
/// <path>\n` each, `<clone>` `<volume>:<stream>` or `-`, the path last since it alone may hold a tab. What
/// `parse_installed` reads back: a checkout's hashes (`seen.rs`), and a pack's list after its first line
/// (`pack_list_bytes`).
pub(in crate::apppack) fn installed_bytes(installed: &[Installed]) -> Vec<u8> {
    let line = |i: &Installed| {
        let s = &i.stamp;
        let clone = i
            .clone
            .map_or("-".to_string(), |(dev, id)| format!("{dev}:{id}"));
        format!(
            "{}\t{}\t{}\t{}\t{}\t{clone}\t{}\t{}\n",
            s.bytes, s.secs, s.nanos, s.changed_secs, s.changed_nanos, i.sha256, i.path
        )
    };
    installed
        .iter()
        .flat_map(|i| line(i).into_bytes())
        .collect()
}

/// The list `installed_bytes` wrote, or None for anything else: a path that is not relative with every component a
/// name is refused, since each is joined to the checkout and read, and a hash that is not 64 lowercase hex digits.
pub(in crate::apppack) fn parse_installed(bytes: &[u8]) -> Option<Vec<Installed>> {
    let text = std::str::from_utf8(bytes).ok()?;
    text.split_terminator('\n')
        .map(|line| {
            let mut fields = line.splitn(8, '\t');
            let mut number = || {
                let n = fields.next()?;
                (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(n)
            };
            let (bytes, secs, nanos) = (number()?, number()?, number()?);
            let (changed_secs, changed_nanos) = (number()?, number()?);
            let clone = parse_clone(fields.next()?)?;
            let sha256 = fields
                .next()
                .filter(|h| crate::apppack::store::is_sha256(h))?;
            let path = fields
                .next()
                .filter(|p| crate::apppack::store::safe_rel(p) && !p.contains('\r'))?;
            let sub = |n: &str| n.parse().ok().filter(|n| *n < 1_000_000_000);
            Some(Installed {
                path: path.to_string(),
                stamp: Stamp {
                    bytes: bytes.parse().ok()?,
                    secs: secs.parse().ok()?,
                    nanos: sub(nanos)?,
                    changed_secs: changed_secs.parse().ok()?,
                    changed_nanos: sub(changed_nanos)?,
                },
                clone,
                sha256: sha256.to_string(),
            })
        })
        .collect()
}

/// A row's `<clone>` field: `-`, or a volume and a stream id, each digits, the id not zero.
fn parse_clone(field: &str) -> Option<Option<CloneId>> {
    if field == "-" {
        return Some(None);
    }
    let digits = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    let (dev, id) = field
        .split_once(':')
        .filter(|(d, i)| digits(d) && digits(i))?;
    let id: u64 = id.parse().ok().filter(|id| *id != 0)?;
    Some(Some((dev.parse().ok()?, id)))
}

/// A pack's installed list as its blob's bytes: `root\t<the recording checkout's path>\n`, which `content.rs` anchors a
/// clone on, then `installed_bytes`; none for a path the line cannot hold (not absolute, not UTF-8, a line break).
pub(in crate::apppack) fn pack_list_bytes(root: &Path, installed: &[Installed]) -> Option<Vec<u8>> {
    let root = root
        .to_str()
        .filter(|r| r.starts_with('/') && !r.contains(['\n', '\r']))?;
    Some(
        [
            format!("root\t{root}\n").into_bytes(),
            installed_bytes(installed),
        ]
        .concat(),
    )
}

/// The list `pack_list_bytes` wrote: the recording checkout's path and the installed files; None for anything else.
pub(in crate::apppack) fn parse_pack_list(bytes: &[u8]) -> Option<(PathBuf, Vec<Installed>)> {
    let at = bytes.iter().position(|&b| b == b'\n')?;
    let root = std::str::from_utf8(&bytes[..at])
        .ok()?
        .strip_prefix("root\t")
        .filter(|r| r.starts_with('/') && !r.contains('\r'))?;
    Some((PathBuf::from(root), parse_installed(&bytes[at + 1..])?))
}

#[cfg(test)]
mod tests;
