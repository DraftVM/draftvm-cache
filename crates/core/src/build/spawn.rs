//! One xcodebuild of the runner (`run`): its arguments, the environment it inherits and the process, its output into
//! the build's log; and the container's folder it runs in, which the agent's relative paths are read from.

use super::log::{copy, start};
use super::packages::{self, PINNED};
use super::{child, cut, BuildRequest};
use crate::apppack::flight::Flight;
use crate::buildcache::{
    merge_swift_flags, yield_defaults, AgentArgs, Env, DSYM, ENV_XCCONFIG, XCCONFIG_OPTION,
};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// `[actions] -project|-workspace <p> -scheme -configuration -destination`, then `env.args` (less the two
/// options that pin the packages' versions where those are Xcode's to choose, `packages`), the agent's other arguments and the build's copy of its xcconfig, and the settings last, the agent's `OTHER_SWIFT_FLAGS` merged into
/// ours and a default it set left to it.
fn argv(req: &BuildRequest, agent: &AgentArgs, env: &Env, xcconfig: Option<&Path>) -> Vec<String> {
    let (flag, path) = req.container.flag_and_path();
    // xcodebuild runs in the container's directory (`spawn`), where a relative path no longer names it.
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut v: Vec<String> = agent.actions().map(String::from).collect();
    v.extend([flag.to_string(), path.display().to_string()]);
    for (k, x) in [
        ("-scheme", &req.scheme),
        ("-configuration", &req.configuration),
        ("-destination", &req.destination),
    ] {
        v.extend([k.to_string(), x.clone()]);
    }
    let free = packages::free(req, env);
    let ours = env.args.iter();
    v.extend(
        ours.filter(|a| !(free && PINNED.contains(&a.as_str())))
            .cloned(),
    );
    v.extend(agent.rest().map(String::from));
    if let Some(p) = xcconfig {
        v.extend([XCCONFIG_OPTION.to_string(), p.display().to_string()]);
    }
    let settings = merge_swift_flags(&env.settings, agent.swift_flags.as_deref());
    let settings = passed(req, agent, settings);
    v.extend(settings.iter().map(|(k, x)| format!("{k}={x}")));
    v
}

/// `settings` without the defaults that are not this build's: those the agent sets, and no dSYM outside a Debug
/// configuration: a Release script that sends it to a crash reporter fails without one, and skipping it saved a
/// small app's build nothing that showed. Xcode's own template writes none
/// in Debug either.
pub(super) fn passed(
    req: &BuildRequest,
    agent: &AgentArgs,
    settings: Vec<(String, String)>,
) -> Vec<(String, String)> {
    let mut kept = yield_defaults(settings, agent);
    if !req.configuration.to_ascii_lowercase().contains("debug") {
        kept.retain(|(k, _)| k != DSYM);
    }
    kept
}

/// What each xcodebuild of one build takes but its table: the program (a parameter so the tests run a fake), the
/// request, the agent's arguments, the build's log, whether to echo it, and the kept tree's lock, handed to each.
pub(super) struct Xcodebuild<'a> {
    pub(super) program: &'a Path,
    pub(super) req: &'a BuildRequest,
    pub(super) agent: &'a AgentArgs,
    pub(super) log: &'a Path,
    pub(super) echo: bool,
    pub(super) tree: Option<&'a Flight>,
}

impl Xcodebuild<'_> {
    /// True when it exited 0.
    pub(super) async fn spawn(&self, env: &Env, append: bool) -> io::Result<bool> {
        let mut cmd = Command::new(self.program);
        let xcconfig = write_xcconfig(self.agent, env)?;
        cmd.args(argv(self.req, self.agent, env, xcconfig.as_deref()))
            .current_dir(build_dir(self.req));
        if let Some(tree) = self.tree {
            tree.pass_to(&mut cmd);
        }
        for (name, value) in changes(env) {
            match value {
                Some(value) => cmd.env(name, value),
                None => cmd.env_remove(name),
            };
        }
        let mut file = start(self.log, append)?;
        let echo = self.echo;
        let tree = env.derived_data.clone();
        tokio::task::spawn_blocking(move || {
            let (mut out, w) = crate::one_spawn::pipe()?;
            cmd.stdin(Stdio::null()).stdout(w.try_clone()?).stderr(w);
            let begun = cut::begin(&tree)?;
            // In its own process group, recorded, so a stop signal reaches it and its tools.
            let mut child = match child::BUILD.spawn(&mut cmd) {
                Ok(child) => child,
                Err(e) => {
                    begun.never_ran();
                    return Err(e);
                }
            };
            drop(cmd); // the command holds the pipe's write ends: the read sees EOF only once they are closed
            let copied = copy(&mut out, &mut file, echo);
            drop(out); // a copy that failed (a closed stdout) must not leave xcodebuild blocked on a full pipe
            let status = child.wait();
            // Before `reaped`, after which a stop ends this process.
            begun.end(&status);
            child::BUILD.reaped();
            // A stopped build failed because it was stopped, not for a reason in its log: `run` must not read the log
            // for a cache failure, delete the plugin store or rebuild.
            if let Some(sig) = child::BUILD.stopping() {
                return Err(child::stopped(sig));
            }
            copied.and(status).map(|s| s.success())
        })
        .await
        .map_err(io::Error::other)?
    }
}

/// What the runner changes of the environment xcodebuild inherits, in order, a later change of a name winning: the
/// table's variables set, and `XCODE_XCCONFIG_FILE` unset, since it is read into the build's copy instead
/// (`AgentArgs::read_xcconfig`). `spawn` applies it and the app pack's key reads through it (`xcodebuild_var`), so a
/// key never reads a variable as the build does not see it.
fn changes(env: &Env) -> impl Iterator<Item = (&str, Option<&str>)> {
    let set = env.vars.iter().map(|(k, v)| (k.as_str(), Some(v.as_str())));
    set.chain([(ENV_XCCONFIG, None)])
}

/// The variable `name` as xcodebuild gets it: the runner's last change of it, else what the build inherits.
pub(crate) fn xcodebuild_var(
    env: &Env,
    inherited: &[(OsString, OsString)],
    name: &str,
) -> Option<OsString> {
    match changes(env).filter(|(k, _)| *k == name).last() {
        Some((_, value)) => value.map(OsString::from),
        None => inherited
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone()),
    }
}

pub(super) fn build_dir(req: &BuildRequest) -> PathBuf {
    let path = req.container.flag_and_path().1;
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .to_path_buf()
}

/// The build's copy of the agent's xcconfig in the kept tree, written only when it changed, so its signature, which
/// swift-build keeps among the inputs of a target's settings (`addXCConfigOverride`), moves only when the agent's files
/// did.
fn write_xcconfig(agent: &AgentArgs, env: &Env) -> io::Result<Option<PathBuf>> {
    let Some(text) = agent.xcconfig_text(&env.settings) else {
        return Ok(None);
    };
    let path = env.derived_data.join(super::XCCONFIG);
    if fs::read(&path).ok().as_deref() != Some(text.as_bytes()) {
        fs::write(&path, text)?;
    }
    Ok(Some(path))
}
