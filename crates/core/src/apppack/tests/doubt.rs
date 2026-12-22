//! Each must be a miss or off, never a hit (the A2 spec's decision 9).

use super::*;
use crate::apppack::testrepo::Repo;
use std::time::Duration;

/// The checkout as a native app: no lockfile names react-native, so recipe tree keys it.
fn native(rig: &Rig) {
    rig.repo.write(
        "package-lock.json",
        "{\"packages\": {\"node_modules/left-pad\": {}}}",
    );
    rig.repo.commit();
}

#[test]
fn a_committed_pod_patched_in_place_is_a_miss_under_either_recipe() {
    for tree in [false, true] {
        let rig = Rig::new(if tree { "db-pods-tree" } else { "db-pods-rn" });
        if tree {
            native(&rig);
        }
        rig.repo.write("ios/Podfile.lock", "L1");
        rig.repo.write("ios/Pods/Manifest.lock", "L1");
        rig.repo.write("ios/Pods/Foo/Foo.m", "v1");
        rig.repo.write("ios/Pods/Foo/Resources/strings.json", "v1");
        rig.repo.commit();
        build_db(&rig.derived, &[rig.node("ios/Pods/Foo/Foo.m")]);
        rig.build();
        assert!(rig.is_hit());
        rig.repo.write("ios/Pods/Foo/Foo.m", "v2 patched");
        rig.repo.commit();
        assert!(!rig.is_hit(), "tree {tree}: a committed pod's source");
        rig.build();
        rig.repo.write("ios/Pods/Foo/Resources/strings.json", "v2");
        assert!(!rig.is_hit(), "tree {tree}: a committed pod's resource");
    }
}

#[test]
fn an_app_s_own_folder_named_pods_or_build_is_keyed_like_any_other() {
    let rig = Rig::new("db-own-pods-tree");
    native(&rig);
    rig.repo.write("Sources/Pods/PodList.swift", "v1");
    rig.repo.commit();
    rig.build();
    rig.repo.write("Sources/Pods/PodList.swift", "v2");
    assert!(!rig.is_hit());
    let rig = Rig::new("db-own-pods-rn");
    rig.repo.write("ios/App/Pods/PodList.txt", "v1");
    rig.repo.write("ios/App/build/Gen.txt", "v1");
    rig.repo.commit();
    rig.build();
    rig.repo.write("ios/App/Pods/PodList.txt", "v2");
    assert!(!rig.is_hit());
    rig.build();
    rig.repo.write("ios/App/build/Gen.txt", "v2");
    assert!(!rig.is_hit());
}

#[test]
fn a_hand_edit_under_node_modules_to_a_file_the_build_compiled_is_a_miss() {
    let rig = Rig::new("db-node-modules");
    rig.repo.write("node_modules/.package-lock.json", "{}");
    rig.repo.write("node_modules/foo/ios/Foo.m", "v1");
    rig.repo.write("node_modules/foo/index.js", "js");
    rig.repo.commit();
    build_db(&rig.derived, &[rig.node("node_modules/foo/ios/Foo.m")]);
    let key = rig.build();
    // JavaScript under node_modules/ is no build node: Metro serves it.
    rig.repo.write("node_modules/foo/index.js", "js 2");
    assert!(rig.is_hit());
    rig.repo.write("node_modules/foo/ios/Foo.m", "v2 hand fix");
    let Decision::Miss {
        key: same,
        miss: Miss::LearnedChanged { changed, .. },
        ..
    } = rig.packs.decide(&rig.req())
    else {
        panic!("not a learned miss");
    };
    assert_eq!(
        (same, changed.names, changed.more),
        (key, vec!["node_modules/foo/ios/Foo.m".to_string()], 0)
    );
}

#[test]
fn an_ignored_file_under_the_ios_folder_is_keyed() {
    let rig = Rig::new("db-ignored-ios");
    rig.repo.write(
        ".gitignore",
        "local.cfg\nios/Local.xcconfig\nios/Generated/\nios/build/\n",
    );
    rig.repo.write("ios/Local.xcconfig", "API=staging");
    rig.repo
        .write("ios/Generated/App.xcodeproj/project.pbxproj", "gen 1");
    rig.repo.write("ios/build/out.o", "o");
    rig.repo.commit();
    let key = rig.build();
    // A build's own output folder is no input, ignored as the template ignores it.
    rig.repo.write("ios/build/out.o", "o 2");
    assert!(rig.is_hit());
    rig.repo.write("ios/Local.xcconfig", "API=local");
    assert_ne!(rig.miss(), key);
    rig.repo.write("ios/Local.xcconfig", "API=staging");
    // XcodeGen and Tuist: the project itself is generated and ignored.
    rig.repo
        .write("ios/Generated/App.xcodeproj/project.pbxproj", "gen 2");
    assert_ne!(rig.miss(), key);
}

#[test]
fn an_ignored_file_of_a_native_app_is_keyed_wherever_it_is() {
    let rig = Rig::new("db-ignored-tree");
    native(&rig);
    rig.repo
        .write(".gitignore", "local.cfg\nConfig/Secrets.xcconfig\n");
    rig.repo.write("Config/Secrets.xcconfig", "KEY=1");
    rig.repo.commit();
    let key = rig.build();
    rig.repo.write("Config/Secrets.xcconfig", "KEY=2");
    assert_ne!(rig.miss(), key);
}

#[test]
fn an_expo_project_whose_ios_folder_is_generated_is_keyed_by_the_tree() {
    let rig = Rig::new("db-expo-cng");
    rig.repo.write(".gitignore", "local.cfg\n/ios\n");
    rig.repo.git(&["rm", "-r", "-q", "--cached", "ios"]);
    rig.repo.write(
        "app.json",
        "{\"expo\": {\"plugins\": [\"./plugins/withThing.js\"]}}",
    );
    rig.repo.write("plugins/withThing.js", "one");
    rig.repo.commit();
    let key = rig.build();
    rig.repo.write("src/App.tsx", "app 2");
    assert_ne!(rig.miss(), key, "a JavaScript edit");
    rig.build();
    rig.repo.write("plugins/withThing.js", "two");
    assert!(!rig.is_hit(), "a config plugin");
    rig.build();
    rig.repo.write("ios/Podfile", "pod 2");
    assert!(!rig.is_hit(), "the generated Podfile");
    rig.build();
    rig.repo.write("ios/App.xcodeproj/project.pbxproj", "p2");
    assert!(!rig.is_hit(), "the generated project");
}

#[test]
fn react_native_with_no_ios_folder_in_the_manifest_is_off() {
    let rig = Rig::new("db-no-ios");
    rig.repo.write(".gitignore", "local.cfg\n/ios\n");
    rig.repo.git(&["rm", "-r", "-q", "--cached", "ios"]);
    rig.repo.commit();
    let (reason, detail) = rig.off();
    assert_eq!(
        (reason, detail.as_str()),
        (
            PackOff::NoRecipe,
            "a lockfile names react-native and no iOS project folder holds a file git lists"
        )
    );
}

#[test]
fn a_file_only_added_by_intent_and_a_same_size_edit_at_once_both_move_the_key() {
    let rig = Rig::new("db-ita");
    rig.repo.write("ios/New.swift", "a");
    rig.repo.git(&["add", "-N", "ios/New.swift"]);
    let key = rig.build();
    rig.repo.write("ios/New.swift", "b");
    assert_ne!(rig.miss(), key);
    // Racy git: the same size, the same second as the commit.
    let rig = Rig::new("db-racy");
    let key = rig.build();
    rig.repo.write("ios/Podfile", "pox");
    assert_ne!(rig.miss(), key);
}

#[test]
fn a_learned_input_edited_while_the_build_ran_is_not_stored() {
    let rig = Rig::new("db-learned-during");
    build_db(&rig.derived, &[rig.node("config/build.yml")]);
    let key = rig.miss();
    let started = build_start();
    // Written a second into the build, after the compiler read `flags: 1`: the product is not of these bytes.
    rig.repo.write("config/build.yml", "flags: 2\n");
    let written = started + Duration::from_secs(1);
    set_modified(&rig.repo.dir.join("config/build.yml"), written);
    let recorded = rig.record_at(&key, started);
    assert_eq!(
        recorded,
        Recorded::Skipped {
            why: "config/build.yml changed after the build started".into()
        }
    );
    assert!(rig.keys().is_empty());
    // A build started after the write read these bytes: they are its input.
    let recorded = rig.record_at(&key, written + Duration::from_secs(1));
    assert!(matches!(recorded, Recorded::Stored), "{recorded:?}");
}

#[test]
fn a_lockfile_bumped_and_built_with_no_install_never_hits_after_the_install() {
    let rig = Rig::new("db-stale-install");
    rig.repo.write("node_modules/.package-lock.json", "foo 1.0");
    rig.repo.write("node_modules/foo/ios/Foo.m", "foo 1.0");
    rig.repo.commit();
    build_db(&rig.derived, &[rig.node("node_modules/foo/ios/Foo.m")]);
    rig.build();
    rig.repo.write("package-lock.json", &format!("{LOCK} "));
    rig.product("binary of foo 1.0, built with no install");
    rig.build();
    rig.repo.write("node_modules/.package-lock.json", "foo 1.1"); // npm install
    rig.repo.write("node_modules/foo/ios/Foo.m", "foo 1.1");
    assert!(!rig.is_hit());
}

#[test]
fn a_lockfile_with_no_install_marker_beside_it_is_off() {
    let rig = Rig::new("db-no-marker");
    fs::remove_file(rig.repo.dir.join("package-lock.json")).expect("delete");
    rig.repo.write(
        "bun.lock",
        "{\n  \"packages\": {\n    \"react-native\": [\"react-native@0.87.1\"]\n  }\n}\n",
    );
    rig.repo.write("node_modules/foo/ios/Foo.m", "foo 1.0");
    rig.repo.commit();
    let (reason, detail) = rig.off();
    assert_eq!((reason, detail.as_str()), (PackOff::NoRecipe, "bun.lock: nothing beside it says what is installed (no node_modules/ marker of its package manager)"));
}

#[test]
fn a_submodule_moved_to_another_commit_and_not_staged_moves_the_key() {
    let lib = Repo::new("db-sub-lib");
    lib.write("README.md", "one");
    lib.commit();
    let rig = Rig::new("db-sub");
    rig.repo.submodule(&lib, "vendor/lib");
    rig.repo.commit();
    let key = rig.build();
    // A commit inside the submodule that changes no file the recipe names: only the commit moved.
    let sub = Repo {
        dir: rig.repo.dir.join("vendor/lib"),
    };
    sub.git(&["commit", "-q", "--allow-empty", "-m", "moved"]);
    assert_ne!(rig.miss(), key);
}

#[test]
fn a_config_the_rules_cannot_read_for_sure_keys_the_whole_tree() {
    // The re-review's three shapes: the Expo config names recipe RN did not know, a config that spreads or requires
    // another file, and a lockfile or a `package.json` naming expo with no config in the manifest. Each JavaScript
    // edit must miss.
    let expo_lock = LOCK.replace(
        "}\n  }",
        "},\n    \"node_modules/expo\": {\"version\": \"56.0.0\"}\n  }",
    );
    for (name, file, body) in [
        ("db-expo-mjs", "app.config.mjs", "export default {};"),
        ("db-expo-cjs", "app.config.cjs", "module.exports = {};"),
        ("db-expo-mts", "app.config.mts", "export default {};"),
        ("db-expo-cts", "app.config.cts", "export = {};"),
        (
            "db-rn-spread",
            "react-native.config.js",
            "module.exports = { ...require('./base') };",
        ),
        ("db-expo-lock", "package-lock.json", expo_lock.as_str()),
        // A dependency just added and not yet installed: no lockfile names it, and its config may be anywhere.
        (
            "db-expo-package",
            "package.json",
            "{\"dependencies\": {\"react-native\": \"0.87.1\", \"expo\": \"56\"}}",
        ),
    ] {
        let rig = Rig::new(name);
        rig.repo.write(file, body);
        let key = rig.miss();
        rig.repo.write("src/App.tsx", "app 2");
        assert_ne!(rig.miss(), key, "{name}");
    }
}

#[test]
fn a_dependency_hidden_behind_a_spread_hides_no_file_of_the_checkout() {
    // Every file of either the build reads moves the key, as a literal entry's or none at all would.
    let rig = Rig::new("db-hidden-root");
    rig.repo
        .write(".gitignore", "local.cfg\nnode_modules/\nvendor/gen/\n");
    rig.repo.write(
        "react-native.config.js",
        "const path = require('path');\nmodule.exports = {dependencies: {...(process.env.KITS ? {\
         kit: {root: path.join(__dirname, 'packages/kit')}, gen: {root: path.join(__dirname, 'vendor/gen/kit')}} \
         : {})}};",
    );
    let files = [
        "packages/kit/package.json",
        "packages/kit/Kit.podspec",
        "packages/kit/ios/Kit.m",
        "packages/kit/ios/Resources/kit.json",
        "packages/kit/src/NativeKit.ts",
        "vendor/gen/kit/package.json",
        "vendor/gen/kit/Gen.podspec",
        "vendor/gen/kit/ios/Gen.m",
        "vendor/gen/kit/src/NativeGen.ts",
    ];
    for file in files {
        rig.repo.write(file, "{\"v\": 1}");
    }
    rig.repo.commit();
    let (_, keyed) = rig.packs.keyed(&rig.req()).expect("a key");
    assert_eq!(keyed.recipe, crate::apppack::key::Recipe::ReactNative);
    for file in files {
        let key = rig.build();
        rig.repo.write(file, "{\"v\": 2}");
        assert_ne!(rig.miss(), key, "{file}");
    }
}
