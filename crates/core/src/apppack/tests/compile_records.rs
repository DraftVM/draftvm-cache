//! clang's compile records in the iOS folder: every build of the React Native example wrote new
//! ones, so its key moved each time and nothing was stored. They are no input, and everything beside them still is.

use super::*;

const DIR: &str = "ios/CompilationDatabase";

/// A record as clang writes it for `source`, under the random `digits`, by a compile with the define `define`.
fn compiled(rig: &Rig, source: &str, digits: &str, define: &str) {
    let text = format!(
        "{{ \"directory\": \"/w/ios\", \"file\": \"App/{source}\", \"output\": \"/d/x.o\", \"arguments\": [\"/x/clang\", \"-D{define}\", \"App/{source}\"]}},\n"
    );
    rig.repo
        .write(&format!("{DIR}/{source}.{digits}.json"), &text);
}

fn example(name: &str) -> Rig {
    let rig = Rig::new(name);
    rig.repo.write(
        ".gitignore",
        "local.cfg\nnode_modules/\nCompilationDatabase\nPods/\n.env\nData.xcassets\n*.local.json\n*.local.xcconfig\n",
    );
    rig.repo.commit();
    rig
}

#[test]
fn a_build_that_writes_new_compile_records_is_stored_and_the_next_is_a_hit() {
    let rig = example("cr-hit");
    let key = rig.miss();
    let started = build_start();
    compiled(&rig, "Observer.mm", "3bed", "A");
    compiled(&rig, "App_vers.c", "894d", "A");
    assert_eq!(rig.record_at(&key, started), Recorded::Stored);
    assert_eq!(rig.hit().key, key);
    // The builds after it leave more, and an editor's tool may clear them all.
    compiled(&rig, "Observer.mm", "9c7b", "B");
    assert_eq!(rig.hit().key, key);
    fs::remove_dir_all(rig.repo.dir.join(DIR)).expect("cleared");
    assert_eq!(rig.hit().key, key);
}

#[test]
fn each_native_input_that_changes_beside_compile_records_is_a_miss_that_names_it() {
    let rig = example("cr-inputs");
    // It reads `.env` into the native build, so the file is an input only beside it (rule 6).
    let config = "{\"packages\": {\"node_modules/react-native\": {}, \"node_modules/react-native-config\": {}}}";
    rig.repo.write("package-lock.json", config);
    let inputs = [
        "ios/App/Observer.mm",
        "ios/App/Observer.h",
        "ios/App/App.swift",
        "ios/App/Info.plist",
        "ios/App.xcodeproj/project.pbxproj",
        "ios/Podfile",
        "ios/Podfile.lock",
        "ios/Pods/Manifest.lock",
        "ios/Pods/Target Support Files/App/App.debug.xcconfig",
        "ios/Pods/Pods.xcodeproj/project.pbxproj",
        "node_modules/.package-lock.json",
        "config/Secrets.local.xcconfig",
        ".env",
        // Ignored files that are no compile record: one an app reads, and two in the records' own folder.
        "ios/App/api.local.json",
        "ios/CompilationDatabase/settings.json",
        "ios/CompilationDatabase/Observer.mm.beef.json",
    ];
    for input in inputs {
        rig.repo.write(input, "{\"v\": 1}\n");
    }
    compiled(&rig, "Observer.mm", "3bed", "A");
    rig.repo.commit();
    for input in inputs {
        let key = rig.build();
        compiled(&rig, "Observer.mm", "9c7b", input);
        assert_eq!(rig.hit().key, key, "{input}: the record alone");
        rig.repo.write(input, &format!("{{\"v\": \"{input}\"}}\n"));
        assert!(!rig.is_hit(), "{input}");
        let (now, changed) = rig.changed();
        assert_ne!(now, key, "{input}");
        assert_eq!(changed.names, [input]);
    }
}

#[test]
fn a_compile_record_git_lists_a_link_an_asset_and_one_grown_past_its_form_are_keyed() {
    let rig = example("cr-near");
    // Not ignored: git lists it, and a row git lists is never left out.
    compiled(&rig, "Observer.mm", "3bed", "A");
    rig.repo.git(&["add", "-f", DIR]);
    rig.repo.commit();
    let key = rig.build();
    compiled(&rig, "Observer.mm", "3bed", "B");
    assert_ne!(rig.miss(), key);
    // A link named like one is a row, whatever it leads to.
    let key = rig.build();
    compiled(&rig, "Real.c", "0001", "A");
    rig.repo
        .symlink("Real.c.0001.json", &format!("{DIR}/Real.c.0002.json"));
    assert_ne!(rig.miss(), key);
    // Any file of an asset catalog is a native source, and the app may hold it.
    let key = rig.build();
    let asset = "ios/App/Data.xcassets/m.c.0001.json";
    let text = "{ \"directory\": \"/w\", \"file\": \"m.c\", \"arguments\": [\"clang\"]},\n";
    rig.repo.write(asset, text);
    let (now, changed) = rig.changed();
    assert_ne!(now, key);
    assert_eq!(changed.names, [asset]);
    // One an app's tool added a word to is no longer clang's.
    let key = rig.build();
    compiled(&rig, "Other.c", "0001", "A");
    assert_eq!(rig.hit().key, key);
    let file = format!("{DIR}/Other.c.0001.json");
    let text = fs::read_to_string(rig.repo.dir.join(&file)).expect("the record");
    rig.repo.write(&file, &format!("{text}x"));
    let (now, changed) = rig.changed();
    assert_ne!(now, key);
    assert_eq!(changed.names, [file]);
}
