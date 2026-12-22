//! The manifest's edges: git's listings parsed entry by entry, the exec bit, where an extra is added, the bounds.

use super::tests::{row, HELLO, HELLO_2};
use super::*;
use crate::apppack::testrepo::Repo;

#[test]
fn an_index_listing_parses_to_rows_and_marks_an_unmerged_path() {
    let out = b"H 100644 ce013625030ba8dba906f756967f9e9ca394464a 0\ta b.txt\0\
                M 100755 ce013625030ba8dba906f756967f9e9ca394464a 2\tx/run\0\
                H 160000 c9835dfd7d3c3d547df9ed94479f556fcaf5615d 0\tsub\0\
                h 100644 ce013625030ba8dba906f756967f9e9ca394464a 0\tassumed\0\
                S 100644 ce013625030ba8dba906f756967f9e9ca394464a 0\tskipped\0\
                H 100644 ce013625030ba8dba906f756967f9e9ca394464a 1\tstaged\0";
    assert_eq!(
        parse_index(out),
        Ok(vec![
            (row("a b.txt", HELLO, Mode::File), false),
            (row("x/run", HELLO, Mode::Exec), true),
            (row("sub", HELLO_2, Mode::Gitlink), false),
            (row("assumed", HELLO, Mode::File), true),
            (row("skipped", HELLO, Mode::File), true),
            (row("staged", HELLO, Mode::File), true),
        ])
    );
    let sha256 = format!("H 120000 {} 0\tl\0", "ab".repeat(32));
    assert_eq!(
        parse_index(sha256.as_bytes()).map(|r| r[0].0.mode),
        Ok(Mode::Link)
    );
}

#[test]
fn an_index_listing_git_never_writes_is_refused_entry_by_entry() {
    let id = HELLO;
    for bad in [
        format!("H 100644 {id} 0 no-tab\0"),
        format!("H 100644 {id}\tpath\0"),
        format!("100644 {id} 0\tpath\0"),
        format!("H 100644 {id} 0 extra\tpath\0"),
        format!("H 100600 {id} 0\tpath\0"),
        format!("H 100644 {} 0\tpath\0", &id[1..]),
        format!("H 100644 {} 0\tpath\0", id.to_uppercase()),
        format!("H 100644 {id} 4\tpath\0"),
        format!("HH 100644 {id} 0\tpath\0"),
        format!("? 100644 {id} 0\tpath\0"),
        format!(" 100644 {id} 0\tpath\0"),
        format!("H 100644 {id} 0\t/abs\0"),
        format!("H 100644 {id} 0\ta/../b\0"),
        format!("H 100644 {id} 0\ta//b\0"),
        format!("H 100644 {id} 0\t\"quoted\0"),
        format!("H 100644 {id} 0\tcr\r\0"),
        format!("H 100644 {id} 0\t\0"),
    ] {
        assert!(parse_index(bad.as_bytes()).is_err(), "{bad:?}");
    }
    assert!(parse_index(format!("H 100644 {id} 0\tpath\0").as_bytes()).is_ok());
    assert!(parse_index(b"H 100644 ce013625030ba8dba906f756967f9e9ca394464a 0\t\xff\0").is_err());
    assert_eq!(parse_index(b""), Ok(vec![]));
}

#[test]
fn a_listing_keeps_a_repository_s_trailing_slash_and_refuses_what_the_index_parse_refuses() {
    assert_eq!(
        parse_listing(b"a.txt\0vendor/lib/\0"),
        Ok(vec!["a.txt".to_string(), "vendor/lib/".to_string()])
    );
    assert!(parse_listing(b"a\nb\0").is_err());
    assert!(parse_listing(b"../up\0").is_err());
    assert!(parse_listing(b"\xff\0").is_err());
}

#[test]
fn the_exec_bit_is_the_owner_s() {
    let repo = Repo::new("mf-exec");
    repo.write("owner", "x");
    repo.write("others", "x");
    repo.chmod("owner", 0o744);
    repo.chmod("others", 0o645);
    let m = Manifest::of_checkout(&repo.dir).expect("a checkout");
    let modes: Vec<(&str, Mode)> = m.rows.iter().map(|r| (r.path.as_str(), r.mode)).collect();
    assert_eq!(modes, [("others", Mode::File), ("owner", Mode::Exec)]);
}

#[test]
fn an_extra_is_added_only_where_git_has_no_row_and_never_under_node_modules() {
    let repo = Repo::new("mf-extras-rows");
    repo.write(".gitignore", "node_modules/x/.env\n");
    repo.write("package.json", "{}");
    repo.write(".env", "hello\n");
    repo.write("node_modules/x/package.json", "{}"); // a repo that commits its node_modules
    repo.chmod(".env", 0o755);
    repo.commit();
    repo.write("node_modules/x/.env", "hello\n");
    let m = Manifest::of_checkout(&repo.dir).expect("a checkout");
    // The tracked .env keeps its own row, exec bit and all; the ignored one inside node_modules/ is no row.
    let rows: Vec<(&str, Mode)> = m.rows.iter().map(|r| (r.path.as_str(), r.mode)).collect();
    assert_eq!(
        rows,
        [
            (".env", Mode::Exec),
            (".gitignore", Mode::File),
            ("node_modules/x/package.json", Mode::File),
            ("package.json", Mode::File)
        ]
    );
}

#[test]
fn a_checkout_of_more_files_than_the_bound_is_refused() {
    let repo = Repo::new("mf-bound");
    for name in ["a", "b", "c"] {
        repo.write(name, "x");
    }
    assert_eq!(Manifest::within(&repo.dir, 3).map(|m| m.rows.len()), Ok(3));
    assert_eq!(
        Manifest::within(&repo.dir, 2),
        Err("the checkout holds more than 2 files".to_string())
    );
}

#[test]
fn submodules_nest_three_deep_and_no_deeper() {
    // e inside d inside c inside b inside a: a's manifest reaches d (three deep) and refuses at e.
    let allow = ["-c", "protocol.file.allow=always"];
    let mut inner = Repo::new("mf-deep-e");
    inner.write("e.txt", "x");
    inner.commit();
    for name in ["d", "c", "b", "a"] {
        let outer = Repo::new(&format!("mf-deep-{name}"));
        outer.write(&format!("{name}.txt"), "x");
        outer.commit();
        let url = inner.dir.to_str().expect("utf-8").to_string();
        outer.git(&[&allow[..], &["submodule", "add", "-q", &url, "sub"]].concat());
        outer.commit();
        inner = outer;
        if name == "b" {
            // b holds c, d and e: e is three deep, within the bound.
            inner.git(
                &[
                    &allow[..],
                    &["submodule", "update", "-q", "--init", "--recursive"],
                ]
                .concat(),
            );
            let m = Manifest::of_checkout(&inner.dir).expect("three deep");
            assert!(m.rows.iter().any(|r| r.path == "sub/sub/sub/e.txt"));
        }
    }
    inner.git(
        &[
            &allow[..],
            &["submodule", "update", "-q", "--init", "--recursive"],
        ]
        .concat(),
    );
    assert_eq!(Manifest::of_checkout(&inner.dir), Err("in submodule sub: in submodule sub: in submodule sub: sub: submodules nest deeper than 3".to_string()));
}

#[test]
fn a_listed_path_that_cannot_be_read_is_refused_and_only_one_that_is_gone_leaves() {
    let repo = Repo::new("mf-on-disk");
    let (mut rows, mut hash) = (BTreeMap::new(), Vec::new());
    let gone = "gone.txt".to_string();
    rows.insert(gone.clone(), row(&gone, HELLO, Mode::File));
    assert_eq!(on_disk(&repo.dir, gone, &mut rows, &mut hash), Ok(()));
    assert!(rows.is_empty() && hash.is_empty());
    // So is a path under what is a file now: a tracked folder replaced by a file, not yet committed.
    fs::write(repo.dir.join("was-a-folder"), "f").expect("the file");
    let under = "was-a-folder/a.json".to_string();
    rows.insert(under.clone(), row(&under, HELLO, Mode::File));
    assert_eq!(on_disk(&repo.dir, under, &mut rows, &mut hash), Ok(()));
    assert!(rows.is_empty() && hash.is_empty());
    // A name the file system refuses is not "gone": its row stays and the manifest is refused.
    let long = "x".repeat(300);
    rows.insert(long.clone(), row(&long, HELLO, Mode::File));
    let refused = on_disk(&repo.dir, long.clone(), &mut rows, &mut hash).expect_err("refused");
    assert!(refused.starts_with(&format!("{long}: ")), "{refused}");
    assert_eq!(rows.len(), 1);
}

#[test]
fn git_s_ids_are_taken_only_when_there_is_one_well_formed_id_for_each_file() {
    let two = format!("{HELLO}\n{HELLO_2}\n");
    assert_eq!(
        ids_of(two.as_bytes(), 2),
        Ok(vec![HELLO.to_string(), HELLO_2.to_string()])
    );
    let refused = |out: &str, files| ids_of(out.as_bytes(), files).expect_err("refused");
    assert_eq!(refused(&two, 3), "git hash-object: 2 ids for 3 files");
    assert_eq!(refused(&two, 1), "git hash-object: 2 ids for 1 files");
    assert_eq!(
        refused(&format!("{HELLO}\nnot an id\n"), 2),
        "git hash-object: 2 ids for 2 files"
    );
    assert!(ids_of(b"\xff\n", 1).is_err());
}

#[test]
fn the_rows_at_and_under_a_folder_are_one_run_of_the_manifest() {
    // `.env` sorts before `/`: every row is under the checkout, whatever its first character.
    let rows = [
        ".env", "a", "ios", "ios-x", "ios.h", "ios/a", "ios/b/c", "ios0", "z",
    ];
    let manifest = Manifest {
        root: PathBuf::new(),
        rows: rows.iter().map(|p| row(p, HELLO, Mode::File)).collect(),
    };
    let under = |dir: &str| -> Vec<&str> { manifest.under(dir).map(|r| r.path.as_str()).collect() };
    assert_eq!(under("ios"), ["ios", "ios/a", "ios/b/c"]);
    assert_eq!(under("ios/b"), ["ios/b/c"]);
    assert_eq!(under("io"), [""; 0]);
    assert_eq!(under("zz"), [""; 0]);
    assert_eq!(under(""), rows);
    assert_eq!(
        manifest.row("ios.h").map(|r| r.path.as_str()),
        Some("ios.h")
    );
    assert_eq!(manifest.row("ios/b"), None);
}

#[test]
fn the_build_s_checkout_is_git_s_top_level_or_none() {
    let repo = Repo::new("checkout-root");
    repo.write("ios/App.xcodeproj/project.pbxproj", "x");
    repo.commit();
    let top = fs::canonicalize(&repo.dir).unwrap();
    assert_eq!(checkout_root(&repo.dir.join("ios")), Some(top.clone()));
    let link = repo.dir.with_extension("link");
    let _ = fs::remove_file(&link);
    std::os::unix::fs::symlink(&repo.dir, &link).unwrap();
    assert_eq!(checkout_root(&link.join("ios")), Some(top));
    let tree = repo.dir.with_extension("worktree");
    let _ = fs::remove_dir_all(&tree);
    repo.git(&[
        "worktree",
        "add",
        "-q",
        "--detach",
        &tree.display().to_string(),
    ]);
    let tree_top = fs::canonicalize(&tree).unwrap();
    assert_eq!(checkout_root(&tree.join("ios")), Some(tree_top));
    let outside = crate::tests::temp("checkout-root-none");
    fs::create_dir_all(&outside).unwrap();
    assert_eq!(checkout_root(&outside), None);
    assert_eq!(checkout_root(&outside.join("missing")), None);
}
