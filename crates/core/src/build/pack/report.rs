//! What the app pack did for one build, as the agent reads it: the `pack:` line and `--json`'s `pack`, spelled as
//! `crate::wire::PackResult` spells it.

use crate::apppack::device::Started;
use crate::apppack::{Changed, Miss, Provenance};
use crate::wire::{PackResult, PackStatus};
use std::time::Duration;

/// Why a build ran where a pack might have been served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Why {
    /// The lookup's miss.
    Missed(Miss),
    /// A pack was held and its app is not running on the device: `reason` is `product_invalid`, `device_busy`,
    /// `install_failed`, `launch_failed`, `launch_crashed` or `device_error`.
    NotStarted { reason: &'static str, said: String },
    /// No lookup: no device, a build the runner refuses, an action that is no build, `--build always`
    /// (`requested`), or the lookup's own `off`.
    Off { reason: String, detail: String },
}

/// What became of the product of the build that ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Packed {
    /// The build did not pass, or was refused.
    Failed,
    /// Stored under the key: the next build of these inputs is a hit.
    Stored,
    /// Another build stored the key first, and its pack stays.
    Held,
    /// The held pack stays though an app crashed at launch: why.
    Kept(String),
    /// A key, and nothing stored: why.
    Not(String),
    /// No key (`Why::Off` without one): nothing to store under.
    Unkeyed,
}

/// Why a product is not running on the device, and how long its install took when one ran before the launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NotStarted {
    pub why: String,
    pub installed: Option<Duration>,
}

/// The app pack's part of one build's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PackReport {
    /// A hit: the pack's app runs on the device and no `xcodebuild` ran.
    Served {
        key: String,
        /// The digest of the native inputs in the key, which the fill behind the hit asks by; in no answer.
        native: String,
        since: Provenance,
        started: Started,
        /// How long this lane's last incremental build that compiled something took (`times::Prepared::keep`), the
        /// line's measure of what a native change costs here; none in a lane whose kept tree has had no such build
        /// yet: one that never built (a pack another lane recorded), or whose only builds were whole
        /// or compiled nothing.
        last_edit: Option<Duration>,
    },
    /// A build ran. `device` is `None` when nothing was put on a device.
    Built {
        why: Why,
        /// Empty when no key could be made.
        key: String,
        packed: Packed,
        device: Option<Result<Started, NotStarted>>,
    },
}

impl Why {
    fn status(&self) -> PackStatus {
        match self {
            Why::Missed(_) | Why::NotStarted { .. } => PackStatus::Miss,
            Why::Off { .. } => PackStatus::Off,
        }
    }

    fn reason(&self) -> &str {
        match self {
            Why::Missed(miss) => miss.as_str(),
            Why::NotStarted { reason, .. } => reason,
            Why::Off { reason, .. } => reason,
        }
    }

    fn changed(&self) -> &[String] {
        match self {
            Why::Missed(Miss::InputsChanged { changed, .. })
            | Why::Missed(Miss::LearnedChanged { changed, .. }) => &changed.names,
            _ => &[],
        }
    }
}

impl PackReport {
    /// `--json`'s `pack`.
    pub(crate) fn to_link(&self) -> PackResult {
        let (status, reason, key, changed, device) = match self {
            PackReport::Served { key, started, .. } => {
                (PackStatus::Hit, "", key, &[][..], Some(Ok(started)))
            }
            PackReport::Built {
                why, key, device, ..
            } => (
                why.status(),
                why.reason(),
                key,
                why.changed(),
                device.as_ref().map(Result::as_ref),
            ),
        };
        // `installed` says `simctl install` ran: not on a relaunch, and also when the launch after it failed, since
        // the device then holds the new product.
        let installed = device.and_then(|d| match d {
            Ok(started) => started.installed,
            Err(not) => not.installed,
        });
        let launched = device.and_then(Result::ok).map(|s| s.launched);
        PackResult {
            status,
            reason: reason.to_string(),
            key: key.clone(),
            from: None,
            changed: changed.to_vec(),
            installed: installed.is_some(),
            install_ms: installed.map_or(0, millis),
            launch_ms: launched.map_or(0, millis),
        }
    }
}

fn millis(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

/// The `pack:` line at `now_unix_ms`, printed before the `cache:` line: what was served or why a build ran, what
/// became of its product, and what is on the device.
pub(crate) fn pack_line(report: &PackReport, now_unix_ms: u64) -> String {
    let since = |p: &Provenance| {
        let age = age(now_unix_ms.saturating_sub(p.at_unix_ms));
        format!("lane {}'s build {age} ago", p.lane)
    };
    let (why, packed, device) = match report {
        PackReport::Served {
            since: p,
            started,
            last_edit,
            ..
        } => {
            let costs = last_edit.map_or(String::new(), |took| {
                format!(
                    ", about {:.0} s (this lane's last incremental build)",
                    took.as_secs_f64()
                )
            });
            return format!(
                "pack: hit, native inputs unchanged since {}; {}, no xcodebuild ran; a native change builds{costs}; \
                 --build always rebuilds",
                since(p),
                on_device(started)
            );
        }
        PackReport::Built {
            why,
            packed,
            device,
            ..
        } => (why, packed, device),
    };
    let head = match why {
        Why::Missed(Miss::NoPack) => "miss, no build of these native inputs is held".to_string(),
        Why::Missed(Miss::InputsChanged { changed, since: p }) => format!(
            "miss, native inputs changed since {}: {}",
            since(p),
            names(changed)
        ),
        Why::Missed(Miss::LearnedChanged { changed, since: p }) => format!(
            "miss, a file the build read outside the key changed since {}: {}",
            since(p),
            names(changed)
        ),
        Why::Missed(Miss::PackCorrupt { blob, since: p }) => format!(
            "miss, the pack of {} lost blob {blob} and was deleted",
            since(p)
        ),
        Why::NotStarted { said, .. } => format!("miss, the held pack was not used: {said}"),
        Why::Off { reason, detail } => format!("off ({reason}), {detail}"),
    };
    let built = match packed {
        Packed::Failed => "the build below did not pass, so nothing is packed".to_string(),
        Packed::Stored => "built below and packed for the next run".to_string(),
        Packed::Held => "built below; the pack another build stored first is kept".to_string(),
        Packed::Kept(why) => format!("built below; the held pack is kept: {why}"),
        Packed::Not(why) => format!("built below, not packed: {why}"),
        Packed::Unkeyed => "built below, not packed".to_string(),
    };
    let device = match device {
        Some(Ok(started)) => format!("; {}", on_device(started)),
        Some(Err(not)) => format!("; not started: {}", not.why),
        None => String::new(),
    };
    format!("pack: {head}; {built}{device}")
}

/// What `Devices::start` did, in seconds.
fn on_device(started: &Started) -> String {
    let launched = started.launched.as_secs_f64();
    match started.installed {
        Some(took) => format!(
            "installed {:.1} s, launched {launched:.1} s",
            took.as_secs_f64()
        ),
        None => format!("relaunched in {launched:.1} s, the app was already installed"),
    }
}

/// The inputs a miss names, and how many more it counted.
fn names(changed: &Changed) -> String {
    match changed.more {
        0 => changed.names.join(", "),
        more => format!("{} and {more} more", changed.names.join(", ")),
    }
}

/// An age in the largest unit that leaves a whole number: seconds under a minute, minutes under an hour, hours
/// under two days, then days.
fn age(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        3600..172_800 => format!("{} h", s / 3600),
        _ => format!("{} d", s / 86_400),
    }
}

#[cfg(test)]
mod tests;
