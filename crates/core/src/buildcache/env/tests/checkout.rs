use super::*;
use std::fs;
use std::path::{Path, PathBuf};

/// A checkout the maps cannot carry builds as before, with the same namespace.
#[test]
fn a_checkout_gets_its_own_map_and_moves_no_namespace() {
    let maps = |c: &BuildCache| {
        let e = c.env(APP, Some(Path::new(SOCKET)));
        let value = |k: &str| {
            e.settings
                .iter()
                .find(|(x, _)| x == k)
                .map(|(_, v)| v.clone())
        };
        let swift = value("SWIFT_OTHER_PREFIX_MAPPINGS");
        assert_eq!(swift, value("CLANG_OTHER_PREFIX_MAPPINGS"));
        swift.unwrap_or_default()
    };
    let at = |name: &str, checkout: Option<&str>| BuildCache {
        checkout: checkout.map(PathBuf::from),
        ..lane(name)
    };
    let before = format!(
        "$(OBJROOT)=/^intermediates $(BUILD_DIR)=/^products /Users/dv-p01=/^home /R/spm/dv-p01=/^spm \
         /R/derived/dv-p01/{APP}/27B52/SourcePackages=/^packages"
    );
    assert_eq!(maps(&at("dv-p01", None)), before);
    for checkout in [
        "/Users/dv-p01/src/shop",
        "/Users/dv-p01/a/b/shop-2",
        "/Volumes/work/shop",
    ] {
        let want = format!("{before} {checkout}=/^checkout");
        assert_eq!(maps(&at("dv-p01", Some(checkout))), want);
    }
    for unmapped in [
        "/Users/dv-p01",
        "/Users",
        "/",
        "src/shop",
        "/Users/dv-p01/my shop",
        "/Users/dv-p01/a\tb",
        "/Users/dv-p01/\"q",
        "/Users/dv-p01/it's",
        "/Users/dv-p01/a\\b",
        "/Users/dv-p01/$(HOME)",
        "/Users/dv-p01/a=b",
    ] {
        assert_eq!(maps(&at("dv-p01", Some(unmapped))), before, "{unmapped:?}");
        let notes = at("dv-p01", Some(unmapped))
            .env(APP, Some(Path::new(SOCKET)))
            .notes;
        assert!(
            notes.len() == 1 && notes[0].contains("is not mapped (it "),
            "{unmapped:?}: {notes:?}"
        );
    }
    let why = |c: &str| {
        at("dv-p01", Some(c))
            .env(APP, Some(Path::new(SOCKET)))
            .notes
            .join("")
    };
    assert!(
        why("/Users/dv-p01/a=b").contains("it holds '='"),
        "{}",
        why("/Users/dv-p01/a=b")
    );
    assert!(why("src/shop").contains("it is relative"));
    assert!(why("/Users").contains("it holds the home"));
    // A mapped checkout, no checkout and an uncached build say nothing.
    for (c, socket) in [
        (Some("/Users/dv-p01/src/shop"), Some(Path::new(SOCKET))),
        (None, Some(Path::new(SOCKET))),
        (Some("/Users/dv-p01/my shop"), None),
    ] {
        assert_eq!(
            at("dv-p01", c).env(APP, socket).notes,
            Vec::<String>::new(),
            "{c:?}"
        );
    }
    let d = crate::tests::temp("canon-checkout");
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("real")).unwrap();
    std::os::unix::fs::symlink(d.join("real"), d.join("link")).unwrap();
    let link = d.join("link").display().to_string();
    let real = fs::canonicalize(d.join("real")).unwrap();
    let want = format!("{before} {}=/^checkout", real.display());
    assert_eq!(maps(&at("dv-p01", Some(&link))), want);
    let ns = lane("dv-p01").namespace(APP).env_digest;
    for c in [
        at("dv-p01", Some("/Users/dv-p01/src/shop")),
        at("dv-p07", Some("/Users/dv-p07/elsewhere/shop")),
        at("dv-p01", Some("/Users/dv-p01/my shop")),
    ] {
        assert_eq!(c.namespace(APP).env_digest, ns, "{:?}", c.checkout);
    }
}

#[test]
fn the_checkout_s_map_is_templated_for_the_crash_memory() {
    let settings = |checkout: Option<&str>| {
        BuildCache {
            checkout: checkout.map(PathBuf::from),
            ..lane("dv-p01")
        }
        .env(APP, Some(Path::new(SOCKET)))
        .settings
    };
    let (one, two) = (
        settings(Some("/Users/dv-p01/src/shop")),
        settings(Some("/Volumes/work/shop-2")),
    );
    assert_ne!(one, two);
    let templated = super::checkout_templated(&one);
    assert_eq!(templated, super::checkout_templated(&two));
    let value = |rows: &[(String, String)], k: &str| {
        rows.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone())
    };
    assert_eq!(
        value(&templated, "CLANG_OTHER_PREFIX_MAPPINGS"),
        Some(format!(
            "$(OBJROOT)=/^intermediates $(BUILD_DIR)=/^products /Users/dv-p01=/^home /R/spm/dv-p01=/^spm \
             /R/derived/dv-p01/{APP}/27B52/SourcePackages=/^packages <checkout>=/^checkout"
        ))
    );
    let none = settings(None);
    assert_eq!(super::checkout_templated(&none), none);
    for (k, v) in &one {
        if !v.contains("=/^checkout") {
            assert_eq!(value(&templated, k).as_ref(), Some(v), "{k}");
        }
    }
}

#[test]
fn only_the_two_map_settings_are_templated() {
    let row = |k: &str, v: &str| (k.to_string(), v.to_string());
    let rows = vec![
        row("CLANG_OTHER_PREFIX_MAPPINGS", "/Volumes/w/shop=/^checkout"),
        row(
            "OTHER_CFLAGS",
            "-fdebug-prefix-map=/Volumes/w/shop=/^checkout",
        ),
    ];
    let templated = super::checkout_templated(&rows);
    assert_eq!(
        templated[0],
        row("CLANG_OTHER_PREFIX_MAPPINGS", "<checkout>=/^checkout")
    );
    assert_eq!(templated[1], rows[1]);
}
