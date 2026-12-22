//! Node's posix `path` over strings the text spells, exact (node `lib/path.js`, the `posix` object): what a config's
//! `path.join('..', 'x')` or `path.dirname('/a/b/package.json')` gives is the string Node gives, so a place spelled
//! that way is placed (`strict.rs`'s finisher) rather than unknown. `testdata/apppack/path-cases.json` holds Node's
//! answers, which this file and the reference (`configvalue.py`) both pass; the property test runs Node over random
//! segments. A result that needs the working folder (`resolve` or `relative` with no absolute argument) is None.

/// The segments of `path`: `.` and empty ones dropped, `..` taking one back, kept at the front when `above_root` (a
/// relative path) and dropped at the top of an absolute one (Node's `normalizeString`).
pub(super) fn segments(path: &str, above_root: bool) -> String {
    let mut out: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." if out.last().is_some_and(|l| *l != "..") => drop(out.pop()),
            ".." if !above_root => {}
            seg => out.push(seg),
        }
    }
    out.join("/")
}

/// `path.normalize(p)`.
pub(super) fn normalize(p: &str) -> String {
    if p.is_empty() {
        return ".".to_string();
    }
    let (absolute, trailing) = (p.starts_with('/'), p.ends_with('/'));
    let mut s = segments(p, !absolute);
    if s.is_empty() {
        let bare = match (absolute, trailing) {
            (true, _) => "/",
            (false, true) => "./",
            (false, false) => ".",
        };
        return bare.to_string();
    }
    if trailing {
        s.push('/');
    }
    if absolute {
        format!("/{s}")
    } else {
        s
    }
}

/// `path.join(args)`: the non-empty arguments joined by `/`, normalised.
pub(super) fn join(args: &[&str]) -> String {
    let parts: Vec<&str> = args.iter().copied().filter(|a| !a.is_empty()).collect();
    if parts.is_empty() {
        return ".".to_string();
    }
    normalize(&parts.join("/"))
}

/// `path.resolve(args)`: from the last absolute argument, the ones after it; None with no absolute argument, which
/// Node resolves from the working folder.
pub(super) fn resolve(args: &[&str]) -> Option<String> {
    let k = args.iter().rposition(|a| a.starts_with('/'))?;
    let tail: Vec<&str> = args[k..]
        .iter()
        .copied()
        .filter(|a| !a.is_empty())
        .collect();
    Some(format!("/{}", segments(&tail.join("/"), false)))
}

/// `path.dirname(p)`: `p` up to its last separator, trailing separators aside, not normalised.
pub(super) fn dirname(p: &str) -> String {
    let b = p.as_bytes();
    let Some(&first) = b.first() else {
        return ".".to_string();
    };
    let root = first == b'/';
    let mut matched_slash = true;
    let mut end = None;
    for i in (1..b.len()).rev() {
        if b[i] == b'/' {
            if !matched_slash {
                end = Some(i);
                break;
            }
        } else {
            matched_slash = false;
        }
    }
    match end {
        None if root => "/".to_string(),
        None => ".".to_string(),
        Some(1) if root => "//".to_string(),
        Some(e) => p[..e].to_string(),
    }
}

/// `path.basename(p[, suffix])`: the last segment, trailing separators aside, less `suffix` when it ends it and is
/// not all of it.
pub(super) fn basename(p: &str, suffix: Option<&str>) -> String {
    let c: Vec<char> = p.chars().collect();
    let last = || {
        let end = c.iter().rposition(|&x| x != '/').map(|i| i + 1)?;
        let start = c[..end]
            .iter()
            .rposition(|&x| x == '/')
            .map_or(0, |i| i + 1);
        Some((start, end))
    };
    let Some(suffix) = suffix.filter(|s| !s.is_empty() && s.chars().count() <= c.len()) else {
        return last().map_or(String::new(), |(s, e)| c[s..e].iter().collect());
    };
    if suffix == p {
        return String::new();
    }
    // Node's loop: the suffix matched from the end, character by character, against the last segment.
    let x: Vec<char> = suffix.chars().collect();
    let (mut start, mut end, mut matched_slash) = (0, None, true);
    let (mut ext, mut first_non_slash_end) = (Some(x.len() - 1), None);
    for i in (0..c.len()).rev() {
        if c[i] == '/' {
            if !matched_slash {
                start = i + 1;
                break;
            }
            continue;
        }
        if first_non_slash_end.is_none() {
            matched_slash = false;
            first_non_slash_end = Some(i + 1);
        }
        if let Some(k) = ext {
            if c[i] == x[k] {
                ext = k.checked_sub(1);
                if ext.is_none() {
                    end = Some(i);
                }
            } else {
                ext = None;
                end = first_non_slash_end;
            }
        }
    }
    let end = match end {
        Some(e) if e == start => first_non_slash_end.unwrap_or(c.len()),
        Some(e) => e,
        None => c.len(),
    };
    c[start.min(end)..end].iter().collect()
}

/// `path.relative(from, to)`: `..` for each segment of `from` past what the two share, then the rest of `to`; None
/// when either needs the working folder.
pub(super) fn relative(from: &str, to: &str) -> Option<String> {
    if from == to {
        return Some(String::new());
    }
    let (f, t) = (resolve(&[from])?, resolve(&[to])?);
    let f: Vec<&str> = f.split('/').filter(|s| !s.is_empty()).collect();
    let t: Vec<&str> = t.split('/').filter(|s| !s.is_empty()).collect();
    let shared = f.iter().zip(&t).take_while(|(a, b)| a == b).count();
    let up = std::iter::repeat_n("..", f.len() - shared);
    Some(
        up.chain(t[shared..].iter().copied())
            .collect::<Vec<_>>()
            .join("/"),
    )
}
