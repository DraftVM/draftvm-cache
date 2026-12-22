//! A pack's record, the file under `apps/keys/<key>`: two lines of JSON, the head (what a scan of the folder reads:
//! whose pack, of which target, how new) and the body (the product's entries and the learned inputs). It is read back
//! strictly: a file that is not exactly what `to_bytes` writes for its own name is no record, since a power loss can
//! cut one and every path in it is later written to disk.

use super::product::{safe_link, safe_rel, Entry, ENTRIES_MAX};
use crate::apppack::learned::Learned;
use crate::apppack::manifest::{Mode, Row};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

/// The most of a record's first line a scan reads, its line break included: a head is a few hundred bytes.
const HEAD_MAX: u64 = 4096;

/// What a scan of `apps/keys/` reads of each record.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::apppack) struct Head {
    pub key: String,
    /// The digest of everything in the key but the native inputs (`key::target_digest`).
    pub target: String,
    pub lane: String,
    pub at_unix_ms: u64,
    /// The bundle's folder name.
    pub app: String,
    /// The blob holding the native inputs this key was made from (`inputs_bytes`).
    pub inputs: String,
    /// The blob holding the installed files the build read and the checkout it read them in (`learned::pack_list_bytes`).
    pub installed: String,
}

impl Head {
    pub(in crate::apppack) fn provenance(&self) -> crate::apppack::Provenance {
        crate::apppack::Provenance {
            lane: self.lane.clone(),
            at_unix_ms: self.at_unix_ms,
        }
    }
}

/// A pack's record. Its body, the record's second line, is the record without its head, which is the first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::apppack) struct Record {
    #[serde(skip)]
    pub head: Head,
    pub entries: Vec<Entry>,
    pub learned: Vec<Learned>,
    /// The hit path's own note about the product (`Built::facts`), never read here.
    pub facts: String,
}

/// The most of `Built::facts` a record keeps.
pub(in crate::apppack) const FACTS_MAX: usize = 4096;

/// 64 lowercase hex digits: a SHA-256 as the store names a blob, a key or an installed file's bytes.
pub(in crate::apppack) fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl Head {
    /// The head of the record at `path`, when its first line is one and names the file.
    pub(in crate::apppack) fn read(path: &Path) -> Option<Head> {
        let mut line = Vec::new();
        BufReader::new(super::read::open(path, u64::MAX).ok()?.take(HEAD_MAX))
            .read_until(b'\n', &mut line)
            .ok()?;
        Head::parse(line.strip_suffix(b"\n")?, path.file_name()?.to_str()?)
    }

    pub(super) fn parse(line: &[u8], name: &str) -> Option<Head> {
        let head: Head = serde_json::from_slice(line).ok()?;
        let app_ok = safe_rel(&head.app) && !head.app.contains('/') && head.app.ends_with(".app");
        let whole = head.key == name
            && is_sha256(&head.key)
            && is_sha256(&head.target)
            && is_sha256(&head.inputs)
            && is_sha256(&head.installed);
        (whole && app_ok).then_some(head)
    }
}

impl Record {
    /// The record's three lines: the head, the body, and the SHA-256 of those two lines, which `parse` checks. A
    /// record is read on every lookup for as long as its pack lives, and every path in it is written to disk on a
    /// hit: one flipped bit must make it no record, not another pack.
    pub(in crate::apppack) fn to_bytes(&self) -> Vec<u8> {
        // Both are plain data, which serde_json always writes; a line break inside a string is written escaped.
        let head = serde_json::to_string(&self.head).unwrap_or_default();
        let body = serde_json::to_string(self).unwrap_or_default();
        let mut bytes = format!("{head}\n{body}\n").into_bytes();
        bytes.extend(format!("{:x}\n", Sha256::digest(&bytes)).into_bytes());
        bytes
    }

    /// The record in `bytes`, the file named `name`: exactly the three lines `to_bytes` writes, the third the hash
    /// of the first two; every path one a bundle may hold, sorted and unique, nothing placed under a link.
    pub(in crate::apppack) fn parse(bytes: &[u8], name: &str) -> Option<Record> {
        let lines = bytes.strip_suffix(b"\n")?;
        let sum_at = lines.iter().rposition(|&b| b == b'\n')? + 1;
        let (text, sum) = (&bytes[..sum_at], &lines[sum_at..]);
        if format!("{:x}", Sha256::digest(text)).as_bytes() != sum {
            return None;
        }
        let text = text.strip_suffix(b"\n")?;
        let split = text
            .iter()
            .position(|&b| b == b'\n')
            .filter(|&at| (at as u64) < HEAD_MAX)?;
        let head = Head::parse(&text[..split], name)?;
        let body = &text[split + 1..];
        let body: Record = serde_json::from_slice(body)
            .ok()
            .filter(|_| !body.contains(&b'\n'))?;
        let entry_ok = |e: &Entry| match e {
            Entry::File { path, sha256, .. } => safe_rel(path) && is_sha256(sha256),
            Entry::Link { path, to } => safe_rel(path) && safe_link(to),
            Entry::Dir { path } => safe_rel(path),
        };
        let sorted = body.entries.windows(2).all(|w| w[0].path() < w[1].path());
        // Listed once: a bundle has few links, and looking through every entry for each entry took a test build 20 s
        // on a record of 100,000.
        let links: Vec<&str> = body
            .entries
            .iter()
            .filter(|l| matches!(l, Entry::Link { .. }))
            .map(Entry::path)
            .collect();
        let under_link = |e: &Entry| {
            links.iter().any(|l| {
                e.path()
                    .strip_prefix(l)
                    .is_some_and(|rest| rest.starts_with('/'))
            })
        };
        let entries_ok = body.entries.len() <= ENTRIES_MAX
            && sorted
            && body.entries.iter().all(|e| entry_ok(e) && !under_link(e));
        let learned_ok = body
            .learned
            .iter()
            .all(|l| l.well_formed() && is_sha256(l.sha256()));
        let whole = entries_ok && learned_ok && body.facts.len() <= FACTS_MAX;
        whole.then_some(Record { head, ..body })
    }

    /// The blobs the record names, each with its length when the record knows it (a file's; not the input list's).
    pub(in crate::apppack) fn blobs(&self) -> Vec<(&str, Option<u64>)> {
        let files = self.entries.iter().filter_map(|e| match e {
            Entry::File { sha256, bytes, .. } => Some((sha256.as_str(), Some(*bytes))),
            _ => None,
        });
        files
            .chain([
                (self.head.inputs.as_str(), None),
                (self.head.installed.as_str(), None),
            ])
            .collect()
    }
}

/// The rows `inputs_bytes` wrote, or None for anything else.
pub(in crate::apppack) fn parse_inputs(bytes: &[u8]) -> Option<Vec<Row>> {
    let text = std::str::from_utf8(bytes).ok()?;
    text.split_terminator('\n')
        .map(|line| {
            let mut fields = line.splitn(3, '\t');
            let mode = Mode::from_kind(fields.next()?)?;
            let (id, path) = (fields.next()?, fields.next()?);
            (!id.is_empty() && !path.is_empty()).then(|| Row {
                path: path.to_string(),
                id: id.to_string(),
                mode,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
