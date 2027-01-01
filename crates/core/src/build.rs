//! The build runner: one `xcodebuild` on the kept tree with `BuildCache::env`'s table, its output to `<derived
//! data>/draftvm-build.log`, the service's counts read before and after, and the uncached rebuild when a cached build
//! fails for a caching reason. The build runs as the current user.

mod admit;
mod changed;
pub mod child;
mod crashed;
mod cut;
pub mod envfile;
mod line;
mod log;
pub(crate) mod pack;
pub(crate) mod packages;
mod recover;
mod spawn;
mod tree;

pub(crate) use tree::{unprivate, TREE_WAIT};

use crate::apppack::flight::Flight;
use crate::buildcache::{
    drop_unread_tree_cache, report, uncached, AgentArgs, BuildCache, CacheWanted, Env,
    Reason::{self, EnvfileRefused},
    StoredDefault, DSYM, REMARKS, UNREAD_TREE_CACHE,
};
use admit::{admit, refuse as refuse_build};
use changed::Before;
use line::kept_tree_is_empty;
#[cfg(test)]
use line::Times;
pub(crate) use line::{result_line, times};
pub(crate) use line::{BuildResult, Remarks};
use log::{count_remarks, note};
use recover::{recover, First, Recovery};
pub(crate) use spawn::xcodebuild_var;
use spawn::{build_dir, Xcodebuild};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

/// The build's log, in the kept tree, overwritten per build.
const LOG: &str = "draftvm-build.log";

/// The agent's xcconfig as the build passes it (`AgentArgs::xcconfig_text`), in the kept tree.
const XCCONFIG: &str = "draftvm-agent.xcconfig";

/// The strings that, on an `error:` line of a failed cached build's log, mean the cache failed it, in the order they
/// are checked; the failure memo reads them too (`apppack/memo.rs`): such a failure is never replayed.
pub(crate) const REBUILD_ON: [(&str, Reason); 3] = [
    ("CAS error", Reason::CasError),
    ("missing object", Reason::MissingObject),
    ("cache poisoned", Reason::CachePoisoned),
];

/// Xcode's line when its build service crashed, which a cache hit's replay can cause (swift issue 92545).
pub(crate) const CRASHED: &str = "The Xcode build system has crashed";

/// The line LLVM's crash handler opens its report with, alone on its line, in every compiler of the toolchain. A
/// swift-frontend of Xcode 26.6 (17F113) crashed in every cached build of a real app and in no uncached one;
/// xcodebuild printed its report on stdout, the compiler's message glued to the bug-report banner on one line
/// (`bad_optional_access was thrown in -fno-exceptions modePlease submit a bug report...`), so the banner is no
/// evidence: the handler's structure is.
const STACK_DUMP: &str = "Stack dump:";

/// How many lines after `Stack dump:` its `0.  Program arguments:` line may come: it is the next one as the handler
/// prints it, and a `note:` of another task can land between.
const PROGRAM_WITHIN: usize = 4;

/// The programs whose crash is a compiler's, as LLVM prints the path's last part; `clang-<n>` too.
const COMPILERS: [&str; 5] = [
    "swift-frontend",
    "swift-driver",
    "swiftc",
    "clang",
    "clang++",
];

/// Whether `log` holds a compiler's crash report: a line that is exactly `Stack dump:`, followed within
/// `PROGRAM_WITHIN` lines by `0.`, whitespace, `Program arguments:` and a compiler's path. A diagnostic or a test that
/// prints the words with other text on the line is none, and so is a linker's or a script's crash.
pub(crate) fn compiler_crashed(log: &str) -> bool {
    crashed_compiler(log).is_some()
}

/// The compiler of `log`'s first crash report (`compiler_crashed`), as LLVM names it.
fn crashed_compiler(log: &str) -> Option<&str> {
    let lines: Vec<&str> = log.lines().collect();
    lines.iter().enumerate().find_map(|(i, line)| {
        let program = || {
            lines[i + 1..]
                .iter()
                .copied()
                .take(PROGRAM_WITHIN)
                .filter_map(crashed_program)
                .find(|p| is_compiler(p))
        };
        (*line == STACK_DUMP).then(program).flatten()
    })
}

/// The program of LLVM's `0.<whitespace>Program arguments: <path> <args>` line: the path's last part, the path read up
/// to its first ` -` argument (a toolchain's folder can hold a space), or to the first space when there is none.
fn crashed_program(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("0.")?;
    let rest = rest.strip_prefix(char::is_whitespace)?.trim_start();
    let args = rest.strip_prefix("Program arguments:")?.trim_start();
    let path = match args.split_once(" -") {
        Some((path, _)) => path,
        None => args.split_whitespace().next()?,
    };
    path.rsplit('/').next()
}

fn is_compiler(program: &str) -> bool {
    let versioned = program
        .strip_prefix("clang-")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    versioned || COMPILERS.contains(&program)
}

/// The line an archive gets when ours (`DSYM`'s default) left it without a dSYM: an archive is the product kept for
/// later, when a crash is symbolicated from one.
const NO_DSYM: &str = concat!(
    "the archive has no dSYM: the build sets DEBUG_INFORMATION_FORMAT=dwarf; ",
    "pass DEBUG_INFORMATION_FORMAT=dwarf-with-dsym for one"
);

#[derive(Debug, Clone)]
pub(crate) enum Container {
    Project(PathBuf),
    Workspace(PathBuf),
}

impl Container {
    fn flag_and_path(&self) -> (&'static str, &Path) {
        match self {
            Container::Project(p) => ("-project", p),
            Container::Workspace(p) => ("-workspace", p),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct BuildRequest {
    pub(crate) container: Container,
    pub(crate) scheme: String,
    pub(crate) configuration: String,
    pub(crate) destination: String,
    /// The app key the caller gave; the CLI resolves it (`buildcache::app_key`) before `prepare`.
    pub(crate) app: Option<String>,
    pub(crate) cache: CacheWanted,
    pub(crate) agent_args: Vec<String>,
    /// `XCODE_XCCONFIG_FILE` as the caller's environment holds it, read as the agent's `-xcconfig` is.
    pub(crate) env_xcconfig: Option<String>,
    /// The `OverridingXCConfigPath` user default of the build's user, when set in a domain xcodebuild reads it from:
    /// xcodebuild reads its file in place of every `-xcconfig`, the build's copy too, so the build cannot keep its
    /// settings and is refused.
    pub(crate) default_xcconfig: Option<StoredDefault>,
}

/// Runs the build `req` on `env` with `xcodebuild` (a parameter so the tests run a fake), echoing its output to stdout
/// when `echo`. Errors are infrastructure only (no log file, no spawn); a failed build is `ok: false`.
#[cfg(test)]
pub(crate) async fn run(
    xcodebuild: &Path,
    req: &BuildRequest,
    env: &Env,
    cache: &BuildCache,
    echo: bool,
) -> io::Result<BuildResult> {
    run_holding(xcodebuild, req, env, cache, echo, None, None).await
}

/// `run`, with `tree`, the kept tree's lock, handed to each xcodebuild (`Flight::pass_to`): a build killed while
/// xcodebuild runs leaves the tree held until xcodebuild ends too, though the build service's compilers write on in
/// the tree past both; and `checkout`, the checkout's root the pack's lookup found (`AppPacks::before_build`), from
/// which the list of what moved names a file under the checkout (`changed/list.rs`), the container's folder without
/// one.
pub(crate) async fn run_holding(
    xcodebuild: &Path,
    req: &BuildRequest,
    env: &Env,
    cache: &BuildCache,
    echo: bool,
    tree: Option<&Flight>,
    checkout: Option<&Path>,
) -> io::Result<BuildResult> {
    let log = env.derived_data.join(LOG);
    let clean = kept_tree_is_empty(&env.derived_data)?;
    let (agent, notes) = match admit(req, cache) {
        Ok(admitted) => admitted,
        Err((refusal, overridden)) => return refuse_build(&log, refusal, env, overridden, echo),
    };
    let mut off = req.cache.off().or(env.off);
    let before = match env.socket {
        Some(_) => cache.counts().await,
        None => None,
    };
    let envfile = cache.envfile.clone();
    let envfile = envfile
        .map(|p| envfile::Watch::start(p, cache.uid))
        .transpose()?;
    // Without the counts before it, this build's hits cannot be told from the next one's: it runs uncached. Counts
    // from another Xcode's service are another store's, which `prepare` may not have read: uncached too.
    let refuse = match &before {
        None if env.socket.is_some() => Some(Reason::CountsUnavailable),
        Some(c) if c.xcode_build != cache.xcode_build => Some(Reason::XcodeMismatch),
        _ => None,
    };
    if let (CacheWanted::Only, Some(reason)) = (req.cache, refuse) {
        let why = format!(
            "this build would have run uncached ({}), and a fill builds with the cache or not at all: no build ran",
            reason.as_str()
        );
        return refuse_build(&log, (reason, why), env, agent.overridden, echo);
    }
    // A compiler that crashed in this tree's cached build of these settings within the hour: no cached attempt to crash
    // again (`crashed.rs`).
    let (digest, remembered) = crashed::ask(env, req, refuse.or(off));
    off = refuse
        .or(off)
        .or(remembered.as_ref().map(|_| Reason::CompilerCrashed));
    let first = if refuse.is_some() || remembered.is_some() {
        uncached(env)
    } else {
        env.clone()
    };
    let cached = first.socket.is_some();
    let xcodebuild = Xcodebuild {
        program: xcodebuild,
        req,
        agent: &agent,
        log: &log,
        echo,
        tree,
    };
    // Before xcodebuild, under the kept tree's lock, cached or not: the restore (`changed/restore.rs`).
    let restore = changed::before_build(req, env, cache, checkout);
    // Last before xcodebuild: what the tree's last builds listed as moved is hashed, for a passing cached run's question
    // (`changed.rs`).
    let listed = if cached {
        Before::take(&env.derived_data, checkout.unwrap_or(&build_dir(req)))
    } else {
        Before::default()
    };
    let packages = packages::before(req, env)?;
    let (t0, started) = (Instant::now(), SystemTime::now());
    let ok = xcodebuild.spawn(&first, false).await?;
    // Only one holds: a remembered crash is the build's reason to run uncached (`crashed::ask`).
    let why = remembered
        .as_ref()
        .map(crashed::Remembered::note)
        .or_else(|| off_note(off, cache));
    for n in notes
        .iter()
        .chain(&env.notes)
        .chain(&restore.lines)
        .chain(&why)
    {
        note(&log, n)?;
    }
    if archives_without_dsym(req, &agent, &first) {
        note(&log, NO_DSYM)?;
    }
    let last = match cached {
        false => Recovery {
            ok,
            ..Recovery::default()
        },
        true => {
            let digest = digest.as_deref();
            let run = First {
                env: &first,
                ok,
                started,
                before: &listed,
                checkout,
            };
            recover(&xcodebuild, env, cache, digest, run).await?
        }
    };
    let Recovery {
        mut ok,
        cache_off,
        retried,
        from,
    } = last;
    off = cache_off.or(off);
    let unpinned = packages::chosen(req, env, packages, &log)?;
    // After the last xcodebuild: one watch covers the first run and the rebuild alike.
    let envfile_read = match envfile.map(envfile::Watch::end) {
        Some(Err(why)) => {
            note(&log, &why)?;
            (ok, off) = (false, Some(EnvfileRefused));
            true
        }
        seen => seen == Some(Ok(envfile::Seen::Own)),
    };
    let seconds = t0.elapsed().as_secs_f64();
    let after = if cached { cache.counts().await } else { None };
    if cached && after.is_none() && off.is_none() {
        note(
            &log,
            "the service's counts were unreadable after the build: off (counts_unavailable)",
        )?;
    }
    // After the build and its time, since nothing reads the tree's own module cache once ours is set.
    if let Err(e) = drop_unread_tree_cache(&first, &agent) {
        note(
            &log,
            &format!("the kept tree's {UNREAD_TREE_CACHE} was not deleted: {e}"),
        )?;
    }
    let remarks = (ok && agent.gives(&format!("{REMARKS}=YES")))
        .then(|| count_remarks(&log, from))
        .transpose()?;
    if ok && clean && cache_off.is_none() && retried.is_none() {
        // A time not kept only drops the line's clean clause; the build passed either way.
        let _ = line::keep_time(&env.derived_data, cached, seconds);
    }
    if ok && cached && cache_off.is_none() {
        crashed::forget(&env.derived_data);
    }
    Ok(BuildResult {
        ok,
        ran: true,
        seconds,
        cache: report(before, after, &first, off, ok),
        overridden: agent.overridden,
        log,
        log_from: from,
        remarks,
        retried,
        restored: restore.counts,
        envfile_read,
        unpinned,
        boundary: restore.at,
    })
}

/// The log's line saying why the build ran uncached, for a reason only the log explains.
fn off_note(off: Option<Reason>, cache: &BuildCache) -> Option<String> {
    match off? {
        Reason::CountsUnavailable => Some(
            "the service's counts were unreadable before the build: it ran uncached".to_string(),
        ),
        Reason::BadApp => Some(
            "the app key is not one segment of A-Z a-z 0-9 . _ -, 1 to 128 characters, not . or .. and not starting \
             with _: the build ran uncached, off (bad_app)"
                .to_string(),
        ),
        Reason::XcodeMismatch => Some(format!(
            "the service on {} does not serve Xcode build {}, the one DEVELOPER_DIR names (another Xcode's service, \
             or one too old to say): the build ran without it, off (xcode_mismatch); this Xcode's service listens \
             on {}",
            cache.socket.display(),
            cache.xcode_build,
            crate::buildcache::socket_for(Path::new(""), &cache.xcode_build).display()
        )),
        _ => None,
    }
}

/// The reason of the first line of `log` that is a caching failure failing a task: an `error:` line naming one of
/// `REBUILD_ON`'s strings, as Xcode prints them, or Xcode's crash line anywhere; else a compiler's crash report
/// (`compiler_crashed`). A `warning: CAS error` is one cache operation the plugin lost and compiled locally, never
/// the build's failure.
fn rebuild_reason(log: &str) -> Option<Reason> {
    let named = log.lines().find_map(|line| {
        if line.contains(CRASHED) {
            return Some(Reason::BuildSystemCrashed);
        }
        REBUILD_ON
            .iter()
            .find(|(s, _)| line.contains(s) && line.replace(s, "").contains("error:"))
            .map(|(_, r)| *r)
    });
    named.or_else(|| compiler_crashed(log).then_some(Reason::CompilerCrashed))
}

/// True when the agent archives and our `DSYM` setting reaches xcodebuild, the agent having set none of its own.
fn archives_without_dsym(req: &BuildRequest, agent: &AgentArgs, env: &Env) -> bool {
    agent.actions().any(|a| a == "archive")
        && !agent.xcconfig_sets(DSYM)
        && spawn::passed(req, agent, env.settings.clone())
            .iter()
            .any(|(k, _)| k == DSYM)
}

#[cfg(test)]
mod tests;
