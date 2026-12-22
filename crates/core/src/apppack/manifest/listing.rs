//! Git's answers as the manifest reads them: the index's entries, a listing of paths, the ids `git hash-object`
//! prints, and which paths a manifest can hold. Each is bytes this code did not write: anything git never writes is
//! refused, never guessed at.

use super::{Mode, Row};

/// `git ls-files -s -v -z`: `<tag> <mode> <id> <stage>\t<path>\0` per entry. True beside a row whose file must be
/// read from disk whatever `ls-files -m` says: a stage that is not 0 (an unmerged path, up to three entries), or a
/// tag that is not `H`. Git never reports a change to a path marked assume-unchanged (a lowercase tag) or
/// skip-worktree (`S`), so the index's id of one says nothing about the file.
pub(in crate::apppack) fn parse_index(out: &[u8]) -> Result<Vec<(Row, bool)>, String> {
    let mut rows = Vec::new();
    for entry in out.split(|&b| b == 0).filter(|e| !e.is_empty()) {
        let entry = std::str::from_utf8(entry).map_err(|_| "a path that is not UTF-8")?;
        let (meta, path) = entry
            .split_once('\t')
            .ok_or("an index entry with no path")?;
        let mut fields = meta.split(' ');
        let (Some(tag), Some(mode), Some(id), Some(stage), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return Err(format!("an index entry git never writes: {meta}"));
        };
        let mode = match mode {
            "100644" => Mode::File,
            "100755" => Mode::Exec,
            "120000" => Mode::Link,
            "160000" => Mode::Gitlink,
            _ => return Err(format!("{path}: mode {mode}")),
        };
        let tagged = tag.len() == 1 && tag.bytes().all(|b| b.is_ascii_alphabetic());
        if !tagged || !is_oid(id) || !matches!(stage, "0" | "1" | "2" | "3") {
            return Err(format!("an index entry git never writes: {meta}"));
        }
        check_path(path)?;
        rows.push((
            Row {
                path: path.to_string(),
                id: id.to_string(),
                mode,
            },
            tag != "H" || stage != "0",
        ));
    }
    Ok(rows)
}

/// `git ls-files -m -d -o -z`: paths ended by NUL; an untracked repository's ends in `/`, which `on_disk` refuses.
pub(in crate::apppack) fn parse_listing(out: &[u8]) -> Result<Vec<String>, String> {
    out.split(|&b| b == 0)
        .filter(|e| !e.is_empty())
        .map(|e| {
            let path = std::str::from_utf8(e).map_err(|_| "a path that is not UTF-8")?;
            check_path(path.strip_suffix('/').unwrap_or(path))?;
            Ok(path.to_string())
        })
        .collect()
}

/// A git object id: 40 lowercase hex digits, or 64 in a SHA-256 repository.
pub(in crate::apppack) fn is_oid(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A path the manifest can hold and `git hash-object --stdin-paths` reads as it is written: relative, every
/// component a name, and none of the three shapes that tool reads differently (a line break splits it, a leading
/// quote is unquoted, a trailing carriage return is dropped).
pub(in crate::apppack) fn check_path(path: &str) -> Result<(), String> {
    let plain = !path.contains(['\n', '\0']) && !path.starts_with('"') && !path.ends_with('\r');
    if plain && path.split('/').all(|c| !matches!(c, "" | "." | "..")) {
        Ok(())
    } else {
        Err(format!("a path the manifest cannot hold: {path:?}"))
    }
}

/// `git hash-object`'s answer for `files` paths: one id a line, as many as were asked for.
pub(in crate::apppack) fn ids_of(out: &[u8], files: usize) -> Result<Vec<String>, String> {
    let ids: Vec<&str> = std::str::from_utf8(out)
        .map_err(|_| "git hash-object: an id that is not text")?
        .lines()
        .collect();
    if ids.len() != files || !ids.iter().all(|id| is_oid(id)) {
        return Err(format!(
            "git hash-object: {} ids for {files} files",
            ids.len()
        ));
    }
    Ok(ids.into_iter().map(str::to_string).collect())
}
