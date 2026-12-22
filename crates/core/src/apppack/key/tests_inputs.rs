//! Which rows a key is made from: the recipe's choice, the folders whose ignored files join it, what refuses it.

use super::tests::{
    checkout, key, keyed_of, ns, paths, rn_app, rn_with, target, LOCK, PACKAGE_JSON,
};
use super::*;
use std::fs;

#[test]
fn the_folders_whose_ignored_files_are_inputs_are_the_recipe_s() {
    let rn = rn_with(
        "key-folders-rn",
        &[
            ("ios/Podfile", "pod"),
            ("packages/cam/package.json", "{}"),
            ("packages/cam/ios/Cam.mm", "mm"),
            ("local-pods/Kit/Kit.podspec", "spec"),
        ],
    );
    let (recipe, chosen, _) = native_inputs(&rn).expect("the inputs");
    assert_eq!(recipe, Recipe::ReactNative);
    assert_eq!(
        chosen.whole.into_iter().collect::<Vec<_>>(),
        ["ios", "local-pods/Kit", "packages/cam"]
    );
    // The build's own output folder is `build` at the top of the iOS folder, and of no other.
    assert_eq!(
        chosen.outputs.into_iter().collect::<Vec<_>>(),
        ["ios/build"]
    );
    let tree = checkout(
        "key-folders-tree",
        &[
            ("App.swift", "s"),
            ("apps/m/package.json", "{}"),
            ("apps/m/not-package.json", "{}"),
        ],
    );
    let (recipe, chosen, _) = native_inputs(&tree).expect("the inputs");
    assert_eq!(
        (recipe, chosen.whole.into_iter().collect::<Vec<_>>()),
        (Recipe::Tree, vec![String::new()])
    );
    // No rule said where the iOS project is: `ios/` of the checkout and of each package.
    assert_eq!(
        chosen.outputs.into_iter().collect::<Vec<_>>(),
        ["apps/m/ios/build", "ios/build"]
    );
    // An app whose iOS folder is the checkout itself builds into `build` at its top.
    let root = rn_with(
        "key-folders-root",
        &[
            ("Podfile", "pod"),
            (
                "react-native.config.js",
                "module.exports = {project: {ios: {sourceDir: '.'}}};",
            ),
        ],
    );
    let (_, chosen, _) = native_inputs(&root).expect("the inputs");
    assert_eq!(chosen.outputs.into_iter().collect::<Vec<_>>(), ["build"]);
}

#[test]
fn a_row_under_pods_is_keyed_like_any_row_under_either_recipe() {
    let native = |source: &'static str| {
        [
            ("App.xcodeproj/project.pbxproj", "p"),
            ("Pods/SDK/SDK.m", source),
        ]
    };
    let a = keyed_of(
        &checkout("key-pods-a", &native("v1")),
        &ns(),
        "tools",
        &target(),
    );
    assert_eq!(
        (a.recipe, paths(&a)),
        (
            Recipe::Tree,
            vec!["App.xcodeproj/project.pbxproj", "Pods/SDK/SDK.m"]
        )
    );
    assert_ne!(
        key(&checkout("key-pods-b", &native("v2"))),
        a.key.to_string()
    );
    let rn = |name: &str, resource: &str| {
        let files = [
            ("ios/Podfile", "pod"),
            ("ios/Pods/SDK/Resources/strings.json", resource),
            ("ios/build/Generated.txt", resource),
        ];
        rn_with(name, &files)
    };
    let b = keyed_of(&rn("key-pods-c", "v1"), &ns(), "tools", &target());
    assert_eq!(b.recipe, Recipe::ReactNative);
    assert!(
        paths(&b).contains(&"ios/Pods/SDK/Resources/strings.json")
            && paths(&b).contains(&"ios/build/Generated.txt")
    );
    assert_ne!(key(&rn("key-pods-d", "v2")), b.key.to_string());
}

#[test]
fn an_expo_config_project_is_keyed_by_the_tree_so_a_javascript_edit_misses_and_never_hits_wrongly()
{
    let files = |app: &'static str| {
        [
            ("package.json", PACKAGE_JSON),
            ("package-lock.json", LOCK),
            ("ios/Podfile", "pod"),
            (
                "app.json",
                "{\"expo\": {\"plugins\": [\"./plugins/withThing.js\"]}}",
            ),
            ("src/App.tsx", app),
        ]
    };
    let a = keyed_of(
        &checkout("key-expo-a", &files("one")),
        &ns(),
        "tools",
        &target(),
    );
    assert_eq!((a.recipe, a.inputs.len()), (Recipe::Tree, 5));
    assert_ne!(
        key(&checkout("key-expo-b", &files("two"))),
        a.key.to_string()
    );
}

#[test]
fn every_checkout_the_reference_keys_by_the_tree_is_keyed_by_every_row() {
    // The golden file's tree fixtures through the choice as built, not only through the rows' digest.
    let golden: serde_json::Value =
        serde_json::from_str(include_str!("../../../testdata/apppack/recipe-golden.json"))
            .expect("the golden file");
    let mut trees = 0;
    for (name, fixture) in golden["fixtures"].as_object().expect("fixtures") {
        if fixture["expect"]["recipe"] != "tree" {
            continue;
        }
        let files = fixture["files"].as_object().expect("files");
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(p, b)| (p.as_str(), b.as_str().expect("text")))
            .collect();
        let manifest = checkout(&format!("key-golden-{name}"), &files);
        let (recipe, chosen, _) = native_inputs(&manifest).expect("the inputs");
        let inputs = chosen.rows;
        assert_eq!(
            (recipe, &inputs, chosen.whole.len()),
            (Recipe::Tree, &manifest.rows, 1),
            "{name}"
        );
        assert_eq!(
            digest(&inputs),
            fixture["expect"]["tree"].as_str().expect("tree"),
            "{name}"
        );
        trees += 1;
    }
    assert_eq!(trees, 27);
}

#[test]
fn a_lockfile_with_nothing_beside_it_that_says_what_is_installed_is_no_key() {
    // Each lockfile names react-native in its own format's shape.
    let files = |lock: &'static str, marker: &'static str| {
        let text = match lock {
            "bun.lock" => {
                "{\"packages\": {\"react-native\": [\"react-native@0.87.1\", \"\", {}, \"s\"]}}"
            }
            _ => "\"react-native@npm:0.87.1\":\n  version: 0.87.1\n",
        };
        [
            ("package.json", PACKAGE_JSON),
            (lock, text),
            (marker, "installed"),
            ("ios/Podfile", "pod"),
        ]
    };
    let why = |lock, marker| native_inputs(&checkout("key-marker", &files(lock, marker))).err();
    let none = |lock: &str| {
        Some(format!("{lock}: nothing beside it says what is installed (no node_modules/ marker of its package manager)"))
    };
    assert_eq!(why("yarn.lock", "node_modules/.yarn-integrity"), None);
    assert_eq!(why("yarn.lock", "node_modules/.yarn-state.yml"), None);
    // Another manager's marker says nothing about this lockfile; nor does one in another folder.
    assert_eq!(
        why("yarn.lock", "node_modules/.package-lock.json"),
        none("yarn.lock")
    );
    assert_eq!(
        why("apps/m/yarn.lock", "node_modules/.yarn-integrity"),
        none("apps/m/yarn.lock")
    );
    assert_eq!(
        why("apps/m/yarn.lock", "apps/m/node_modules/.yarn-integrity"),
        None
    );
    // Bun writes none this code knows.
    assert_eq!(
        why("bun.lock", "node_modules/.package-lock.json"),
        none("bun.lock")
    );
}

#[test]
fn a_recipe_s_refusal_and_a_config_gone_from_disk_are_no_key() {
    let outside = checkout(
        "key-off",
        &[
            ("package.json", "{}"),
            ("package-lock.json", LOCK),
            (
                "react-native.config.js",
                "module.exports = {project: {ios: {sourceDir: '../native/ios'}}};",
            ),
        ],
    );
    assert_eq!(
        native_inputs(&outside).err(),
        Some("project.ios.sourceDir ../native/ios is outside the workspace".into())
    );
    let no_ios = checkout(
        "key-no-ios",
        &[("package.json", "{}"), ("package-lock.json", LOCK)],
    );
    assert_eq!(
        native_inputs(&no_ios).err(),
        Some(
            "a lockfile names react-native and no iOS project folder holds a file git lists".into()
        )
    );
    let gone = rn_app("key-gone", "one", "pod");
    fs::remove_file(gone.root.join("package-lock.json")).expect("delete");
    let why = native_inputs(&gone).expect_err("no key");
    assert!(why.starts_with("package-lock.json: "), "{why}");
}
