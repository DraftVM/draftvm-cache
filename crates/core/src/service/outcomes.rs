//! What builds told the service they did: counts in memory since the service
//! started. Each status and reason is one of a fixed list or `other`, so a member of the socket's group can skew a
//! count and never add a series.

use crate::rpc::counts::RecordRequest;
use std::collections::BTreeMap;

pub const CACHE_STATUSES: [&str; 4] = ["hit", "partial", "miss", "off"];
pub(super) const PACK_STATUSES: [&str; 5] = ["hit", "miss", "none", "replayed", "off"];
/// Any other counts as `other`.
pub(super) const PACK_REASONS: [&str; 23] = [
    "no_pack",
    "inputs_changed",
    "learned_changed",
    "pack_corrupt",
    "requested",
    "device",
    "no_recipe",
    "no_manifest",
    "fingerprint_incomplete",
    "audit_mismatch",
    "no_device",
    "not_a_build",
    "product_moved",
    "xcconfig_refused",
    "args_refused",
    "envfile_refused",
    "envfile",
    "product_invalid",
    "device_busy",
    "install_failed",
    "launch_failed",
    "launch_crashed",
    "device_error",
];
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcomes {
    /// Builds by their cache's status.
    pub builds: BTreeMap<&'static str, u64>,
    /// Pack lookups by status and reason (empty for a hit).
    pub packs: BTreeMap<(&'static str, &'static str), u64>,
}

impl Outcomes {
    pub fn record(&mut self, r: &RecordRequest) {
        let named = |list: &[&'static str], v: &str| match v {
            "" => None,
            v => Some(list.iter().copied().find(|k| *k == v).unwrap_or("other")),
        };
        if let Some(c) = named(&CACHE_STATUSES, &r.cache_status) {
            *self.builds.entry(c).or_default() += 1;
        }
        if let Some(p) = named(&PACK_STATUSES, &r.pack_status) {
            let reason = named(&PACK_REASONS, &r.pack_reason).unwrap_or("");
            *self.packs.entry((p, reason)).or_default() += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apppack::{Miss, PackOff};

    #[test]
    fn a_build_counts_its_cache_and_its_pack_with_the_reason_from_the_list() {
        let mut o = Outcomes::default();
        let built = |cache: &str, pack: &str, reason: &str| RecordRequest {
            cache_status: cache.into(),
            pack_status: pack.into(),
            pack_reason: reason.into(),
        };
        o.record(&built("hit", "miss", "inputs_changed"));
        o.record(&built("hit", "miss", "inputs_changed"));
        o.record(&built("", "hit", ""));
        o.record(&built("partial", "off", "a reason nobody wrote down"));
        o.record(&built("miss", "", ""));
        assert_eq!(
            o.builds,
            BTreeMap::from([("hit", 2), ("partial", 1), ("miss", 1)])
        );
        assert_eq!(
            o.packs,
            BTreeMap::from([
                (("miss", "inputs_changed"), 2),
                (("hit", ""), 1),
                (("off", "other"), 1)
            ])
        );
    }

    #[test]
    fn a_status_off_the_list_counts_as_other() {
        let mut o = Outcomes::default();
        let newer = RecordRequest {
            cache_status: "great".into(),
            pack_status: "HIT".into(),
            pack_reason: "a reason of tomorrow".into(),
        };
        o.record(&newer);
        assert_eq!(o.builds, BTreeMap::from([("other", 1)]));
        assert_eq!(o.packs, BTreeMap::from([(("other", "other"), 1)]));
    }

    /// A pack's status as the client tells it (`client::pack_status_name`) is one the service takes; the match fails to
    /// compile when `PackStatus` gains a variant this list lacks.
    #[test]
    fn every_pack_status_is_on_the_list() {
        use crate::wire::PackStatus;
        for s in [
            PackStatus::Hit,
            PackStatus::Miss,
            PackStatus::None,
            PackStatus::Replayed,
            PackStatus::Off,
        ] {
            match s {
                PackStatus::Hit
                | PackStatus::Miss
                | PackStatus::None
                | PackStatus::Replayed
                | PackStatus::Off => {}
            }
            let name = crate::client::pack_status_name(s);
            assert!(PACK_STATUSES.contains(&name), "{name}");
            assert_eq!(
                serde_json::to_value(s).unwrap(),
                name,
                "PackResult spells it otherwise"
            );
        }
    }

    /// A build's status as the client tells it (`Status::name`) is one the service takes.
    #[test]
    fn every_build_status_is_on_the_list() {
        use crate::buildcache::{Reason, Status};
        let off = Status::Off {
            reason: Reason::ServiceDown,
        };
        for s in [Status::Hit, Status::Partial, Status::Miss, off] {
            assert!(CACHE_STATUSES.contains(&s.name()), "{}", s.name());
        }
    }

    /// A new reason in the pack's own enums is a new entry here, or it would count as `other`.
    #[test]
    fn every_reason_the_pack_writes_is_on_the_list() {
        let changed = || crate::apppack::Changed {
            names: vec![],
            more: 0,
        };
        let since = || crate::apppack::Provenance {
            lane: String::new(),
            at_unix_ms: 0,
        };
        let misses = [
            Miss::NoPack,
            Miss::InputsChanged {
                changed: changed(),
                since: since(),
            },
            Miss::LearnedChanged {
                changed: changed(),
                since: since(),
            },
            Miss::PackCorrupt {
                blob: String::new(),
                since: since(),
            },
        ];
        for m in &misses {
            // Fails to compile when `Miss` gains a variant the list above lacks.
            match m {
                Miss::NoPack
                | Miss::InputsChanged { .. }
                | Miss::LearnedChanged { .. }
                | Miss::PackCorrupt { .. } => {}
            }
            assert!(PACK_REASONS.contains(&m.as_str()), "{}", m.as_str());
        }
        for off in [PackOff::Device, PackOff::NoRecipe, PackOff::NoManifest] {
            match off {
                PackOff::Device | PackOff::NoRecipe | PackOff::NoManifest => {}
            }
            assert!(PACK_REASONS.contains(&off.as_str()), "{}", off.as_str());
        }
        use crate::buildcache::Reason;
        for refused in [
            Reason::XcconfigRefused,
            Reason::ArgsRefused,
            Reason::EnvfileRefused,
        ] {
            assert!(
                PACK_REASONS.contains(&refused.as_str()),
                "{}",
                refused.as_str()
            );
        }
    }
}
