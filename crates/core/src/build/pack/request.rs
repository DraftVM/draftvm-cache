//! What of a build's request is in no other field of the app pack key: which container is built, for which
//! destination, with which of the agent's arguments and xcconfig, in which environment. Each changes the product
//! without changing a native input, so each moves the key.
//!
//! The environment is the `build` process's, since the build runs in the agent's shell and a Podfile, a
//! script phase or a Pods xcconfig's `$(VAR)` reads any variable of it (`RCT_NEW_ARCH_ENABLED`, `USE_FRAMEWORKS`,
//! `RCT_METRO_PORT`), less `UNKEYED`, with the build's home a template where a path in a value starts with it, so
//! another account or Mac with the same tools and settings computes the same key. A tool upgraded in place under the
//! same `PATH` moves nothing.

use super::super::{admit, envfile, BuildRequest};
use super::Wanted;
use crate::buildcache::{AgentArgs, BuildCache};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// The variables left out of the digest (a trailing `*` takes every name it begins), each because no build step reads
/// it and puts something in the app: not xcodebuild, a script phase, CocoaPods' generated settings, node or Metro.
/// What they name is the session, never the build: a shell's own place and depth (`PWD`, `OLDPWD`, `SHLVL`, `_`, the
/// last command); a terminal tab's or window's id, its app's name and version and its colours (`TERM_SESSION_ID`,
/// `ITERM_*`, `TERM_PROGRAM*`, `LC_TERMINAL*`, which is iTerm's and no locale category, `COLORFGBG`, `COLORTERM`,
/// `WINDOWID`); a multiplexer's socket and pane (`TMUX*`, `STY`); the login session (`SECURITYSESSIONID`) and the
/// launchd context of the app that opened the shell (`XPC_*`); an SSH connection's ends, its tty and its agent
/// (`SSH_CLIENT`, `SSH_CONNECTION`, `SSH_TTY`, `SSH_AGENT_PID`, `SSH_AUTH_SOCK`: a script phase that fetches over ssh
/// uses the agent's socket, whose path says nothing of what the fetch returns, and a fetch during a build is the
/// audit's class whatever the key holds); an agent harness's own ids and flags (`CLAUDECODE`, `CLAUDE_PID`,
/// `CLAUDE_EFFORT`, `CLAUDE_CODE_*`, `AI_AGENT`); and the account's own, which differ on every Mac and between two
/// accounts of one and name no part of the app: its temporary folder (`TMPDIR`, named from the account's random
/// GeneratedUID), its name (`USER`, `LOGNAME`) and its uid (`__CF_USER_TEXT_ENCODING`). `HOME` stays, written as a
/// template (`buildcache::home_templated`), as does every value that holds it. Kept, though per session: `TERM` and
/// the locale (tools read them), `__CFBundleIdentifier` (CoreFoundation takes it as the process's bundle id, so it
/// can change which defaults xcodebuild reads), any other SSH or Claude name (`CLAUDE_API_KEY` could be an app's),
/// and every credential. A variable a config names is in the key all the same (`apppack`'s environment digest reads
/// it through `Request::env`).
const UNKEYED: [&str; 29] = [
    "PWD",
    "OLDPWD",
    "SHLVL",
    "_",
    "TERM_SESSION_ID",
    "ITERM_*",
    "TERM_PROGRAM*",
    "LC_TERMINAL*",
    "COLORFGBG",
    "COLORTERM",
    "WINDOWID",
    "TMUX*",
    "STY",
    "SECURITYSESSIONID",
    "XPC_*",
    "SSH_CLIENT",
    "SSH_CONNECTION",
    "SSH_TTY",
    "SSH_AGENT_PID",
    "SSH_AUTH_SOCK",
    "CLAUDECODE",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
    "CLAUDE_CODE_*",
    "AI_AGENT",
    "TMPDIR",
    "USER",
    "LOGNAME",
    "__CF_USER_TEXT_ENCODING",
];

/// Whether the variable `name` is left out of the digest (`UNKEYED`); a name that is not UTF-8 is keyed.
fn unkeyed(name: &OsString) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    UNKEYED.iter().any(|u| match u.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => name == *u,
    })
}

/// Ends the digest of a build admitted beside its user's `/tmp/envfile`. No other digest ends so (hex), and no pack is
/// kept under one (`Lane::keep`), so the lookup finds none.
pub(super) const BESIDE_ENVFILE: &str = "-envfile";

/// The agent's arguments as the build takes them with the request's digest, or the runner's refusal, since no pack
/// answers a build it refuses; and the log's line when another user's `/tmp/envfile` was waited for first.
pub(super) async fn admitted(
    req: &BuildRequest,
    cache: &BuildCache,
    wanted: &Wanted,
) -> (
    Option<String>,
    Result<(AgentArgs, String), (&'static str, String)>,
) {
    let path = cache.envfile.as_ref();
    let waited = match path {
        Some(path) => envfile::wait(path, cache.uid, wanted.envfile_wait).await,
        None => None,
    };
    let admitted = admit(req, cache)
        .map(|(agent, _)| {
            let xcconfig = agent.xcconfig_text(&[]);
            let mut asked = digest(req, xcconfig.as_deref(), &wanted.environment, &cache.home);
            if path.is_some_and(|p| envfile::check(p, cache.uid) == Ok(envfile::Seen::Own)) {
                asked.push_str(BESIDE_ENVFILE);
            }
            (agent, asked)
        })
        .map_err(|((reason, why), _)| (reason.as_str(), why));
    (waited, admitted)
}

/// The digest of `req`, the build's copy of the agent's xcconfig and the process's `environment`, each value with the
/// build's `home` as a template: every field with its length before it, the arguments with their count, so no two
/// requests share a byte string.
pub(super) fn digest(
    req: &BuildRequest,
    xcconfig: Option<&str>,
    environment: &[(OsString, OsString)],
    home: &Path,
) -> String {
    let (flag, path) = req.container.flag_and_path();
    let mut vars: Vec<&(OsString, OsString)> = environment
        .iter()
        .filter(|(name, _)| !unkeyed(name))
        .collect();
    vars.sort();
    let container = in_checkout(path);
    let args = req.agent_args.len().to_string();
    let mut fields: Vec<&[u8]> = vec![
        b"draftvm-dev-request-v1",
        flag.as_bytes(),
        container.as_bytes(),
        req.destination.as_bytes(),
        xcconfig.unwrap_or_default().as_bytes(),
        args.as_bytes(),
    ];
    fields.extend(req.agent_args.iter().map(String::as_bytes));
    // A variable's bytes, as xcodebuild is given them, the home a template in a value that is UTF-8: two values that
    // are not UTF-8 never read as one.
    let values: Vec<(&OsString, Vec<u8>)> = vars
        .into_iter()
        .map(|(name, value)| match value.to_str() {
            Some(text) => (
                name,
                crate::buildcache::home_templated(text, home).into_bytes(),
            ),
            None => (name, value.as_bytes().to_vec()),
        })
        .collect();
    for (name, value) in &values {
        fields.extend([name.as_bytes(), value.as_slice()]);
    }
    let mut hash = Sha256::new();
    for field in fields {
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field);
    }
    format!("{:x}", hash.finalize())
}

/// The container's path below its checkout's top, the nearest folder above it holding `.git`, so two checkouts of
/// one repo at two paths ask for the same thing; the whole path where there is no checkout (and no pack).
fn in_checkout(container: &Path) -> String {
    let full = fs::canonicalize(container).unwrap_or_else(|_| container.to_path_buf());
    let below = full
        .ancestors()
        .skip(1)
        .find(|above| above.join(".git").exists())
        .and_then(|top| full.strip_prefix(top).ok());
    below.unwrap_or(&full).display().to_string()
}

#[cfg(test)]
mod tests;
