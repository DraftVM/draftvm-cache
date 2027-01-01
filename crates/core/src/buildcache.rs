//! The build cache: the two verbs a build sees, `prepare` before it and `report` after, and the table of settings
//! between them; `prepare` makes the lane's kept directories and checks the compilation-cache service, `report`
//! derives the cache's status from the service's counts. No trait: one implementation, the files on this Mac.

mod app_key;
pub(crate) mod args;
mod env;
mod lane;
mod module_cache;

use crate::rpc::counts::CountsReply as Counts;
pub(crate) use app_key::{app_key, check_app, check_lane, check_xcode_build};
pub(crate) use args::{
    filter_agent_args, merge_swift_flags, overriding_default, yield_defaults, AgentArgs,
    StoredDefault, DEFAULTS_BIN, ENV_XCCONFIG, OVERRIDING_DEFAULT, REMARKS, XCCONFIG_OPTION,
    XCODEBUILD_DOMAIN,
};
pub(crate) use env::{checkout_templated, home_templated, unmappable_path};
pub(crate) use env::{uncached, ALWAYS, DSYM};
pub(crate) use module_cache::{drop_unread_tree_cache, UNREAD_TREE_CACHE};
use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

/// What the agent asked: a cached build, or `cache: off`; or what a fill asks, a cached build or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CacheWanted {
    On,
    Off,
    /// The fill's (`build/pack/fill.rs`): an empty tree filled uncached would be rebuilt whole by the lane's next cached
    /// build, which waited for it (rule 5), so the runner refuses a build it would run uncached for want of the
    /// service's counts (`run_holding`), and rule 6's uncached rerun never follows a fill whose cached run failed on
    /// caching (`recover.rs`' `rebuild`). A crash remembered beside the tree still runs it uncached, as the lane's next
    /// build of it would run (`crashed.rs`).
    Only,
}

impl CacheWanted {
    /// Why a build that wants this runs uncached; none when it wants the cache.
    pub(crate) fn off(self) -> Option<Reason> {
        match self {
            CacheWanted::Off => Some(Reason::CacheOffRequested),
            CacheWanted::On | CacheWanted::Only => None,
        }
    }
}

/// Whose entries they are, `<app>/<xcode build>/<env digest>`, so a build never sees
/// another app's, Xcode's or settings' entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Namespace {
    pub app: String,
    pub xcode_build: String,
    pub env_digest: String,
}

/// A build's settings (`KEY=VALUE` arguments), its kept DerivedData, the service's socket (None: the build runs
/// uncached), its xcodebuild options and its environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Env {
    pub(crate) settings: Vec<(String, String)>,
    pub(crate) derived_data: PathBuf,
    pub(crate) socket: Option<PathBuf>,
    pub(crate) args: Vec<String>,
    pub(crate) vars: Vec<(String, String)>,
    /// Why `prepare` gave the uncached settings, when the cause is the request's (`Reason::BadApp`) or the service's
    /// Xcode (`Reason::XcodeMismatch`); a service that does not answer shows as no `socket`.
    pub(crate) off: Option<Reason>,
    /// What `prepare` changed in the table for this build, and why (a module cache it could not make), which `run`
    /// writes into the build's log as `draftvm:` lines.
    pub(crate) notes: Vec<String>,
}

/// Why a build ran without the cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reason {
    ServiceDown,
    CacheOffRequested,
    CasError,
    MissingObject,
    CachePoisoned,
    BuildSystemCrashed,
    /// A compiler crashed in a cached build (its crash handler's banner and stack dump in the log): the build ran
    /// again without the cache, once (`build::compiler_crashed`).
    CompilerCrashed,
    /// The service's counts could not be read before the build (it ran uncached) or after it.
    CountsUnavailable,
    /// The app key names no namespace (`check_app`): the build ran uncached rather than failing.
    BadApp,
    /// The agent's `-xcconfig` could not be read as Xcode reads it (`AgentArgs::read_xcconfig`): no xcodebuild ran.
    XcconfigRefused,
    /// The agent's arguments end, actions aside, in an option that takes a value (`AgentArgs::check`), which would take
    /// the build's own next argument as it: no xcodebuild ran.
    ArgsRefused,
    /// The service on the build's socket serves another Xcode build's store than the build's `DEVELOPER_DIR` names,
    /// so the build ran on Xcode's local store alone.
    XcodeMismatch,
    /// Something not the user's own was at `BuildCache::envfile` (`build::envfile`): as the build started,
    /// and no xcodebuild ran, or when xcodebuild exited, and the build is no pass.
    EnvfileRefused,
    /// The build failed and the service counted no hit and no miss for it: no cacheable task ran before it failed, or
    /// the lane's own plugin store answered each, which the counts never see. A passing build with none is a no-op,
    /// `Hit`.
    BuildFailed,
}

impl Reason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Reason::ServiceDown => "service_down",
            Reason::CacheOffRequested => "cache_off_requested",
            Reason::CasError => "cas_error",
            Reason::MissingObject => "missing_object",
            Reason::CachePoisoned => "cache_poisoned",
            Reason::BuildSystemCrashed => "build_system_crashed",
            Reason::CompilerCrashed => "compiler_crashed",
            Reason::CountsUnavailable => "counts_unavailable",
            Reason::BadApp => "bad_app",
            Reason::XcconfigRefused => "xcconfig_refused",
            Reason::ArgsRefused => "args_refused",
            Reason::XcodeMismatch => "xcode_mismatch",
            Reason::EnvfileRefused => "envfile_refused",
            Reason::BuildFailed => "build_failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Hit,
    Partial,
    Miss,
    Off { reason: Reason },
}

impl Status {
    /// The status alone, as `CacheStatus` and the service's record spell it: `hit`, `partial`, `miss`, `off`.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Status::Hit => "hit",
            Status::Partial => "partial",
            Status::Miss => "miss",
            Status::Off { .. } => "off",
        }
    }

    /// As the result line spells it: `hit`, `partial`, `miss`, `off (<reason>)`.
    pub(crate) fn label(&self) -> String {
        match self {
            Status::Hit => "hit".into(),
            Status::Partial => "partial".into(),
            Status::Miss => "miss".into(),
            Status::Off { reason } => format!("off ({})", reason.as_str()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CacheReport {
    pub status: Status,
    pub hits: u32,
    pub misses: u32,
}

/// One lane's build cache on this Mac. `envfile` is `Some(build::envfile::ENVFILE)` in the binary, a test's own path in
/// the tests, and `None` checks nothing, for a runner no other user shares. Whoever builds one has checked `lane` and
/// `xcode_build` first with `check_lane` and `check_xcode_build`, since every path and deletion here joins each as
/// one segment, and taken `home` from `cli/args.rs`' `home`, which refuses one that is no absolute path.
#[derive(Debug, Clone)]
pub(crate) struct BuildCache {
    pub(crate) root: PathBuf,
    pub(crate) lane: String,
    pub(crate) home: PathBuf,
    pub(crate) uid: u32,
    pub(crate) developer_dir: PathBuf,
    pub(crate) socket: PathBuf,
    pub(crate) xcode_build: String,
    pub(crate) envfile: Option<crate::build::envfile::Place>,
    /// The build's checkout: the git top level of its container's folder, mapped as `/^checkout` so another checkout
    /// of the app, at another folder or in another lane, shares the keys of what it builds from outside a project's
    /// own folder. `None` outside a git checkout and for the commands that build nothing; `env`'s `checkout_map` says
    /// which checkouts it maps.
    pub(crate) checkout: Option<PathBuf>,
}

impl BuildCache {
    /// Makes the lane's kept DerivedData and plugin store if missing and checks the service: the cache settings are
    /// set only when its health `GetValue` answered within a second. `cache: off` is `uncached`'s table. Idempotent:
    /// a second call returns the same settings and pulls only what the first did not hold.
    pub(crate) async fn prepare(&self, app: &str, cache: CacheWanted) -> io::Result<Env> {
        // The root first: `env` builds every path from its canonical form, which only a path that exists has.
        fs::create_dir_all(&self.root)?;
        // An app key that is no safe path segment costs a cold start, never a failed build: the build runs uncached and
        // says why.
        let bad_app = check_app(app).is_err();
        let mut env = match cache {
            _ if bad_app => Env {
                off: Some(Reason::BadApp),
                ..uncached(&self.env(app, None))
            },
            CacheWanted::On | CacheWanted::Only if !crate::client::healthy(&self.socket).await => {
                self.env(app, None)
            }
            // One service per Xcode build: the socket is picked from the build's Xcode, and a service that serves
            // another's store would give the build another Xcode's entries. Counts that cannot be read here are the
            // runner's to find, before the build.
            CacheWanted::On | CacheWanted::Only => {
                match crate::client::counts(&self.socket, self.uid).await {
                    Some(c) if c.xcode_build != self.xcode_build => Env {
                        off: Some(Reason::XcodeMismatch),
                        ..self.env(app, None)
                    },
                    _ => self.env(app, Some(&self.socket)),
                }
            }
            CacheWanted::Off => uncached(&self.env(app, None)),
        };
        let spool = self.root.join("spool").join(self.uid.to_string());
        let packages = self.packages();
        let repo = self.repo();
        let own = [&env.derived_data, &self.plugin_store(), &spool];
        for dir in own.into_iter().chain([&packages, &repo]) {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        // A default that only removes work never fails a build: a folder that cannot be made drops the row instead.
        self.keep_module_cache(&mut env);
        Ok(env)
    }

    /// The service's counts for this lane's uid; None when it does not answer.
    pub(crate) async fn counts(&self) -> Option<Counts> {
        crate::client::counts(&self.socket, self.uid).await
    }
}

/// The cache's part of a build's result, from the service's counts for the lane's uid read before and after it (None:
/// unread). No build id: the plugin's RPCs carry none, so the service
/// counts by peer uid and a build's counts are the difference. `uncached` is why the build ran without the cache when
/// the caller knows (asked off, unread counts before it, or the uncached rebuild); a build prepared without a socket
/// is `service_down`; `ok` is whether the build passed.
pub(crate) fn report(
    before: Option<Counts>,
    after: Option<Counts>,
    env: &Env,
    uncached: Option<Reason>,
    ok: bool,
) -> CacheReport {
    let counted = before.zip(after).map(|(before, after)| {
        // A restart between the two reads zeroes the counts: the build's are those since the restart.
        let base = if after.started_unix_ms == before.started_unix_ms {
            before
        } else {
            Counts::default()
        };
        let n = |a: u64, b: u64| u32::try_from(a.saturating_sub(b)).unwrap_or(u32::MAX);
        (n(after.hits, base.hits), n(after.misses, base.misses))
    });
    let off = |reason| Status::Off { reason };
    // `hit` with no misses among cacheable jobs (a no-op build, which passes, has none), `miss` with no hits; a
    // failed build with neither is no hit.
    let status = match (uncached, &env.socket, counted) {
        (Some(reason), _, _) => off(reason),
        (None, None, _) => off(Reason::ServiceDown),
        (None, Some(_), None) => off(Reason::CountsUnavailable),
        (None, Some(_), Some((0, 0))) if !ok => off(Reason::BuildFailed),
        (None, Some(_), Some((_, 0))) => Status::Hit,
        (None, Some(_), Some((0, _))) => Status::Miss,
        _ => Status::Partial,
    };
    let (hits, misses) = counted.unwrap_or((0, 0));
    CacheReport {
        status,
        hits,
        misses,
    }
}

/// The service's socket for `xcode_build` in `dir` (`~/.draftvm`):
/// `cas-<xcode build>.sock`, one service per installed Xcode build: the socket a build's settings name picks its
/// store.
pub(crate) fn socket_for(dir: &Path, xcode_build: &str) -> PathBuf {
    dir.join(format!("cas-{xcode_build}.sock"))
}

/// This process's uid: the lane's.
pub(crate) fn this_uid() -> u32 {
    // SAFETY: getuid(2) always succeeds and touches no memory.
    unsafe { libc::getuid() }
}

#[cfg(test)]
mod tests;
