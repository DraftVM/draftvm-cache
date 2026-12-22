//! The paths a repo names as dependency patches outside any `patches/` folder (recipe RN rule 3): pnpm's and bun's
//! `patchedDependencies`, yarn's `patch:` protocol, and `pnpm-workspace.yaml`'s block. Ports of `recipe.py`'s
//! `patched_paths`, `workspace_patches` and Python's `posixpath.normpath`.

use crate::apppack::manifest::join;
use serde_json::Value;
use std::collections::BTreeSet;

/// The dependency tables of a `package.json` whose values may use yarn's `patch:` protocol.
const TABLES: [&str; 5] = [
    "dependencies",
    "devDependencies",
    "optionalDependencies",
    "resolutions",
    "overrides",
];

/// Paths a `package.json` in `pkg_dir` names as patches, each relative to the checkout.
pub(super) fn patched_paths<'a>(pkg_dir: &str, pkg: &'a Value) -> BTreeSet<String> {
    let strings = |table: Option<&'a Value>| {
        let values = table.and_then(Value::as_object).into_iter();
        values.flat_map(|t| t.values()).filter_map(Value::as_str)
    };
    let pnpm = pkg.get("pnpm").and_then(|p| p.get("patchedDependencies"));
    let named = strings(pkg.get("patchedDependencies")).chain(strings(pnpm));
    let protocol = TABLES
        .iter()
        .flat_map(|t| strings(pkg.get(t)).filter_map(patch_protocol));
    named
        .map(str::to_string)
        .chain(protocol)
        .map(|p| under(pkg_dir, &p))
        .collect()
}

/// `dir/path` normalised; `path` alone at the root.
pub(super) fn under(dir: &str, path: &str) -> String {
    normpath(&join(dir, path))
}

/// The file a yarn `patch:<package>#<file>` value names, its first `~/` dropped: `^patch:[^#]+#(.+)$`.
fn patch_protocol(value: &str) -> Option<String> {
    let (package, file) = value.strip_prefix("patch:")?.split_once('#')?;
    (!package.is_empty() && !file.is_empty() && !file.contains('\n'))
        .then(|| file.replacen("~/", "", 1))
}

/// `patchedDependencies` in a `pnpm-workspace.yaml`: the indented `name@range: path` lines of its block. None when
/// the key holds its map on its own line (`patchedDependencies: {a@1: p.patch}`), which this line scan does not
/// read: the caller keys the whole tree rather than miss a patch.
pub(super) fn workspace_patches(text: &str) -> Option<BTreeSet<String>> {
    let (mut out, mut inside) = (BTreeSet::new(), false);
    for line in text.lines() {
        let indented = line.starts_with(char::is_whitespace) && !line.trim().is_empty();
        if let Some(rest) = line.strip_prefix("patchedDependencies:") {
            let rest = rest.trim();
            if !rest.is_empty() && !rest.starts_with('#') {
                return None;
            }
            inside = true;
        } else if inside && indented {
            let value = line.split_once(':').map_or(line, |(_, v)| v);
            let value = value.trim().trim_matches(['\'', '"']);
            if !value.is_empty() {
                out.insert(normpath(value));
            }
        } else if inside && !line.trim().is_empty() {
            inside = false;
        }
    }
    Some(out)
}

/// Python's `posixpath.normpath`: `.` and empty components dropped, `..` resolved where it can be, a leading `/` (or
/// exactly two) kept, and `.` for nothing left.
pub(super) fn normpath(path: &str) -> String {
    let slashes = match path {
        p if p.starts_with("//") && !p.starts_with("///") => "//",
        p if p.starts_with('/') => "/",
        _ => "",
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/').filter(|p| !matches!(*p, "" | ".")) {
        match (part, parts.last()) {
            ("..", Some(&last)) if last != ".." => drop(parts.pop()),
            ("..", None) if !slashes.is_empty() => {}
            _ => parts.push(part),
        }
    }
    let joined = format!("{slashes}{}", parts.join("/"));
    if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}
