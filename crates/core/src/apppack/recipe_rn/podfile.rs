//! Where the React Native CLI finds an app's Podfile: the port of `podfile` in
//! `testdata/apppack/reference/iosproject.py`, which reads `findPodfilePath` of
//! `@react-native-community/cli-config-apple` v20.2.0. `**/Podfile` to a depth of ten, left out of the folders below
//! and of dot folders, a path that looks like a test or an example dropped, `ios/Podfile` first.

use crate::apppack::manifest::split;
use std::collections::BTreeSet;

const NAME: &str = "Podfile";
/// The folders the CLI's search does not enter.
const SKIPPED: [&str; 5] = ["Pods", "node_modules", "Carthage", "vendor", "android"];
/// The CLI drops a path matching `/test|example|sample/i`.
const TEST_PROJECTS: [&str; 3] = ["test", "example", "sample"];
/// The most names a Podfile's path below the root may have, its own included.
const DEPTH: usize = 10;

/// The Podfile's folder, and whether the CLI picked it by the disk's order.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Podfile {
    pub dir: String,
    /// Several Podfiles and none in `ios/`: the CLI takes the first its glob lists and warns, so `dir` (the
    /// shallowest, then the first by name) is a guess, and the recipe keys the whole tree.
    pub by_disk: bool,
}

/// The Podfile the CLI finds below `root`, if any. `under` holds the sorted paths below `root`; `nested` the package
/// roots whose Podfiles are their own.
pub(super) fn podfile(under: &[&str], root: &str, nested: &BTreeSet<&str>) -> Option<Podfile> {
    let inside = |path: &str, dir: &str| {
        path.strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'))
    };
    let mut found = Vec::new();
    for &path in under {
        // `under` is the paths below `root`, so each starts with it and a `/`.
        let Some(rel) = (if root.is_empty() {
            Some(path)
        } else {
            path.get(root.len() + 1..)
        }) else {
            continue;
        };
        let (folders, name) = split(rel);
        let mut folders = folders.split('/').filter(|f| !f.is_empty());
        let depth = folders.clone().count() + 1;
        let skipped = folders
            .clone()
            .any(|f| SKIPPED.contains(&f) || f.starts_with('.'));
        if name != NAME || depth > DEPTH || skipped || nested.iter().any(|n| inside(path, n)) {
            continue;
        }
        // Python's `re.I` folds the long s to `s` as well as ASCII's letters; no other letter folds to one here.
        let lower = rel.to_ascii_lowercase().replace('\u{17f}', "s");
        if !TEST_PROJECTS.iter().any(|t| lower.contains(t)) {
            let in_ios = folders.next() == Some("ios") && depth == 2;
            found.push((!in_ios, depth, rel));
        }
    }
    let &(outside_ios, _, first) = found.iter().min()?;
    let sub = split(first).0;
    let dir = match (root, sub) {
        ("", sub) => sub.to_string(),
        (root, "") => root.to_string(),
        (root, sub) => format!("{root}/{sub}"),
    };
    Some(Podfile {
        dir,
        by_disk: outside_ios && found.len() > 1,
    })
}
