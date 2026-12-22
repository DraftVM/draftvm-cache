//! The app pack's part of `build --json`: what the lookup did, and the build it points at.

use serde::{Deserialize, Serialize};

/// What the app pack lookup before `xcodebuild` did. `Off`'s reason is one of `requested`, `device`, `fingerprint_incomplete`, `audit_mismatch`,
/// `no_recipe`.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum PackStatus {
    Hit,
    Miss,
    None,
    Replayed,
    Off,
}

/// The build a pack result points at.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PackFrom {
    pub(crate) build_id: String,
    pub(crate) lane: String,
    /// RFC 3339.
    pub(crate) at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) commit: String,
}

/// The app pack's part of a build's result.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PackResult {
    pub(crate) status: PackStatus,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) reason: String,
    /// Always written, empty only with `Off` when no key could be made.
    pub(crate) key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) from: Option<PackFrom>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) changed: Vec<String>,
    pub(crate) installed: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) install_ms: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) launch_ms: i64,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}
