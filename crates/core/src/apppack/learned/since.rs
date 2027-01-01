//! Whether something a build read changed at or after the build's start: then its bytes now are not for sure the
//! bytes the product was made from, and the product is not recorded. Asked of each keyed input and of each file the
//! build read outside the key, hashed or installed.
//!
//! The file is asked, and so is every folder and link on the way to it from the checkout's own folder, through
//! each link: a folder renamed over, or a link retargeted, puts other bytes under the same path and leaves the
//! file's own two times as they were, and a rename moves the change time of what was renamed. The checkout's own
//! folder is not asked (a build writes there), nor is anything outside the checkout but the file itself: a folder
//! renamed over above a file outside it is not seen.
//!
//! A folder or link on the way to a keyed input or an install marker is asked for its identity instead: its device,
//! inode and birth time, a link's target too, taken at the lookup before the build (`Folders`), so a folder that only
//! gained or lost a child during the build (CocoaPods' resource list made and deleted in `Pods/`, the
//! `project.xcworkspace` xcodebuild makes in a fresh checkout's project) is recorded, while one renamed over or a
//! link retargeted is not; and one whose change time moved after the start with its modification time left behind
//! (the folder itself renamed away and back, or its mode changed) is not either. APFS gives a new inode to every
//! folder and file made, and a child added or removed moves a folder's two times to one value. The identities never
//! leave the process: the lookup leaves them under its key.
//!
//! A folder codegen writes in (`codegen.rs`) is asked by its times too, but a time codegen itself set there
//! is excused when nothing else under `build/generated` moved.
//!
//! The price, for a folder on the way to a learned input alone (deep under `Pods/` or `node_modules/`, known only
//! after the build, so no identity from before it exists): its change time also moves when a direct child of it is
//! added, removed or renamed, so a build that does that there is not recorded, and the reason names that folder.

use super::codegen::{excused, Listing};
use super::installed::stamp;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The most names one walk from the checkout to a file steps through, links' targets included: a path is at most
/// 1,024 bytes and the kernel follows at most 32 links, so a walk past this is a loop of links.
const STEPS: usize = 4096;

/// When what `meta` describes last changed: the later of its modification time and its inode's change time. A file
/// moved or copied into place with an old modification time (`mv`, `cp -p`, `tar x`, `rsync -t`), or written by a
/// tool that keeps whole seconds, still has the change time of the moment it got there, which no tool can set.
pub(in crate::apppack) fn changed_at(meta: &fs::Metadata) -> SystemTime {
    // No modification time is no later time: the change time alone then says when.
    let modified = meta.modified().unwrap_or(UNIX_EPOCH);
    modified.max(changed(meta))
}

/// What of an input changed at or after the start.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::apppack) enum Written {
    /// The file, or a link that is its last name.
    Itself,
    /// A folder or a link on the way to it, by its path under the checkout: the deepest one.
    Above(String),
}

impl Written {
    /// The reason not to record, for the input a result names `name`.
    pub(in crate::apppack) fn why(&self, name: &str) -> String {
        match self {
            Written::Itself => format!("{name} changed after the build started"),
            Written::Above(above) => {
                format!("{above}, a folder or link above {name}, changed after the build started")
            }
        }
    }
}

/// What one name is on disk, `None` when it is not there: whether it changed at or after the start (one that
/// cannot be asked did), and where it leads when it is a link.
type Seen = Option<(bool, Option<PathBuf>)>;

/// What a folder or link is, beyond its path: another one at the path, or this one retargeted, is another identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Identity {
    dev: u64,
    ino: u64,
    born: Option<SystemTime>,
    to: Option<PathBuf>,
}

impl Identity {
    pub(super) fn of(meta: &fs::Metadata, to: Option<PathBuf>) -> Identity {
        Identity {
            dev: meta.dev(),
            ino: meta.ino(),
            born: meta.created().ok(),
            to,
        }
    }
}

/// The modification time of `meta` alone.
pub(super) fn modified(meta: &fs::Metadata) -> SystemTime {
    let (secs, nanos) = stamp(meta.mtime(), meta.mtime_nsec());
    UNIX_EPOCH + Duration::new(secs, nanos)
}

/// The change time of `meta` alone.
pub(super) fn changed(meta: &fs::Metadata) -> SystemTime {
    let (secs, nanos) = stamp(meta.ctime(), meta.ctime_nsec());
    UNIX_EPOCH + Duration::new(secs, nanos)
}

/// The identities of the folders and links on the way to some files, by absolute path, and what the folders codegen
/// writes in held, taken at a lookup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::apppack) struct Folders(HashMap<PathBuf, Identity>, Vec<Listing>);

impl Folders {
    /// The folders and links under the checkout `root` on the way to each of `files` (absolute), through each link:
    /// one `lstat` each, once.
    pub(in crate::apppack) fn of(root: &Path, files: impl Iterator<Item = PathBuf>) -> Folders {
        let mut found = HashMap::new();
        for file in files {
            walk(root, &file, |at, last| {
                let meta = fs::symlink_metadata(at).ok()?;
                let to = meta.is_symlink().then(|| fs::read_link(at).ok()).flatten();
                if !last && at.starts_with(root) {
                    found
                        .entry(at.to_path_buf())
                        .or_insert_with(|| Identity::of(&meta, to.clone()));
                }
                Some(to)
            });
        }
        Folders(found, Vec::new())
    }

    /// Lists the folder codegen writes in at `top` (absolute) too, when it can be listed whole.
    pub(in crate::apppack) fn codegen(&mut self, top: &Path) {
        self.1.extend(Listing::of(top));
    }
}

/// Walks from the checkout `root` to `file` (absolute), name by name, every link behind it followed: `each(at, last)`
/// says what is at `at` (`None`: nothing, and the walk ends) and where it leads when it is a link; `last` when `at`
/// is the file's own last name. False when the walk does not end: a loop of links.
fn walk(
    root: &Path,
    file: &Path,
    mut each: impl FnMut(&Path, bool) -> Option<Option<PathBuf>>,
) -> bool {
    let names = |path: &Path| -> Vec<OsString> {
        let parts = path.components().rev();
        parts.map(|c| c.as_os_str().to_owned()).collect()
    };
    let (mut at, mut todo) = match file.strip_prefix(root) {
        Ok(rel) => (root.to_path_buf(), names(rel)),
        Err(_) => (PathBuf::new(), names(file)),
    };
    for _ in 0..STEPS {
        let Some(name) = todo.pop() else {
            return true;
        };
        // `/` and `.` need no case of their own: pushed, `/` replaces the path, as a link to an absolute target
        // does, and a path reads the same with a `.` in it.
        if name == ".." {
            at.pop();
            continue;
        }
        at.push(&name);
        match each(&at, todo.is_empty()) {
            None => return true,
            Some(Some(to)) => {
                at.pop();
                todo.extend(names(&to));
            }
            Some(None) => {}
        }
    }
    false
}

/// One record's questions about one build's start. Each name is asked of the file system once, since ten thousand
/// installed files share a few hundred folders: `seen` holds one entry per name asked, so at most the inputs and
/// their folders.
pub(in crate::apppack) struct Since<'a> {
    root: &'a Path,
    started: SystemTime,
    seen: HashMap<PathBuf, Seen>,
    /// The identities the lookup before the build took: a name among them is asked for its identity.
    before: Option<&'a Folders>,
    /// The folders under one codegen writes in where nothing but folders' times changed, each with its time at the lookup.
    dated: HashMap<&'a Path, SystemTime>,
}

impl<'a> Since<'a> {
    /// `root` is the checkout's folder, canonical; `started` is when the build began.
    #[cfg(test)]
    pub(in crate::apppack) fn new(root: &'a Path, started: SystemTime) -> Since<'a> {
        Since::with(root, started, None)
    }

    /// The questions about a build that began at `started` in the checkout `root` (canonical), with the identities the
    /// lookup before it took (`Folders`), if one did.
    pub(in crate::apppack) fn with(
        root: &'a Path,
        started: SystemTime,
        before: Option<&'a Folders>,
    ) -> Since<'a> {
        Since {
            root,
            started,
            seen: HashMap::new(),
            before,
            dated: HashMap::new(),
        }
    }

    /// The same questions with codegen's folders listed again now, so asked for once every file was read. Only learned
    /// inputs need it: each folder above a keyed one has its identity from the lookup.
    pub(super) fn after_codegen(mut self) -> Since<'a> {
        let listed = self.before.into_iter().flat_map(|b| &b.1);
        let unmoved = listed.filter_map(Listing::unmoved).flatten();
        self.dated = unmoved.map(|(at, was)| (at.as_path(), *was)).collect();
        self
    }

    /// Whether the name at `at`, described by `meta`, changed in a way that can put other bytes under it: by its
    /// identity against the lookup's when one was taken (or its change time moved after the start and away from its
    /// modification time: it was itself renamed, or its mode changed), else by its times, one codegen set excused.
    fn moved(&self, at: &Path, meta: &fs::Metadata, to: &Option<PathBuf>) -> bool {
        let Some(was) = self.before.and_then(|b| b.0.get(at)) else {
            let set = |was: &SystemTime| excused(meta, *was);
            return changed_at(meta) >= self.started && !self.dated.get(at).is_some_and(set);
        };
        let (ctime, mtime) = (changed(meta), modified(meta));
        Identity::of(meta, to.clone()) != *was || (ctime >= self.started && ctime != mtime)
    }

    fn look(&mut self, at: &Path) -> Seen {
        if let Some(seen) = self.seen.get(at) {
            return seen.clone();
        }
        let seen = match fs::symlink_metadata(at) {
            Ok(meta) => {
                let to = meta.is_symlink().then(|| fs::read_link(at).ok()).flatten();
                Some((self.moved(at, &meta, &to), to))
            }
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => None,
            // What cannot be asked may have changed.
            Err(_) => Some((true, None)),
        };
        self.seen.insert(at.to_path_buf(), seen.clone());
        seen
    }

    /// True when the name at `path` (absolute) itself changed at or after the start, or cannot be asked: a link's
    /// question, since what a link leads to is asked as rows of its own.
    pub(in crate::apppack) fn itself(&mut self, path: &Path) -> bool {
        self.look(path).is_some_and(|(late, _)| late)
    }

    /// What of `file` (absolute) changed at or after the start, if anything: the file itself before a folder
    /// above it, since it says more. A name that is not there ends the walk: what is gone was not written.
    pub(in crate::apppack) fn written(&mut self, file: &Path) -> Option<Written> {
        let (mut itself, mut above) = (false, None);
        let root = self.root;
        let ended = walk(root, file, |at, last| {
            let (late, to) = self.look(at)?;
            let under = at.strip_prefix(root).ok();
            match under.filter(|rel| !rel.as_os_str().is_empty()) {
                _ if late && last => itself = true,
                Some(rel) if late => above = Some(rel.to_string_lossy().into_owned()),
                _ => {}
            }
            Some(to)
        });
        // A walk that does not end is a loop of links: what it leads to cannot be asked, so it may have changed.
        if !ended || itself {
            return Some(Written::Itself);
        }
        above.map(Written::Above)
    }
}

#[cfg(test)]
mod tests;
