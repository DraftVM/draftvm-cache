//! The files `.gitignore` hides and a build reads all the same. The build runs in the agent's own
//! checkout, so what git does not list is still on disk for `xcodebuild`: an ignored `ios/Local.xcconfig`, a project
//! XcodeGen generated, a `.env`, and what the package managers installed. A file left out of the key that changes the
//! product is a stale app served as a hit. So the whole checkout's ignored files are looked through (`Ignored`, then
//! `ignored_under`):
//! every one under the recipe's folders is a row, and outside them every one with a native source's extension, since
//! an xcconfig is no node of a build database and nothing else would see it; the build's own output folders are left
//! out, and so are clang's compile records (`hidden/compile_record.rs`); what is installed is keyed by its markers (`extras`) and
//! CocoaPods' generated xcconfigs and projects.

use super::{check_path, hashed, on_disk, Manifest, Row};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::Path;

/// What each package manager writes into `node_modules/` to say what it installed, by its lockfile's name. Bun has
/// none this code has seen written, so its lockfile has no marker (`marker_beside`).
const MARKERS: [(&str, &[&str]); 5] = [
    ("package-lock.json", &[".package-lock.json"]),
    ("yarn.lock", &[".yarn-integrity", ".yarn-state.yml"]),
    ("pnpm-lock.yaml", &[".pnpm/lock.yaml"]),
    ("bun.lock", &[]),
    ("bun.lockb", &[]),
];
/// What CocoaPods writes to say what it installed, beside a `Podfile`.
const PODS_MARKER: &str = "Pods/Manifest.lock";
/// Folders whose ignored files are no input of their own, wherever they are: a build's outputs and per-user state
/// (rule 1's list), what a package manager installed (keyed by its marker, and file by file as the build's nodes,
/// `learned.rs`), and git's own. `Pods/` is one of them but for `pods`' files.
const NOT_LISTED: [&str; 5] = [PODS, NODE_MODULES, DERIVED_DATA, PER_USER, ".git"];
/// Where CocoaPods installs, and a package manager.
pub(in crate::apppack) const PODS: &str = "Pods";
pub(in crate::apppack) const NODE_MODULES: &str = "node_modules";
/// Where a build writes when it is given no other place.
pub(in crate::apppack) const DERIVED_DATA: &str = "DerivedData";
/// Xcode's per-user state (rules 1 and 4), and Finder's.
pub(in crate::apppack) const PER_USER: &str = "xcuserdata";
pub(in crate::apppack) const DS_STORE: &str = ".DS_Store";
/// Where CocoaPods writes each target's xcconfig: an edit there changes the build and moves nothing else.
const PODS_SUPPORT: &str = "Target Support Files";
/// The file of an `.xcodeproj` that holds its targets and their settings.
const PROJECT: &str = "project.pbxproj";
/// A build's output folder by its name. One at the top of an iOS folder is left out whole (`Reads::outputs`); under
/// any other, only a native source is an input (an `ios/App/build/Local.xcconfig`), never the folder's every file.
pub(in crate::apppack) const BUILD: &str = "build";
/// The most ignored files a key takes; a checkout with more is refused. Each is hashed by one `git hash-object` on
/// every lookup: 20,000 of them took 3.4 to 3.8 s, and one sparse 2 GiB file 3.7 s, so the bound is also the most a
/// lookup pays here.
const IGNORED_MAX: usize = 20_000;
/// The most ignored files and folders looked through to find them: a checkout's `vendor/bundle` and Android outputs
/// are tens of thousands.
const VISITS_MAX: usize = 1_000_000;

/// `name` under folder `dir`, where `""` is the checkout.
pub(in crate::apppack) fn join(dir: &str, name: &str) -> String {
    match dir {
        "" => name.to_string(),
        _ => format!("{dir}/{name}"),
    }
}

/// A path's folder (`""` at the top) and its last name.
pub(in crate::apppack) fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// True for an install marker's path: under a `node_modules/` or a `Pods/` folder, at any depth.
pub(in crate::apppack) fn is_marker(path: &str) -> bool {
    let under = |folder: &str, marker: &str| {
        path.strip_suffix(marker)
            .and_then(|head| head.strip_suffix(folder))
            .is_some_and(|head| head.is_empty() || head.ends_with('/'))
    };
    let mut node = MARKERS.iter().flat_map(|(_, markers)| markers.iter());
    node.any(|m| under("node_modules/", m)) || under("", PODS_MARKER)
}

/// True for a JavaScript lockfile's name (rule 2).
pub(in crate::apppack) fn is_lockfile(name: &str) -> bool {
    MARKERS.iter().any(|(lock, _)| *lock == name)
}

/// The marker beside a lockfile that says what its package manager installed, when the manifest holds one.
pub(in crate::apppack) fn marker_beside<'a>(lockfile: &str, rows: &'a [Row]) -> Option<&'a Row> {
    let (dir, name) = split(lockfile);
    let markers = MARKERS.iter().find(|(lock, _)| *lock == name)?.1;
    let held = |p: String| rows.binary_search_by(|r| r.path.as_str().cmp(&p)).ok();
    let mut paths = markers
        .iter()
        .map(|m| join(dir, &format!("node_modules/{m}")));
    paths.find_map(held).map(|i| &rows[i])
}

/// Files `.gitignore` usually hides, each when it exists and has no row yet: `.env*` at the root and beside each
/// `package.json` (react-native-config reads them into the native build), what the package manager says it
/// installed, and beside a `Podfile` what CocoaPods says it installed. The agent runs the installs, so
/// the key holds what is installed, never what a lockfile asks for.
pub(super) fn extras(root: &Path, rows: &BTreeMap<String, Row>) -> io::Result<Vec<String>> {
    let mut out = BTreeSet::new();
    let dirs = rows
        .keys()
        .map(|p| split(p))
        .filter(|(dir, _)| !dir.split('/').any(|c| c == NODE_MODULES));
    for (dir, base) in dirs.chain([("", "package.json")]) {
        let candidates: Vec<String> = match base {
            "Podfile" => vec![join(dir, PODS_MARKER)],
            "package.json" => {
                let markers = MARKERS.iter().flat_map(|(_, markers)| markers.iter());
                let mut names: Vec<String> = markers
                    .map(|m| join(dir, &format!("node_modules/{m}")))
                    .collect();
                names.extend(env_files(&root.join(dir))?.iter().map(|n| join(dir, n)));
                names
            }
            _ => continue,
        };
        for path in candidates {
            // Followed: a `.env` that is a link is read through it by the build, and so by `git hash-object`.
            if !rows.contains_key(&path)
                && fs::metadata(root.join(&path)).is_ok_and(|m| m.is_file())
            {
                out.insert(path);
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// The names in `dir` that start `.env`.
fn env_files(dir: &Path) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        match name.to_str() {
            Some(n) if n.starts_with(".env") && check_path(n).is_ok() => out.push(n.to_string()),
            _ => {}
        }
    }
    Ok(out)
}

/// Which ignored files of a checkout a key reads.
pub(in crate::apppack) struct Reads<'a> {
    /// The folders whose every ignored file is an input (`""` is the whole checkout).
    pub whole: &'a BTreeSet<String>,
    /// The build's own output folders, left out whole: `build` at the top of each iOS folder.
    pub outputs: &'a BTreeSet<String>,
    /// True for a file that is an input wherever it is (rule 10's extensions).
    pub native: fn(&str) -> bool,
    /// True for a file that is an input wherever it is outside a `build/` folder (codegen's and react-native-
    /// firebase's reads: `recipe_rn::read_anywhere`).
    pub also: fn(&str) -> bool,
}

/// The file in an iOS folder's `build/` that `use_native_modules!` writes and ReactCodegen's `Generate Specs` phase
/// reads back inside `xcodebuild` (React Native 0.87.1 `generate-artifacts-executor/utils.js` 99-140): the one input
/// in that output folder.
const AUTOLINKING: &str = "generated/autolinking/autolinking.json";

/// The folder React Native's codegen writes in, when `path` (a keyed input's) is the file `use_native_modules!` leaves
/// in it: an iOS folder's `build/generated`.
pub(in crate::apppack) fn generated(path: &str) -> Option<&str> {
    let ios_build = path.strip_suffix(AUTOLINKING)?.strip_suffix('/')?;
    let whole = ios_build == BUILD || ios_build.ends_with("/build");
    whole.then(|| &path[..ios_build.len() + "/generated".len()])
}

/// True for a path at or under a folder named `build`: there only a native source is an input.
pub(in crate::apppack) fn built(path: &str) -> bool {
    path.split('/').any(|c| c == BUILD)
}

impl Reads<'_> {
    fn takes(&self, path: &str) -> bool {
        (self.native)(path)
            || (!built(path)
                && ((self.also)(path) || self.whole.iter().any(|dir| inside(path, dir))))
    }

    /// True for a path that is one of the build's own output folders, or in one.
    pub(in crate::apppack) fn output(&self, path: &str) -> bool {
        self.outputs.iter().any(|out| inside(path, out))
    }
}

/// The rows of every ignored file of `listing` that `reads` takes and that neither the manifest nor `held` holds
/// yet, sorted. A row `held` holds is not read again: its caller keeps the row it has.
pub(in crate::apppack) fn ignored_under(
    manifest: &Manifest,
    listing: &Ignored,
    reads: &Reads,
    held: &dyn Fn(&str) -> bool,
) -> Result<Vec<Row>, String> {
    ignored_within(manifest, listing, reads, held, IGNORED_MAX, VISITS_MAX)
}

/// `ignored_under`, refusing more than `max` files, or more than `visits` files and folders to look through.
fn ignored_within(
    manifest: &Manifest,
    listing: &Ignored,
    reads: &Reads,
    held: &dyn Fn(&str) -> bool,
    max: usize,
    visits: usize,
) -> Result<Vec<Row>, String> {
    let mut found = Found {
        root: &manifest.root,
        paths: BTreeSet::new(),
        pods: BTreeSet::new(),
        visited: 0,
        max,
        visits,
    };
    for (path, folder) in &listing.0 {
        found.look(reads, path.clone(), *folder)?;
    }
    for pods in std::mem::take(&mut found.pods) {
        found.pods(&pods)?;
    }
    for out in reads.outputs {
        let json = join(out, AUTOLINKING);
        if fs::symlink_metadata(manifest.root.join(&json)).is_ok_and(|m| !m.is_dir()) {
            found.take(json)?;
        }
    }
    let unheld: Vec<String> = found
        .paths
        .into_iter()
        .filter(|p| manifest.row(p).is_none() && !held(p))
        .filter(|p| (reads.native)(p) || !is_compile_record(&manifest.root, p))
        .collect();
    #[cfg(test)]
    WORK.set((WORK.get().0, WORK.get().1 + unheld.len()));
    rows_on_disk(manifest, unheld.into_iter())
}

#[cfg(test)]
thread_local! {
    /// The ignored listings run and the ignored paths read from disk on this thread, for the tests that count a
    /// lookup's work.
    pub(in crate::apppack) static WORK: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// The rows of these paths as they are on disk now: a file by the id git would commit, a link by its target.
pub(in crate::apppack) fn rows_on_disk(
    manifest: &Manifest,
    paths: impl Iterator<Item = String>,
) -> Result<Vec<Row>, String> {
    let (mut rows, mut hash) = (BTreeMap::new(), Vec::new());
    for path in paths {
        check_path(&path)?;
        on_disk(&manifest.root, path, &mut rows, &mut hash)?;
    }
    hashed(&manifest.root, hash, &mut rows)?;
    Ok(rows.into_values().collect())
}

/// True when `path` is `folder` or under it; everything is under `""`.
pub(in crate::apppack) fn inside(path: &str, folder: &str) -> bool {
    folder.is_empty()
        || path == folder
        || path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The first folder of `path` whose ignored files are not listed, with the path up to it: `ios/Pods/Foo/a.h` is
/// under `Pods`, at `ios/Pods`.
fn unlisted(path: &str) -> Option<(&'static str, &str)> {
    let mut end = 0;
    for part in path.split('/') {
        end += part.len();
        if let Some(name) = NOT_LISTED.iter().find(|name| **name == part) {
            return Some((*name, &path[..end]));
        }
        end += 1;
    }
    None
}

/// True when the ignored files under `folder` can be listed: it is in no folder of `NOT_LISTED`.
pub(in crate::apppack) fn listed(folder: &str) -> bool {
    unlisted(folder).is_none()
}

/// The ignored files found so far, within their two bounds.
struct Found<'a> {
    root: &'a Path,
    paths: BTreeSet<String>,
    /// Each `Pods` folder met, for `pods`.
    pods: BTreeSet<String>,
    visited: usize,
    max: usize,
    visits: usize,
}

impl Found<'_> {
    fn take(&mut self, path: String) -> Result<(), String> {
        self.paths.insert(path);
        if self.paths.len() > self.max {
            return Err(format!(
                "more than {} ignored files that the key reads",
                self.max
            ));
        }
        Ok(())
    }

    /// Every file and link at or under `start`, each given to `each`, which answers whether to go into a folder.
    fn walk(
        &mut self,
        start: (String, bool),
        mut each: impl FnMut(&mut Self, &str, bool) -> Result<bool, String>,
    ) -> Result<(), String> {
        let mut todo = vec![start];
        while let Some((path, folder)) = todo.pop() {
            self.visited += 1;
            if self.visited > self.visits {
                return Err(format!(
                    "more than {} ignored files and folders to look through",
                    self.visits
                ));
            }
            if !each(self, &path, folder)? {
                continue;
            }
            let failed = |e: io::Error| format!("{path}: {e}");
            for entry in fs::read_dir(self.root.join(&path)).map_err(failed)? {
                let entry = entry.map_err(failed)?;
                let name = entry.file_name();
                let name = name
                    .to_str()
                    .ok_or_else(|| format!("{path}: a name that is not UTF-8"))?;
                let folder = entry.file_type().map_err(failed)?.is_dir();
                todo.push((join(&path, name), folder));
            }
        }
        Ok(())
    }

    /// One ignored path git listed, a file or a folder ignored whole: the inputs at and under it.
    fn look(&mut self, reads: &Reads, path: String, folder: bool) -> Result<(), String> {
        self.walk((path, folder), |found, path, folder| {
            match unlisted(path) {
                Some((PODS, pods)) => drop(found.pods.insert(pods.to_string())),
                Some(_) => {}
                None if reads.output(path) || split(path).1 == DS_STORE => {}
                None if folder => return Ok(true),
                None if reads.takes(path) => found.take(path.to_string())?,
                // A link is a row wherever it is: it may be on the way to a file the key holds (`inputs.rs`).
                // One whose name no row can hold is left out: only an input's name refuses a key.
                None if check_path(path).is_ok() && found.root.join(path).is_symlink() => {
                    found.take(path.to_string())?
                }
                None => {}
            }
            Ok(false)
        })
    }

    /// What of a `Pods` folder is a row: its `Manifest.lock`, each project at its top (`Pods.xcodeproj`, where a
    /// pod's settings are edited by hand), and each target's xcconfig. Only the top and the targets' folder are
    /// walked, never a pod's own files.
    fn pods(&mut self, pods: &str) -> Result<(), String> {
        let marker = join(pods, split(PODS_MARKER).1);
        if self.root.join(&marker).is_file() {
            self.take(marker)?;
        }
        let support = join(pods, PODS_SUPPORT);
        self.walk((pods.to_string(), true), |found, path, folder| {
            let project = join(path, PROJECT);
            if !folder && path.ends_with(".xcconfig") && inside(path, &support) {
                found.take(path.to_string())?;
            } else if folder && path.ends_with(".xcodeproj") && found.root.join(&project).is_file()
            {
                found.take(project)?;
            }
            Ok(folder && (path == pods || inside(path, &support)))
        })
    }
}

mod compile_record;
mod ignored;
use compile_record::is_compile_record;
pub(in crate::apppack) use {compile_record::fuzz_compile_record, ignored::Ignored};

#[cfg(test)]
mod tests;
