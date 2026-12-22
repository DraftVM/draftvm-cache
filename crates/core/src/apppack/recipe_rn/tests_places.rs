//! Every value a config gives as a folder is placed: a dependency's `root` written, spread or set, a path function of
//! strings the text spells, `reactNativePath`, `require.resolve`'s `paths` and a `project.ios.sourceDir` that is no
//! string literal each end inside the checkout, in what is installed, outside it (no key), or none the reader can
//! name (no key). Node's answers for these shapes are the real CLI's (`@react-native-community/cli-config` 20.2.0
//! `loadConfig`, node v26.13.0): each root below is the folder Node gives, which the recipe would otherwise not key.

use super::strict;
use super::tests_config::{pick, CONFIG};
use std::time::Instant;

const PATH: &str = "const path = require('path');\n";

/// True when the rules give recipe RN with no doubt and no refusal: the wrong hit, when the config's dependency
/// root (or reactNativePath) is a folder outside the checkout.
fn recipe_rn(body: &str) -> bool {
    matches!(pick(&[(CONFIG, body)]), Ok(chosen) if chosen.tree_because.is_none())
}

/// True when no key holds the config: the rules refuse it.
fn no_key(body: &str) -> bool {
    pick(&[(CONFIG, body)]).is_err()
}

#[test]
fn a_literal_root_outside_the_checkout_is_no_key() {
    assert!(no_key(
        "module.exports = {dependencies: {x: {root: '/outside/lib'}}};"
    ));
}

/// The CLI gives `dependencies.x.root == '/outside/lib'` for each.
#[test]
fn a_root_spread_or_computed_into_a_dependency_is_placed() {
    for body in [
        "const Y = {root: '/outside/lib'};\nmodule.exports = {dependencies: {x: {...Y}}};",
        "const Y = {root: '/outside/lib'};\nconst D = {};\nD.x = {...Y};\nmodule.exports = {dependencies: D};",
        "const Y = {root: '/outside/lib'};\nmodule.exports = {dependencies: {x: {...(process.env.A ? Y : {})}}};",
    ] {
        assert!(no_key(body), "{body}");
    }
    // A computed key in an entry may be `root`, and so may what a value the reader follows no further spreads, or
    // is: no key, since the folder it may name is one the reader cannot see (decision 8). So is `dependencies`
    // spreading such a value: any entry may follow.
    for (body, why) in [
        (
            "module.exports = {dependencies: {x: {['root']: '/outside/lib'}}};",
            "holds a computed key",
        ),
        (
            "const k = 'root';\nmodule.exports = {dependencies: {x: {[k]: 'libs/x'}}};",
            "holds a computed key",
        ),
        (
            "module.exports = {dependencies: {x: {...(process.env.A), platforms: {ios: null}}}};",
            "a spread the reader cannot list",
        ),
        (
            "module.exports = {dependencies: {x: process.env.A}};",
            "a spread the reader cannot list",
        ),
        (
            "module.exports = {dependencies: {...process.env.A}};",
            "dependencies spreads a value whose entries the reader cannot list",
        ),
    ] {
        assert!(no_key(body), "{body}");
        let read = strict::read(body);
        assert!(read.offs.iter().any(|d| d.contains(why)), "{read:?}");
    }
    // Spread inside the checkout: placed, so recipe RN.
    let inside =
        "const path = require('path');\nconst Y = {root: path.join(__dirname, 'libs/x')};\n\
                  module.exports = {dependencies: {x: {...Y, platforms: {ios: null}}}};";
    assert!(recipe_rn(inside), "{inside}");
    assert_eq!(strict::read(inside).places.len(), 1, "{inside}");
}

/// The CLI gives '/outside/lib', '/outside/lib', '../outside' (from the working folder), '../../../outside' and
/// reactNativePath '/outside/rn': strings the text spells whole.
#[test]
fn a_path_function_of_literal_strings_is_placed() {
    let wrong: Vec<String> = [
        "{dependencies: {x: {root: path.dirname('/outside/lib/package.json')}}}",
        "{dependencies: {x: {root: path.join('', '/outside/lib')}}}",
        "{dependencies: {x: {root: path.relative('/a', '/outside')}}}",
        "{dependencies: {x: {root: path.join('..', '..', '..', 'outside')}}}",
        "{reactNativePath: path.dirname('/outside/rn/package.json')}",
        "{dependencies: {x: {root: path.dirname(require.resolve('pkg/package.json', {paths: [path.dirname('/outside/a/b')]}))}}}",
        "{project: {ios: {sourceDir: path.join(__dirname, '..', '..', 'outside')}}}",
    ]
    .iter()
    .map(|tail| format!("{PATH}module.exports = {tail};"))
    .filter(|body| !no_key(body))
    .collect();
    assert!(wrong.is_empty(), "a key for each of: {wrong:#?}");
    // Spelled out inside the checkout: placed, recipe RN.
    for tail in [
        "{dependencies: {x: {root: path.join('libs', 'x')}}}",
        "{dependencies: {x: {root: path.dirname('libs/x/package.json')}}}",
        "{project: {ios: {sourceDir: path.join('ios', '.')}}}",
    ] {
        let body = format!("{PATH}module.exports = {tail};");
        assert!(recipe_rn(&body), "{body}");
    }
}

/// A folder the environment gives: the variable is keyed, the folder's files are not, so no key. One the
/// environment chooses among folders the text spells is placed.
#[test]
fn a_folder_the_environment_gives_is_no_key_and_one_it_chooses_is_placed() {
    for tail in [
        "{dependencies: {x: {root: process.env.LIB_ROOT}}}",
        "{dependencies: {x: {root: path.join(__dirname, process.env.LIB || 'libs/x')}}}",
        "{reactNativePath: process.env.RN_PATH}",
        "{project: {ios: {sourceDir: process.env.IOS_DIR || 'ios'}}}",
        "{dependencies: {x: {root: path.dirname(require.resolve('x/package.json', {paths: [process.env.P]}))}}}",
        "{dependencies: {x: {root: path.resolve('libs/x')}}}",
    ] {
        let body = format!("{PATH}module.exports = {tail};");
        let read = strict::read(&body);
        assert!(
            read.offs
                .iter()
                .any(|o| o.contains("a path the reader cannot place")),
            "{body}: {read:?}"
        );
        assert!(no_key(&body), "{body}");
    }
    let chosen =
        "module.exports = {dependencies: {x: {root: process.env.A ? 'libs/a' : 'libs/b'}}};";
    assert!(recipe_rn(chosen));
    assert_eq!(strict::read(chosen).places.len(), 2);
}

/// What `process` gives but its environment is in no key: a value it chooses can change with no key changing.
#[test]
fn what_of_process_is_not_its_environment_is_no_key() {
    for m in [
        "platform",
        "arch",
        "argv.length",
        "cwd()",
        "version",
        "versions.node",
    ] {
        let body = format!(
            "module.exports = {{dependencies: {{x: {{platforms: {{ios: process.{m} === 'x' ? null : {{}}}}}}}}}};"
        );
        assert!(!strict::read(&body).offs.is_empty(), "{body}");
        assert!(no_key(&body), "{body}");
    }
}

/// `require.resolve` looks in `NODE_PATH`'s folders too: the variable is keyed whenever a config calls it.
#[test]
fn a_config_that_calls_require_resolve_names_node_path() {
    for body in [
        "module.exports = {dependencies: {x: {root: require('path').dirname(require.resolve('x/package.json'))}}};",
        // A doubt: the scan names it all the same.
        "module.exports = {dependencies: {x: {root: require.resolve('x/lib/index.js')}}};",
    ] {
        assert!(strict::read(body).env.contains("NODE_PATH"), "{body}");
    }
}

/// A dependency's iOS pod, as `pod install` reads it (`platforms.ios`, read whole as the entry is): its `podspecPath`
/// is a place, and inside the checkout its folder is keyed as a native package's; a script phase's `path` is a file
/// `pod install` reads into the build, which no rule keys.
#[test]
fn a_dependency_s_podspec_and_script_phases_are_placed() {
    // Outside the checkout, a relative podspecPath (read from `pod install`'s own folder), one the environment gives,
    // or what may name one unseen: no key.
    for tail in [
        "{dependencies: {x: {platforms: {ios: {podspecPath: '/outside/X.podspec'}}}}}",
        "{dependencies: {x: {platforms: {ios: {podspecPath: path.join(__dirname, '..', '..', 'X.podspec')}}}}}",
        "{dependencies: {x: {platforms: {ios: {podspecPath: 'libs/x/X.podspec'}}}}}",
        "{dependencies: {x: {platforms: {ios: {podspecPath: process.env.SPEC}}}}}",
        "{dependencies: {x: {platforms: {ios: {...(process.env.A)}}}}}",
        "{dependencies: {x: {platforms: {['ios']: {podspecPath: '/outside/X.podspec'}}}}}",
        "{dependencies: {x: {platforms: {ios: {scriptPhases: [{name: 's', path: '/outside/s.sh'}]}}}}}",
        "{dependencies: {x: {platforms: {ios: {scriptPhases: [{name: 's', path: '../../s.sh'}]}}}}}",
        "{dependencies: {x: {platforms: {ios: {scriptPhases: [{path: process.env.S}]}}}}}",
        "{dependencies: {x: {platforms: {ios: {scriptPhases: [...(process.env.P)]}}}}}",
        "{dependency: {platforms: {ios: {scriptPhases: [{name: 's', path: '../s.sh'}]}}}}",
    ] {
        let body = format!("{PATH}module.exports = {tail};");
        assert!(no_key(&body), "{body}: {:?}", strict::read(&body));
    }
    // A phase's file inside its package: a doubt, the whole tree keyed (no rule of recipe RN keys it).
    for tail in [
        "{dependencies: {x: {root: path.join(__dirname, 'libs/x'), platforms: {ios: {scriptPhases: [{name: 's', path: './gen.sh'}]}}}}}",
        "{dependencies: {x: {platforms: {ios: {scriptPhases: [{name: 'a', script: 'echo'}, {name: 's', path: 'gen.sh'}]}}}}}",
        "{dependency: {platforms: {ios: {scriptPhases: [{name: '[RNFB] Core Configuration', path: './ios_config.sh'}]}}}}",
    ] {
        let body = format!("{PATH}module.exports = {tail};");
        let read = strict::read(&body);
        assert!(read.offs.is_empty(), "{body}: {read:?}");
        assert!(read.doubts.iter().any(|d| d.contains("a phase's path")), "{body}: {read:?}");
    }
    // No phase with a path, a podspec installed or inside the checkout: recipe RN, the podspec's folder rule 4's.
    for tail in [
        "{dependencies: {x: {platforms: {ios: {scriptPhases: [{name: 'a', script: 'echo', path: null}], configurations: ['Debug'], version: '1'}}}}}",
        "{dependencies: {x: {platforms: {ios: {podspecPath: path.resolve(__dirname, 'node_modules/x/x.podspec')}}}}}",
        "{dependencies: {x: {platforms: {ios: null, android: {sourceDir: '/outside/android'}}}}}",
    ] {
        let body = format!("{PATH}module.exports = {tail};");
        assert!(recipe_rn(&body), "{body}: {:?}", strict::read(&body));
    }
    let local = format!(
        "{PATH}module.exports = {{dependencies: {{x: {{platforms: {{ios: {{podspecPath: path.join(__dirname, 'vendor/x/X.podspec')}}}}}}}}}};"
    );
    assert_eq!(strict::read(&local).podspecs, ["vendor/x"]);
    // The podspec itself is no row here (ignored, or made by a script): its folder is keyed all the same.
    let chosen = pick(&[(CONFIG, local.as_str()), ("vendor/x/x.h", "h")]).expect("no refusal");
    assert_eq!(chosen.tree_because, None);
    assert!(
        chosen.native_packages.contains("vendor/x"),
        "{:?}",
        chosen.native_packages
    );
}

/// "A const referenced once" is counted by object too: `E` is `D`, so `E.ios = ...` sets `project.ios`. Node:
/// module.exports.project.ios.sourceDir === 'ios2'. (CLI 20.2.0's schema then refuses the config, so no build
/// follows; the reader refuses to tie it either way.)
#[test]
fn an_entry_set_through_a_second_name_of_an_object_is_a_doubt() {
    let body = "const D = {};\nconst E = D;\nE.ios = {sourceDir: 'ios2'};\nmodule.exports = {dependencies: E, project: D};";
    let read = strict::read(body);
    assert!(
        read.doubts
            .iter()
            .any(|d| d.contains("cannot tie to the exported dependencies")),
        "{read:?}"
    );
}

/// A dependency entry is read through `value::fields` alone: no function of `exported.rs` but those that read the
/// export, `project` and `project.ios` (where a spread is a doubt) reads the keys an object writes.
#[test]
fn a_dependency_entry_is_read_through_fields_alone() {
    let source = include_str!("strict/exported.rs");
    let readers: Vec<&str> = source
        .split("fn ")
        .skip(1)
        .filter(|f| f.contains("written()"))
        .filter_map(|f| f.split('(').next())
        .collect();
    assert_eq!(
        readers,
        [
            "export_object",
            "project",
            "ios",
            "assigned",
            "dep_names_of"
        ]
    );
}

/// The two shapes of the spans and of `dependencies` found per entry, a value spread into every entry and a root
/// shared by every entry, each a step the reader counts: linear in the text.
// Slow by design: the reader's steps over large texts in a debug build.
#[test]
fn entries_set_and_spreads_take_steps_linear_in_the_text() {
    for (name, make) in shapes() {
        for n in [3_000, 24_000] {
            let text = make(n);
            assert!(text.len() < strict::MAX_CHARS);
            let steps = strict::steps(&text);
            assert!(
                steps <= 64 * text.chars().count() + 64,
                "{name} at {n}: {steps}"
            );
        }
    }
}

type Shape = (&'static str, fn(usize) -> String);

fn shapes() -> [Shape; 6] {
    [
        ("many consts and the keys of the exported const", |n| {
            let consts: String = (0..n.min(4000)).map(|i| format!("const c{i}=1;")).collect();
            let keys: String = (0..n).map(|i| format!("k{i}:1,")).collect();
            format!("{consts}const C={{{keys}}};module.exports=C;")
        }),
        ("entries set, each a spread", |n| {
            let sets: String = (0..n).map(|i| format!("D.a{i}={{...Y}};")).collect();
            format!("const Y={{}};const D={{}};{sets}module.exports={{dependencies:D}};")
        }),
        ("keys before entries set in C.dependencies", |n| {
            let keys: String = (0..n).map(|i| format!("k{i}:1,")).collect();
            let sets: String = (0..n).map(|i| format!("C.dependencies.a{i}=1;")).collect();
            format!("const C={{dependencies:{{}},{keys}}};{sets}module.exports=C;")
        }),
        ("one large object spread into every entry", |n| {
            let keys: String = (0..n).map(|i| format!("k{i}:1,")).collect();
            let sets: String = (0..n).map(|i| format!("D.a{i}={{...Y}};")).collect();
            format!(
                "const Y={{{keys}root:'x'}};const D={{}};{sets}module.exports={{dependencies:D}};"
            )
        }),
        (
            "one root chosen through a chain of consts, in every entry",
            |n| {
                let chain: String = (1..(n / 8).min(4000))
                    .map(|i| format!("const R{i}=process.env.A?R{}:R{};", i - 1, i - 1))
                    .collect();
                let last = (n / 8).min(4000) - 1;
                let deps: String = (0..n).map(|i| format!("a{i}:{{root:R{last}}},")).collect();
                format!("const R0=process.env.A?'a':'b';{chain}module.exports={{dependencies:{{{deps}}}}};")
            },
        ),
        (
            "a value chosen through a chain of consts, in every path call",
            |n| {
                let chain: String = (1..(n / 8).min(4000))
                    .map(|i| format!("const R{i}=process.env.A?R{}:R{};", i - 1, i - 1))
                    .collect();
                let last = (n / 8).min(4000) - 1;
                let calls: String = (0..n).map(|_| format!("path.join(R{last}),")).collect();
                format!("const path=require('path');const R0=process.env.A?'a':'b';{chain}module.exports={{x:[{calls}]}};")
            },
        ),
    ]
}

/// The same shapes by the clock (the reference's are timed by `configreader.test.py`): ignored, since a test run's
/// other threads make one run's time noisy; the steps above are the gate.
#[test]
#[ignore = "wall-clock timing, noisy beside other tests"]
fn entries_set_and_spreads_take_time_linear_in_the_text() {
    let seconds = |text: &str| {
        (0..3)
            .map(|_| {
                let start = Instant::now();
                assert!(strict::read(text).offs.is_empty());
                start.elapsed().as_secs_f64()
            })
            .fold(f64::MAX, f64::min)
    };
    let mut slow = Vec::new();
    for (name, make) in shapes() {
        let (small, large) = (seconds(&make(3_000)), seconds(&make(24_000)));
        println!(
            "{name}: 3,000 in {small:.3}s, 24,000 in {large:.3}s, ratio {:.1}",
            large / small
        );
        if large / small > 16.0 {
            slow.push(name);
        }
    }
    assert!(slow.is_empty(), "{slow:?}");
}

/// Rock's literal `root` is a place too: with no `sourceDir`, Rock searches it for the iOS project, so one outside the
/// checkout is no key, as a `sourceDir` outside it is.
#[test]
fn a_rock_root_outside_the_checkout_is_no_key() {
    let head = "import { platformIOS } from '@rock-js/platform-ios';\n";
    // At the repo root and for an app in a package of its own, whose rock config is beside it.
    let app = r#"{"name": "m", "dependencies": {"react-native": "0.80.0"}}"#;
    for (at, root) in [
        ("", "/outside/app"),
        ("", "../../outside"),
        ("apps/m/", "/outside/app"),
        ("apps/m/", "../../../outside"),
    ] {
        let rock = format!(
            "{head}export default {{ root: '{root}', platforms: {{ ios: platformIOS() }} }};\n"
        );
        let config = format!("{at}rock.config.mjs");
        let got = pick(&[
            (config.as_str(), rock.as_str()),
            ("apps/m/package.json", app),
            ("apps/m/ios/Podfile", "pod"),
            ("apps/m/ios/A.swift", "s"),
        ]);
        assert!(
            got.as_ref()
                .is_err_and(|why| why.contains("is outside the workspace")),
            "{at}{root}: {:?}",
            got.map(|c| c.tree_because)
        );
    }
}
