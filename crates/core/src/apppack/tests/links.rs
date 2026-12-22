//! A symlink among the key's inputs: git holds a link's target path, and the build reads what the link leads to. So
//! the key holds that too: the file's hash or the folder's rows; a link it cannot follow to something inside the
//! checkout is `off`, never a guess.

use super::*;

#[test]
fn a_link_s_file_is_keyed_whether_git_lists_it_ignores_it_or_ignores_the_link_too() {
    let rig = Rig::new("ln-file");
    rig.repo.write(
        ".gitignore",
        "local.cfg\nnode_modules/\nsecrets/\nios/Local.xcconfig\n",
    );
    rig.repo.write("secrets/real.xcconfig.txt", "API=1");
    rig.repo.write("secrets/local.txt", "L=1");
    rig.repo.write("shared/app-config.json", "{\"a\": 1}");
    rig.repo
        .symlink("../secrets/real.xcconfig.txt", "ios/S.xcconfig");
    rig.repo
        .symlink("../shared/app-config.json", "ios/app-config.json");
    rig.repo
        .symlink("../secrets/local.txt", "ios/Local.xcconfig");
    rig.repo.commit();
    for (target, body) in [
        ("secrets/real.xcconfig.txt", "API=2"),
        ("shared/app-config.json", "{\"a\": 2}"),
        ("secrets/local.txt", "L=2"),
    ] {
        let key = rig.build();
        rig.repo.write(target, body);
        let (now, changed) = rig.changed();
        assert_ne!(now, key, "{target}");
        assert_eq!(changed.names, [target], "the file itself is named");
    }
}

#[test]
fn a_link_s_folder_is_keyed_row_by_row_ignored_files_and_links_inside_it_included() {
    let rig = Rig::new("ln-folder");
    rig.repo.write(
        ".gitignore",
        "local.cfg\nnode_modules/\nshared/res/local.strings\n/elsewhere/\n",
    );
    rig.repo.write("shared/res/a.json", "a");
    rig.repo.write("shared/res/local.strings", "s");
    rig.repo.write("elsewhere/deep.txt", "d");
    rig.repo.symlink("../../elsewhere", "shared/res/more");
    rig.repo.symlink("../shared/res", "ios/res");
    rig.repo.commit();
    for (file, body) in [
        ("shared/res/a.json", "a 2"),
        ("shared/res/local.strings", "s 2"),
        ("elsewhere/deep.txt", "d 2"),
    ] {
        let key = rig.build();
        rig.repo.write(file, body);
        assert_ne!(rig.miss(), key, "{file}");
    }
    let key = rig.build();
    rig.repo.write("shared/res/new.json", "n");
    assert_ne!(rig.miss(), key, "a file added to the folder");
    // A JavaScript edit is still no input.
    let key = rig.build();
    rig.repo.write("src/App.tsx", "app 2");
    assert_eq!(rig.hit().key, key);
}

#[test]
fn a_link_that_leads_nowhere_in_the_checkout_is_off_with_its_reason() {
    for (name, to, why) in [
        ("ln-dangling", "../gone.xcconfig", "does not resolve"),
        ("ln-loop", "Loop.xcconfig", "does not resolve"),
        ("ln-outside", "/etc/hosts", "outside the checkout"),
        ("ln-up", "../..", "outside the checkout"),
        (
            "ln-installed",
            "../node_modules",
            "a folder the key does not list",
        ),
    ] {
        let rig = Rig::new(name);
        rig.repo.symlink(to, "ios/Loop.xcconfig");
        let (reason, detail) = rig.off();
        assert_eq!(reason, PackOff::NoManifest, "{name}");
        assert!(
            detail.starts_with("ios/Loop.xcconfig") && detail.contains(why),
            "{name}: {detail}"
        );
    }
}

#[test]
fn a_link_the_key_does_not_read_is_not_followed() {
    // Under recipe RN a link among the JavaScript is no input, like its neighbours: one that dangles refuses nothing.
    let rig = Rig::new("ln-js");
    rig.repo.symlink("../gone.ts", "src/alias.ts");
    rig.repo.commit();
    let key = rig.build();
    assert_eq!(rig.hit().key, key);
}

#[test]
fn a_link_to_a_folder_under_a_build_folder_is_off_since_its_ignored_files_would_be_no_rows() {
    // The third review's finding 2: the ignored-file walk leaves out all but native sources under a `build` folder.
    let rig = Rig::new("ln-built");
    rig.repo
        .write(".gitignore", "local.cfg\nnode_modules/\nbuild/\n");
    rig.repo.write("web/build/index.html", "1");
    rig.repo.symlink("../web/build", "ios/web");
    rig.repo.commit();
    let why = "ios/web links to web/build, a folder the key does not list";
    assert_eq!(rig.off(), (PackOff::NoManifest, why.to_string()));
}

/// A checkout keyed by the tree (an Expo config), ignoring what a `.gitignore` of its kind does.
fn tree_keyed(name: &str) -> Rig {
    let rig = Rig::new(name);
    rig.repo.write("app.config.ts", "export default {}");
    rig.repo.write(
        ".gitignore",
        "local.cfg\nnode_modules/\n.venv/\ntmp/\ntools\nios/vendor/\nconfig/\n",
    );
    rig
}

#[test]
fn an_ignored_link_that_is_no_native_input_is_a_row_of_its_target_and_is_not_followed() {
    // Under recipe tree every ignored file is a row; a virtualenv's `python`, a dangling temp link and a link into
    // `node_modules/` are no reason to refuse the key, and the link's own target still moves it.
    let rig = tree_keyed("ln-venv");
    for dir in [".venv/bin", "tmp", "node_modules/.bin"] {
        fs::create_dir_all(rig.repo.dir.join(dir)).expect("the folder");
    }
    rig.repo.symlink("/usr/bin/python3", ".venv/bin/python");
    rig.repo.symlink("gone", "tmp/x");
    rig.repo.symlink("node_modules/.bin", "tools");
    rig.repo.commit();
    let key = rig.build();
    assert_eq!(rig.hit().key, key);
    fs::remove_file(rig.repo.dir.join(".venv/bin/python")).expect("the link away");
    rig.repo.symlink("/usr/bin/python2", ".venv/bin/python");
    let (now, changed) = rig.changed();
    assert_ne!(now, key);
    assert_eq!(changed.names, [".venv/bin/python"]);
}

#[test]
fn a_link_among_the_recipe_s_rows_or_under_an_ios_folder_or_named_like_a_native_source_is_followed()
{
    for (name, to, link) in [
        // Listed by git, under no iOS folder, with no native name: the only one of the five git lists.
        ("ln-tracked", "/etc/hosts", "docs/hosts"),
        ("ln-ig-ios", "/usr/bin/python3", "ios/vendor/py"),
        ("ln-ig-name", "/etc/hosts", "config/Secrets.xcconfig"),
        (
            "ln-ig-target",
            "/opt/gone/Secrets.xcconfig",
            "config/current",
        ),
        ("ln-ig-target-case", "/opt/gone/Info.PLIST", "config/info"),
    ] {
        let rig = tree_keyed(name);
        let at = rig.repo.dir.join(link);
        fs::create_dir_all(at.parent().expect("a parent")).expect("the folder");
        rig.repo.symlink(to, link);
        rig.repo.commit();
        let (reason, detail) = rig.off();
        assert_eq!(reason, PackOff::NoManifest, "{name}");
        assert!(detail.starts_with(link), "{name}: {detail}");
    }
}

#[test]
fn an_ignored_link_in_a_folder_a_followed_link_leads_to_is_followed_too() {
    // The build reads through `res`, so what is in the folder behind it is read like an iOS folder's own.
    let rig = tree_keyed("ln-ig-inside");
    rig.repo.write("shared/res/a.json", "a");
    rig.repo.symlink("shared/res", "res");
    rig.repo.commit();
    fs::create_dir_all(rig.repo.dir.join("shared/res/tmp")).expect("the folder");
    rig.repo.symlink("/etc/hosts", "shared/res/tmp/x");
    let (reason, detail) = rig.off();
    assert_eq!(reason, PackOff::NoManifest);
    assert!(
        detail.starts_with("shared/res/tmp/x links outside"),
        "{detail}"
    );
}

#[test]
fn a_link_the_key_does_not_follow_refuses_nothing_whatever_it_leads_to_or_is_called() {
    // The re-check of every link being a row: a row of its target's text and no more, so what it leads to is never
    // read (an unreadable file, a file of any size), and a name the manifest cannot hold is no row and no refusal.
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new("ln-ig-quiet");
    rig.repo
        .write(".gitignore", "local.cfg\nnode_modules/\ntmp/\n");
    rig.repo.write("tmp/secret.bin", "s");
    rig.repo.symlink("secret.bin", "tmp/latest");
    rig.repo.symlink("loop", "tmp/loop");
    rig.repo.symlink("secret.bin", "tmp/a\nb");
    let secret = rig.repo.dir.join("tmp/secret.bin");
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).expect("chmod");
    rig.repo.commit();
    let key = rig.build();
    let hit = rig.hit().key;
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o644)).expect("chmod");
    assert_eq!(hit, key);
}

#[test]
fn a_link_on_the_way_to_a_native_source_is_a_row_wherever_it_is_and_a_retarget_is_a_miss() {
    // The fourth review's finding 2, under recipe RN: `ios/App.xcconfig` includes `../config/current/S.xcconfig`,
    // both folders' files are rows, and the link that chooses between them was none.
    for (name, ignored) in [
        ("ln-way-tracked", ""),
        ("ln-way-ignored", "config/current\n"),
    ] {
        let rig = Rig::new(name);
        let ignore = format!("local.cfg\nnode_modules/\n{ignored}");
        rig.repo.write(".gitignore", &ignore);
        rig.repo.write("config/dev/S.xcconfig", "A=dev");
        rig.repo.write("config/prod/S.xcconfig", "A=prod");
        rig.repo.symlink("dev", "config/current");
        rig.repo.commit();
        let key = rig.build();
        assert_eq!(rig.hit().key, key, "{name}");
        fs::remove_file(rig.repo.dir.join("config/current")).expect("the link away");
        rig.repo.symlink("prod", "config/current");
        let (now, changed) = rig.changed();
        assert_ne!(now, key, "{name}");
        assert_eq!(changed.names, ["config/current"], "{name}");
    }
}

/// A build in a clone of a checkout whose cached compiles replayed the first checkout's dependency output names that
/// checkout's header by its CocoaPods link, a relative link to `node_modules/`. The compiler read it through the
/// link, so the record hashes what the link leads to, and a change there is a miss naming the link.
#[test]
fn a_learned_input_outside_the_checkout_reached_by_a_link_is_hashed_through_it() {
    let rig = Rig::new("ln-learned-outside");
    let other = rig.root.parent().expect("the top").join("other");
    let header = other.join("node_modules/foo/ios/Foo.h");
    fs::create_dir_all(header.parent().expect("its folder")).expect("the folder");
    fs::write(&header, "v1").expect("the header");
    let public = other.join("ios/Pods/Headers/Public/foo");
    fs::create_dir_all(&public).expect("the folder");
    std::os::unix::fs::symlink(
        "../../../../../node_modules/foo/ios/Foo.h",
        public.join("Foo.h"),
    )
    .expect("the link");
    let link = public.join("Foo.h");
    build_db(&rig.derived, &[format!("N{}", link.display())]);
    let key = rig.build();
    assert!(rig.is_hit());
    fs::write(&header, "v2").expect("the header edited");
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
        (key, vec![link.display().to_string()], 0)
    );
}
