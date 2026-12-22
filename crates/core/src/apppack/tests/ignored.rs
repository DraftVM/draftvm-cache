//! Ignored native files outside the recipe's folders: an xcconfig is no node of the build database, so one
//! `.gitignore` hides is seen by the key or by nothing. A file with one of rule 10's extensions is keyed wherever it
//! is, and CocoaPods' generated xcconfigs under `Pods/` with it.

use super::*;
use crate::apppack::testrepo::Repo;

#[test]
fn an_ignored_native_file_is_keyed_wherever_it_is_in_the_checkout() {
    let rig = Rig::new("ig-anywhere");
    rig.repo.write(
        ".gitignore",
        "local.cfg\nnode_modules/\n*.local.xcconfig\nGoogleService-Info.plist\nbuild/\n",
    );
    let files = [
        "config/Secrets.local.xcconfig",
        "GoogleService-Info.plist",
        // A `build` folder that is not the iOS folder's own.
        "ios/App/build/S.local.xcconfig",
        "tools/build/Gen.h",
    ];
    for file in files {
        rig.repo.write(file, "one");
    }
    rig.repo.write("ios/build/Products/out.plist", "o");
    rig.repo.write("tools/build/notes.txt", "n");
    rig.repo.commit();
    for file in files {
        let key = rig.build();
        rig.repo.write(file, "two");
        let (now, changed) = rig.changed();
        assert_ne!(now, key, "{file}");
        assert_eq!(changed.names, [file]);
    }
    // The iOS folder's own `build/` is a build's output whatever it holds, and a file that is no native source
    // outside the recipe's folders is no input.
    let key = rig.build();
    rig.repo.write("ios/build/Products/out.plist", "o 2");
    rig.repo.write("tools/build/notes.txt", "n 2");
    assert_eq!(rig.hit().key, key);
}

#[test]
fn an_ignored_native_file_in_a_submodule_that_is_no_recipe_folder_is_keyed() {
    let rig = Rig::new("ig-submodule");
    let lib = Repo::at(rig.root.join("lib-origin"));
    lib.write(".gitignore", "ios/Local.xcconfig\n");
    lib.write("README.md", "lib");
    lib.commit();
    rig.repo.submodule(&lib, "vendor/lib");
    rig.repo.write("vendor/lib/ios/Local.xcconfig", "one");
    rig.repo.commit();
    let key = rig.build();
    rig.repo.write("vendor/lib/ios/Local.xcconfig", "two");
    assert_ne!(rig.miss(), key);
}

#[test]
fn a_hand_edit_to_a_pods_xcconfig_is_a_miss() {
    let rig = Rig::new("ig-pods-xcconfig");
    rig.repo
        .write(".gitignore", "local.cfg\nnode_modules/\nPods/\n");
    let xcconfig = "ios/Pods/Target Support Files/Pods-App/Pods-App.debug.xcconfig";
    rig.repo.write(xcconfig, "OTHER_LDFLAGS = -ObjC");
    rig.repo.write("ios/Pods/Manifest.lock", "PODS: 1");
    rig.repo.write("ios/Pods/Foo/Foo.m", "m");
    rig.repo
        .write("ios/Pods/Target Support Files/Foo/Foo-dummy.m", "d");
    rig.repo.commit();
    let key = rig.build();
    // A pod's own source is the build database's to see (a learned input), never a row.
    rig.repo.write("ios/Pods/Foo/Foo.m", "m 2");
    rig.repo
        .write("ios/Pods/Target Support Files/Foo/Foo-dummy.m", "d 2");
    assert!(rig.is_hit());
    rig.repo.write(xcconfig, "OTHER_LDFLAGS = -ObjC -lz");
    let (now, changed) = rig.changed();
    assert_ne!(now, key);
    assert_eq!(changed.names, [xcconfig]);
}

#[test]
fn a_hand_edit_to_a_pods_project_is_a_miss() {
    // a pod's deployment target or flags changed in `Pods.xcodeproj`, the fix an
    // agent reaches for, is no node of the build database and moves no marker.
    let rig = Rig::new("ig-pods-project");
    rig.repo
        .write(".gitignore", "local.cfg\nnode_modules/\nPods/\n");
    let project = "ios/Pods/Pods.xcodeproj/project.pbxproj";
    rig.repo
        .write(project, "IPHONEOS_DEPLOYMENT_TARGET = 12.0;");
    rig.repo.write("ios/Pods/Manifest.lock", "PODS: 1");
    // Neither a project deeper in a pod, nor a pod's file of that name, nor a project's other files is a row.
    rig.repo
        .write("ios/Pods/Foo/Foo.xcodeproj/project.pbxproj", "f");
    rig.repo.write("ios/Pods/Foo/project.pbxproj", "g");
    rig.repo
        .write("ios/Pods/Pods.xcodeproj/xcuserdata/me/x.plist", "u");
    rig.repo.commit();
    let key = rig.build();
    rig.repo
        .write("ios/Pods/Foo/Foo.xcodeproj/project.pbxproj", "f 2");
    rig.repo.write("ios/Pods/Foo/project.pbxproj", "g 2");
    rig.repo
        .write("ios/Pods/Pods.xcodeproj/xcuserdata/me/x.plist", "u 2");
    // By the decision itself, so a lookup that was refused (a `git` that did not answer) reads as that.
    assert_eq!(rig.hit().key, key);
    rig.repo
        .write(project, "IPHONEOS_DEPLOYMENT_TARGET = 15.1;");
    let (now, changed) = rig.changed();
    assert_ne!(now, key);
    assert_eq!(changed.names, [project]);
}

#[test]
fn an_ignored_native_file_is_keyed_whatever_the_case_of_its_extension() {
    // The default APFS volume folds case, and Xcode opens `S.XCCONFIG` as it opens `S.xcconfig`.
    let rig = Rig::new("ig-case");
    rig.repo
        .write(".gitignore", "local.cfg\nnode_modules/\nconfig/\n");
    for file in ["config/S.XCCONFIG", "config/Images.XCAssets/a.png"] {
        rig.repo.write(file, "one");
        rig.repo.commit();
        let key = rig.build();
        rig.repo.write(file, "two");
        assert_ne!(rig.miss(), key, "{file}");
    }
}

#[test]
fn autolinking_json_under_the_ios_folder_s_build_is_keyed_under_either_recipe() {
    // `use_native_modules!` writes it at `pod install` and ReactCodegen's `Generate Specs` phase reads it back inside
    // `xcodebuild` (React Native 0.87.1 `generate-artifacts-executor/utils.js` 99-140, `autolinking.rb` 43), under the
    // `build/` the key leaves out as the build's output.
    for tree in [false, true] {
        let rig = Rig::new(if tree {
            "ig-autolink-tree"
        } else {
            "ig-autolink-rn"
        });
        if tree {
            rig.repo.write(
                "package-lock.json",
                "{\"packages\": {\"node_modules/left-pad\": {}}}",
            );
        }
        rig.repo
            .write(".gitignore", "local.cfg\nnode_modules/\nios/build/\n");
        let json = "ios/build/generated/autolinking/autolinking.json";
        rig.repo.write(json, "{\"dependencies\": {}}");
        rig.repo
            .write("ios/build/generated/ios/Gen.txt", "an output");
        rig.repo.commit();
        let key = rig.build();
        rig.repo
            .write("ios/build/generated/ios/Gen.txt", "an output 2");
        assert_eq!(
            rig.hit().key,
            key,
            "tree {tree}: the rest of build/ is output"
        );
        rig.repo.write(json, "{\"dependencies\": {\"x\": {}}}");
        assert!(!rig.is_hit(), "tree {tree}: autolinking.json changed");
        rig.build();
        std::fs::remove_file(rig.repo.dir.join(json)).expect("delete");
        assert!(!rig.is_hit(), "tree {tree}: autolinking.json gone");
    }
}

#[test]
fn an_ignored_package_s_codegen_inputs_and_an_ignored_firebase_json_are_keyed() {
    // A dependency whose root is a folder git ignores (a generated package): codegen reads its package.json and its
    // specs inside `xcodebuild`, and react-native-firebase's phase reads firebase.json; recipe RN keys each.
    let rig = Rig::new("ig-codegen");
    rig.repo.write(
        ".gitignore",
        "local.cfg\nnode_modules/\nvendor/gen/\nfirebase.json\n",
    );
    let files = [
        "vendor/gen/kit/package.json",
        "vendor/gen/kit/src/NativeKit.ts",
        "firebase.json",
    ];
    for file in files {
        rig.repo.write(file, "one");
    }
    rig.repo.write("vendor/gen/kit/src/notes.md", "n");
    rig.repo
        .write("vendor/gen/kit/build/package.json", "an output");
    rig.repo.commit();
    for file in files {
        let key = rig.build();
        rig.repo.write(file, "two");
        assert_ne!(rig.miss(), key, "{file}");
    }
    let key = rig.build();
    rig.repo.write("vendor/gen/kit/src/notes.md", "n 2");
    rig.repo
        .write("vendor/gen/kit/build/package.json", "an output 2");
    assert_eq!(rig.hit().key, key);
}
