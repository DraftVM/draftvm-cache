//! Does a JavaScript lockfile name a package as installed? Each format is read by its own shape, from the bytes
//! without a parser: the port of `scans.py`'s `lock_names`, rule for rule. A name that appears in a lockfile without
//! being installed is never counted: a peer, an optional peer's meta, a catalog's entry, an override, a patch's key, a
//! dependency's meta, a time stamp, a specifier alone. Counted: what the format records as installed, nested installs
//! included, and an alias's target, whose code the alias installs under its own name (autolinking links it and its
//! build phases run: react-native-config's reads `.env`).

/// Where a pnpm lockfile lists what a project or a package installs.
const INSTALLS: [&[u8]; 3] = [b"dependencies", b"devDependencies", b"optionalDependencies"];
/// The top-level keys of pnpm's importers and packages, under each of which a key holds its own dependencies blocks.
const OWNERS: [&[u8]; 3] = [b"importers", b"packages", b"snapshots"];

/// True when `blob`, the bytes of the lockfile named `file`, holds `name` as installed.
pub(super) fn names(file: &str, blob: &[u8], name: &str) -> bool {
    match file {
        "pnpm-lock.yaml" => pnpm(blob, name.as_bytes()),
        "yarn.lock" => yarn(blob, name.as_bytes()),
        "package-lock.json" => npm(blob, name),
        "bun.lock" => bun(blob, name),
        "bun.lockb" => bun_binary(blob, name),
        _ => false,
    }
}

/// pnpm 5.4, 6 and 9: a key under a top-level `packages:` or `snapshots:` that is `/name/<digit>` (5.4),
/// `/name@<digit>` (6) or `name@<digit>` (9); in a dependencies block, `name:` with or without a value, an alias
/// whose value is the target's (`rnc: /name/1.5.0`), or an alias's entry whose `version:` or `specifier:` names it;
/// a dependencies block given as a flow mapping holding `name:`. A dependencies block is one at the top (5.4 and 6's
/// one project) or right under an importer's or a package's key, never under a peer's meta. A line's parent is the
/// nearest line above it indented less.
fn pnpm(blob: &[u8], name: &[u8]) -> bool {
    let mut parents: Vec<(usize, &[u8])> = Vec::new();
    for line in blob.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let indent = line.iter().take_while(|&&b| b == b' ').count();
        let content = &line[indent..];
        if content.iter().all(|&b| b == b' ' || b == b'\t') || content.starts_with(b"#") {
            continue;
        }
        while parents.last().is_some_and(|&(at, _)| at >= indent) {
            parents.pop();
        }
        let n = parents.len();
        let section = n == 1
            && parents[0].0 == 0
            && (keyed(parents[0].1, b"packages") || keyed(parents[0].1, b"snapshots"));
        let in_block = block_of(&parents);
        let in_entry = n >= 2 && block_of(&parents[..n - 1]);
        let a_block = || block_of(&[parents.as_slice(), &[(indent, content)]].concat());
        if (section && package_key(content, name))
            || (in_block && (keyed(content, name) || value_names(content, name)))
            || (in_entry && named_by(content, name))
            || (flow(content) && flow_names(content, name) && a_block())
        {
            return true;
        }
        parents.push((indent, content));
    }
    false
}

/// True when the lines `chain` (a line and its parents, outermost first) end in a dependencies block: one at the top,
/// or right under a key of `importers:`, `packages:` or `snapshots:`.
fn block_of(chain: &[(usize, &[u8])]) -> bool {
    let Some(&(_, last)) = chain.last() else {
        return false;
    };
    INSTALLS.iter().any(|w| keyed(last, w))
        && (chain.len() == 1 || (chain.len() == 3 && OWNERS.iter().any(|w| keyed(chain[0].1, w))))
}

/// `version: <target>` or `specifier: npm:<target>` of an alias's entry, naming `name`.
fn named_by(content: &[u8], name: &[u8]) -> bool {
    [&b"version"[..], b"specifier"]
        .iter()
        .any(|k| keyed(content, k) && value(content).is_some_and(|v| target(v, name)))
}

/// A dependency line `alias: <value>` whose value is `name`'s path or descriptor.
fn value_names(content: &[u8], name: &[u8]) -> bool {
    value(content).is_some_and(|v| target(v, name))
}

/// The value after a line's first `: `, its quotes taken off.
fn value(content: &[u8]) -> Option<&[u8]> {
    let colon = content.windows(2).position(|w| w == b": ")?;
    let v = content[colon + 2..].trim_ascii();
    let v = v
        .strip_prefix(b"'")
        .or_else(|| v.strip_prefix(b"\""))
        .unwrap_or(v);
    Some(v)
}

/// A value that installs `name`: its package's key (`/name/1`, `/name@1`, `name@1`) or `npm:name@`.
fn target(v: &[u8], name: &[u8]) -> bool {
    package_key(v, name)
        || v.strip_prefix(b"npm:")
            .and_then(|r| r.strip_prefix(name))
            .is_some_and(|r| r.starts_with(b"@"))
}

/// A line whose value is a flow mapping: `key: {...`.
fn flow(content: &[u8]) -> bool {
    value(content).is_some_and(|v| v.starts_with(b"{"))
}

/// `name:` as a key inside a flow mapping's text: after `{`, `,` or a space, quoted or not.
fn flow_names(content: &[u8], name: &[u8]) -> bool {
    occurrences(content, name).any(|i| {
        let open = i.checked_sub(1).map(|j| content[j]);
        let (before, after) = match open {
            Some(q @ (b'\'' | b'"')) => (i.checked_sub(2).map(|j| content[j]), Some(q)),
            other => (other, None),
        };
        let mut end = i + name.len();
        if let Some(q) = after {
            if content.get(end) != Some(&q) {
                return false;
            }
            end += 1;
        }
        matches!(before, Some(b'{' | b',' | b' ')) && content.get(end) == Some(&b':')
    })
}

/// `word:`, `'word':` or `"word":`, then the line's end, a space or a tab.
fn keyed(content: &[u8], word: &[u8]) -> bool {
    [&b""[..], b"'", b"\""].iter().any(|q| {
        let rest = content
            .strip_prefix(*q)
            .and_then(|r| r.strip_prefix(word))
            .and_then(|r| r.strip_prefix(*q))
            .and_then(|r| r.strip_prefix(b":"));
        rest.is_some_and(|r| r.is_empty() || r[0] == b' ' || r[0] == b'\t')
    })
}

/// A pnpm package's key for `name`, quoted or not: `/name/<digit>`, `/name@<digit>` or `name@<digit>`.
fn package_key(content: &[u8], name: &[u8]) -> bool {
    let key = match content.first() {
        Some(b'\'' | b'"') => &content[1..],
        _ => content,
    };
    let digit_after = |rest: Option<&[u8]>, sep: u8| {
        rest.and_then(|r| r.strip_prefix(&[sep]))
            .and_then(|r| r.first())
            .is_some_and(u8::is_ascii_digit)
    };
    match key.strip_prefix(b"/") {
        Some(slashed) => {
            let rest = slashed.strip_prefix(name);
            digit_after(rest, b'/') || digit_after(rest, b'@')
        }
        None => digit_after(key.strip_prefix(name), b'@'),
    }
}

/// yarn 1 and berry: an entry's line, at a line's start and ending with `:`, one of whose comma-separated
/// descriptors, unquoted, starts `name@`, or is an alias's `<alias>@npm:name@<range>`.
fn yarn(blob: &[u8], name: &[u8]) -> bool {
    blob.split(|&b| b == b'\n').any(|line| {
        if line
            .first()
            .is_none_or(|b| matches!(b, b' ' | b'\t' | b'#'))
        {
            return false;
        }
        let end = line
            .iter()
            .rposition(|b| !matches!(b, b' ' | b'\t' | b'\r'))
            .map_or(0, |i| i + 1);
        let Some(entry) = line[..end].strip_suffix(b":") else {
            return false;
        };
        entry.split(|&b| b == b',').any(|d| {
            let d = &d[d.iter().take_while(|b| matches!(b, b' ' | b'\t')).count()..];
            let d = d.strip_prefix(b"\"").unwrap_or(d);
            d.strip_prefix(name).is_some_and(|r| r.starts_with(b"@"))
                || occurrences(d, b"@npm:").any(|i| {
                    d[i + b"@npm:".len()..]
                        .strip_prefix(name)
                        .is_some_and(|r| r.starts_with(b"@"))
                })
        })
    })
}

/// package-lock.json 2 and 3: a key `"node_modules/name"` or `".../node_modules/name"` (installed nested), or an
/// alias's entry's `"name": "name"`; 1: `"name": {` with its `"version"` first, or an alias's `"version":
/// "npm:name@...`.
fn npm(blob: &[u8], name: &str) -> bool {
    let at = |i: usize, lit: &[u8]| blob.get(i..).is_some_and(|rest| rest.starts_with(lit));
    occurrences(blob, name.as_bytes()).any(|i| {
        let end = i + name.len();
        let key = |j: usize| at(skip_space(blob, j), b":");
        (blob[..i].ends_with(b"node_modules/")
            && string_tail(blob, i - b"node_modules/".len())
            && at(end, b"\"")
            && key(end + 1))
            || (blob[..i].ends_with(b"\"")
                && at(end, b"\": {")
                && at(skip_space(blob, end + 4), b"\"version\""))
            || (at(end, b"\"") && value_of(blob, i, b"name", b""))
            || (at(end, b"@") && value_of(blob, i, b"version", b"npm:"))
    })
}

/// True when the JSON string holding `start` is the value of `key` with `prefix` first: `"key"\s*:\s*"prefix` right
/// before `start`.
fn value_of(blob: &[u8], start: usize, key: &[u8], prefix: &[u8]) -> bool {
    let Some(open) = start.checked_sub(prefix.len() + 1) else {
        return false;
    };
    if blob[open] != b'"' || &blob[open + 1..start] != prefix {
        return false;
    }
    let back = |from: usize| (0..from).rev().find(|&j| !space(blob[j]));
    let Some(colon) = back(open).filter(|&c| blob[c] == b':') else {
        return false;
    };
    back(colon).is_some_and(|q| {
        blob[..=q].ends_with(b"\"")
            && blob[..q].ends_with(key)
            && blob[..q - key.len()].ends_with(b"\"")
    })
}

/// bun.lock: an entry `"<key>": ["name@`, its key `name`, `.../name` (installed nested) or an alias's.
fn bun(blob: &[u8], name: &str) -> bool {
    occurrences(blob, name.as_bytes())
        .any(|i| blob[..i].ends_with(b"\": [\"") && blob[i + name.len()..].starts_with(b"@"))
}

fn bun_binary(blob: &[u8], name: &str) -> bool {
    binary(blob) && occurrences(blob, name.as_bytes()).any(|i| alone(blob, i, i + name.len()))
}

/// True when the JSON string holding `start` starts there, or at a `"` before it that a `/` right before `start`
/// follows with no other `"` between: `"(?:[^"]*/)?` ending at `start`.
fn string_tail(blob: &[u8], start: usize) -> bool {
    match start.checked_sub(1).map(|j| blob[j]) {
        Some(b'"') => true,
        // The byte before `start` is that `/`, no quote: `blob[..start]` holds the quotes `blob[..start - 1]` does.
        Some(b'/') => blob[..start].contains(&b'"'),
        _ => false,
    }
}

/// Every index where `needle` starts in `hay`.
fn occurrences<'a>(hay: &'a [u8], needle: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    // An empty needle starts nowhere: its windows are one byte, which it never equals.
    let windows = hay.windows(needle.len().max(1)).enumerate();
    windows.filter(move |(_, w)| *w == needle).map(|(i, _)| i)
}

/// Python's `\s` over bytes.
fn space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn skip_space(blob: &[u8], from: usize) -> usize {
    (from..blob.len())
        .find(|&i| !space(blob[i]))
        .unwrap_or(blob.len())
}

/// bun.lockb's shape: not JSON's opening, and a NUL in the first 64 bytes.
fn binary(blob: &[u8]) -> bool {
    !blob.starts_with(b"{\n  ") && blob[..blob.len().min(64)].contains(&0)
}

/// `(?<![\w@/.-])name(?![\w.-])`: no name character on either side.
fn alone(blob: &[u8], start: usize, end: usize) -> bool {
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let before = start.checked_sub(1).map(|i| blob[i]);
    let after = blob.get(end).copied();
    !before.is_some_and(|b| word(b) || matches!(b, b'@' | b'/' | b'.' | b'-'))
        && !after.is_some_and(|b| word(b) || matches!(b, b'.' | b'-'))
}
