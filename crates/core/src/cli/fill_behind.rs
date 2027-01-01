//! It is given the build's target and lane and no device, so it touches no network, starts no app,
//! records no pack. It runs at the default priority: a native edit in the lane waits for it
//! (`build/tree.rs`).

use crate::build::pack::{
    fill, fills, uncached, Filled, Outcome, PackReport, Unbuilt, START_AFTER,
};
use crate::build::{result_line, times, BuildRequest, Container};
use crate::buildcache::{BuildCache, Env};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// The flag of the fill's own run, its value the digest of the native inputs of the pack served, which only `start` passes: never in `build`'s
/// usage.
pub(super) const FILL: &str = "--fill";

/// The variable a process test names its fake fill in (`signals::this_or_fake`).
const FAKE: &str = "DRAFTVM_TEST_FILL";

/// A fill asked for behind a hit: why, and its pid or why it did not start.
pub(super) struct Behind {
    why: Unbuilt,
    started: Result<u32, String>,
    log: PathBuf,
}

/// When a build's pack was served and its lane's kept tree is to be filled (`fills`), starts the fill behind it with the
/// build's target, `app` its resolved key. Before the build's lines, since `--json` says it; never waited for, so the
/// hit pays one spawn. A fill that cannot start leaves the tree as it is, and the lane's next native edit builds what it
/// lacks, as before.
pub(super) fn start(
    r: &Outcome,
    (req, app): (&BuildRequest, &str),
    env: &Env,
    cache: &BuildCache,
) -> Option<Behind> {
    let PackReport::Served { native, .. } = &r.pack else {
        return None;
    };
    let why = fills(req, env, native)?;
    let log = log_of(env, cache);
    let started = super::signals::this_or_fake(FAKE)
        .and_then(|bin| super::signals::spawn_behind(&bin, &argv(req, (app, native), cache), &log))
        .map(|child| child.id())
        .map_err(|e| e.to_string());
    Some(Behind { why, started, log })
}

/// The `--json` line of `r`, with the fill behind it as `fill`: `reason` (`tree_empty`, `tree_behind`) and `pid`, or
/// `error` when it did not start; no `fill` when none was asked for.
pub(super) fn to_json(r: &Outcome, fill: Option<&Behind>) -> Value {
    let mut line = r.to_json();
    if let Some(fill) = fill {
        line["fill"] = match &fill.started {
            Ok(pid) => json!({"reason": fill.why.as_str(), "pid": pid}),
            Err(why) => json!({"reason": fill.why.as_str(), "error": why}),
        };
    }
    line
}

impl Behind {
    /// `build`'s line on stderr, after the `pack:` line.
    pub(super) fn line(&self) -> String {
        let lacks = match self.why {
            Unbuilt::Empty => "empty",
            Unbuilt::Behind => "last built from other native inputs",
        };
        let when = match self.why {
            Unbuilt::Empty => String::new(),
            Unbuilt::Behind => format!(
                " in {} s, unless a build comes first,",
                START_AFTER.as_secs()
            ),
        };
        match &self.started {
            Ok(pid) => format!(
                "fill: started behind the app pack (pid {pid}), building this lane's kept tree ({lacks}){when} for its \
                 next native edit, which waits for a fill that builds; its line in {}",
                self.log.display()
            ),
            Err(e) => format!(
                "fill: not started ({e}); this lane's next native edit builds what its kept tree ({lacks}) lacks"
            ),
        }
    }
}

/// `draftvm-fill-<xcode build>.log` beside the kept tree, with its times file and last build's: never in the tree,
/// which a first fill must find empty.
fn log_of(env: &Env, cache: &BuildCache) -> PathBuf {
    let beside = env.derived_data.parent().unwrap_or(&env.derived_data);
    beside.join(format!("draftvm-fill-{}.log", cache.xcode_build))
}

/// `build`'s arguments for the fill of `req` in `cache`'s lane: the target, the app's key, the root and socket, `--fill`
/// with the pack's native inputs' digest, and the agent's arguments after `--`, as given.
fn argv(req: &BuildRequest, (app, native): (&str, &str), cache: &BuildCache) -> Vec<OsString> {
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
        native.into(),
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
    (env, native): (&Env, &str),
    cache: &BuildCache,
) -> io::Result<bool> {
    if let Some(why) = uncached(req, env) {
        println!("fill: not run, {why}");
        return Ok(true);
    }
    let wait = tokio::time::sleep(START_AFTER);
    match fill(xcodebuild, req, (env, native), cache, wait).await? {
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
