//! Learned inputs: the files a build read that the recipe does not name, from the node keys of llbuild's `build.db`,
//! kept with their hashes in the pack and checked on every lookup. They are a check, never the key, and each class
//! they find moves into the recipe. A file a script phase reads without declaring it is no node, so it is not seen
//! here.
//!
//! Two kinds. A file outside the recipe's rows is hashed: an asset the project copies, a tool under `/opt`. A file
//! the build read under `node_modules/` or `Pods/` is one of thousands a package manager installed, so it is
//! checked by its size, its modification time and its inode's change time first, and by its bytes only when its
//! times moved (`learned/installed.rs`, `learned/content.rs`): a hand fix to a pod's source, a patch applied after the
//! build, an install after a lockfile was bumped, each a miss; a second checkout's copy of the same bytes, a hit.

mod asked;
mod caps;
mod clone;
mod content;
mod during;
mod file_info;
mod installed;
pub(crate) mod kept_list;
pub(super) mod rewritten;
mod seen;
mod since;

use asked::{ask, keep_by_hash, Read};
pub(super) use caps::admit;
use caps::{Caps, CAPS};
pub(super) use content::changed;
pub(crate) use during::{changed_during, restored_since_last, written_by_the_build};
pub(super) use installed::{pack_list_bytes, parse_pack_list, Installed, Stamp};
pub(super) use rewritten::{write as write_rewritten, Rewritten};
pub(super) use seen::Seen;
pub(super) use since::{Folders, Since, Written};

use super::manifest::{DERIVED_DATA, NODE_MODULES, PODS};
use super::store::read;
use crate::proc::run;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::io::{ErrorKind, Read as _};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime};

const SQLITE: &str = "/usr/bin/sqlite3";
/// One `N<absolute path>` key per file node (llbuild `SQLiteBuildDB.cpp` 227 to 230), written as hex so a path
/// holding a line break stays one line. The kind letter is compared exactly: `LIKE` would fold its case. The rows
/// `keep` drops whatever the roots are are left in the database, which halves what is printed and parsed: a
/// prefix-mapped root (`/^`), which `normal` cannot walk either, and a node under any `Build/Intermediates.noindex/`
/// or `Build/Products/` with no `.` or `..` or empty component that `normal` could take elsewhere (`instr`'s `/.` and
/// `//`); and one row `keep` passes, a build folder's own node in directory form (`.../Build/Products/`, whose `/`
/// `keep` folds), a folder no reader of the rows takes (`read_within` skips a folder, `during.rs` asks files only).
/// The bare React Native app's database holds 27,263 file nodes, 10,020 of them under `Build/` and 5,115 mapped. The
/// condition on `key_names.key` alone, so the query of each node's record (`file_info.rs`) asks the same nodes.
const FILE_NODES: &str = "substr(key, 1, 2) = 'N/' and substr(key, 2, 2) != '/^' \
    and not ((instr(key, '/Build/Intermediates.noindex/') > 0 or instr(key, '/Build/Products/') > 0) \
    and instr(key, '/.') = 0 and instr(key, '//') = 0)";
/// Where a kept tree's llbuild database is.
const BUILD_DB: &str = "Build/Intermediates.noindex/XCBuildData/build.db";
/// The query is milliseconds warm; this only ends a sqlite3 that hangs.
const QUERY_WAIT: Duration = Duration::from_secs(30);
/// The most the query may print: 10^5 nodes of 300-byte paths, as hex.
const QUERY_OUT: u64 = 128 << 20;
/// A folder under the workspace a package manager or CocoaPods fills.
const INSTALLED: [&str; 2] = [PODS, NODE_MODULES];

/// One learned input and the SHA-256 of its bytes when the pack was recorded.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, tag = "at")]
pub(super) enum Learned {
    /// Under the checkout, by its path there, so a twin checkout at another path checks its own file.
    Workspace { path: String, sha256: String },
    /// Outside it, by its absolute path (`/opt/homebrew/bin/ccache`).
    Outside { path: String, sha256: String },
}

impl Learned {
    pub(super) fn sha256(&self) -> &str {
        match self {
            Learned::Workspace { sha256, .. } | Learned::Outside { sha256, .. } => sha256,
        }
    }

    /// The path as a result names it.
    pub(super) fn name(&self) -> &str {
        match self {
            Learned::Workspace { path, .. } | Learned::Outside { path, .. } => path,
        }
    }

    /// True for a path of its kind: relative with every component a name, or absolute.
    pub(super) fn well_formed(&self) -> bool {
        match self {
            Learned::Workspace { path, .. } => super::store::safe_rel(path),
            Learned::Outside { path, .. } => path.starts_with('/') && !path.contains('\0'),
        }
    }

    /// The file it names, a workspace path under the checkout at `root`.
    fn file(&self, root: &Path) -> std::path::PathBuf {
        match self {
            Learned::Workspace { path, .. } => root.join(path),
            Learned::Outside { path, .. } => path.into(),
        }
    }

    /// True when the file is there now, within the lookup's remaining byte budget `left`, and holds the bytes it held
    /// at the record; charges any bytes hashed against `left`.
    fn unchanged_within(&self, root: &Path, left: &mut u64) -> bool {
        let Ok((hash, len)) = hash_learned(&self.file(root), *left) else {
            return false;
        };
        *left = left.saturating_sub(len);
        hash == self.sha256()
    }
}

/// The SHA-256 and length of a learned input up to `max` bytes, read through its links as the compiler read it: a
/// clone's build can name another checkout's header by its CocoaPods link, which `O_NOFOLLOW` refused with ELOOP, so
/// no clone stored a pack. Still never blocking on a FIFO, and a regular file (`read::open_followed`), bounded both
/// at open and while reading.
fn hash_learned(path: &Path, max: u64) -> std::io::Result<(String, u64)> {
    let file = read::open_followed(path, max)?;
    let (hash, len) = read::hash(file.take(max.saturating_add(1)))?;
    (len <= max).then_some((hash, len)).ok_or_else(|| {
        let why = format!("{} is over {max} bytes", path.display());
        std::io::Error::new(ErrorKind::InvalidData, why)
    })
}

/// What a build read that its key does not hold.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Learnt {
    pub hashed: Vec<Learned>,
    pub installed: Vec<Installed>,
}

/// Where the build ran, for the filter: every root canonical.
pub(crate) struct Roots<'a> {
    pub workspace: &'a Path,
    pub cache_root: &'a Path,
    pub derived_data: &'a Path,
    pub developer_dir: &'a Path,
}

/// What the lookup and the pre-build step took of a build before it ran: the folders' identities (`Folders`) and the
/// listed installed files' hashes (`Rewritten`).
pub(super) struct Before<'a> {
    pub folders: Option<&'a Folders>,
    pub rewritten: &'a Rewritten,
}

/// The learned inputs of the build whose kept tree is `roots.derived_data` and which began at `started`: its
/// `build.db` nodes through the filter, each hashed or, when installed, read for its size and times and hashed
/// (the checkout's kept hashes, `seen`, spare a file whose stamp they hold), and then asked whether it changed since
/// the start (`learned/since.rs`). `named` holds the workspace paths the key names. An installed file whose own times
/// moved is kept by its hash when it holds the bytes it held before the build (`rewritten.rs`). The result is an
/// `Err` for a reason not to record the pack, and, once every file was asked, the installed files whose own times
/// moved, for the kept tree's next list.
pub(super) fn learn(
    roots: &Roots,
    named: &BTreeSet<&str>,
    (started, before): (SystemTime, &Before),
    seen: &mut Seen,
) -> (Result<Learnt, String>, Option<Vec<String>>) {
    learn_within(roots, named, (started, before), (&CAPS, seen))
}

/// `learn`, refusing a build that read more than `caps`.
fn learn_within(
    roots: &Roots,
    named: &BTreeSet<&str>,
    (started, before): (SystemTime, &Before),
    (caps, seen): (&Caps, &mut Seen),
) -> (Result<Learnt, String>, Option<Vec<String>>) {
    let (mut learnt, bytes, read) = match read_within(roots, named, caps, seen) {
        Ok(read) => read,
        Err(why) => return (Err(why), None),
    };
    // Asked after every read, never before one: an edit between an ask and a read, of the file or of a folder
    // above it that was asked for an earlier file, would else be hashed as the build's input under times from
    // before it.
    let mut since = Since::with(roots.workspace, started, before.folders);
    let asked = ask(&mut since, &read, before.rewritten, roots.workspace);
    let result = match asked.refused {
        Some(why) => Err(why),
        None => keep_by_hash(&mut learnt, bytes, asked.same, caps).map(|()| learnt),
    };
    (result, Some(asked.moved))
}

/// The learned inputs `build.db` names under the caps, each read once: what is kept, the hashed bytes, and each file
/// read. An installed file is hashed after its stat and before `learn_within` asks whether it changed since the
/// start, so bytes written after the stat are refused there, never kept under the stat's times.
fn read_within(
    roots: &Roots,
    named: &BTreeSet<&str>,
    caps: &Caps,
    seen: &mut Seen,
) -> Result<(Learnt, u64, Vec<Read>), String> {
    let db = roots.derived_data.join(BUILD_DB);
    if !db.is_file() {
        return Err(format!("no build database at {}", db.display()));
    }
    let nodes = nodes(&db)?;
    let (mut learnt, mut bytes) = (Learnt::default(), 0u64);
    // Each file read, to be asked about once the last is read; within the caps, as `learnt` is.
    let mut read = Vec::new();
    // The installed files' stamps and data streams, hashed once the last is stamped.
    let mut stamped = Vec::new();
    for kept in nodes
        .iter()
        .filter_map(|n| keep(n, roots, named))
        .collect::<BTreeSet<_>>()
    {
        let (file, name) = match &kept {
            Kept::Workspace(rel) | Kept::Installed(rel) => (roots.workspace.join(rel), rel),
            Kept::Outside(path) => (path.into(), path),
        };
        // Exists at record time, and is a file: a cached lane's graph is a fifth paths that name no file.
        let meta = match fs::metadata(&file) {
            Ok(meta) if meta.is_file() => meta,
            Ok(_) => continue,
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                continue
            }
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        let name = name.clone();
        let installed = matches!(kept, Kept::Installed(_));
        match kept {
            Kept::Installed(path) if path.contains(['\n', '\r']) => {
                return Err(format!("{path:?}: a name the installed list cannot hold"));
            }
            Kept::Installed(path) => {
                let stamp = Stamp::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
                stamped.push((path, stamp, clone::clone_id(&file)));
            }
            Kept::Workspace(path) | Kept::Outside(path) => {
                let next = bytes.saturating_add(meta.len());
                caps.hold(learnt.hashed.len() + 1, next, stamped.len())?;
                let left = caps.bytes.saturating_sub(bytes);
                let (sha256, len) =
                    hash_learned(&file, left).map_err(|e| format!("{}: {e}", file.display()))?;
                bytes = bytes.saturating_add(len);
                let outside = path.starts_with('/');
                learnt.hashed.push(if outside {
                    Learned::Outside { path, sha256 }
                } else {
                    Learned::Workspace { path, sha256 }
                });
            }
        }
        caps.hold(learnt.hashed.len(), bytes, stamped.len())?;
        read.push((file, name, installed));
    }
    learnt.installed = content::hash_installed(roots.workspace, stamped, seen)?;
    Ok((learnt, bytes, read))
}

/// The file nodes of the `build.db` at `db`, each as the path the build read (`normal`).
fn nodes(db: &Path) -> Result<Vec<String>, String> {
    Ok(rows(db, None)?.iter().filter_map(|n| normal(n)).collect())
}

/// The rows of one read-only query of the `build.db` at `db`, at most `limit` when one is given, as printed: before
/// `normal` drops any, so a bound on their count counts every row (`during.rs`).
fn rows(db: &Path, limit: Option<usize>) -> Result<Vec<String>, String> {
    let sql = format!("select hex(substr(key, 2)) from key_names where {FILE_NODES}");
    let sql = match limit {
        Some(n) => format!("{sql} limit {n}"),
        None => sql,
    };
    let out = query(db, &sql)?;
    parse_nodes(&out).ok_or_else(|| "sqlite3: a row that is not a path".to_string())
}

/// What one read-only `sqlite3` query `sql` of the database at `db` prints, within `QUERY_WAIT` and `QUERY_OUT`.
fn query(db: &Path, sql: &str) -> Result<Vec<u8>, String> {
    let mut sqlite = Command::new(SQLITE);
    sqlite.arg("-readonly").arg(db).arg(sql);
    run("sqlite3", &mut sqlite, b"", QUERY_WAIT, QUERY_OUT)
}

/// The fuzz target's reader of llbuild's database's rows (`apppack::fuzz_parsers`): its node keys and its records.
pub(super) fn fuzz_database(bytes: &[u8]) -> bool {
    let nodes = parse_nodes(bytes).is_some();
    file_info::parse(bytes, usize::MAX).is_some() | nodes
}

/// The query's rows: one hex line per node (either case), each a UTF-8 path; anything else is none.
pub(super) fn parse_nodes(out: &[u8]) -> Option<Vec<String>> {
    let text = std::str::from_utf8(out).ok()?;
    text.lines().map(unhex_line).collect()
}

/// One row's hex as its text, decoded byte pair by byte pair, with no lowercased copy of the line: a database's 12,000
/// printed rows of 170-byte paths (the bare React Native app's) are parsed on every passing cached build (`during.rs`).
fn unhex_line(line: &str) -> Option<String> {
    String::from_utf8(unhex(line).filter(|b| !b.is_empty())?).ok()
}

/// Hex of either case as its bytes; none for anything that is not.
fn unhex(hex: &str) -> Option<Vec<u8>> {
    let nibble = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|&[high, low]| Some(nibble(high)? << 4 | nibble(low)?))
        .collect()
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kept {
    /// Under the checkout and not installed: hashed.
    Workspace(String),
    /// Under the checkout's `node_modules/` or `Pods/`: read for its size, times and data stream, and hashed.
    Installed(String),
    /// Outside the checkout: hashed.
    Outside(String),
}

/// A node as the path the build really read: `.` and empty components dropped, and `x/..` taken back to `x`'s folder
/// only where `x` is a real folder; after a link, through the link's real path, since `link/..` is the target's
/// folder. CocoaPods' header search paths make nodes such as `ios/Pods/<pod>/Core/aes/../Handler.h` (18 of about
/// 5,500 on the bare React Native app), which no list holds as written (`safe_rel`). `None`: a name before a `..` is
/// not there, so neither is the file, which is no input. A node with none of these forms is itself, with no question
/// asked.
fn normal(node: &str) -> Option<String> {
    let path = node.strip_suffix('/').unwrap_or(node);
    let plain = !path.contains("//") && !path.split('/').any(|c| c == "." || c == "..");
    if plain || !path.starts_with('/') {
        return Some(node.to_string());
    }
    let mut at = std::path::PathBuf::from("/");
    for name in path.split('/') {
        match name {
            "" | "." => {}
            ".." => {
                let meta = fs::symlink_metadata(&at).ok()?;
                if meta.is_symlink() {
                    at = fs::canonicalize(&at).ok()?;
                } else if !meta.is_dir() {
                    return None;
                }
                at.pop();
            }
            name => at.push(name),
        }
    }
    at.to_str().map(str::to_string)
}

/// Section 3a's filter on one node: None for a path that is no learned input. A trailing `/` is folded (`x.m/` is
/// x.m's directory-form node).
pub(super) fn keep(node: &str, roots: &Roots, named: &BTreeSet<&str>) -> Option<Kept> {
    let path = node.strip_suffix('/').unwrap_or(node);
    let under = |root: &Path| Path::new(path).starts_with(root);
    let tools_cache = (path.starts_with("/var/folders/")
        || path.starts_with("/private/var/folders/"))
        && path.contains("/C/com.apple.DeveloperTools/");
    // A prefix-mapped root names no file.
    let no_input = !path.starts_with('/')
        || path.starts_with("/^")
        || written_by_the_build(path, roots.derived_data)
        || under(roots.cache_root)
        || under(roots.developer_dir)
        || tools_cache;
    if no_input {
        return None;
    }
    let Ok(rel) = Path::new(path).strip_prefix(roots.workspace) else {
        return Some(Kept::Outside(path.to_string()));
    };
    let rel = rel.to_str()?;
    let folders = rel.rsplit_once('/').map_or("", |(f, _)| f);
    let within = |name: &str| folders.split('/').any(|f| f == name);
    // What the build itself writes is no input.
    let generated = rel.starts_with("build/generated/") || rel.contains("/build/generated/");
    let built = within(DERIVED_DATA) || generated;
    if rel.is_empty() || built || named.contains(rel) {
        return None;
    }
    let installed = INSTALLED.iter().any(|f| within(f));
    Some(if installed {
        Kept::Installed(rel.to_string())
    } else {
        Kept::Workspace(rel.to_string())
    })
}

#[cfg(test)]
mod tests;
