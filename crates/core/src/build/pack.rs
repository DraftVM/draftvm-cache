//! The build with its app pack: look the pack up before the runner; a hit installs and launches the stored app and
//! runs no `xcodebuild`; a miss enters the key's flight, looks again, builds through the runner, puts the product on
//! the device and then records it (`keep.rs`). Any doubt is a build: a step of the hit path that fails, a device that
//! cannot be asked, a store that cannot be opened. A build holds its kept tree from before xcodebuild until its
//! product is copied out and recorded (`build/tree.rs`, which states the lock order).

mod fill;
mod join;
mod keep;
mod lane;
mod leftovers;
mod notes;
mod pause;
mod product;
mod report;
mod request;
mod times;

use super::{admit, envfile, run_holding, tree, BuildRequest, BuildResult, LOG};
use crate::apppack::checks::{self, Product};
use crate::apppack::device::simctl::{Simctl, Udid};
use crate::apppack::device::{Bundle, Failed, Hashes, Started};
use crate::apppack::{Decision, Miss, Pack, PackKey};
use crate::buildcache::{BuildCache, Env};
pub(crate) use fill::{fill, fills, uncached, Filled};
use lane::Lane;
use notes::Notes;
pub(crate) use report::{pack_line, NotStarted, PackReport, Packed, Why};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

/// The most the app store holds before the reaper evicts by last hit, 10 GiB.
const APPS_BYTES: u64 = 10_737_418_240;

/// The two reasons a held pack is forgotten for: it can never be served under its key, or its app does not stay up.
const INVALID: &str = "product_invalid";
const CRASHED: &str = "launch_crashed";

/// The tools a build runs, parameters so the tests run fakes.
pub(crate) struct Tools<'a> {
    pub xcodebuild: &'a Path,
    pub plutil: &'a Path,
    pub simctl: Simctl,
}

/// What the caller's flags ask of the pack.
pub(crate) struct Wanted {
    /// `--device`: where the app is put. Without one there is no lookup.
    pub device: Option<Udid>,
    /// `--build always`: no lookup, and the build's product replaces the held pack.
    pub always: bool,
    /// How long a miss waits for another build of its key before it builds beside it (the `build` verb's `flight::PACK_WAIT`,
    /// well under `tree_wait`: the waiter holds its kept tree the whole wait).
    pub join: Duration,
    /// The process's environment, which the build inherits (`request.rs`, `build::xcodebuild_var`).
    pub environment: Vec<(OsString, OsString)>,
    /// How long a build waits for another build of its kept tree before it gives up (`TREE_WAIT`).
    pub tree_wait: Duration,
}

/// One `build`'s result: the pack's part, and the runner's when a build ran.
pub(crate) struct Outcome {
    pub pack: PackReport,
    pub build: Option<BuildResult>,
    /// The whole call, lookup to launch, and after a build the pack's record that follows the launch.
    pub seconds: f64,
}

impl Outcome {
    /// A build that passed, or a pack's app running with no build.
    pub(crate) fn ok(&self) -> bool {
        self.build.as_ref().is_none_or(|b| b.ok)
    }

    /// The `--json` line: the runner's flat keys when a build ran, none of its cache's without one (build-cache
    /// rule 7), and `pack` either way.
    pub(crate) fn to_json(&self) -> Value {
        let mut v = match &self.build {
            Some(build) => build.to_json(),
            None => json!({"ok": true, "seconds": self.seconds}),
        };
        v["pack"] = serde_json::to_value(self.pack.to_link()).unwrap_or_default();
        v
    }
}

/// What one lookup ends in.
enum Looked {
    /// The pack's app runs on the device.
    Served(PackReport),
    Build(Todo),
}

/// What a lookup leaves to do: a build, and what to say and store of it.
struct Todo {
    why: Why,
    /// The key the build is recorded under; `None`: no record.
    key: Option<PackKey>,
    /// Whether another build of the key is worth waiting for: a plain miss.
    join: bool,
    /// Lines for the build's log.
    notes: Vec<String>,
    /// The product id of the held pack whose app crashed at launch on this run's hit: the build's product decides
    /// whether that pack stays (`keep.rs`).
    crashed: Option<String>,
}

/// Why a held pack's app is not running on the device: the reason, one sentence, a line for the log, and the pack's
/// product id when its app crashed at launch.
struct Unserved {
    reason: &'static str,
    said: String,
    note: Option<String>,
    crashed: Option<String>,
}

/// Runs the build `req` for `app` with its pack. Errors are the runner's (infrastructure); nothing of the pack is
/// one.
pub(crate) async fn run_packed(
    tools: &Tools<'_>,
    req: &BuildRequest,
    app: &str,
    env: &Env,
    cache: &BuildCache,
    wanted: &Wanted,
    echo: bool,
) -> io::Result<Outcome> {
    let t0 = Instant::now();
    let served = |pack| Outcome {
        pack,
        build: None,
        seconds: t0.elapsed().as_secs_f64(),
    };
    // A build the runner refuses is refused there, the same way: no pack answers it. With the arguments, what
    // the request asks beyond the native inputs (`request.rs`).
    let admitted = admit(req, cache)
        .map(|(agent, _)| {
            let xcconfig = agent.xcconfig_text(&[]);
            let asked = request::digest(req, xcconfig.as_deref(), &wanted.environment, &cache.home);
            (agent, asked)
        })
        .map_err(|((reason, why), _)| (reason.as_str(), why));
    let lane = match &admitted {
        Ok(admitted) => Lane::ready(tools, req, app, cache, env, wanted, admitted),
        Err(refused) => Err(refused.clone()),
    };
    let mut todo = match &lane {
        Err((reason, detail)) => Todo::off(reason, detail.clone()),
        Ok(lane) => match lane.look() {
            Looked::Served(pack) => return Ok(served(pack)),
            Looked::Build(todo) => todo,
        },
    };
    let lane = lane.ok();
    // A build: its kept tree first, then the key's flight, then the device (the lock order, `tree.rs`).
    let tree = tree::lock(&env.derived_data, wanted.tree_wait, echo)?;
    // Held until the product is on the device and then recorded (`keep.rs`): a second build of the key waits, then
    // finds the pack.
    let mut _flight = None;
    let key = todo.key.as_ref().map(PackKey::to_string);
    if let (Some(lane), Some(key), true) = (&lane, key, todo.join) {
        let waited;
        let locks = lane.packs.shared().join("locks");
        (_flight, waited) = join::enter(&locks, &key, wanted.join, echo);
        let mut joined = join::Joined::StillRan;
        if _flight.is_some() {
            // A build of the key may have ended while this waited: its pack is served now.
            match lane.look() {
                Looked::Served(pack) => return Ok(served(pack)),
                Looked::Build(again) => {
                    (joined, todo) = (join::Joined::after(&again.why), todo.then(again))
                }
            }
        }
        // The next waiter's lookup would miss as this one did: holding the key would make the lanes build in turn.
        if joined == join::Joined::Unservable {
            _flight = None;
        }
        todo.notes
            .extend(waited.map(|w| join::said(&key, w, joined)));
    }
    // Under the kept tree's lock and after the last lookup: what the tree's last build listed as rewritten during it
    // is hashed now, for this build's record to compare; the lookup's checkout root goes on.
    let looked = lane.as_ref().zip(todo.key.as_ref());
    let root = looked.and_then(|(lane, key)| lane.packs.before_build(key, &env.derived_data));
    // The record judges what changed after the restore question began (`changed::restored`), before its touch: a file
    // put back after the question read it and before xcodebuild started is then a change, never packed as built from
    // its bytes.
    let (held, checkout) = (Some(&tree), root.as_deref());
    let timing = times::prepare(&env.derived_data, admitted.as_ref().ok().map(|(a, _)| a));
    let build = run_holding(tools.xcodebuild, req, env, cache, echo, held, checkout).await?;
    timing.keep(&env.derived_data, &build);
    let mut notes = Notes {
        lines: std::mem::take(&mut todo.notes),
        log: env.derived_data.join(LOG),
        echo,
    };
    let (packed, device) = match (&lane, &todo.key, build.ok) {
        (_, _, false) => (Packed::Failed, None),
        (Some(lane), Some(_), true) if lane.envfile() => {
            let why = "react-native-config's envfile appeared during the build";
            (Packed::Not(why.into()), None)
        }
        (Some(lane), Some(key), true) => {
            let crashed = todo.crashed.as_deref();
            lane.keep(key, &build, (req, env), crashed, tree, &mut notes)
        }
        _ => (Packed::Unkeyed, None),
    };
    notes.flush();
    Ok(Outcome {
        pack: PackReport::Built {
            why: todo.why,
            key: todo.key.map(|k| k.to_string()).unwrap_or_default(),
            packed,
            device,
        },
        build: Some(build),
        seconds: t0.elapsed().as_secs_f64(),
    })
}

impl Todo {
    /// The second lookup's answer, under the flight, with what only the first could see: its lines for the log,
    /// and a corrupt pack's reason, since that lookup deleted the pack and the second finds none.
    fn then(self, mut again: Todo) -> Todo {
        if matches!(self.why, Why::Missed(Miss::PackCorrupt { .. })) {
            again.why = self.why;
        }
        again.notes.splice(..0, self.notes);
        again
    }

    /// A build with no key: nothing is looked up or recorded.
    fn off(reason: &str, detail: String) -> Todo {
        Todo {
            why: Why::Off {
                reason: reason.to_string(),
                detail,
            },
            key: None,
            join: false,
            notes: Vec::new(),
            crashed: None,
        }
    }
}

impl Lane<'_> {
    /// Whether react-native-config's envfile is there: it chose this build's environment, or may have.
    fn envfile(&self) -> bool {
        self.cache.envfile.as_deref().is_some_and(envfile::present)
    }

    /// One lookup: the pack's app running on the device, or the build left to do.
    fn look(&self) -> Looked {
        if self.envfile() {
            let why = "react-native-config's envfile is there, and an app's key does not hold it";
            return Looked::Build(Todo::off("envfile", why.into()));
        }
        let mut crashed = None;
        let (why, key, join, notes) = match self.packs.decide(&self.request()) {
            Decision::Hit { pack } => match self.serve(&pack) {
                Ok(started) => {
                    return Looked::Served(PackReport::Served {
                        key: pack.key.to_string(),
                        since: pack.from,
                        started,
                        last_edit: times::last_edit(self.kept_tree),
                    })
                }
                Err(not) => {
                    crashed = not.crashed;
                    let why = Why::NotStarted {
                        reason: not.reason,
                        said: not.said,
                    };
                    (why, Some(pack.key), false, not.note.into_iter().collect())
                }
            },
            Decision::Miss { key, miss, dropped } => (Why::Missed(miss), Some(key), true, dropped),
            Decision::Always { key } => {
                let why = Why::Off {
                    reason: "requested".into(),
                    detail: "--build always".into(),
                };
                (why, Some(key), false, Vec::new())
            }
            Decision::Off { reason, detail } => {
                return Looked::Build(Todo::off(reason.as_str(), detail))
            }
        };
        Looked::Build(Todo {
            why,
            key,
            join,
            notes,
            crashed,
        })
    }

    /// A held pack onto the device: its facts checked with no process, its bundle made only for an install. A pack
    /// that can never be served here (facts that do not read or do not pass, whose device is in the key) is
    /// forgotten, so the build that follows records afresh; one whose app crashes at launch stays for that build's
    /// product to judge (`keep.rs`).
    fn serve(&self, pack: &Pack) -> Result<Started, Unserved> {
        let checked = serde_json::from_str::<Product>(&pack.facts)
            .map_err(|e| format!("its facts do not read: {e}"))
            .and_then(|facts| {
                checks::check(&facts, &self.cache.xcode_build, self.runtime)
                    .map_err(|no| format!("it is not for this device ({})", no.as_str()))?;
                Ok(facts)
            });
        let (reason, said) = match checked {
            Err(why) => (INVALID, why),
            Ok(facts) => {
                let bundle = |into: &Path| self.packs.materialize(pack, into);
                let hashes = pack.hashes();
                match self.start(
                    (Some(&pack.product), Some(&hashes)),
                    &facts.bundle_id,
                    (&bundle, &|| {}),
                ) {
                    Ok(started) => return Ok(started),
                    Err((reason, not)) => (reason, not.why),
                }
            }
        };
        let (note, crashed) = match reason {
            INVALID => {
                let forgot = match self.packs.forget(&pack.key) {
                    Ok(()) => format!("the app pack {} was deleted: {said}", pack.key),
                    Err(e) => format!("the app pack {} was not deleted: {e}", pack.key),
                };
                (Some(forgot), None)
            }
            CRASHED => {
                let judged = format!(
                    "the app pack {}'s app crashed at launch on {}: it stays if the build below makes the same app \
                     and that runs",
                    pack.key,
                    self.udid.as_str()
                );
                (Some(judged), Some(pack.product.clone()))
            }
            _ => (None, None),
        };
        Err(Unserved {
            reason,
            said,
            note,
            crashed,
        })
    }

    /// `Devices::start`, every way it can fail a result: the reason, one line of why and the install that ran
    /// before the failure, if one did. `held` is `Devices::start_hashed`'s.
    fn start(
        &self,
        (product, hashes): (Option<&str>, Option<&Hashes>),
        bundle_id: &str,
        (bundle, held): (Bundle, &dyn Fn()),
    ) -> Result<Started, (&'static str, NotStarted)> {
        let one_line = |s: String| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let (reason, why, installed) = match self
            .devices
            .start_hashed(self.udid, product, hashes, bundle_id, bundle, held)
        {
            Ok(Ok(started)) => return Ok(started),
            Ok(Err(Failed::Busy)) => ("device_busy", "another build held the device".into(), None),
            Ok(Err(Failed::Install(why))) => ("install_failed", one_line(why), None),
            Ok(Err(Failed::Launch { why, installed })) => {
                ("launch_failed", one_line(why), installed)
            }
            Ok(Err(Failed::Crashed { pid, installed })) => {
                let why = format!("the app crashed at launch (pid {pid})");
                (CRASHED, why, installed)
            }
            Err(e) => {
                let why = format!("simctl or the device's record: {e}");
                ("device_error", why, None)
            }
        };
        Err((reason, NotStarted { why, installed }))
    }
}

#[cfg(test)]
mod tests;
