//! The manifest: every file of a checkout as (path, id, mode), which the app pack's key is computed from.
//! The tool makes it from git: the index's own ids for what git knows is unchanged, and `git hash-object` for what
//! is modified or untracked, so every id is the one git would commit and a commit of the same bytes moves no key (but
//! a changed or untracked symlink's, `on_disk`). Files `.gitignore` hides are left out here, as a sync leaves them
//! out; the ones a build reads all the same are `manifest/hidden.rs`'s, and what a symlink leads to is
//! `manifest/links.rs`'s. A checkout git cannot describe is refused with a sentence, never guessed: the build still
//! runs, without a pack.

mod hidden;
mod links;
mod listing;

use crate::proc::run;
#[cfg(test)]
pub(super) use hidden::WORK;
pub(super) use hidden::{
    built, fuzz_compile_record, generated, ignored_under, inside, is_lockfile, is_marker, join,
    listed, marker_beside, rows_on_disk, split, Ignored, Reads, BUILD, DERIVED_DATA, DS_STORE,
    NODE_MODULES, PER_USER, PODS,
};
pub(super) use links::{target, Target};
pub(super) use listing::{check_path, parse_index, parse_listing};
use listing::{ids_of, is_oid};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

const NAME: &str = "git";
/// macOS's `git`, which finds the real one through `xcrun` each time it starts, and `xcrun`.
const SHIM: &str = "/usr/bin/git";
const XCRUN: &str = "/usr/bin/xcrun";

/// A git call's deadline: a listing of 10^5 files takes tens of milliseconds, so this only ends a git that hangs.
pub(super) const GIT_WAIT: Duration = Duration::from_secs(30);
/// The most a git call may print: 2 * 10^6 rows of a 64-hex id and a 200-byte path.
pub(super) const GIT_OUT: u64 = 512 << 20;
/// The most rows a manifest holds; a checkout past it is refused.
const ROWS_MAX: usize = 2_000_000;
/// Submodules inside submodules, at most this deep.
const DEPTH_MAX: usize = 3;
/// What a row is: a file, a file with the exec bit, a symlink, or a submodule's commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Mode {
    File,
    Exec,
    Link,
    Gitlink,
}

impl Mode {
    /// The mode as a row's digest and a pack's input list write it: `recipe.py`'s exec bit (1, else 0), with a link
    /// and a submodule told apart from a file, which a file holding a link's target would else equal.
    pub(super) fn kind(self) -> &'static str {
        Mode::KINDS
            .iter()
            .find(|(mode, _)| *mode == self)
            .map_or("0", |(_, kind)| kind)
    }

    /// The mode a `kind` spells, or None for anything else.
    pub(super) fn from_kind(kind: &str) -> Option<Mode> {
        Mode::KINDS
            .iter()
            .find(|(_, k)| *k == kind)
            .map(|(mode, _)| *mode)
    }

    const KINDS: [(Mode, &'static str); 4] = [
        (Mode::File, "0"),
        (Mode::Exec, "1"),
        (Mode::Link, "l"),
        (Mode::Gitlink, "g"),
    ];
}

/// One file of the checkout. `id` moves when the bytes move: a git object id, or `link:<sha256>` of a symlink's
/// target when git's index does not hold it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Row {
    pub path: String,
    pub id: String,
    pub mode: Mode,
}

/// A checkout's rows, sorted by path, each path once, and its top level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Manifest {
    pub root: PathBuf,
    pub rows: Vec<Row>,
}

impl Manifest {
    /// The manifest of the git checkout that holds `dir`, or why there is none.
    pub(super) fn of_checkout(dir: &Path) -> Result<Manifest, String> {
        Manifest::within(dir, ROWS_MAX)
    }

    /// The row at `path`, when the manifest holds one.
    pub(super) fn row(&self, path: &str) -> Option<&Row> {
        let at = self.rows.binary_search_by(|r| r.path.as_str().cmp(path));
        at.ok().map(|i| &self.rows[i])
    }

    /// The rows at and under folder `dir` (`""` is every row): one run of the sorted rows.
    pub(super) fn under<'a>(&'a self, dir: &str) -> impl Iterator<Item = &'a Row> + use<'a> {
        let first = format!("{dir}/");
        let start = match dir {
            "" => 0,
            _ => self
                .rows
                .binary_search_by(|r| r.path.as_str().cmp(&first))
                .unwrap_or_else(|i| i),
        };
        let run = self.rows[start..]
            .iter()
            .take_while(move |r| first == "/" || r.path.starts_with(&first));
        self.row(dir).into_iter().chain(run)
    }

    /// `of_checkout`, refusing a checkout of more than `max` rows.
    fn within(dir: &Path, max: usize) -> Result<Manifest, String> {
        let root = top_level(dir)?;
        let rows = rows_of(&root, 0, max)?.into_values().collect();
        Ok(Manifest { root, rows })
    }
}

/// The top level of `dir`'s git checkout as git names it, or why there is none; the pack's checkout and the build's
/// (`checkout_root`) are read the one way.
fn top_level(dir: &Path) -> Result<PathBuf, String> {
    let out = run(
        "git rev-parse",
        git(dir).args(["rev-parse", "--show-toplevel"]),
        b"",
        GIT_WAIT,
        GIT_OUT,
    )?;
    let top = String::from_utf8(out).map_err(|_| "the checkout's path is not UTF-8")?;
    let root = PathBuf::from(top.strip_suffix('\n').unwrap_or(&top));
    if !root.is_absolute() {
        return Err(format!("git names no top level for {}", dir.display()));
    }
    Ok(root)
}

/// The build's checkout, which the cached settings map: `top_level`, or `None` when `dir` is in no checkout or git
/// gives no answer within `GIT_WAIT`, and the build then maps none.
pub(crate) fn checkout_root(dir: &Path) -> Option<PathBuf> {
    top_level(dir).ok()
}

/// The `git` this process runs, found once: the first on `PATH`, but on macOS the one `xcrun` names when that first
/// is `/usr/bin/git`. That one is a shim that asks `xcrun` where the real git is on every start: a tenth of a second
/// on a quiet Mac for each of a lookup's six, and past `GIT_WAIT` while other processes start (six lookups of 566
/// tests were `off` with "no answer in 30000 ms" beside another suite). The name alone when neither is found: the run
/// then says so.
pub(in crate::apppack) fn program() -> &'static Path {
    static GIT: OnceLock<PathBuf> = OnceLock::new();
    GIT.get_or_init(|| {
        let on_path = |dir: PathBuf| Some(dir.join(NAME)).filter(|git| git.is_file());
        let first = env::var_os("PATH").and_then(|path| env::split_paths(&path).find_map(on_path));
        // `xcrun -f git`: the git of the Xcode the shim would run, `DEVELOPER_DIR` and `xcode-select` read as it
        // reads them.
        let xcrun = || printed_file(Command::new(XCRUN).args(["-f", NAME]));
        chosen(first, cfg!(target_os = "macos"), xcrun)
    })
}

/// `program`'s choice, apart from the machine it runs on, so a Linux test reads the macOS branch too.
fn chosen(first: Option<PathBuf>, macos: bool, xcrun: impl FnOnce() -> Option<PathBuf>) -> PathBuf {
    match first {
        Some(shim) if macos && shim == Path::new(SHIM) => xcrun(),
        first => first,
    }
    .unwrap_or_else(|| NAME.into())
}

/// The file whose path `command` prints, as `xcrun -f` does; None when it fails or names no file.
fn printed_file(command: &mut Command) -> Option<PathBuf> {
    let found = run("xcrun -f git", command, b"", GIT_WAIT, 4096);
    let path = PathBuf::from(String::from_utf8(found.ok()?).ok()?.trim_end());
    path.is_file().then_some(path)
}

/// `git -C <root>` reading this checkout and nothing an environment variable points it at, taking no lock and asking
/// no fsmonitor: the run's group kill would end the checkout's fsmonitor daemon on every lookup, each then paying its
/// restart (0.6 s became 3.0 to 4.5 s).
pub(super) fn git(root: &Path) -> Command {
    let mut c = Command::new(program());
    c.args(["-c", "core.fsmonitor=false", "-C"])
        .arg(root)
        .env("GIT_OPTIONAL_LOCKS", "0");
    for var in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(var);
    }
    c
}

fn rows_of(root: &Path, depth: usize, max: usize) -> Result<BTreeMap<String, Row>, String> {
    let index = run(
        "git ls-files -s -v",
        git(root).args(["ls-files", "-s", "-v", "-z"]),
        b"",
        GIT_WAIT,
        GIT_OUT,
    )?;
    let listing = run(
        "git ls-files -m -o",
        git(root).args(["ls-files", "-m", "-o", "--exclude-standard", "-z"]),
        b"",
        GIT_WAIT,
        GIT_OUT,
    )?;
    let mut rows = BTreeMap::new();
    // What the index's id does not speak for: paths git was told not to look at or holds unmerged (`parse_index`),
    // modified, deleted and untracked paths, then the extras.
    let mut look = BTreeSet::new();
    for (row, unsure) in parse_index(&index)? {
        if unsure {
            look.insert(row.path.clone());
        }
        rows.insert(row.path.clone(), row);
    }
    look.extend(parse_listing(&listing)?);
    let mut hash = Vec::new();
    for path in look {
        on_disk(root, path, &mut rows, &mut hash)?;
    }
    let extras = hidden::extras(root, &rows).map_err(|e| format!("reading the checkout: {e}"))?;
    hash.extend(extras.into_iter().map(|path| (path, Mode::File)));
    hashed(root, hash, &mut rows)?;
    submodules(root, depth, max, &mut rows)?;
    if rows.len() > max {
        return Err(format!("the checkout holds more than {max} files"));
    }
    Ok(rows)
}

/// What a listed path is on disk now: gone, or under a file (its row leaves), a symlink (its row is its target's
/// hash), a file (to be hashed), or a folder (a submodule's stays as the index has it; a file's that became a folder
/// leaves).
pub(super) fn on_disk(
    root: &Path,
    path: String,
    rows: &mut BTreeMap<String, Row>,
    hash: &mut Vec<(String, Mode)>,
) -> Result<(), String> {
    if path.ends_with('/') {
        // `ls-files -o` names an untracked repository by its folder and lists nothing inside it.
        return Err(format!(
            "{path} is a repository git does not track: its files are not listed"
        ));
    }
    let full = root.join(&path);
    let meta = match fs::symlink_metadata(&full) {
        Ok(meta) => meta,
        // Gone, or under what is a file now (a tracked folder replaced by one).
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            rows.remove(&path);
            return Ok(());
        }
        Err(e) => return Err(format!("{path}: {e}")),
    };
    let kind = meta.file_type();
    if kind.is_symlink() {
        let to = fs::read_link(&full).map_err(|e| format!("{path}: {e}"))?;
        let id = format!("link:{:x}", Sha256::digest(to.as_os_str().as_bytes()));
        rows.insert(
            path.clone(),
            Row {
                path,
                id,
                mode: Mode::Link,
            },
        );
    } else if kind.is_file() {
        let exec = meta.permissions().mode() & 0o100 != 0;
        hash.push((path, if exec { Mode::Exec } else { Mode::File }));
    } else if kind.is_dir() {
        if rows.get(&path).is_none_or(|r| r.mode != Mode::Gitlink) {
            rows.remove(&path);
        }
    } else {
        return Err(format!("{path} is neither a file, a link nor a folder"));
    }
    Ok(())
}

/// A row for each of `files`, its id the one git would commit.
pub(super) fn hashed(
    root: &Path,
    files: Vec<(String, Mode)>,
    rows: &mut BTreeMap<String, Row>,
) -> Result<(), String> {
    let ids = hash_objects(root, &files)?;
    for ((path, mode), id) in files.into_iter().zip(ids) {
        rows.insert(path.clone(), Row { path, id, mode });
    }
    Ok(())
}

/// The ids git would commit for these files, in order: one `git hash-object`, the paths on its input.
pub(super) fn hash_objects(root: &Path, files: &[(String, Mode)]) -> Result<Vec<String>, String> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let input: String = files.iter().map(|(p, _)| format!("{p}\n")).collect();
    let out = run(
        "git hash-object",
        git(root).args(["hash-object", "--stdin-paths"]),
        input.as_bytes(),
        GIT_WAIT,
        GIT_OUT,
    )?;
    ids_of(&out, files.len())
}

/// True for a submodule that is checked out: its folder holds a `.git`.
pub(super) fn initialised(root: &Path, link: &str) -> bool {
    fs::symlink_metadata(root.join(link).join(".git")).is_ok()
}

/// Each initialised submodule's own rows under its path, and its row's id made the commit it is at: the checkout's
/// index holds only the commit it was last staged at, so a submodule moved to another commit, or edited, is
/// invisible there. One not initialised holds no file a build could read, and keeps the index's row only; one whose
/// folder holds files all the same is refused.
fn submodules(
    root: &Path,
    depth: usize,
    max: usize,
    rows: &mut BTreeMap<String, Row>,
) -> Result<(), String> {
    let links: Vec<String> = rows
        .values()
        .filter(|r| r.mode == Mode::Gitlink)
        .map(|r| r.path.clone())
        .collect();
    for link in links {
        let sub = root.join(&link);
        if !initialised(root, &link) {
            // Never initialised, its folder is empty or not there. Files in it with no `.git` (one deleted, an
            // archive unpacked there) are listed by no git, the outer or its own, so no row would hold them.
            if fs::read_dir(&sub).is_ok_and(|mut entries| entries.next().is_some()) {
                return Err(format!(
                    "{link}: a submodule's folder that holds files and no .git"
                ));
            }
            continue;
        }
        if depth == DEPTH_MAX {
            return Err(format!("{link}: submodules nest deeper than {DEPTH_MAX}"));
        }
        let inside =
            rows_of(&sub, depth + 1, max).map_err(|why| format!("in submodule {link}: {why}"))?;
        for (path, row) in inside {
            let path = format!("{link}/{path}");
            rows.insert(path.clone(), Row { path, ..row });
        }
        let head = run(
            "git rev-parse HEAD",
            git(&sub).args(["rev-parse", "HEAD"]),
            b"",
            GIT_WAIT,
            GIT_OUT,
        )?;
        let id = String::from_utf8_lossy(&head).trim_end().to_string();
        if !is_oid(&id) {
            return Err(format!("{link}: its commit is not an id: {id:?}"));
        }
        let (path, mode) = (link.clone(), Mode::Gitlink);
        rows.insert(link, Row { path, id, mode });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_edges;
