//! The lane's module cache, `DEFAULTS`' `MODULE_CACHE_DIR`: `modules/<lane>/<xcode build>` on the cache root, which
//! `prepare` makes beside the plugin store and marks used, pruning the lane's other Xcode builds' folders no build
//! used for `STALE_AFTER`; the recovery after a caching failure empties it with the plugin store, whose include trees
//! its scanning modules name; a build whose `MODULE_CACHE_DIR` is ours deletes the kept tree's own, which nothing
//! reads then. Every step that fails is a `draftvm:` line, never a failed build.

use super::env::{CLANG_MODULE_CACHE, MODULE_CACHE};
use super::{yield_defaults, AgentArgs, BuildCache, Env};
use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// How long a folder of the lane's other Xcode builds stays with no build using it: a build marks its own folder used
/// at every `prepare`, so only an Xcode the lane stopped building with ages, and 14 days outlasts a lane that switches
/// between two Xcode builds for a release. Clang prunes inside the folder a build uses (a module unused for 4 days);
/// nothing else ever reads a folder no build uses.
pub(super) const STALE_AFTER: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// Xcode's own module cache in a kept tree, `$(DERIVED_DATA_DIR)/ModuleCache.noindex`, which no build reads while
/// `MODULE_CACHE_DIR` is ours.
pub(crate) const UNREAD_TREE_CACHE: &str = "ModuleCache.noindex";

impl BuildCache {
    /// Makes this lane's module cache for this Xcode (mode 0700, the lane's, made as the plugin store is), marks it used
    /// now, and deletes the lane's other Xcode builds' folders unused for `STALE_AFTER`. A folder that cannot be made,
    /// or that would be made through a link (`own_parents`), costs the build the default, never the build: `env` loses
    /// the row, so xcodebuild uses Xcode's own in the kept tree, and gains the note saying so.
    pub(super) fn keep_module_cache(&self, env: &mut Env) {
        let dir = self.module_cache();
        let now = SystemTime::now();
        let kept = own_parents(&dir)
            .and_then(|()| make(&dir))
            .and_then(|()| fs::File::open(&dir)?.set_modified(now));
        if let Err(e) = kept {
            env.settings.retain(|(k, _)| k != MODULE_CACHE);
            env.notes.push(format!(
                "the lane's module cache {} could not be made ({e}): this build uses Xcode's own, in its kept tree",
                dir.display()
            ));
            return;
        }
        env.notes.extend(prune_others(&dir, now));
    }

    /// Empties this lane's module cache, made again at once, since the uncached rebuild after a caching failure uses
    /// it: its scanning modules name include trees in the plugin store the recovery deletes. A link at the lane or at
    /// `modules/` empties nothing and is its error (`own_parents`).
    pub(crate) fn empty_module_cache(&self) -> io::Result<()> {
        let dir = self.module_cache();
        own_parents(&dir)?;
        remove_dir_if_present(&dir)?;
        make(&dir)
    }
}

/// A project that sets `CLANG_MODULE_CACHE_PATH` itself is not seen here.
pub(crate) fn drop_unread_tree_cache(env: &Env, agent: &AgentArgs) -> io::Result<()> {
    let ours = yield_defaults(env.settings.clone(), agent)
        .iter()
        .any(|(k, _)| k == MODULE_CACHE);
    let theirs = agent.xcconfig_sets(MODULE_CACHE)
        || agent.sets(CLANG_MODULE_CACHE)
        || agent.xcconfig_sets(CLANG_MODULE_CACHE);
    if !ours || theirs {
        return Ok(());
    }
    remove_dir_if_present(&env.derived_data.join(UNREAD_TREE_CACHE))
}

/// Why `dir`'s lane folder or `modules/` is not a folder of its own, a link or a file, if one is: a link there would
/// point the make, the mark, the prune and the emptying at another lane's folders or anywhere else. One not there yet
/// is `make`'s to make, and one that cannot be read fails the make and the delete, which reach it by the same path.
fn own_parents(dir: &Path) -> io::Result<()> {
    for p in dir.ancestors().skip(1).take(2) {
        if fs::symlink_metadata(p).is_ok_and(|m| !m.is_dir()) {
            return Err(io::Error::other(format!(
                "{} is not a folder of its own",
                p.display()
            )));
        }
    }
    Ok(())
}

/// `dir` and its parents, each made mode 0700, as `prepare` makes the plugin store.
fn make(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

/// Deletes each folder beside `dir`, the lane's other Xcode builds', last marked used over `STALE_AFTER` before `now`,
/// and says what it could not, a line each, going on past it. Run once `own_parents` passed and `dir` is made, so
/// only below folders of their own; `dir` itself was marked used at `now`, so it is never stale.
fn prune_others(dir: &Path, now: SystemTime) -> Vec<String> {
    let not_pruned = |why: String| {
        format!("the lane's module caches of other Xcode builds were not pruned: {why}")
    };
    let Some(lane) = dir.parent() else {
        return vec![];
    };
    match fs::read_dir(lane) {
        Ok(entries) => entries
            .flatten()
            .map(|e| e.path())
            .filter_map(|p| {
                let e = prune_one(&p, now).err()?;
                Some(not_pruned(format!("{}: {e}", p.display())))
            })
            .collect(),
        Err(e) => vec![not_pruned(e.to_string())],
    }
}

/// Deletes `path`, from the lane's listing, if it is stale when read again here, just before it goes: one another Xcode
/// build's `prepare` marked since the listing stays, and one already gone is nothing to say.
fn prune_one(path: &Path, now: SystemTime) -> io::Result<()> {
    if stale(path, now) {
        remove_dir_if_present(path)
    } else {
        Ok(())
    }
}

/// Deletes the folder `dir` and what it holds; one already gone is nothing to say.
fn remove_dir_if_present(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// True for a folder, not a link, last modified over `STALE_AFTER` before `now`; false for one gone since the listing or
/// one this lane cannot read, none to prune.
fn stale(path: &Path, now: SystemTime) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.is_dir()
            && m.modified()
                .is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > STALE_AFTER))
    })
}

#[cfg(test)]
mod tests;
