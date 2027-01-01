//! The settings the build owns, read from `env`'s table rather than spelled a third time: a row that changes a key
//! and that the filter does not own would let an agent override it unnamed.

use super::*;
use crate::buildcache::BuildCache;
use std::path::Path;

/// Every setting the cached `env` carries is removed from the agent's arguments and named in `overridden`, but the
/// defaults, which are the agent's when it sets one (`yield_defaults`), and `OTHER_SWIFT_FLAGS`, which is merged.
#[test]
fn every_setting_the_cached_env_carries_is_removed_and_named_by_the_filter() {
    let c = BuildCache {
        root: "/R".into(),
        lane: "dv-p01".into(),
        home: "/Users/dv-p01".into(),
        uid: 0,
        developer_dir: "/Dev".into(),
        socket: "/s.sock".into(),
        xcode_build: "27B52".into(),
        envfile: Some(std::path::PathBuf::from("/R/envfile").into()),
        checkout: None,
    };
    let settings = c.env("app", Some(Path::new("/s.sock"))).settings;
    let owned: Vec<&str> = settings
        .iter()
        .map(|(k, _)| k.as_str())
        .filter(|k| !is_default(k) && *k != SWIFT_FLAGS)
        .collect();
    assert!(
        owned.contains(&"COMPILATION_CACHE_REMOTE_SERVICE_PATH") && owned.contains(&"ARCHS"),
        "the cache's rows and ALWAYS' both reach the loop: {owned:?}"
    );
    for k in owned {
        let a = filter_agent_args(&[format!("{k}=agent")]);
        assert_eq!(
            (a.kept, a.overridden),
            (Vec::<String>::new(), vec![k.to_string()]),
            "{k}"
        );
    }
}
