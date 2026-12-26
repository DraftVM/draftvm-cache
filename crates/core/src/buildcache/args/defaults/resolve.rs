//! Cross-platform route precedence and `READ_WAIT` deadline wrapper for the macOS CoreFoundation defaults scan.

use super::{delete, first_hit, Route};
use crate::buildcache::{StoredDefault, OVERRIDING_DEFAULT};
use crate::cf::Pref;
use std::error::Error;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

/// Evaluates `routes` in precedence order via `read_one` inside one `wait` deadline (so a wedged `cfprefsd` refuses
/// the build in `READ_WAIT`); any `NonString` before the first string hit or any `None` (sync failure) falls back to
/// `fallback` with the remaining budget. Every route runs through `read_one` so unreadable/corrupt `/Library/...`
/// plists still refuse the build even after an earlier user-domain hit.
pub(crate) fn resolve_routes<F, B>(
    routes: &[Route],
    wait: Duration,
    read_one: F,
    fallback: B,
) -> Result<Option<StoredDefault>, Box<dyn Error>>
where
    F: Fn(&Route) -> Result<Option<Pref>, String> + Send + 'static,
    B: FnOnce(&[Route], Duration) -> Result<Vec<Option<String>>, Box<dyn Error>>,
{
    let deadline = Instant::now() + wait;
    let owned: Vec<Route> = routes.to_vec();
    let scanned = run_within(wait, move || {
        owned.iter().map(read_one).collect::<Result<Vec<_>, _>>()
    })?;
    let mut fb_routes: Vec<Route> = Vec::new();
    let mut cf_hit: Option<StoredDefault> = None;
    let mut before_hit = 0usize;
    for (route, pref) in routes.iter().zip(scanned) {
        match pref {
            Some(Pref::Missing) => {}
            Some(Pref::String(v)) if v.is_empty() => {}
            Some(Pref::String(path)) if cf_hit.is_none() => {
                before_hit = fb_routes.len();
                cf_hit = Some(StoredDefault {
                    path,
                    delete: delete(route),
                });
            }
            Some(Pref::String(_)) => {}
            Some(Pref::NonString) if cf_hit.is_none() => fb_routes.push(route.clone()),
            Some(Pref::NonString) => {}
            None => fb_routes.push(route.clone()),
        }
    }
    if fb_routes.is_empty() {
        return Ok(cf_hit);
    }
    let rem = deadline.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        return Err(format!(
            "CFPreferences read of {OVERRIDING_DEFAULT} failed: no answer within {} ms",
            wait.as_millis()
        )
        .into());
    }
    let found = fallback(&fb_routes, rem)?;
    let head = if cf_hit.is_some() {
        before_hit
    } else {
        fb_routes.len()
    };
    Ok(first_hit(&fb_routes[..head], found).or(cf_hit))
}

/// Bounds `work` on a helper thread by `wait` and joins it on normal completion so no helper thread outlives the read.
/// On timeout a wedged `cfprefsd` thread is detached until the short-lived `build` process exits with `Err`.
fn run_within<T, F>(wait: Duration, work: F) -> Result<T, Box<dyn Error>>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let handle = std::thread::Builder::new()
        .name("defaults-cf".into())
        .spawn(move || {
            let _ = tx.send(work()); // receiver already timed out and returned Err
        })?;
    match rx.recv_timeout(wait) {
        Ok(res) => {
            let _ = handle.join(); // worker already finished work() and sent its result
            res.map_err(Into::into)
        }
        Err(RecvTimeoutError::Timeout) => Err(format!(
            "CFPreferences read of {OVERRIDING_DEFAULT} failed: no answer within {} ms",
            wait.as_millis()
        )
        .into()),
        Err(RecvTimeoutError::Disconnected) => {
            let _ = handle.join(); // worker dropped tx while unwinding
            Err(format!(
                "CFPreferences read of {OVERRIDING_DEFAULT} failed: helper thread exited without an answer"
            )
            .into())
        }
    }
}
