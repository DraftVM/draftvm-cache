use super::*;

/// Recipe RN's control: the rig's key moves for a native input, so a hit below would not be vacuous.
fn control(rig: &Rig) {
    rig.repo.write("ios/Podfile", "pod changed");
    assert!(!rig.is_hit(), "control: ios/Podfile is keyed");
    rig.repo.write("ios/Podfile", "pod");
    assert!(rig.is_hit(), "control: back to the hit");
}

#[test]
fn a_config_that_re_exports_another_file_keys_the_whole_tree() {
    let rig = Rig::new("hd-export-from");
    rig.repo.write(
        "react-native.config.mjs",
        "export { default } from './config/rn.base.mjs';\n",
    );
    rig.repo.write(
        "config/rn.base.mjs",
        "export default {dependencies: {x: {platforms: {ios: null}}}};\n",
    );
    rig.repo.commit();
    rig.build();
    control(&rig);
    // The file the config really is: the library is linked now, and an iOS project elsewhere is named.
    rig.repo.write(
        "config/rn.base.mjs",
        "export default {project: {ios: {sourceDir: 'apple'}}, dependencies: {}};\n",
    );
    rig.repo.commit();
    assert!(!rig.is_hit(), "the re-exported config changed");
}

#[test]
fn require_resolve_of_a_relative_file_keys_the_whole_tree() {
    let rig = Rig::new("hd-resolve-relative");
    rig.repo.write(
        "react-native.config.js",
        "let on = false;\ntry { require.resolve('./feature.js'); on = true; } catch (e) {}\n\
         module.exports = {dependencies: {x: {platforms: {ios: on ? {} : null}}}};\n",
    );
    rig.repo.commit();
    rig.build();
    control(&rig);
    rig.repo.write("feature.js", "module.exports = 1;\n");
    rig.repo.commit();
    assert!(
        !rig.is_hit(),
        "the file require.resolve finds is there now: x is linked"
    );
}

#[test]
fn a_config_that_names_two_ios_source_dirs_keys_the_whole_tree() {
    let rig = Rig::new("hd-two-source-dirs");
    rig.repo.write(
        "react-native.config.js",
        "module.exports = process.env.ALT ? {project: {ios: {sourceDir: 'alt-ios'}}} : {project: {ios: \
         {sourceDir: 'ios'}}};\n",
    );
    rig.repo.write("alt-ios/Podfile", "pod");
    rig.repo.write("alt-ios/scripts/phase.sh", "echo 1");
    rig.repo.commit();
    rig.set_env("ALT", Some("1"));
    rig.build();
    control(&rig);
    // With ALT set the CLI's project is alt-ios/: its Podfile and its script are the build's.
    rig.repo.write("alt-ios/Podfile", "pod 'Other'");
    rig.repo.write("alt-ios/scripts/phase.sh", "echo 2");
    rig.repo.commit();
    assert!(!rig.is_hit(), "the iOS folder the config names under ALT");
}

#[test]
fn a_line_comment_ends_at_every_line_terminator_javascript_has() {
    for (name, end) in [
        ("hd-cr", "\r"),
        ("hd-ls", "\u{2028}"),
        ("hd-ps", "\u{2029}"),
    ] {
        let rig = Rig::new(name);
        let body = format!(
            "// note{end}module.exports = {{dependencies: {{x: {{platforms: {{ios: process.env.NO_X ? null : \
             {{}}}}}}}}}};"
        );
        rig.repo.write("react-native.config.js", &body);
        rig.repo.commit();
        rig.build();
        control(&rig);
        rig.set_env("NO_X", Some("1"));
        assert!(
            !rig.is_hit(),
            "{name}: JavaScript ends the comment there, and the variable is read"
        );
    }
}

#[test]
fn a_constructor_reached_by_a_string_is_no_key() {
    let rig = Rig::new("hd-ctor");
    rig.repo.write(
        "react-native.config.js",
        "const f = (() => 0)['constructor'];\nmodule.exports = {dependencies: {x: {platforms: {ios: \
         f('return process.env.NO_X')() ? null : {}}}}};\n",
    );
    rig.repo.commit();
    let (reason, detail) = rig.off();
    assert_eq!(reason, PackOff::NoRecipe);
    assert_eq!(
        detail,
        "react-native.config.js line 1: reads the member constructor by a string, which can reach code or the \
         environment: no key can hold what it reads"
    );
}

/// What reads `NO_X` when JavaScript runs the text, and unlinks `x`.
const LINKED_UNLESS_ON: &str =
    "module.exports = {dependencies: {x: {platforms: {ios: on ? null : {}}}}};\n";

#[test]
fn code_the_text_scan_read_as_a_string_is_no_key() {
    // The tokenizer reads neither form, and the text names process: no key.
    for (name, head) in [
        (
            "hd-html-open",
            "const x = `${1 <!-- }`\n}`; const on = process.env.NO_X; const y = `/* `; /* */\n",
        ),
        (
            "hd-html-close",
            "const x = `${1\n--> }`\n}`; const on = process.env.NO_X; const y = `/* `; /* */\n",
        ),
        (
            "hd-hashbang",
            "#!`\nconst on = process.env.NO_X; const t = ``; // `\n",
        ),
    ] {
        let rig = Rig::new(name);
        rig.repo.write(
            "react-native.config.js",
            &format!("{head}{LINKED_UNLESS_ON}"),
        );
        rig.repo.commit();
        let (reason, detail) = rig.off();
        assert_eq!(reason, PackOff::NoRecipe, "{name}");
        assert!(
            detail.contains("and the text names process"),
            "{name}: {detail}"
        );
    }
}

#[test]
fn a_member_taken_of_the_exported_literal_keys_the_whole_tree() {
    // Finding 2: `module.exports = {...}.dependencies` exports the object the text scan passed over as entries, so
    // the CLI's project is apple/, which rule 1 did not hold.
    for (name, tail) in [
        ("hd-member", ".dependencies"),
        ("hd-index", "['dependencies']"),
    ] {
        let rig = Rig::new(name);
        rig.repo.write(
            "react-native.config.js",
            &format!("module.exports = {{dependencies: {{project: {{ios: {{sourceDir: 'apple'}}}}}}}}{tail};\n"),
        );
        rig.repo.write("apple/Podfile", "pod");
        rig.repo.write("apple/scripts/phase.sh", "echo 1");
        rig.repo.commit();
        rig.build();
        rig.repo.write("apple/Podfile", "pod 'Other'");
        rig.repo.write("apple/scripts/phase.sh", "echo 2");
        rig.repo.commit();
        assert!(!rig.is_hit(), "{name}: the iOS folder the config names");
    }
}

#[test]
fn require_resolve_of_a_workspace_package_s_file_keys_the_whole_tree() {
    // Finding 3: node_modules/flags is a link to packages/flags, so require.resolve('flags/on.js'), or a helper over
    // `${n}/on.js`, finds a file of the checkout no rule keys. The grammar reads only '<package>/package.json'.
    for (name, config) in [
        (
            "hd-ws-literal",
            "let on = false;\ntry { require.resolve('flags/on.js'); on = true; } catch (e) {}\n\
             module.exports = {dependencies: {x: {platforms: {ios: on ? {} : null}}}};\n",
        ),
        (
            "hd-ws-helper",
            "const has = (n) => { try { require.resolve(`${n}/on.js`); return true; } catch (e) { return false; } };\n\
             module.exports = {dependencies: {x: {platforms: {ios: has('flags') ? {} : null}}}};\n",
        ),
        (
            "hd-ws-main",
            "const path = require('path');\nmodule.exports = {dependencies: {x: {root: path.dirname(require.resolve('flags'))}}};\n",
        ),
    ] {
        let rig = Rig::new(name);
        rig.repo.write("react-native.config.js", config);
        rig.repo
            .write("packages/flags/package.json", "{\"name\": \"flags\", \"version\": \"1.0.0\"}");
        rig.repo.commit();
        rig.build();
        rig.repo.write("packages/flags/on.js", "module.exports = 1;\n");
        rig.repo.commit();
        assert!(!rig.is_hit(), "{name}: the file require.resolve finds is there now");
    }
}

#[test]
fn a_workspace_package_s_package_json_is_keyed_and_an_exports_map_over_it_keys_the_whole_tree() {
    // What the grammar reads, require.resolve('<package>/package.json'), finds that package's package.json, a row of
    // rule 2 wherever it is in the checkout: recipe RN, and an edit to it moves the key.
    let config = "const path = require('path');\nmodule.exports = {dependencies: {x: {root: \
                  path.dirname(require.resolve('flags/package.json'))}}};\n";
    let rig = Rig::new("hd-ws-package-json");
    rig.repo.write("react-native.config.js", config);
    rig.repo.write(
        "packages/flags/package.json",
        "{\"name\": \"flags\", \"version\": \"1.0.0\"}",
    );
    rig.repo.commit();
    let (_, keyed) = rig.packs.keyed(&rig.req()).expect("a key");
    assert_eq!(keyed.recipe, crate::apppack::key::Recipe::ReactNative);
    let key = rig.build();
    rig.repo.write("src/App.tsx", "app 2");
    assert_eq!(rig.hit().key, key, "a JavaScript edit keeps the key");
    rig.repo.write(
        "packages/flags/package.json",
        "{\"name\": \"flags\", \"version\": \"1.0.1\"}",
    );
    assert!(!rig.is_hit(), "the package.json require.resolve finds");
    // An exports map can send '<package>/package.json' to another file of the package, which no rule keys: the
    // whole tree, so the file it names, there or not, moves the key.
    let mapped = Rig::new("hd-ws-exports-map");
    mapped.repo.write("react-native.config.js", config);
    mapped.repo.write(
        "packages/flags/package.json",
        "{\"name\": \"flags\", \"exports\": {\"./package.json\": \"./on.json\"}}",
    );
    mapped.repo.commit();
    mapped.build();
    mapped.repo.write("packages/flags/on.json", "{}");
    mapped.repo.commit();
    assert!(!mapped.is_hit(), "the file the exports map names");
}

#[test]
fn an_export_that_does_not_run_or_is_overridden_keys_the_whole_tree() {
    // Finding 4: the text holds an export JavaScript does not run, or overrides; the CLI's config has no sourceDir,
    // so it searches from the package and finds apple/Podfile, which rule 1 did not hold.
    for (name, config) in [
        ("hd-dup-key", "module.exports = {project: {ios: {sourceDir: 'decoy'}}, project: {}};\n"),
        ("hd-if-zero", "if (0) module.exports = {project: {ios: {sourceDir: 'decoy'}}};\n"),
        (
            "hd-return",
            "if (!process.env.DECOY) return;\nmodule.exports = {project: {ios: {sourceDir: 'decoy'}}};\n",
        ),
    ] {
        let rig = Rig::new(name);
        std::fs::remove_dir_all(rig.repo.dir.join("ios")).expect("no ios/");
        rig.repo.write("react-native.config.js", config);
        rig.repo.write("apple/Podfile", "pod");
        rig.repo.write("apple/scripts/phase.sh", "echo 1");
        rig.repo.write("decoy/readme.txt", "1");
        rig.repo.commit();
        rig.build();
        rig.repo.write("apple/Podfile", "pod 'Other'");
        rig.repo.write("apple/scripts/phase.sh", "echo 2");
        rig.repo.commit();
        assert!(!rig.is_hit(), "{name}: the only Podfile, which the CLI finds");
    }
}
