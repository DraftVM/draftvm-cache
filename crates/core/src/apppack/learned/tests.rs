mod bounds;
mod normal;
mod query;

use super::*;
use crate::apppack::testrepo::build_db;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

/// `learn` with nothing taken before the build: what it kept, or why not.
pub(super) fn learn(
    roots: &Roots,
    named: &BTreeSet<&str>,
    started: SystemTime,
    folders: Option<&Folders>,
) -> Result<Learnt, String> {
    let rewritten = Rewritten::default();
    let before = Before {
        folders,
        rewritten: &rewritten,
    };
    super::learn(roots, named, (started, &before), &mut Seen::none()).0
}

pub(super) fn roots<'a>(ws: &'a Path, cache: &'a Path, derived: &'a Path) -> Roots<'a> {
    Roots {
        workspace: ws,
        cache_root: cache,
        derived_data: derived,
        developer_dir: Path::new("/Applications/Xcode-27.2.0.app/Contents/Developer"),
    }
}

#[test]
fn the_filter_keeps_only_files_a_build_read_that_no_rule_names() {
    let (ws, cache, derived) = (
        Path::new("/w/app"),
        Path::new("/cache"),
        Path::new("/cache/derived/l/r/27B52"),
    );
    let roots = roots(ws, cache, derived);
    let named = BTreeSet::from(["ios/App/AppDelegate.swift", "package-lock.json"]);
    let ws_kept = |p: &str| Some(Kept::Workspace(p.to_string()));
    let outside = |p: &str| Some(Kept::Outside(p.to_string()));
    let installed = |p: &str| Some(Kept::Installed(p.to_string()));
    for (node, want) in [
        // Under the workspace: learned unless the recipe names it or a setup step generated it.
        (
            "/w/app/shared/Base.xcconfig",
            ws_kept("shared/Base.xcconfig"),
        ),
        (
            "/w/app/local-pods/Kit/Sources/Kit.swift/",
            ws_kept("local-pods/Kit/Sources/Kit.swift"),
        ),
        ("/w/app/ios/App/AppDelegate.swift", None),
        ("/w/app/package-lock.json", None),
        ("/w/app/ios/Pods/Foo/a.h", installed("ios/Pods/Foo/a.h")),
        (
            "/w/app/node_modules/react-native/b.h",
            installed("node_modules/react-native/b.h"),
        ),
        (
            "/w/app/node_modules/x/node_modules/y/c.h/",
            installed("node_modules/x/node_modules/y/c.h"),
        ),
        ("/w/app/packages/x/build/generated/y.h", None),
        ("/w/app/ios/DerivedData/x.o", None),
        ("/w/app/Podsy/a.h", ws_kept("Podsy/a.h")),
        (
            "/w/app/build/generatedness/a.h",
            ws_kept("build/generatedness/a.h"),
        ),
        ("/w/app/Pods", ws_kept("Pods")),
        ("/w/app", None),
        ("/w/app/", None),
        // Outside it: learned unless it is the toolchain's or another build's output.
        (
            "/opt/homebrew/bin/ccache",
            outside("/opt/homebrew/bin/ccache"),
        ),
        ("/w/application/x.h", outside("/w/application/x.h")),
        // The directory-form node of a file outside the checkout names that file: kept as it is, it names nothing.
        (
            "/opt/homebrew/bin/ccache/",
            outside("/opt/homebrew/bin/ccache"),
        ),
        (
            "/Applications/Xcode-27.2.0.app/Contents/Developer/usr/include/x.h",
            None,
        ),
        (
            "/Applications/Xcode-27.2.0.app/Contents/x.h",
            outside("/Applications/Xcode-27.2.0.app/Contents/x.h"),
        ),
        ("/cache/derived/l/r/27B52/Build/x.o", None),
        ("/cache/plugin/l/27B52/x", None),
        ("/cache/spm/checkouts/x/Package.swift", None),
        ("/cachet/x", outside("/cachet/x")),
        (
            "/Users/u/dd/lane-a/Build/Products/Debug-iphonesimulator/R.framework/Headers/R.h",
            None,
        ),
        (
            "/Users/u/dd/lane-a/Build/Intermediates.noindex/x.hmap",
            None,
        ),
        (
            "/var/folders/ab/cd/C/com.apple.DeveloperTools/27.2/x.pcm",
            None,
        ),
        (
            "/private/var/folders/ab/cd/C/com.apple.DeveloperTools/27.2/x.pcm",
            None,
        ),
        (
            "/var/folders/ab/cd/T/x.txt",
            outside("/var/folders/ab/cd/T/x.txt"),
        ),
        (
            "/elsewhere/C/com.apple.DeveloperTools/x",
            outside("/elsewhere/C/com.apple.DeveloperTools/x"),
        ),
        // A prefix-mapped root, and a row that is no absolute path.
        ("/^home/app/x.h", None),
        ("relative/x.h", None),
    ] {
        assert_eq!(keep(node, &roots, &named), want, "{node}");
    }
}

#[test]
fn a_build_database_is_read_through_sqlite3_and_each_kept_file_hashed() {
    let top = crate::tests::temp("learned-read").canonicalize_or_make();
    let (ws, cache, tools) = (top.join("ws"), top.join("cache"), top.join("tools"));
    let derived = cache.join("derived/l/r/27B52");
    for (file, body) in [
        (ws.join("shared/Base.xcconfig"), "A = 1\n"),
        (ws.join("ios/App.swift"), "s"),
        (ws.join("shared/lower.cfg"), "l"),
        (tools.join("ccache"), "bin"),
    ] {
        fs::create_dir_all(file.parent().expect("a parent")).expect("the folder");
        fs::write(file, body).expect("the file");
    }
    fs::create_dir_all(ws.join("shared/folder")).expect("a folder node");
    let node = |p: PathBuf| format!("N{}", p.display());
    build_db(
        &derived,
        &[
            node(ws.join("shared/Base.xcconfig")),
            format!("{}/", node(ws.join("shared/Base.xcconfig"))), // the directory-form node of the same file
            node(ws.join("ios/App.swift")),                        // named by the recipe
            node(ws.join("shared/gone.h")),                        // names no file
            node(ws.join("shared/folder")),                        // a folder
            node(tools.join("ccache")),
            node(derived.join("Build/x.o")),
            "N<target-App-start>".to_string(),
            format!("n{}", ws.join("shared/lower.cfg").display()), // a lowercase kind is no file node
            "CP0:::CreateBuildDirectory /x".to_string(),
            format!("D{}", ws.join("shared").display()),
        ],
    );
    let roots = roots(&ws, &cache, &derived);
    let learnt = learn(
        &roots,
        &BTreeSet::from(["ios/App.swift"]),
        SystemTime::now(),
        None,
    )
    .expect("the learned inputs");
    // printf 'A = 1\n' | shasum -a 256; printf bin | shasum -a 256
    assert_eq!(
        learnt.hashed,
        [
            Learned::Workspace {
                path: "shared/Base.xcconfig".into(),
                sha256: "06edbcf4336165a271e6524025a6439c3caa3246fd0796f116772279707a5325".into()
            },
            Learned::Outside {
                path: tools.join("ccache").display().to_string(),
                sha256: "51a1f05af85e342e3c849b47d387086476282d5f50dc240c19216d6edfb1eb5a".into()
            },
        ]
    );
    assert_eq!(learnt.installed, []);
}

#[test]
fn a_build_that_read_more_than_a_lookup_should_check_is_a_reason_not_to_record() {
    // 2,048 hashed files, 256 MiB of them, 100,000 installed ones: each bound is the last value that passes.
    assert_eq!(CAPS.hold(2048, 256 << 20, 100_000), Ok(()));
    let outside =
        "the build read more than 2048 files or 268435456 bytes outside the recipe".to_string();
    assert_eq!(CAPS.hold(2049, 0, 0), Err(outside.clone()));
    assert_eq!(CAPS.hold(0, (256 << 20) + 1, 0), Err(outside));
    assert_eq!(
        CAPS.hold(0, 0, 100_001),
        Err("the build read more than 100000 installed files".to_string())
    );
    // And through the read, under small caps: two files of three bytes outside the recipe, two installed.
    let top = crate::tests::temp("learned-caps").canonicalize_or_make();
    let (ws, derived) = (top.join("ws"), top.join("cache/derived"));
    let files = ["gen/a.txt", "gen/b.txt", "Pods/A/a.h", "Pods/B/b.h"];
    for file in files {
        fs::create_dir_all(ws.join(file).parent().expect("a parent")).expect("the folder");
        fs::write(ws.join(file), "abc").expect("the file");
    }
    let nodes: Vec<String> = files
        .iter()
        .map(|f| format!("N{}", ws.join(f).display()))
        .collect();
    let cache = top.join("cache");
    let roots = roots(&ws, &cache, &derived);
    build_db(&derived, &nodes);
    let read = |hashed, bytes, installed| {
        let caps = Caps {
            hashed,
            bytes,
            installed,
        };
        let rewritten = Rewritten::default();
        let before = Before {
            folders: None,
            rewritten: &rewritten,
        };
        learn_within(
            &roots,
            &BTreeSet::new(),
            (SystemTime::now(), &before),
            (&caps, &mut Seen::none()),
        )
        .0
        .map(|l| (l.hashed.len(), l.installed.len()))
    };
    assert_eq!(read(2, 6, 2), Ok((2, 2)));
    assert!(read(1, 6, 2).is_err(), "one hashed file too many");
    assert!(read(2, 5, 2).is_err(), "one byte too many");
    assert!(read(2, 6, 1).is_err(), "one installed file too many");
}

#[test]
fn an_installed_file_whose_name_the_list_cannot_hold_is_a_reason_not_to_record() {
    // The list is a line per file: a name with a line break would read back as two lines, and no list.
    let top = crate::tests::temp("learned-newline").canonicalize_or_make();
    let (ws, derived, cache) = (top.join("ws"), top.join("cache/derived"), top.join("cache"));
    let file = ws.join("node_modules/a\nb/x.h");
    fs::create_dir_all(file.parent().expect("a parent")).expect("the folder");
    fs::write(&file, "h").expect("the file");
    build_db(&derived, &[format!("N{}", file.display())]);
    let refused = learn(
        &roots(&ws, &cache, &derived),
        &BTreeSet::new(),
        SystemTime::now(),
        None,
    );
    assert_eq!(
        refused,
        Err("\"node_modules/a\\nb/x.h\": a name the installed list cannot hold".to_string())
    );
}

#[test]
fn a_tree_with_no_build_database_or_one_sqlite3_cannot_read_is_a_reason_not_to_record() {
    let top = crate::tests::temp("learned-nodb").canonicalize_or_make();
    let derived = top.join("derived");
    let roots = roots(&top, &top, &derived);
    let none = learn(&roots, &BTreeSet::new(), SystemTime::now(), None).expect_err("no database");
    assert!(
        none.starts_with("no build database at ") && none.ends_with("XCBuildData/build.db"),
        "{none}"
    );
    let db = derived.join(BUILD_DB);
    fs::create_dir_all(db.parent().expect("a parent")).expect("the folder");
    fs::write(&db, "not a database").expect("the file");
    let bad = learn(&roots, &BTreeSet::new(), SystemTime::now(), None).expect_err("no table");
    assert!(bad.starts_with("sqlite3: "), "{bad}");
}

#[test]
fn a_learned_input_is_unchanged_only_while_its_bytes_are_the_recorded_ones() {
    let top = crate::tests::temp("learned-check").canonicalize_or_make();
    fs::write(top.join("in.cfg"), "bin").expect("the file");
    let sha = "51a1f05af85e342e3c849b47d387086476282d5f50dc240c19216d6edfb1eb5a".to_string();
    let learned = [
        Learned::Workspace {
            path: "in.cfg".into(),
            sha256: sha.clone(),
        },
        Learned::Outside {
            path: top.join("in.cfg").display().to_string(),
            sha256: sha.clone(),
        },
        Learned::Workspace {
            path: "gone.cfg".into(),
            sha256: sha.clone(),
        },
        Learned::Outside {
            path: "/nonexistent/tool".into(),
            sha256: sha,
        },
    ];
    assert_eq!(
        changed(&learned, &[], (&top, &top), &mut Seen::none()),
        ["gone.cfg", "/nonexistent/tool"]
    );
    fs::write(top.join("in.cfg"), "bin 2").expect("the edit");
    assert_eq!(
        changed(&learned, &[], (&top, &top), &mut Seen::none()).len(),
        4
    );
}

#[test]
fn a_learned_path_is_well_formed_for_its_kind() {
    let ws = |p: &str| {
        Learned::Workspace {
            path: p.into(),
            sha256: String::new(),
        }
        .well_formed()
    };
    let out = |p: &str| {
        Learned::Outside {
            path: p.into(),
            sha256: String::new(),
        }
        .well_formed()
    };
    assert_eq!(
        [ws("a/b"), ws("/a"), ws("a/../b"), ws(""), ws("a\0")],
        [true, false, false, false, false]
    );
    assert_eq!(
        [out("/a/b"), out("a/b"), out(""), out("/a\0")],
        [true, false, false, false]
    );
}

pub(super) trait CanonicalOrMake {
    fn canonicalize_or_make(self) -> PathBuf;
}

impl CanonicalOrMake for PathBuf {
    /// The folder made and canonical: the filter compares paths as the build wrote them.
    fn canonicalize_or_make(self) -> PathBuf {
        fs::create_dir_all(&self).expect("the folder");
        self.canonicalize().expect("the folder's path")
    }
}

#[test]
fn a_file_the_build_read_that_cannot_be_asked_what_it_is_refuses_the_record() {
    // Only a path that names nothing is left out: one in a folder this user cannot look into may be a file the build
    // read, and left out it would be stored unhashed (the spec review).
    let top = crate::tests::temp("learned-locked").canonicalize_or_make();
    let (ws, derived, cache) = (top.join("ws"), top.join("cache/derived"), top.join("cache"));
    let (locked, file) = (ws.join("assets"), ws.join("assets/a.bin"));
    fs::create_dir_all(&locked).expect("the folder");
    fs::write(&file, "x").expect("the file");
    build_db(
        &derived,
        &[
            format!("N{}", file.display()),
            format!("N{}/gone.bin", ws.display()),
        ],
    );
    let roots = roots(&ws, &cache, &derived);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod");
    let refused = learn(&roots, &BTreeSet::new(), SystemTime::now(), None);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("chmod");
    let refused = refused.expect_err("a file that cannot be asked");
    assert!(
        refused.starts_with(&format!("{}: ", file.display())),
        "{refused}"
    );
}
