//! Recipe RN against its reference: `testdata/apppack/recipe-golden.json` holds what `recipe.py` answered for the
//! fixtures of its own table test and for seeded random texts (`golden.py` beside it writes the file), so every
//! expected value here comes from the reference's run, never from this port. Rules 9, 10 and the install markers,
//! which the reference left out, are pinned by the examples below.

use super::patches::{normpath, patched_paths};
use super::*;
use crate::apppack::key::digest;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) fn golden() -> Value {
    serde_json::from_str(include_str!("../../../testdata/apppack/recipe-golden.json"))
        .expect("the golden file")
}

pub(super) fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("a list")
        .iter()
        .map(|s| s.as_str().expect("a string").to_string())
        .collect()
}

/// Rows as the reference's test makes them: the id is the SHA-256 of the bytes, the mode a plain file.
pub(super) fn rows_of(files: &BTreeMap<String, String>) -> Vec<Row> {
    let row = |(path, body): (&String, &String)| Row {
        path: path.clone(),
        id: format!("{:x}", Sha256::digest(body.as_bytes())),
        mode: Mode::File,
    };
    files.iter().map(row).collect()
}

fn files_of(fixture: &Value) -> BTreeMap<String, String> {
    let files = fixture["files"].as_object().expect("files");
    files
        .iter()
        .map(|(p, b)| (p.clone(), b.as_str().expect("text").to_string()))
        .collect()
}

pub(super) fn fixture(name: &str) -> BTreeMap<String, String> {
    files_of(&golden()["fixtures"][name])
}

fn picked(rows: &[Row], paths: &BTreeSet<&str>) -> Vec<Row> {
    rows.iter()
        .filter(|r| paths.contains(r.path.as_str()))
        .cloned()
        .collect()
}

/// Checks one fixture against what the reference answered for it: which recipe and why, and for recipe RN every
/// rule's paths and digest and the digest of them all, which is the key's.
fn check(name: &str, files: &BTreeMap<String, String>, rows: &[Row], expect: &Value) {
    let read = |p: &str| {
        files
            .get(p)
            .map(|b| b.clone().into_bytes())
            .ok_or(format!("{p}: read though absent"))
    };
    assert_eq!(
        digest(rows),
        expect["tree"].as_str().expect("tree"),
        "{name}: recipe tree"
    );
    let chosen = match (
        expect["recipe"].as_str().expect("recipe"),
        select(rows, &read),
    ) {
        ("off", Err(why)) => {
            return assert_eq!(why, expect["off"].as_str().expect("off"), "{name}")
        }
        ("tree", Ok(chosen)) => {
            assert_eq!(
                chosen.tree_because.as_deref(),
                expect["tree_because"].as_str(),
                "{name}: why the tree"
            );
            check_env(name, &chosen, expect);
            return assert!(chosen.rules.is_empty(), "{name}");
        }
        ("rn", Ok(chosen)) => chosen,
        (recipe, got) => panic!(
            "{name}: the reference says {recipe}, the port {:?}",
            got.map(|c| c.tree_because)
        ),
    };
    assert_eq!(chosen.tree_because, None, "{name}");
    check_env(name, &chosen, expect);
    let mut union = BTreeSet::new();
    let rules: Vec<&str> = chosen.rules.keys().copied().collect();
    assert_eq!(
        rules,
        ["1", "10", "2", "3", "4", "5", "6", "9", "installed"],
        "{name}"
    );
    for rule in rules {
        let got: Vec<&str> = chosen.rules[rule].iter().copied().collect();
        assert_eq!(
            got,
            strings(&expect["paths"][rule]),
            "{name}: rule {rule}'s paths"
        );
        let rule_digest = digest(&picked(rows, &chosen.rules[rule]));
        assert_eq!(
            rule_digest,
            expect["rules"][rule].as_str().expect("digest"),
            "{name}: rule {rule}'s digest"
        );
        union.extend(chosen.rules[rule].iter().copied());
    }
    assert_eq!(
        digest(&picked(rows, &union)),
        expect["rn"].as_str().expect("rn"),
        "{name}: every rule together"
    );
    let ios: Vec<&str> = chosen.ios_dirs.iter().map(String::as_str).collect();
    assert_eq!(ios, strings(&expect["ios_dirs"]), "{name}: the iOS folders");
    let native: Vec<&str> = chosen.native_packages.iter().map(String::as_str).collect();
    assert_eq!(
        native,
        strings(&expect["native_packages"]),
        "{name}: rule 4's folders"
    );
}

/// The environment variables the configs name, as the reference names them.
fn check_env(name: &str, chosen: &Selection, expect: &Value) {
    let env: Vec<&str> = chosen.env.iter().map(String::as_str).collect();
    assert_eq!(env, strings(&expect["env"]), "{name}: the environment");
}

#[test]
fn every_fixture_of_the_reference_selects_what_the_reference_selected_rule_by_rule() {
    let golden = golden();
    let fixtures = golden["fixtures"].as_object().expect("fixtures");
    assert_eq!(fixtures.len(), 75);
    let mut recipes = BTreeMap::new();
    for (name, fixture) in fixtures {
        let files = files_of(fixture);
        check(name, &files, &rows_of(&files), &fixture["expect"]);
        *recipes
            .entry(fixture["expect"]["recipe"].as_str().expect("recipe"))
            .or_insert(0) += 1;
    }
    // The file holds every kind of answer, so a port that gave one answer for all would not pass.
    assert_eq!(
        recipes,
        BTreeMap::from([("off", 8), ("rn", 40), ("tree", 27)])
    );
}

#[test]
fn rows_a_file_s_bytes_do_not_give_are_selected_as_the_reference_selects_them() {
    // A submodule's commit (rule 9), the install markers, a link: rows with their own ids and modes.
    let golden = golden();
    let files = fixture("base");
    for (name, extra) in golden["extra"].as_object().expect("extra") {
        let mut rows = rows_of(&files);
        for row in extra["rows"].as_array().expect("rows") {
            let mode = match row[2].as_str().expect("mode") {
                "160000" => Mode::Gitlink,
                "120000" => Mode::Link,
                "100755" => Mode::Exec,
                _ => Mode::File,
            };
            let (path, id) = (row[0].as_str().expect("path"), row[1].as_str().expect("id"));
            rows.push(Row {
                path: path.into(),
                id: id.into(),
                mode,
            });
        }
        rows.sort();
        check(name, &files, &rows, &extra["expect"]);
        assert_eq!(
            strings(&extra["expect"]["paths"]["9"]),
            ["Mobile-Expensify", "node_modules/sub"]
        );
        assert_eq!(strings(&extra["expect"]["paths"]["installed"]).len(), 6);
    }
}

#[test]
fn an_exec_bit_moves_the_digest_as_the_reference_has_it() {
    let golden = golden();
    let files = fixture("base");
    let mut rows = rows_of(&files);
    let exec = golden["exec"]["path"].as_str().expect("path");
    rows.iter_mut()
        .find(|r| r.path == exec)
        .expect("the row")
        .mode = Mode::Exec;
    check("exec", &files, &rows, &golden["exec"]["expect"]);
    assert_ne!(
        golden["exec"]["expect"]["rn"],
        golden["fixtures"]["base"]["expect"]["rn"]
    );
}

#[test]
fn the_podfile_is_found_where_the_reference_finds_it_and_the_disk_s_order_is_told() {
    let golden = golden();
    let cases = golden["podfile"].as_array().expect("cases");
    let (mut dirs, mut by_disk) = (0, 0);
    for case in cases {
        let mut under = strings(&case[0]);
        under.sort();
        let under: Vec<&str> = under.iter().map(String::as_str).collect();
        let root = case[1].as_str().expect("the root");
        let nested = strings(&case[2]);
        let nested = nested.iter().map(String::as_str).collect();
        let want = case[3][0].as_str().map(|dir| podfile::Podfile {
            dir: dir.to_string(),
            by_disk: case[3][1].as_bool().expect("bool"),
        });
        dirs += usize::from(want.is_some());
        by_disk += usize::from(want.as_ref().is_some_and(|p| p.by_disk));
        assert_eq!(podfile::podfile(&under, root, &nested), want, "{case}");
    }
    assert!(cases.len() > 20 && dirs > 10 && dirs < cases.len() && by_disk > 3);
}

#[test]
fn a_folder_s_paths_are_its_own_and_per_user_state_is_told_by_its_folder() {
    // `ios0` sorts right after everything under `ios/`: a neighbour, never a member.
    let paths = vec!["ios/Podfile", "ios/x/a.m", "ios0", "ios0/x.m", "iosa"];
    let tree = Tree {
        paths,
        read: &|p: &str| Err(format!("{p}: not read")),
        doubt: RefCell::default(),
        env: RefCell::default(),
        resolves: RefCell::default(),
        podspecs: RefCell::default(),
    };
    assert_eq!(tree.within("ios"), ["ios/Podfile", "ios/x/a.m"]);
    assert_eq!(tree.within("ios0"), ["ios0/x.m"]);
    assert_eq!(tree.within("io"), [""; 0]);
    assert_eq!(tree.within("").len(), 5);
    for (path, root, want) in [
        ("ios/App.xcodeproj/xcuserdata/me/x.plist", "ios", true),
        ("xcuserdata/x.plist", "", true),
        ("ios/.DS_Store", "ios", true),
        // A file of that name is no folder of per-user state, and a root of that name is the app's own.
        ("ios/xcuserdata", "ios", false),
        ("xcuserdata/ios/App.m", "xcuserdata/ios", false),
        ("ios/App.m", "ios", false),
    ] {
        assert_eq!(per_user(path, root), want, "{path} under {root}");
    }
}

#[test]
fn patch_paths_and_normalised_paths_are_the_reference_s() {
    let golden = golden();
    let mut one_line = 0;
    for case in golden["workspace_patches"].as_array().expect("cases") {
        let text = case[0].as_str().expect("text");
        let got = workspace_patches(text).map(|found| found.into_iter().collect::<Vec<String>>());
        let want = (!case[1].is_null()).then(|| strings(&case[1]));
        one_line += usize::from(want.is_none());
        assert_eq!(got, want, "{text:?}");
    }
    assert!(one_line > 20, "{one_line}");
    for case in golden["normpath"].as_array().expect("cases") {
        let text = case[0].as_str().expect("text");
        assert_eq!(normpath(text), case[1].as_str().expect("path"), "{text:?}");
    }
    let named = golden["patched_paths"].as_array().expect("cases");
    assert_eq!(named.len(), 5);
    for case in named {
        let pkg: Value = serde_json::from_str(case[1].as_str().expect("json")).expect("json");
        let got: Vec<String> = patched_paths(case[0].as_str().expect("dir"), &pkg)
            .into_iter()
            .collect();
        assert_eq!(got, strings(&case[2]), "{}", case[1]);
    }
}

#[test]
fn a_config_that_cannot_be_read_refuses_the_recipe_and_a_repo_without_react_native_reads_only_its_lockfiles(
) {
    let files = fixture("base");
    let rows = rows_of(&files);
    let unreadable = |p: &str| match p {
        "packages/cam/package.json" => {
            Err("packages/cam/package.json: permission denied".to_string())
        }
        _ => Ok(files[p].clone().into_bytes()),
    };
    assert_eq!(
        select(&rows, &unreadable).err(),
        Some("packages/cam/package.json: permission denied".to_string())
    );
    let files = fixture("no-rn");
    let only_locks = |p: &str| match p {
        "package-lock.json" => Ok(files[p].clone().into_bytes()),
        _ => Err(format!("{p}: read by a recipe that does not apply")),
    };
    let rows = rows_of(&files);
    let chosen = select(&rows, &only_locks).expect("recipe tree");
    assert_eq!(
        chosen.tree_because.as_deref(),
        Some("no lockfile names react-native")
    );
}

#[test]
fn the_fuzz_entry_runs_the_rules_over_its_input() {
    // The checkout's react-native.config.js holds the input and its lockfile names react-native: a config the
    // grammar reads is recipe RN, and anything it does not read is not.
    assert!(fuzz(b"module.exports = {};"));
    for input in [
        "",
        "{}",
        "{",
        "module.exports = {project: {ios: {sourceDir: '../x'}}};",
        "patchedDependencies:\n  a: b\n",
        "\u{0}'",
    ] {
        assert!(!fuzz(input.as_bytes()), "{input:?}");
    }
}
