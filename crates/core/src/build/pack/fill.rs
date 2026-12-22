//! The fill behind a served app pack. A lane served another lane's pack keeps an empty
//! tree, so its first native edit replays a whole build through the compile cache, about three times an incremental
//! edit's time, and its hit line has no time to quote. `build` starts a fill behind such a hit
//! (`cli/fill_behind.rs`): the same build in the same lane with no device and no store, which fills the tree and
//! keeps its time for the lane's pull bound (`times::keep_build`), so the next native edit is incremental; a hit
//! quotes no fill, a whole build several times an edit's time (`times::quotes`).
//!
//! A fill never waits: it takes the tree's lock at once or builds nothing. A build that finds the tree held waits for
//! the fill as for any build of the tree (`tree::lock`), up to `TREE_WAIT`, an order of magnitude past any whole
//! build measured, so a fill too, and is never let in early. A stop ends xcodebuild and its build service while
//! orphaned compilers run on until `tree::lock` waits them out, and a fill stopped before its question still leaves
//! an edit made while it ran unasked about: DraftVM never stops a fill to hand an edit the tree. A fill that runs to
//! its end asks that question itself; one that passed runs once, each file that changed while it built having its
//! time moved and listed (`recover.rs`) for the waiting edit's own build to compile, and one that failed runs once
//! more.

use super::times;
use crate::apppack::checkout_root;
use crate::build::spawn::build_dir;
use crate::build::{kept_tree_is_empty, run_holding, tree, BuildRequest, BuildResult};
use crate::buildcache::{filter_agent_args, BuildCache, CacheWanted, Env};
use std::io;
use std::path::Path;

/// What a fill ended in.
#[derive(Debug)]
pub(crate) enum Filled {
    /// It built in the kept tree: the build's result.
    Built(BuildResult),
    /// It ran no xcodebuild: why.
    Skipped(String),
}

/// Whether a build served from a pack starts a fill behind it: its actions build the kept tree (never bare `clean` or
/// `build clean`), it asked for the cache and has its service (a tree filled uncached would be rebuilt whole by the
/// next cached edit, since caching is never switched in a kept tree, rule 5), and the lane's kept tree is empty and
/// held by no build. A tree that cannot be read is not filled.
pub(crate) fn fills(req: &BuildRequest, env: &Env) -> bool {
    times::builds_tree(&filter_agent_args(&req.agent_args))
        && uncached(req, env).is_none()
        && kept_tree_is_empty(&env.derived_data).unwrap_or(false)
        && !tree::held(&env.derived_data)
}

/// Why a fill of `env`'s tree would build it uncached, which no fill does: asked at the hit and again in the fill's
/// own run, since the service can stop between them, and the runner refuses the fill's build when its counts say so
/// (`CacheWanted::Only`). None when the cache is asked for and its service answered.
pub(crate) fn uncached(req: &BuildRequest, env: &Env) -> Option<&'static str> {
    if req.cache == CacheWanted::Off {
        Some("the cache is off")
    } else if env.socket.is_none() {
        Some("the build cache has no service for this build")
    } else {
        None
    }
}

pub(crate) async fn fill(
    xcodebuild: &Path,
    req: &BuildRequest,
    env: &Env,
    cache: &BuildCache,
) -> io::Result<Filled> {
    if !times::builds_tree(&filter_agent_args(&req.agent_args)) {
        return Ok(Filled::Skipped(
            "the arguments do not build the kept tree".to_string(),
        ));
    }
    let derived = &env.derived_data;
    let held = match tree::try_lock(derived)? {
        Ok(held) => held,
        Err(why) => return Ok(Filled::Skipped(why)),
    };
    if !kept_tree_is_empty(derived)? {
        return Ok(Filled::Skipped(
            "the kept tree is no longer empty".to_string(),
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
    times::keep_build(derived, &build);
    Ok(Filled::Built(build))
}
