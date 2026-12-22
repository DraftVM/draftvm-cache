//! What a cached build does next: a caching failure is rebuilt uncached; else a build that read a file changed while
//! it ran (`changed.rs`), failing on an error in it or passing, gets the same build once more, and a caching failure
//! in that run is rebuilt uncached as the first run's is (build-cache rule 6: every cache failure ends in a correct
//! build). At most three runs: cached, cached again, uncached; a fill that passed runs once, the lane's next build
//! compiling what changed while it ran. A cached pass lists the files whose times moved during the build for the next
//! one (`Before::list`): a first run's after its question and the touch, a second run's after it. A second run's own
//! question moves the times of what changed during it and runs nothing (`after_the_second`).

use super::changed::{self, real, Before, Left, Passed};
use super::log::{end, note, read_from};
use super::spawn::{build_dir, Xcodebuild};
use super::tree;
use super::{crashed, rebuild_reason, BuildRequest};
use crate::apppack::{changed_during, checkout_root, Roots};
use crate::buildcache::{uncached, BuildCache, CacheWanted, Env, Reason};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What a build's runs ended in.
#[derive(Default)]
pub(super) struct Recovery {
    /// The last run's result.
    pub(super) ok: bool,
    /// The caching failure that turned caching off (rebuilt uncached, or stopped a fill without rebuilding).
    pub(super) cache_off: Option<Reason>,
    /// The file the build ran once more for (`changed.rs`).
    pub(super) retried: Option<PathBuf>,
    /// Where the last run's part of the log starts, 0 for the first run's.
    pub(super) from: u64,
}

/// A cached build's first run, as what comes after it reads it.
pub(super) struct First<'a> {
    /// Its table, the second run's too.
    pub(super) env: &'a Env,
    pub(super) ok: bool,
    pub(super) started: SystemTime,
    /// The listed files' hashes taken just before it.
    pub(super) before: &'a Before,
    /// The checkout the pack's lookup found, for `checkout_of`.
    pub(super) checkout: Option<&'a Path>,
}

/// What comes after a cached build's `first` run; `env` is the build's table, `digest` the crash memory's
/// (`crashed::ask`). Each run's failure is read from its own part of the log: the first run's holds no caching failure
/// when the second is asked.
pub(super) async fn recover(
    xcodebuild: &Xcodebuild<'_>,
    env: &Env,
    cache: &BuildCache,
    digest: Option<&str>,
    first: First<'_>,
) -> io::Result<Recovery> {
    let once_more = if first.ok {
        // A fill that passed runs once: what changed has its time moved and is listed, and the lane's next build, the
        // native edit's that waits for the fill (`tree::lock`), compiles it; a run here would compile it first, in
        // that wait. A fill that failed runs once more: on an app whose script phase rewrites a header, a fresh
        // tree's first cached build fails and its second passes, and a fill is always a fresh tree's first.
        after_a_pass(xcodebuild, env, cache, &first)?.filter(|_| !a_fill(xcodebuild))
    } else {
        let text = read_from(xcodebuild.log, 0)?;
        if let Some(reason) = rebuild_reason(&text) {
            return rebuild(
                xcodebuild,
                env,
                cache,
                digest,
                reason,
                (&text, 0),
                (&first, first.started, first.before),
            )
            .await;
        }
        after_a_failure(xcodebuild, env, cache, &first, &text)?
    };
    let Some(file) = once_more else {
        return Ok(Recovery {
            ok: first.ok,
            ..Recovery::default()
        });
    };
    let from = end(xcodebuild.log)?;
    let fallback = build_dir(xcodebuild.req);
    let listed = Before::take(&env.derived_data, first.checkout.unwrap_or(&fallback));
    let second = SystemTime::now();
    let again = xcodebuild.spawn(first.env, true).await?;
    let retried = Some(file);
    if !again {
        let text = read_from(xcodebuild.log, from)?;
        if let Some(reason) = rebuild_reason(&text) {
            let rebuilt = rebuild(
                xcodebuild,
                env,
                cache,
                digest,
                reason,
                (&text, from),
                (&first, second, &listed),
            )
            .await?;
            return Ok(Recovery { retried, ..rebuilt });
        }
    }
    after_the_second(xcodebuild, env, cache, &first, (second, &listed), true)?;
    if again {
        // A second run that passes lists what moved during both runs for the next build, as a passing first run's
        // question does (preserving any `error_file` `after_a_failure` added to `listed`), and asks nothing of it. No
        // answer is no line: nothing reads it, and the next build pays its comparison.
        if let Ok(moved) = moved_since(xcodebuild, env, cache, first.started) {
            listed.list(&env.derived_data, &moved);
        }
    }
    Ok(Recovery {
        ok: again,
        cache_off: None,
        retried,
        from,
    })
}

/// After a passing first run: the question (`changed::passed`), the changed files' times set to now
/// (`Passed::touch`), what moved listed for the next build, and the log's lines; the file to run once more for.
fn after_a_pass(
    xcodebuild: &Xcodebuild,
    env: &Env,
    cache: &BuildCache,
    first: &First,
) -> io::Result<Option<PathBuf>> {
    let asked = moved_since(xcodebuild, env, cache, first.started);
    let passed = changed::passed(asked.as_deref().map_err(String::as_str), first.before);
    // The times first, then the list: a build stopped between the two still leaves the next build to run every task
    // that read the changed files, and none listed whose time did not move, which the next build would not ask about.
    let left = passed.touch(|| checkout_of(xcodebuild.req, cache, first.checkout));
    if let Ok(moved) = &asked {
        first.before.list(&env.derived_data, moved);
    }
    let Some((line, file)) = passed.said(a_fill(xcodebuild)) else {
        return Ok(None);
    };
    note(xcodebuild.log, &line)?;
    for line in left.iter().flat_map(Left::lines) {
        note(xcodebuild.log, &line)?;
    }
    Ok(file.map(Path::to_path_buf))
}

/// After a second run that was not rebuilt uncached, passing or failing: the question for that run alone, from its
/// start, and each changed file's time set to now, with the log's lines, and no other run. An agent's save while the
/// cached second run compiled the file can leave its object built from the bytes the build service's scanner read
/// before the save while llbuild keeps the new stat, and the next build asks only of what moved after its own start,
/// so it would keep that object and pack it; the moved time makes it run every task that read the file. An uncached
/// run compiles what is on disk and is not asked (`an_uncached_passing_build_is_not_asked`). Asked against `listed`,
/// the list's files hashed at this run's start, never the first run's hashes, which would pass a file put back to
/// them while this run's scan read the edit
/// (`a_file_put_back_during_the_second_run_to_its_bytes_before_the_first_is_asked`): a file written again during it
/// with the bytes it held at its start costs nothing. No answer is no line, as after a passing second run's list.
fn after_the_second(
    xcodebuild: &Xcodebuild,
    env: &Env,
    cache: &BuildCache,
    first: &First,
    (second, listed): (SystemTime, &Before),
    retried: bool,
) -> io::Result<()> {
    let asked = moved_since(xcodebuild, env, cache, second);
    let found = changed::passed(asked.as_deref().map_err(String::as_str), listed);
    let left = found.touch(|| checkout_of(xcodebuild.req, cache, first.checkout));
    let Passed::Changed { first: file, more } = &found else {
        return Ok(());
    };
    let once = if retried { " once more" } else { "" };
    let line = format!(
        "{}{} changed while this cached build ran{once}: each such file's time is set to now, so that the next \
         build runs every task that read it",
        file.display(),
        changed::and_more(more.len(), " it read")
    );
    note(xcodebuild.log, &line)?;
    for line in left.iter().flat_map(Left::lines) {
        note(xcodebuild.log, &line)?;
    }
    Ok(())
}

/// After a failed first run with no caching failure in `text`: the file an error names that changed while it ran
/// (`changed::during`) leading, and the passing case's question for the rest, which alone finds the file when no
/// error names one (an error in the includer alone, clang's for a declaration the rewritten header adds); the files'
/// times set to now, what moved listed, and the log's lines, as after a pass; the file to run once more for.
fn after_a_failure(
    xcodebuild: &Xcodebuild,
    env: &Env,
    cache: &BuildCache,
    first: &First,
    text: &str,
) -> io::Result<Option<PathBuf>> {
    // The kept tree is canonical: `BuildCache::env` makes it from the canonical root.
    let named = changed::during(text, first.started, &env.derived_data);
    // Asked whether or not an error named a file: a build `during` named one for runs again anyway, so the question
    // adds no run, and finds the other files that changed, whose times move too.
    let asked = moved_since(xcodebuild, env, cache, first.started);
    let answer = changed::passed(asked.as_deref().map_err(String::as_str), first.before);
    if let Passed::Unasked(_) = &answer {
        if let Some((line, _)) = answer.said(false) {
            note(xcodebuild.log, &line)?;
        }
    }
    let by_error = named.is_some();
    let error_file = named.clone();
    let found = match named {
        Some(file) => answer.led_by(file),
        None => answer,
    };
    // The times first, then the list, as after a pass.
    let left = found.touch(|| checkout_of(xcodebuild.req, cache, first.checkout));
    let mut moved = asked.unwrap_or_default();
    if let Some(file) = error_file {
        if !moved.contains(&file) {
            moved.push(file);
        }
    }
    if !moved.is_empty() {
        first.before.list(&env.derived_data, &moved);
    }
    let Passed::Changed { first: file, more } = found else {
        return Ok(None);
    };
    note(xcodebuild.log, &changed::note(&file, more.len(), by_error))?;
    for line in left.iter().flat_map(Left::lines) {
        note(xcodebuild.log, &line)?;
    }
    Ok(Some(file))
}

/// Whether `xcodebuild` builds a fill (`CacheWanted::Only`, `build/pack/fill.rs`): one that passed runs once, and
/// none is rebuilt uncached (`rebuild`).
fn a_fill(xcodebuild: &Xcodebuild) -> bool {
    xcodebuild.req.cache == CacheWanted::Only
}

/// The files the build read whose times moved at or after `started` (`apppack::changed_during`), or no answer and why.
fn moved_since(
    xcodebuild: &Xcodebuild,
    env: &Env,
    cache: &BuildCache,
    started: SystemTime,
) -> Result<Vec<PathBuf>, String> {
    with_roots(xcodebuild.req, env, cache, |roots| {
        changed_during(roots, started)
    })
}

/// `ask` of where a build of `req` runs as `build.db` names paths: the container's folder, the cache root, the kept
/// tree and Xcode, each canonical; one that cannot be is asked as it is.
pub(super) fn with_roots<T>(
    req: &BuildRequest,
    env: &Env,
    cache: &BuildCache,
    ask: impl FnOnce(&Roots) -> T,
) -> T {
    let workspace = real(&build_dir(req));
    let (cache_root, developer_dir) = (real(&cache.root), real(&cache.developer_dir));
    let derived_data = real(&env.derived_data);
    ask(&Roots {
        workspace: &workspace,
        cache_root: &cache_root,
        derived_data: &derived_data,
        developer_dir: &developer_dir,
    })
}

/// Where the runner may set the time of a file a build of `req` read (`changed::touch`): the checkout the
/// pack's lookup found (`found`), else the one the cached settings map, else git's top level of the container's folder,
/// else that folder; never one that holds the build user's home by its real path (`/`, `/Users`, the home itself: a
/// home kept in git, a project in the home itself, a home named through a link, whose top level git gives by its real
/// path), which would let every file through, so none when each does; the home is an absolute path, `HOME` checked
/// where the command reads it (`cli/args.rs`' `home`). Asked only when a file's time is to be set: the git run is
/// then its one cost.
pub(super) fn checkout_of(
    req: &BuildRequest,
    cache: &BuildCache,
    found: Option<&Path>,
) -> Option<PathBuf> {
    let dir = build_dir(req);
    let home = real(&cache.home);
    let narrow = |root: &PathBuf| !home.starts_with(real(root));
    found
        .map(Path::to_path_buf)
        .filter(narrow)
        .or_else(|| cache.checkout.clone().filter(narrow))
        .or_else(|| checkout_root(&dir).filter(narrow))
        .or_else(|| Some(dir).filter(narrow))
}

/// The uncached rebuild for `reason`, read in `text`, the failed run's part of the log, which starts at `from`: the
/// lane's stores deleted, the log's line, the build without the cache, and a compiler's crash remembered when the
/// build passes there. A fill (`CacheWanted::Only`) is not rebuilt: its tree filled uncached would be rebuilt whole
/// by the lane's next cached build (rule 5), so it fails `off (<reason>)` with its tree as the cached run left it,
/// which the lane's next build, cached, completes; the stores go all the same, since their state failed it.
async fn rebuild(
    xcodebuild: &Xcodebuild<'_>,
    env: &Env,
    cache: &BuildCache,
    digest: Option<&str>,
    reason: Reason,
    (text, from): (&str, u64),
    (first, run_started, run_before): (&First<'_>, SystemTime, &Before),
) -> io::Result<Recovery> {
    let log = xcodebuild.log;
    // What the failed run left working in the tree has ended first, as before a first run (`tree::lock`), and before
    // its stores go: a build service that crashed leaves its compilers writing on as a stopped one does, a cached one
    // into the lane's plugin store. A retry needs no wait: it follows a run xcodebuild ended, its service's tasks
    // done.
    tree::settled(&env.derived_data, tree::TREE_WAIT, xcodebuild.echo)?;
    delete_lane_stores(cache, log)?;
    if a_fill(xcodebuild) {
        // The cached tree stays for the lane's next cached build: bump any file modified during this failed run so
        // llbuild recompiles every task that read its pre-edit bytes.
        after_the_second(
            xcodebuild,
            env,
            cache,
            first,
            (run_started, run_before),
            from > 0,
        )?;
        note(
            log,
            &format!(
                "not rebuilt without the cache ({}): a fill builds with the cache or not at all, and leaves the \
                 tree as this run left it to the lane's next build",
                reason.as_str()
            ),
        )?;
        return Ok(Recovery {
            ok: false,
            cache_off: Some(reason),
            retried: None,
            from,
        });
    }
    note(
        log,
        &format!("rebuilding without the cache: {}", reason.as_str()),
    )?;
    let from = end(log)?;
    let ok = xcodebuild.spawn(&uncached(env), true).await?;
    // The cache's crash only when the build passes without it: one that crashes there too is the build's.
    if ok && reason == Reason::CompilerCrashed {
        crashed::remember(log, &env.derived_data, digest, text)?;
    }
    Ok(Recovery {
        ok,
        cache_off: Some(reason),
        retried: None,
        from,
    })
}

/// Recovery is deletion, since it is a cache: after a caching failure the lane's plugin store goes, `prepare` makes
/// it again empty, and the service refills it; its module cache is emptied with it, since its scanning modules name
/// the store's include trees, and made again at once for the rebuild. A store that will not go is a line in the log;
/// the rebuild runs either way.
fn delete_lane_stores(cache: &BuildCache, log: &Path) -> io::Result<()> {
    match fs::remove_dir_all(cache.plugin_store()) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            note(log, &format!("the plugin store was not deleted: {e}"))?
        }
        _ => {}
    }
    match cache.empty_module_cache() {
        Err(e) => note(log, &format!("the module cache was not emptied: {e}")),
        Ok(()) => Ok(()),
    }
}
