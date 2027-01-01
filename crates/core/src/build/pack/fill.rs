//! The fill behind a served app pack. A lane served another lane's pack keeps an empty
//! tree, so its first native edit replays a whole build through the compile cache, about three times an incremental
//! edit's time, and its hit line has no time to quote. `build` starts a fill behind such a hit
//! (`cli/fill_behind.rs`): the same build in the same lane with no device and no store, which fills the tree and
//! keeps its time for the lane's pull bound (`times::keep_build`), so the next native edit is incremental; a hit
//! quotes no fill, a whole build several times an edit's time (`times::quotes`).
//!
//! A hit also skips what changed since the lane's tree was built (a checkout of another commit, an undo), which the
//! next native edit then built beside its own change: 10.59 s against 3.80 s. So a fill also starts behind a hit whose
//! native inputs are not the ones the tree was last built at (`built_at.rs`), an incremental build of the difference.
//! A fill that ran is not started again for the same inputs, passed or failed, so an app whose fill fails pays one
//! fill for a state and not one for every hit.
//!
//! A fill of a tree that is behind starts `START_AFTER` late and builds nothing when a build came first: an edit made
//! straight after the hit would wait for the whole fill, 10.05 s against 8.02 s with none. A fill of an empty tree
//! starts at once, since the edit it saves is a whole build.
//!
//! A fill never waits for the tree: it takes the tree's lock at once or builds nothing. A build that finds the tree
//! held waits for the fill as for any build of the tree (`tree::lock`), up to `TREE_WAIT`, an order of magnitude past
//! any whole build measured, so a fill too, and is never let in early. A stop ends xcodebuild and its build service
//! while orphaned compilers run on until `tree::lock` waits them out, and a fill stopped before its question still
//! leaves an edit made while it ran unasked about: DraftVM never stops a fill to hand an edit the tree. A fill that
//! runs to its end asks that question itself; one that passed runs once, each file that changed while it built having
//! its time moved and listed (`recover.rs`) for the waiting edit's own build to compile, and one that failed runs once
//! more.

use super::{built_at, times};
use crate::apppack::checkout_root;
use crate::build::log::note;
use crate::build::spawn::build_dir;
use crate::build::{cut, kept_tree_is_empty, run_holding, tree, BuildRequest, BuildResult, LOG};
use crate::buildcache::{filter_agent_args, BuildCache, CacheWanted, Env};
use std::future::Future;
use std::io;
use std::path::Path;
use std::time::Duration;

/// How long after its hit a fill of a tree that is behind starts, so a build straight after the hit finds the tree free.
pub(crate) const START_AFTER: Duration = Duration::from_secs(3);

/// What a fill ended in.
#[derive(Debug)]
pub(crate) enum Filled {
    /// It built in the kept tree: the build's result.
    Built(BuildResult),
    /// It ran no xcodebuild: why.
    Skipped(String),
}

/// Why a kept tree is filled behind a hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unbuilt {
    /// No build ran in it.
    Empty,
    /// Its last build was of other native inputs than the pack served (`built_at::behind`).
    Behind,
}

impl Unbuilt {
    /// The reason in `--json`'s `fill`.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Unbuilt::Empty => "tree_empty",
            Unbuilt::Behind => "tree_behind",
        }
    }
}

/// Whether `req`'s actions leave a tree a later build of them uses: `clean build` empties it first, so its fill would be
/// thrown away.
fn fillable(req: &BuildRequest) -> bool {
    let agent = filter_agent_args(&req.agent_args);
    times::builds_tree(&agent) && !agent.actions().any(|a| a == "clean")
}

/// What the kept tree lacks of a pack of the inputs `native`; none when it is built at them, or is another checkout's.
fn unbuilt(req: &BuildRequest, derived: &Path, native: &str) -> io::Result<Option<Unbuilt>> {
    Ok(if kept_tree_is_empty(derived)? {
        Some(Unbuilt::Empty)
    } else {
        built_at::behind(derived, req, native).then_some(Unbuilt::Behind)
    })
}

/// Why a build served a pack of the inputs `native` starts a fill behind it, or none: its actions are `fillable`, it
/// asked for the cache and has its service (a tree filled uncached would be rebuilt whole by the next cached edit, since caching is never switched in a kept tree, rule 5), and the lane's kept tree is empty or
/// behind the pack and held by no build. A tree that cannot be read is not filled.
pub(crate) fn fills(req: &BuildRequest, env: &Env, native: &str) -> Option<Unbuilt> {
    if !fillable(req) || uncached(req, env).is_some() {
        return None;
    }
    let why = unbuilt(req, &env.derived_data, native).ok().flatten()?;
    (!tree::held(&env.derived_data)).then_some(why)
}

/// Why a fill of `env`'s tree would build it uncached, which no fill does: asked at the hit and again in the fill's
/// own run, since the service can stop between them, and the runner refuses the fill's build when its counts say so
/// (`CacheWanted::Only`). None when the cache is asked for and its service answered.
pub(crate) fn uncached(req: &BuildRequest, env: &Env) -> Option<&'static str> {
    if req.cache.off().is_some() {
        Some("the cache is off")
    } else if env.socket.is_none() {
        Some("the build cache has no service for this build")
    } else {
        None
    }
}

/// Fills `env`'s kept tree for a pack of the inputs `native`, which the hit before it served; one that is behind once
/// `wait` is over (`START_AFTER`), and only when no build ran in it meanwhile, asked under the lock a build takes.
pub(crate) async fn fill(
    xcodebuild: &Path,
    req: &BuildRequest,
    (env, native): (&Env, &str),
    cache: &BuildCache,
    wait: impl Future<Output = ()>,
) -> io::Result<Filled> {
    if !fillable(req) {
        return Ok(Filled::Skipped(
            "the arguments do not build the kept tree, or clean it first".to_string(),
        ));
    }
    let derived = &env.derived_data;
    let mark = built_at::mark(derived);
    if unbuilt(req, derived, native)? == Some(Unbuilt::Behind) {
        wait.await;
    }
    let held = match tree::try_lock(derived)? {
        Ok(held) => held,
        Err(why) => return Ok(Filled::Skipped(why)),
    };
    if built_at::mark(derived) != mark {
        return Ok(Filled::Skipped(
            "a build ran in the kept tree before the fill started".to_string(),
        ));
    }
    let cleared = cut::clear(derived, &held)?;
    if unbuilt(req, derived, native)?.is_none() {
        return Ok(Filled::Skipped(
            "the kept tree is no longer empty or behind the pack".to_string(),
        ));
    }
    let checkout = checkout_root(&build_dir(req));
    let only = BuildRequest {
        cache: CacheWanted::Only,
        ..req.clone()
    };
    let build = run_holding(
        xcodebuild,
        &only,
        env,
        cache,
        false,
        Some(&held),
        checkout.as_deref(),
    )
    .await?;
    if let Some(said) = cleared {
        note(&derived.join(LOG), &said)?;
    }
    times::keep_build(derived, &build);
    if build.ran {
        built_at::keep(derived, req, Some(native));
    }
    Ok(Filled::Built(build))
}
