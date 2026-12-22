//! A list of files a kept tree keeps for its next build, one path a line, beside the build's log: the installed files
//! a record found rewritten (`rewritten.rs`, `draftvm-rewritten`), and the files a passing cached build read whose
//! times moved (the runner's `build/changed/list.rs`, `draftvm-read-changed`). Each lists a file whose times move on
//! every build so the next build can hash it before it starts and compare. Each caller says which lines it takes and
//! what it does past the bound; the bounds, the read, the write and the hash of a listed file are here, once.
//!
//! A list is advice, never trust: it only makes a file eligible for the comparison of two hashes this process takes.

use crate::apppack::store::{read, safe_rel};
use std::fs;
use std::path::Path;

/// The most files a list names: each listed file is hashed before every build that reads the list and again after it,
/// so 64 holds that to 64 reads of at most `FILE_MAX`, where the apps seen rewrite one small header on every build (a
/// maps library's) and a few more once, on the first build after `pod install`.
pub(crate) const FILES_MAX: usize = 64;

/// The most bytes of one listed file hashed: a generated header is a few hundred bytes.
pub(crate) const FILE_MAX: u64 = 1 << 20;

/// The most bytes a list itself may hold: `FILES_MAX` paths of up to 1,024 bytes each.
const LIST_MAX: u64 = (FILES_MAX as u64) * 1025;

/// Whether `line` names a file under the checkout as a list does: relative, every component a name (`safe_rel`).
pub(crate) fn relative(line: &str) -> bool {
    safe_rel(line)
}

/// The lines of the list at `path`: none unless it reads through the store's protocol (no link, a regular file)
/// within `LIST_MAX` bytes as UTF-8, with at most `FILES_MAX` lines, each passing `line_ok` and holding no `\0` or
/// `\r`.
pub(crate) fn listed(path: &Path, line_ok: impl Fn(&str) -> bool) -> Vec<String> {
    let Ok(bytes) = read::read(path, LIST_MAX) else {
        return Vec::new();
    };
    let line = |l: &str| (line_ok(l) && !l.contains(['\0', '\r'])).then(|| l.to_string());
    let lines: Option<Vec<String>> = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| text.split_terminator('\n').map(line).collect());
    lines.filter(|l| l.len() <= FILES_MAX).unwrap_or_default()
}

/// Replaces the list `name` in `dir` with `lines`, one a line; none leaves no list. Whole or not at all: written
/// beside it and renamed over it. A list not written costs the next build its comparison, never a wrong answer.
pub(crate) fn write(dir: &Path, name: &str, lines: &[impl AsRef<str>]) {
    let list = dir.join(name);
    if lines.is_empty() {
        // Gone already is the state wanted; one that will not go reads as advice the next build checks.
        let _ = fs::remove_file(&list);
        return;
    }
    let tmp = dir.join(format!("{name}.{}", std::process::id()));
    let text: String = lines.iter().map(|l| format!("{}\n", l.as_ref())).collect();
    if fs::write(&tmp, text)
        .and_then(|()| fs::rename(&tmp, &list))
        .is_err()
    {
        let _ = fs::remove_file(&tmp);
    }
}

/// The SHA-256 of a regular file of at most `FILE_MAX` bytes, read through the store's one protocol (no link).
pub(crate) fn hash(file: &Path) -> Option<String> {
    let (sha256, _) = read::open(file, FILE_MAX).and_then(read::hash).ok()?;
    Some(sha256)
}
