//! Whether a build is taken at all: what refuses it before xcodebuild runs, asked by the runner and, before it looks
//! a pack up, by the app pack's wiring, so a refused build is never served a pack.

use super::{build_dir, envfile, BuildRequest, BuildResult};
use crate::buildcache::Reason::EnvfileRefused;
use crate::buildcache::{filter_agent_args, report, AgentArgs, BuildCache, Env, Reason};
use std::io::{self, Write};
use std::path::Path;
use std::time::SystemTime;

/// Why a build is refused, and what the argument filter had removed by then (`cache.overridden`).
pub(super) type Refusal = ((Reason, String), Vec<String>);

/// The agent's arguments as the build takes them, with the notes of reading its xcconfig; or why the build is
/// refused.
pub(super) fn admit(
    req: &BuildRequest,
    cache: &BuildCache,
) -> Result<(AgentArgs, Vec<String>), Refusal> {
    let mut agent = filter_agent_args(&req.agent_args);
    agent.env_xcconfig = req.env_xcconfig.clone();
    agent.default_xcconfig = req.default_xcconfig.clone();
    if let Some(Err(why)) = cache.envfile.as_ref().map(|p| envfile::check(p, cache.uid)) {
        return Err(((EnvfileRefused, why), agent.overridden));
    }
    match agent.check(&build_dir(req), &cache.developer_dir, cache.uid) {
        Ok(notes) => Ok((agent, notes)),
        Err(refusal) => Err((refusal, agent.overridden)),
    }
}

/// A build refused before xcodebuild runs: the reason is the log, on stdout when `echo`, and the result's `off`.
pub(super) fn refuse(
    log: &Path,
    (reason, why): (Reason, String),
    env: &Env,
    overridden: Vec<String>,
    echo: bool,
) -> io::Result<BuildResult> {
    writeln!(super::log::start(log, false)?, "draftvm: {why}")?;
    if echo {
        println!("draftvm: {why}");
    }
    Ok(BuildResult {
        ok: false,
        ran: false,
        seconds: 0.0,
        cache: report(None, None, env, Some(reason), false),
        overridden,
        log: log.to_path_buf(),
        log_from: 0,
        remarks: None,
        retried: None,
        restored: None,
        envfile_read: false,
        unpinned: false,
        // no xcodebuild ran, so nothing is packed and nothing reads it
        boundary: SystemTime::now(),
    })
}
