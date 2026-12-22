//! It is given the build's target and lane and no device, so it touches no network, starts no app,
//! records no pack. It runs at the default priority: a native edit in the lane waits for it
//! (`build/tree.rs`).

use crate::build::pack::{fill, fills, uncached, Filled, Outcome, PackReport};
use crate::build::{result_line, times, BuildRequest, Container};
use crate::buildcache::{BuildCache, Env};
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The flag of the fill's own run, which only `after` passes: never in `build`'s usage.
pub(super) const FILL: &str = "--fill";

/// The variable a process test names its fake fill in (`signals::this_or_fake`).
const FAKE: &str = "DRAFTVM_TEST_FILL";

/// After a build's lines: when its pack was served and its lane's kept tree is to be filled (`fills`), starts the fill
/// behind it with the build's target, `app` its resolved key; says which on `err`, `build`'s stderr, after the `pack:`
/// line. A fill that cannot start leaves the tree empty, and the lane's next native edit builds it whole, as before.
pub(super) fn after(
    r: &Outcome,
    (req, app): (&BuildRequest, &str),
    env: &Env,
    cache: &BuildCache,
    err: &mut impl Write,
) {
    let served = matches!(r.pack, PackReport::Served { .. });
    if !served || !fills(req, env) {
        return;
    }
    let log = log_of(env, cache);
    let started = super::signals::this_or_fake(FAKE)
        .and_then(|bin| super::signals::spawn_behind(&bin, &argv(req, app, cache), &log));
    let line = match started {
        Ok(child) => format!(
            "fill: started behind the app pack (pid {}), building this lane's kept tree for its next native edit, \
             which waits for it; its line in {}",
            child.id(),
            log.display()
        ),
        Err(e) => format!("fill: not started ({e}); this lane's next native edit builds its whole tree"),
    };
    // A reader gone after the `pack:` line fails this write, which is no failure of the hit (EPIPE, never a panic).
    let _ = writeln!(err, "{line}");
}

/// `draftvm-fill-<xcode build>.log` beside the kept tree, with its times file and last build's: never in the tree,
/// which a fill must find empty.
fn log_of(env: &Env, cache: &BuildCache) -> PathBuf {
    let beside = env.derived_data.parent().unwrap_or(&env.derived_data);
    beside.join(format!("draftvm-fill-{}.log", cache.xcode_build))
}

/// `build`'s arguments for the fill of `req` in `cache`'s lane: the target, the key, the root and socket, `--fill`,
/// and the agent's arguments after `--`, as given.
fn argv(req: &BuildRequest, app: &str, cache: &BuildCache) -> Vec<OsString> {
    let (flag, path) = match &req.container {
        Container::Project(p) => ("--project", p),
        Container::Workspace(w) => ("--workspace", w),
    };
    let mut args: Vec<OsString> = vec!["build".into(), flag.into(), path.into()];
    for (name, value) in [
        ("--scheme", req.scheme.as_str()),
        ("--configuration", &req.configuration),
        ("--destination", &req.destination),
        ("--lane", &cache.lane),
        ("--app", app),
    ] {
        args.extend([name.into(), value.into()]);
    }
    args.extend([
        "--root".into(),
        cache.root.clone().into(),
        "--socket".into(),
        cache.socket.clone().into(),
        FILL.into(),
        "--".into(),
    ]);
    args.extend(req.agent_args.iter().map(OsString::from));
    args
}

/// `build --fill`: the fill of `env`'s kept tree by `xcodebuild`; xcodebuild's output goes to the tree's build log, and
/// one line here, the fill's log, says what it did. True unless its build failed; a fill with nothing to do passes, and
/// so does one with no cache asked or no service, which would fill the tree uncached. Its build is in the service's
/// counts of compile-cache hits and misses, as every build of the uid's is, and never in its record of builds
/// (`client::record`), which counts the builds an agent asked for.
pub(super) async fn run(
    xcodebuild: &Path,
    req: &BuildRequest,
    env: &Env,
    cache: &BuildCache,
) -> io::Result<bool> {
    if let Some(why) = uncached(req, env) {
        println!("fill: not run, {why}");
        return Ok(true);
    }
    match fill(xcodebuild, req, env, cache).await? {
        Filled::Skipped(why) => {
            println!("fill: not run, {why}");
            Ok(true)
        }
        Filled::Built(build) => {
            println!("{}", result_line(&build, &times(&env.derived_data)));
            Ok(build.ok)
        }
    }
}

#[cfg(test)]
mod tests;
