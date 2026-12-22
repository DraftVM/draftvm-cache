//! What the strict reader makes of a `react-native.config.*`, through the rules: which configs are no doubt, and for
//! each doubt the reason it gives, with its line. The reference's own answers over the same texts are `tests.rs`'
//! golden cases.

use super::tests::{fixture, rows_of};
use super::*;

/// The rules over the reference's base checkout with `extra` files written over it: the selection, or the refusal.
pub(super) fn pick(extra: &[(&str, &str)]) -> Result<Selection<'static>, String> {
    let mut files = fixture("base");
    for (path, body) in extra {
        files.insert(path.to_string(), body.to_string());
    }
    // Leaked: a test's few rows outlive the selection that borrows them.
    let rows: &'static [Row] = Box::leak(rows_of(&files).into_boxed_slice());
    let read = move |p: &str| {
        files
            .get(p)
            .map(|b| b.clone().into_bytes())
            .ok_or(format!("{p}: read though absent"))
    };
    select(rows, &read)
}

/// Why that checkout keys the whole tree; None for recipe RN.
pub(super) fn because(extra: &[(&str, &str)]) -> Option<String> {
    pick(extra).expect("no refusal").tree_because
}

pub(super) const CONFIG: &str = "react-native.config.js";

#[test]
fn a_source_dir_of_another_platform_is_no_doubt_and_a_doubt_names_what_it_found() {
    // The CLI reads `project.android.sourceDir` for Android alone, literal or not: the iOS build never sees it. Its
    // value is still evaluated, so it is read by the grammar.
    for body in [
        "module.exports = {project: {android: {sourceDir: './android'}}};",
        "const path = require('path');\nmodule.exports = {project: {android: {sourceDir: path.join(__dirname, 'android')}}};",
        "const x = 'w';\nmodule.exports = {project: {'windows': {sourceDir: x}, android: {appName: 'a', sourceDir: 'android'}}};",
        "module.exports = {project: {android: {sourceDir: './android'}, ios: {}}};",
        // A top-level `sourceDir` is a key the CLI's schema allows and ignores (research note A1): never project.ios's.
        "module.exports = {sourceDir: './ios'};",
    ] {
        assert_eq!(because(&[(CONFIG, body)]), None, "{body}");
    }
    // What may be `project.ios`'s, or what the grammar does not read, says what was found and where.
    for (body, found) in [
        // Recipe RN under the text scan, which passed over another platform's value: a name nothing binds.
        (
            "module.exports = {project: {android: {sourceDir: path.join(a, 'android')}}};",
            "line 1: `path`, a name no const binds",
        ),
        (
            "module.exports = {project: {'windows': {sourceDir: x}, android: {appName: 'a', sourceDir: 'android'}}};",
            "line 1: `x`, a name no const binds",
        ),
        (
            "module.exports = {project: {ios: {sourceDir: path.join(a, 'ios')}}};",
            "line 1: `path`, a name no const binds",
        ),
        (
            "const path = require('path');\nmodule.exports = {project: {ios: {sourceDir: path.join(__dirname, 'ios')}}};",
            "line 2: project.ios.sourceDir is no string literal",
        ),
        (
            "module.exports = {project: {ios: {}, x: {sourceDir: './ios'}}};",
            "line 1: project.x, a platform the reader does not read",
        ),
    ] {
        assert_eq!(
            because(&[(CONFIG, body)]),
            Some(format!("{CONFIG} {found}")),
            "{body}"
        );
    }
    // A shorthand of a const is that const's value: its folder, which holds no file here.
    let shorthand = "const sourceDir = './n/ios';\nmodule.exports = {project: {ios: {sourceDir}}};";
    assert_eq!(
        pick(&[(CONFIG, shorthand)]).err().as_deref(),
        Some("project.ios.sourceDir n/ios holds no file")
    );
}

#[test]
fn a_platform_key_the_scan_cannot_read_whole_is_never_taken_for_another_platform() {
    // Each key may be `ios` to JavaScript: an escape in it, a name the look-back window cuts, a computed key, a
    // getter, a name with a letter before it the scan does not take. Passed over, its sourceDir would leave the
    // project out of rule 1.
    let window = format!(
        "module.exports = {{project: {{ios:{}{{sourceDir: path.join(a, 'b')}}}}}};",
        " ".repeat(197)
    );
    for body in [
        "module.exports = {project: {i\\u006fs: {sourceDir: path.join(a, 'b')}}};",
        "module.exports = {project: {'i\\x6fs': {sourceDir: path.join(a, 'b')}}};",
        "module.exports = {project: {\"\\u0069os\": {sourceDir: path.join(a, 'b')}}};",
        window.as_str(),
        "module.exports = {project: {['ios']: {sourceDir: path.join(a, 'b')}}};",
        "module.exports = {project: {get ios() { return {sourceDir: path.join(a, 'b')}; }}};",
        "module.exports = {project: {\u{e9}ios: {sourceDir: './b'}}};",
    ] {
        assert!(because(&[(CONFIG, body)]).is_some(), "{body}");
    }
}

#[test]
fn a_config_the_tokenizer_cannot_read_keys_the_tree() {
    let slash = "a `/` outside a comment (a regular expression or a division)";
    for (body, why) in [
        // A regular expression's quote opened a string to the text scan that hid project.ios.
        (
            "module.exports = {re: /'/, project: {ios: {sourceDir: dir}}, s: 'x'};",
            slash,
        ),
        // A regular expression's brace moved what the text scan read as project.ios's.
        (
            "module.exports = {project: {ios: {re: /}, android: {/, sourceDir: './evil'}}};",
            slash,
        ),
        (
            "module.exports = {project: {ios: {sourceDir: './ios'}}, n: 1 / 2};",
            slash,
        ),
        (
            "module.exports = {project: {ios: {sourceDir: './ios'}}}; /* open",
            "a comment left open",
        ),
        (
            "module.exports = {project: {ios: {sourceDir: './ios'}}}; const s = 'open",
            "a string left open",
        ),
    ] {
        assert_eq!(
            because(&[(CONFIG, body), ("ios/App.swift", "s")]),
            Some(format!("{CONFIG} line 1: {why}")),
            "{body}"
        );
    }
    // A string inside a template's substitution holds a backtick: the tokenizer reads the template to its true end,
    // so what follows is code (here a name nothing binds), never a string.
    for body in [
        "module.exports = {a: `${ '`' }`, project: {ios: {sourceDir: dir}}, b: '`'};",
        "a = `${ '`' }` + '`'; module.exports = {project: {ios: {sourceDir: dir}}}; // `",
    ] {
        let why = because(&[(CONFIG, body)]).unwrap_or_default();
        assert!(
            why.contains("`dir`, a name no const binds"),
            "{body}: {why}"
        );
    }
    // A template that is no helper of require.resolve keeps its parameter out of the grammar.
    let plain = "const at = (n) => `${n}/package.json`;\nmodule.exports = {project: {android: {sourceDir: 'a'}}};";
    assert_eq!(
        because(&[(CONFIG, plain)]),
        Some(format!(
            "{CONFIG} line 1: the helper's parameter `n` used other than as `${{n}}/package.json` in require.resolve"
        ))
    );
}

#[test]
fn every_doubt_is_reported_each_once_so_one_run_shows_all_that_must_change() {
    let expo_lock =
        "{\n  \"packages\": {\n    \"node_modules/react-native\": {\"version\": \"0.87.1\"},\n    \
                     \"node_modules/expo\": {\"version\": \"56.0.0\"}\n  }\n}\n";
    let config = "const p = require('node:path');\nmodule.exports = {project: {ios: {sourceDir: p.join(a, 'b')}}};";
    // A package.json that does not parse is read by three rules, and said once.
    let found = because(&[
        ("package-lock.json", expo_lock),
        (CONFIG, config),
        ("packages/n/package.json", "[1, 2"),
    ]);
    assert_eq!(
        found.as_deref(),
        Some(
            "a lockfile or a package.json names expo and no Expo config is in the manifest; packages/n/package.json \
             is not a JSON object; react-native.config.js line 2: `a`, a name no const binds"
        )
    );
    // An Expo config is said beside the doubts.
    let found = because(&[(CONFIG, config), ("app.config.ts", "export default {};")]);
    assert_eq!(
        found.as_deref(),
        Some("an Expo config; react-native.config.js line 2: `a`, a name no const binds")
    );
}

#[test]
fn another_apple_platform_s_source_dir_stays_a_doubt() {
    // The pack takes any Simulator runtime, and a visionOS or tvOS build reads its own platform's folder: only the
    // platforms no Apple build reads are passed over.
    for platform in ["macos", "visionos", "tvos"] {
        let body =
            format!("module.exports = {{project: {{{platform}: {{sourceDir: './{platform}'}}}}}};");
        let found = because(&[(CONFIG, &body)]);
        assert_eq!(
            found,
            Some(format!(
                "{CONFIG} line 1: project.{platform}, a platform the reader does not read"
            )),
            "{platform}"
        );
    }
}

#[test]
fn a_source_dir_key_the_scan_could_miss_is_a_doubt() {
    // Each sets project.ios.sourceDir to JavaScript with no `sourceDir:` the brace scan reads as project.ios's.
    for body in [
        "module.exports = {project: {ios: {['sourceDir']: 'native/ios'}}};",
        "module.exports = {project: {ios: {[`sourceDir`]: 'native/ios'}}};",
        "module.exports = {project: {ios: {sourc\\u0065Dir: 'native/ios'}}};",
        "module.exports = {project: {ios: {'sourc\\u0065Dir': 'native/ios'}}};",
        "module.exports = {project: {ios: {\"source\\x44ir\": 'native/ios'}}};",
        "const c = {project: {ios: {}}};\nc.project.ios['sourceDir'] = 'native/ios';\nmodule.exports = c;",
        // Code inside dependencies is no dependency entry.
        "const project = {ios: {}};\nmodule.exports = {project, dependencies: {x: (() => { project.ios.sourceDir = \
         'native/ios'; return {}; })()}};",
        "const project = {ios: {}};\nmodule.exports = {project, dependencies: {x: Object.assign(project.ios, \
         {sourceDir: 'native/ios'})}};",
        "const project = {ios: {}};\nmodule.exports = {project, dependencies: {x: {root: (project.ios.sourceDir = \
         'native/ios')}}};",
    ] {
        let found = because(&[(CONFIG, body), ("native/ios/Podfile", "pod")]);
        assert!(found.is_some(), "{body}");
    }
    // Set inside a template's `${...}`, which the string mask hides.
    let template = "const project = {ios: {}};\nconst s = `${(project.ios.sourceDir = x)}`;\nmodule.exports = {project};";
    assert!(because(&[(CONFIG, template)]).is_some());
    // A dependency's own sourceDir, a key of its entry, is still no doubt.
    let entry = "module.exports = {dependencies: {x: {platforms: {ios: {sourceDir: 'v/ios'}}}}};";
    assert_eq!(because(&[(CONFIG, entry)]), None);
}

#[test]
fn the_config_the_cli_reads_first_names_the_ios_folder() {
    // Every CLI version reads react-native.config.js first (cli-config readConfigFromDisk.ts: v13.6.4 `.js` alone,
    // v14 and v15.0 `.js` then `.ts`, v15.1 `.js .cjs .mjs .ts`, v20.2.0 `.js .cjs .ts .mjs`): its sourceDir is the
    // one, whatever another config says.
    let both = pick(&[
        (
            CONFIG,
            "module.exports = {project: {ios: {sourceDir: 'a/ios'}}};",
        ),
        (
            "react-native.config.ts",
            "export default {project: {ios: {sourceDir: 'b/ios'}}};",
        ),
        ("a/ios/A.swift", "s"),
        ("b/ios/B.swift", "s"),
    ])
    .expect("no refusal");
    assert!(both.ios_dirs.contains("a/ios") && !both.ios_dirs.contains("b/ios"));
    // With no `.js`, which of the others a CLI reads depends on its version, or it reads none: every one's folder
    // and the folder with no sourceDir at all.
    let others = pick(&[
        (
            "react-native.config.cjs",
            "module.exports = {project: {ios: {sourceDir: 'a/ios'}}};",
        ),
        (
            "react-native.config.ts",
            "export default {project: {ios: {sourceDir: 'b/ios'}}};",
        ),
        ("a/ios/A.swift", "s"),
        ("b/ios/B.swift", "s"),
    ])
    .expect("no refusal");
    for dir in ["a/ios", "b/ios", "ios"] {
        assert!(
            others.ios_dirs.contains(dir),
            "{dir}: {:?}",
            others.ios_dirs
        );
    }
}

#[test]
fn a_rock_config_is_a_doubt_and_firebase_json_is_keyed_where_the_build_finds_it() {
    // Rock's `config` command, which a Rock app's Podfile runs, replaces project.ios with what its rock.config.*
    // sets (rock packages/cli/src/lib/plugins/logConfig.ts at cb08140c), searched up from the app (config.ts).
    // One in a folder that is no package's is a doubt: the scan cannot tell which app reads it. One it reads is
    // `tests_rock.rs`'.
    let found = because(&[("apps/rock.config.ts", "export default {};")]);
    assert_eq!(
        found.as_deref(),
        Some("apps/rock.config.ts: Rock sets the iOS project there, which the scan does not read")
    );
    let found = because(&[("rock.config.js", "module.exports = {};")]);
    assert_eq!(
        found.as_deref(),
        Some(
            "rock.config.js line 1: is no shape the reader reads: imports of Rock's packages, then export default \
             {...}"
        )
    );
    // react-native-firebase's build phase finds firebase.json within two folders above the iOS project's and
    // embeds it in Info.plist (packages/app/ios_config.sh 97-109 at 461659ea).
    let chosen = pick(&[("firebase.json", "{}"), ("src/firebase.json", "{}")]).expect("rn");
    assert!(chosen.rules["6"].contains("firebase.json"));
    assert!(chosen.rules["6"].contains("src/firebase.json"));
}

#[test]
fn a_package_whose_config_names_a_source_dir_is_an_app_whatever_its_dependencies() {
    // The CLI builds the iOS project a config names; whether the package depends on react-native, or has a Podfile
    // there yet, does not decide it.
    let chosen = pick(&[
        ("packages/m/package.json", "{\"name\": \"m\"}"),
        (
            "packages/m/react-native.config.js",
            "module.exports = {project: {ios: {sourceDir: 'native/ios'}}};",
        ),
        ("packages/m/native/ios/A.swift", "s"),
    ])
    .expect("no refusal");
    assert!(
        chosen.ios_dirs.contains("packages/m/native/ios"),
        "{:?}",
        chosen.ios_dirs
    );
}
