//! `BuildCache::env`'s table, the app key, `Status` from counts, and `prepare` with and without a service.

use super::*;

const ROOT: &str = "/R";
const SOCKET: &str = "/run/dvc/cas-27B52.sock";
const DEV: &str = "/Applications/Xcode-27.2.0.app/Contents/Developer";
/// The default app key of `https://github.com/draftvm/sample`: sha256("github.com/draftvm/sample"), from Python's
/// hashlib.
pub(super) const REPO: &str = "2f8813e433b6c185a1dc928fd52389a91a88d1c93ccd0e9621d0d938439c865e";
const APP: &str = REPO;

fn lane(lane: &str) -> BuildCache {
    BuildCache {
        root: ROOT.into(),
        lane: lane.into(),
        home: Path::new("/Users").join(lane),
        uid: 0,
        developer_dir: DEV.into(),
        socket: SOCKET.into(),
        xcode_build: "27B52".into(),
        envfile: Some(Path::new(ROOT).join("envfile").into()),
        checkout: None,
    }
}

fn env_for(name: &str, socket: Option<&str>) -> Env {
    lane(name).env(APP, socket.map(Path::new))
}

fn strings(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(k, x)| (k.to_string(), x.to_string()))
        .collect()
}

#[test]
fn the_env_is_the_table_in_order() {
    let e = env_for("dv-p01", Some(SOCKET));
    let maps = format!(
        "$(OBJROOT)=/^intermediates $(BUILD_DIR)=/^products /Users/dv-p01=/^home /R/spm/dv-p01=/^spm /R/derived/dv-p01/{REPO}/27B52/SourcePackages=/^packages"
    );
    assert_eq!(
        e.settings,
        strings(&[
            ("COMPILATION_CACHE_ENABLE_CACHING", "YES"),
            ("COMPILATION_CACHE_ENABLE_PLUGIN", "YES"),
            ("COMPILATION_CACHE_REMOTE_SERVICE_PATH", SOCKET),
            ("COMPILATION_CACHE_CAS_PATH", "/R/plugin/dv-p01/27B52"),
            ("SWIFT_ENABLE_PREFIX_MAPPING", "YES"),
            ("CLANG_ENABLE_PREFIX_MAPPING", "YES"),
            ("SWIFT_ENABLE_PROJECT_PREFIX_MAPPING", "YES"),
            ("CLANG_ENABLE_PROJECT_PREFIX_MAPPING", "YES"),
            ("SWIFT_OTHER_PREFIX_MAPPINGS", &maps),
            ("CLANG_OTHER_PREFIX_MAPPINGS", &maps),
            ("OTHER_SWIFT_FLAGS", "$(inherited) -driver-batch-count 8"),
            ("ONLY_ACTIVE_ARCH", "YES"),
            ("ARCHS", "arm64"),
            ("COMPILER_INDEX_STORE_ENABLE", "NO"),
            ("CODE_SIGN_IDENTITY", "-"),
            ("DEBUG_INFORMATION_FORMAT", "dwarf"),
            ("MODULE_CACHE_DIR", "/R/modules/dv-p01/27B52"),
        ])
    );
    let kept = format!("/R/derived/dv-p01/{REPO}/27B52");
    assert_eq!(e.derived_data, PathBuf::from(&kept));
    assert_eq!(e.socket, Some(PathBuf::from(SOCKET)));
    assert_eq!(
        e.args,
        [
            "-derivedDataPath",
            &kept,
            "-packageCachePath",
            "/R/spm/dv-p01",
            "-onlyUsePackageVersionsFromResolvedFile",
            "-disableAutomaticPackageResolution",
            "-showBuildTimingSummary",
        ]
    );
    assert_eq!(
        e.vars,
        strings(&[
            ("DEVELOPER_DIR", DEV),
            ("DRAFTVM_CACHE_DIR", &format!("/R/repo/dv-p01/{REPO}")),
            ("CP_HOME_DIR", &format!("/R/repo/dv-p01/{REPO}/cocoapods")),
        ])
    );
}

/// The settings that change no key stay without the cache, the dSYM's and the module cache's too: an uncached build
/// is the cached one without the cache, never a dSYM step more nor a module cache of its own.
#[test]
fn without_a_socket_only_the_settings_that_change_no_key_remain() {
    let always = [
        ("ONLY_ACTIVE_ARCH", "YES"),
        ("ARCHS", "arm64"),
        ("COMPILER_INDEX_STORE_ENABLE", "NO"),
        ("CODE_SIGN_IDENTITY", "-"),
        ("DEBUG_INFORMATION_FORMAT", "dwarf"),
        ("MODULE_CACHE_DIR", "/R/modules/dv-p01/27B52"),
    ];
    let e = env_for("dv-p01", None);
    assert_eq!(e.settings, strings(&always));
    assert_eq!(e.socket, None);
    // Uncached means uncached: a project may turn caching on in its own settings, so the rebuild and `--cache off`
    // turn it off on the command line, which wins.
    let off = uncached(&env_for("dv-p01", Some(SOCKET)));
    assert_eq!(
        off.settings,
        strings(&[&[("COMPILATION_CACHE_ENABLE_CACHING", "NO")][..], &always].concat())
    );
    assert_eq!(
        off,
        Env {
            settings: off.settings.clone(),
            ..e
        }
    );
}

#[test]
fn the_root_and_the_home_are_canonical_in_every_path() {
    let d = crate::tests::temp("canon");
    let _ = std::fs::remove_dir_all(&d);
    for real in ["real-root", "real-home"] {
        std::fs::create_dir_all(d.join(real)).unwrap();
    }
    std::os::unix::fs::symlink(d.join("real-root"), d.join("root")).unwrap();
    std::os::unix::fs::symlink(d.join("real-home"), d.join("home")).unwrap();
    let real = std::fs::canonicalize(&d).unwrap();
    let c = BuildCache {
        root: d.join("root"),
        home: d.join("home"),
        ..lane("dv-p01")
    };
    let e = c.env(APP, Some(Path::new(SOCKET)));
    let (root, home) = (real.join("real-root"), real.join("real-home"));
    let pkgs = root.join(format!("derived/dv-p01/{REPO}/27B52/SourcePackages"));
    let value = |k: &str| e.settings.iter().find(|(x, _)| x == k).unwrap().1.clone();
    assert_eq!(
        value("COMPILATION_CACHE_CAS_PATH"),
        root.join("plugin/dv-p01/27B52").display().to_string()
    );
    let want_maps = format!(
        "$(OBJROOT)=/^intermediates $(BUILD_DIR)=/^products {}=/^home {}=/^spm {}=/^packages",
        home.display(),
        root.join("spm/dv-p01").display(),
        pkgs.display()
    );
    assert_eq!(value("SWIFT_OTHER_PREFIX_MAPPINGS"), want_maps);
    assert_eq!(value("CLANG_OTHER_PREFIX_MAPPINGS"), want_maps);
    assert_eq!(
        e.derived_data,
        root.join(format!("derived/dv-p01/{REPO}/27B52"))
    );
    assert_eq!(c.plugin_store(), root.join("plugin/dv-p01/27B52"));
    assert_eq!(c.module_cache(), root.join("modules/dv-p01/27B52"));
    let under = |path: &str| root.join(path).display().to_string();
    assert!(e.args.contains(&under("spm/dv-p01")));
    assert_eq!(e.vars[1].1, under(&format!("repo/dv-p01/{REPO}")));
}

fn counts(started: u64, hits: u64, misses: u64) -> Option<Counts> {
    Some(Counts {
        hits,
        misses,
        started_unix_ms: started,
        ..Counts::default()
    })
}

/// A passing build's report.
fn report_of(
    before: Option<Counts>,
    after: Option<Counts>,
    socket: Option<&str>,
    uncached: Option<Reason>,
) -> CacheReport {
    report(before, after, &env_for("dv-p01", socket), uncached, true)
}

/// `miss` with no hits, `hit` with no misses among cacheable jobs, `partial` otherwise.
#[test]
fn status_comes_from_the_counts_of_this_build() {
    let r = report_of(counts(1, 10, 4), counts(1, 13, 4), Some(SOCKET), None);
    assert_eq!(
        r,
        CacheReport {
            status: Status::Hit,
            hits: 3,
            misses: 0,
        }
    );
    let r = report_of(counts(1, 10, 4), counts(1, 12, 9), Some(SOCKET), None);
    assert_eq!(
        r,
        CacheReport {
            status: Status::Partial,
            hits: 2,
            misses: 5,
        }
    );
    let r = report_of(counts(1, 10, 4), counts(1, 10, 6), Some(SOCKET), None);
    assert_eq!((r.status, r.hits, r.misses), (Status::Miss, 0, 2));
    let r = report_of(counts(1, 10, 4), counts(1, 10, 4), Some(SOCKET), None);
    assert_eq!(
        (r.status, r.hits, r.misses),
        (Status::Hit, 0, 0),
        "a no-op build has no misses among its cacheable jobs: a hit"
    );
}

/// A failed build with counts takes its status from them, and a reason the build ran uncached for, or unread counts,
/// stays its own.
#[test]
fn a_failed_build_that_counted_nothing_is_never_a_hit() {
    let env = env_for("dv-p01", Some(SOCKET));
    let failed = |before, after| report(before, after, &env, None, false).status;
    let off = |reason| Status::Off { reason };
    let r = report(counts(1, 10, 4), counts(1, 10, 4), &env, None, false);
    assert_eq!(
        (r.status, r.hits, r.misses),
        (off(Reason::BuildFailed), 0, 0)
    );
    assert_eq!(failed(counts(1, 10, 4), counts(1, 13, 4)), Status::Hit);
    assert_eq!(failed(counts(1, 10, 4), counts(1, 10, 6)), Status::Miss);
    assert_eq!(failed(counts(1, 10, 4), counts(1, 12, 6)), Status::Partial);
    assert_eq!(
        failed(counts(1, 10, 4), None),
        off(Reason::CountsUnavailable)
    );
    let down = report(
        counts(1, 0, 0),
        counts(1, 0, 0),
        &uncached(&env),
        None,
        false,
    );
    assert_eq!(down.status, off(Reason::ServiceDown));
    let cas = report(None, None, &env, Some(Reason::CasError), false);
    assert_eq!(cas.status, off(Reason::CasError));
}

#[test]
fn a_restart_mid_build_counts_from_the_restart() {
    let r = report_of(counts(1, 100, 50), counts(2, 3, 1), Some(SOCKET), None);
    assert_eq!((r.status, r.hits, r.misses), (Status::Partial, 3, 1));
}

#[test]
fn unread_counts_are_off_and_never_a_hit() {
    let off = Status::Off {
        reason: Reason::CountsUnavailable,
    };
    for (before, after) in [
        (None, counts(1, 5, 0)),
        (counts(1, 0, 0), None),
        (None, None),
    ] {
        let said = format!("{before:?} {after:?}");
        let r = report_of(before, after, Some(SOCKET), None);
        assert_eq!((r.status, r.hits, r.misses), (off, 0, 0), "{said}");
    }
}

#[test]
fn uncached_builds_are_off_with_their_reason() {
    let r = report_of(counts(1, 0, 0), counts(1, 5, 0), None, None);
    assert_eq!(
        r.status,
        Status::Off {
            reason: Reason::ServiceDown
        }
    );
    let r = report_of(
        counts(1, 0, 0),
        counts(1, 5, 0),
        Some(SOCKET),
        Some(Reason::CasError),
    );
    assert_eq!(
        r.status,
        Status::Off {
            reason: Reason::CasError
        }
    );
    let r = report_of(None, None, None, Some(Reason::CacheOffRequested));
    assert_eq!(
        r.status,
        Status::Off {
            reason: Reason::CacheOffRequested
        }
    );
}

#[test]
fn statuses_and_reasons_read_as_the_result_line_spells_them() {
    let labels: Vec<String> = [
        Status::Hit,
        Status::Partial,
        Status::Miss,
        Status::Off {
            reason: Reason::ServiceDown,
        },
        Status::Off {
            reason: Reason::CacheOffRequested,
        },
        Status::Off {
            reason: Reason::CasError,
        },
        Status::Off {
            reason: Reason::MissingObject,
        },
        Status::Off {
            reason: Reason::CachePoisoned,
        },
        Status::Off {
            reason: Reason::BuildSystemCrashed,
        },
        Status::Off {
            reason: Reason::CompilerCrashed,
        },
        Status::Off {
            reason: Reason::CountsUnavailable,
        },
    ]
    .iter()
    .map(Status::label)
    .collect();
    assert_eq!(
        labels,
        [
            "hit",
            "partial",
            "miss",
            "off (service_down)",
            "off (cache_off_requested)",
            "off (cas_error)",
            "off (missing_object)",
            "off (cache_poisoned)",
            "off (build_system_crashed)",
            "off (compiler_crashed)",
            "off (counts_unavailable)",
        ]
    );
}

#[test]
fn this_uid_owns_the_files_this_process_makes() {
    use std::os::unix::fs::MetadataExt;
    let f = crate::tests::temp("uid");
    std::fs::write(&f, b"").unwrap();
    assert_eq!(this_uid(), std::fs::metadata(&f).unwrap().uid());
}

#[test]
fn the_health_key_is_draftvm_health_then_zeros() {
    let mut k = b"draftvm-health".to_vec();
    k.resize(65, 0);
    assert_eq!(crate::client::HEALTH_KEY.to_vec(), k);
}

/// One service per Xcode build, each on its own socket, named by the build as the plist templates name it.
#[test]
fn each_xcode_build_has_its_own_socket() {
    assert_eq!(
        socket_for(Path::new("/run/dvc"), "27B52"),
        Path::new(SOCKET)
    );
    assert_eq!(
        socket_for(Path::new("/Users/me/.draftvm"), "27C10"),
        Path::new("/Users/me/.draftvm/cas-27C10.sock")
    );
}
