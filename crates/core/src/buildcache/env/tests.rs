//! The namespace `prepare` records: its digest of the templated table, and the lane line; the table of a Swift before
//! 6.4.

use super::super::*;
use super::MapPaths;
use std::fs;
use std::path::Path;

mod checkout;

const ROOT: &str = "/R";
/// The host's socket of Xcode 27B52's service (`socket_for`).
const SOCKET: &str = "/run/dvc/cas-27B52.sock";
/// The default app key of `https://github.com/draftvm/sample`: sha256("github.com/draftvm/sample"), from Python's
/// hashlib.
const APP: &str = "2f8813e433b6c185a1dc928fd52389a91a88d1c93ccd0e9621d0d938439c865e";

fn lane(lane: &str) -> BuildCache {
    BuildCache {
        root: ROOT.into(),
        lane: lane.into(),
        home: Path::new("/Users").join(lane),
        uid: 0,
        developer_dir: "/Applications/Xcode-27.2.0.app/Contents/Developer".into(),
        socket: SOCKET.into(),
        xcode_build: "27B52".into(),
        envfile: Some(Path::new(ROOT).join("envfile")),
        checkout: None,
    }
}

/// The namespace's digest: the cached table's lines with the lane's values in template form, hashed. Expected from
/// Python's hashlib over the lines written out by hand, which hold no default, the socket as
/// `/run/dvc/cas-<xcode build>.sock` and the maps ending in
/// `<derived>/SourcePackages=/^packages <checkout>=/^checkout`.
#[test]
fn the_env_digest_is_the_templated_table_and_the_same_for_every_lane() {
    let ns = lane("dv-p01").namespace(APP);
    assert_eq!((ns.app.as_str(), ns.xcode_build.as_str()), (APP, "27B52"));
    assert_eq!(
        ns.env_digest,
        "5002c7e4585a29f5c086625b2f3f21002a4de84099eac77d4d83566e7a7a63b1"
    );
    // another lane and another home: the same digest
    let other = BuildCache {
        home: "/Users/someone-else".into(),
        ..lane("dv-p07")
    };
    assert_eq!(other.namespace(APP).env_digest, ns.env_digest);
    // another app: the package folder's map names its build folder, and the digest its template
    assert_eq!(other.namespace("other-app").env_digest, ns.env_digest);
    // a setting that changes a key changes it: another socket path, another root's spm map
    for changed in [
        BuildCache {
            socket: "/tmp/other.sock".into(),
            ..lane("dv-p01")
        },
        BuildCache {
            root: "/S".into(),
            ..lane("dv-p01")
        },
    ] {
        assert_ne!(changed.namespace(APP).env_digest, ns.env_digest);
    }
    // Another Xcode build, on its own service's socket: the same digest, since the Xcode build is the namespace's own
    // part and each Xcode's service has its own socket (`socket_for`).
    let x = BuildCache {
        xcode_build: "27C10".into(),
        socket: socket_for(Path::new("/run/dvc"), "27C10"),
        ..lane("dv-p01")
    }
    .namespace(APP);
    assert_eq!(
        (x.xcode_build.as_str(), x.env_digest == ns.env_digest),
        ("27C10", true),
        "the Xcode build is its own part"
    );
}

/// Xcode's major version leads its build number: 26's Swift is 6.3 (issue 93917's abort), 27's is 6.4 (PR 90700's
/// fix); a build number with no leading digits counts as older.
#[test]
fn a_swift_before_6_4_is_an_xcode_build_below_27() {
    for (build, older) in [
        ("17F113", true),
        ("16F6", true),
        ("27A266a", false),
        ("27B52", false),
        ("28A1", false),
        ("F113", true),
        ("", true),
    ] {
        assert_eq!(super::swift_before_6_4(build), older, "{build:?}");
    }
}

/// On a Swift before 6.4 (Xcode 26.6's `17F113`) the one cell `SWIFT_ENABLE_PREFIX_MAPPING` is `NO`: the table is
/// Xcode 27's otherwise, row for row, its own Xcode build in its paths, so its namespace's digest is 27's table's with
/// that cell flipped, and differs from 27's by that cell alone.
#[test]
fn a_swift_before_6_4_leaves_its_sources_unmapped_and_nothing_else() {
    let new = lane("dv-p01");
    let old = BuildCache {
        xcode_build: "17F113".into(),
        socket: socket_for(Path::new("/run/dvc"), "17F113"),
        ..lane("dv-p01")
    };
    let rows = |c: &BuildCache| c.settings(Path::new(ROOT), Some(&c.socket), MapPaths::Template);
    let cell = |want: &str| ("SWIFT_ENABLE_PREFIX_MAPPING".to_string(), want.to_string());
    assert!(rows(&new).contains(&cell("YES")));
    let flipped = |c: &BuildCache| -> Vec<(String, String)> {
        let unmapped = |r| if r == cell("YES") { cell("NO") } else { r };
        rows(c).into_iter().map(unmapped).collect()
    };
    let in_its_paths = |(k, v): (String, String)| (k, v.replace("27B52", "17F113"));
    let want: Vec<_> = flipped(&new).into_iter().map(in_its_paths).collect();
    assert_eq!(rows(&old), want);
    let digest = old.namespace(APP).env_digest;
    assert_eq!(digest, new.digest(flipped(&new)));
    assert_ne!(digest, new.namespace(APP).env_digest);
    // clang's sources are mapped on that Xcode too, its package folder among them
    let packages = format!("/R/derived/dv-p01/{APP}/17F113/SourcePackages=/^packages");
    let env = old.env(APP, Some(&old.socket));
    assert!(env
        .settings
        .iter()
        .any(|(k, v)| k == "CLANG_OTHER_PREFIX_MAPPINGS" && v.contains(&packages)));
}

/// A default changes no key, so it enters no digest: the table's digest is the same with its default row, without it
/// and with the agent's value, so a default added re-keys no app's packs; a row that is no default moves it.
#[test]
fn a_default_enters_no_digest() {
    let c = lane("dv-p01");
    let rows = c.settings(Path::new(ROOT), Some(Path::new(SOCKET)), MapPaths::Template);
    let row = |k: &str, v: &str| (k.to_string(), v.to_string());
    let digest = c.digest(rows.clone());
    assert_eq!(digest, c.namespace(APP).env_digest);
    for (key, value, theirs) in [
        ("DEBUG_INFORMATION_FORMAT", "dwarf", "dwarf-with-dsym"),
        ("MODULE_CACHE_DIR", "/R/modules/dv-p01/27B52", "/elsewhere"),
    ] {
        let ours = row(key, value);
        assert!(rows.contains(&ours), "{rows:?}");
        let without: Vec<_> = rows.iter().filter(|r| **r != ours).cloned().collect();
        let with = |extra| without.iter().cloned().chain([extra]).collect();
        assert_eq!(c.digest(without.clone()), digest, "without {key}");
        assert_eq!(
            c.digest(with(row(key, theirs))),
            digest,
            "the agent's {key}"
        );
        assert_ne!(
            c.digest(with(row("ARCHS", "x86_64"))),
            digest,
            "a row that is no default"
        );
    }
}

/// A default: in every build, cached or not, and the agent's own value replaces it, named nowhere in `overridden`.
#[test]
fn the_module_cache_is_the_lanes_and_xcodes_beside_its_plugin_store() {
    let at = |c: &BuildCache, socket: Option<&str>| {
        let e = c.env(APP, socket.map(Path::new));
        let v = e.settings.iter().find(|(k, _)| k == "MODULE_CACHE_DIR");
        v.map(|(_, v)| v.clone()).unwrap_or_default()
    };
    let a = lane("dv-p01");
    assert_eq!(at(&a, Some(SOCKET)), "/R/modules/dv-p01/27B52");
    assert_eq!(at(&a, None), "/R/modules/dv-p01/27B52", "uncached");
    assert_eq!(at(&lane("dv-p02"), Some(SOCKET)), "/R/modules/dv-p02/27B52");
    let x = BuildCache {
        xcode_build: "27C10".into(),
        ..lane("dv-p01")
    };
    assert_eq!(at(&x, Some(SOCKET)), "/R/modules/dv-p01/27C10");
    let off = uncached(&a.env(APP, Some(Path::new(SOCKET))));
    assert!(off.settings.contains(&(
        "MODULE_CACHE_DIR".to_string(),
        "/R/modules/dv-p01/27B52".to_string()
    )));
    let agent = filter_agent_args(&["MODULE_CACHE_DIR=/mine".to_string()]);
    let ours = a.env(APP, Some(Path::new(SOCKET))).settings;
    let kept = yield_defaults(ours, &agent);
    assert!(
        !kept.iter().any(|(k, _)| k == "MODULE_CACHE_DIR"),
        "{kept:?}"
    );
    assert!(agent.overridden.is_empty(), "{:?}", agent.overridden);
    assert_eq!(agent.kept, ["MODULE_CACHE_DIR=/mine"]);
}

/// An app key that is no safe path segment costs a cold start, never a failed build: `prepare` gives the uncached settings, says why (`off (bad_app)`), and keeps
/// the build's DerivedData in a folder of its own under the lane, named by the key's sha256, so a `/` or a `..` never
/// climbs out of the cache root.
#[tokio::test]
async fn prepare_runs_a_bad_app_uncached_in_a_folder_of_its_own() {
    let root = crate::tests::temp("lane-bad-app");
    let _ = fs::remove_dir_all(&root);
    let c = BuildCache {
        root: root.clone(),
        uid: 501,
        socket: root.join("none.sock"),
        ..lane("dv-p01")
    };
    for app in ["github.com/o/x", "My App", "_unknown", "", ".."] {
        let e = c.prepare(app, CacheWanted::On).await.unwrap();
        assert_eq!(
            (e.socket.as_deref(), e.off),
            (None, Some(Reason::BadApp)),
            "{app:?}"
        );
        let canon = fs::canonicalize(&root).unwrap();
        let folder = e
            .derived_data
            .strip_prefix(canon.join("derived/dv-p01"))
            .unwrap_or_else(|_| panic!("{app:?}: {}", e.derived_data.display()));
        let parts: Vec<_> = folder
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        assert_eq!(parts.len(), 2, "{app:?}: {parts:?}");
        assert!(
            parts[0].len() == 64 && parts[0].bytes().all(|b| b.is_ascii_hexdigit()),
            "{app:?}: {parts:?}"
        );
        assert!(e.derived_data.is_dir());
    }
    assert_eq!(
        c.prepare("shop", CacheWanted::On).await.unwrap().off,
        None,
        "a good key"
    );
    // a bad key's text reaches no map: the package folder's map names the folder of its hash
    let direct = c.env("My App/x", Some(Path::new(SOCKET)));
    let packages = format!(
        "{}/SourcePackages=/^packages",
        direct.derived_data.display()
    );
    assert!(direct.settings.iter().any(|(k, v)| {
        k == "SWIFT_OTHER_PREFIX_MAPPINGS" && !v.contains("My App/x") && v.contains(&packages)
    }));
}
