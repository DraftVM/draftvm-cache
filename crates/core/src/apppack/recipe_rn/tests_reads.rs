//! What a `react-native.config.*` reads beyond its own text: which shapes stay recipe RN, which key the whole tree,
//! which no key can hold, the environment variables it names, and a path it names outside the checkout. Made-up
//! configs, one per construct of the corpus of real ones.

use super::tests_config::{because, pick, CONFIG};
use std::collections::BTreeSet;

/// Recipe RN, the tree's reason, or the refusal, for a base checkout with this config.
fn answer(body: &str) -> Result<Option<String>, String> {
    pick(&[(CONFIG, body)]).map(|chosen| chosen.tree_because)
}

fn env(body: &str) -> BTreeSet<String> {
    pick(&[(CONFIG, body)]).expect("no refusal").env
}

/// Constructs the corpus's configs use that add, past the config's keyed text, only the environment (keyed by name)
/// and what is installed (keyed by its markers): recipe RN.
pub(super) const RN: [(&str, &str); 9] = [
    (
        "the template's NO_FLIPPER spread",
        "module.exports = {dependencies: {...(process.env.NO_FLIPPER ? {'react-native-flipper': {platforms: \
         {ios: null}}} : {})}};",
    ),
    (
        "require('node:path'), a root by require.resolve of a package's name (corpus rows 27 and 43), a conditional \
         spread in dependencies (the template's)",
        "const path = require(\"node:path\");\nconst extra = process.env.EXTRA_LIBS === \"1\";\nmodule.exports = \
         {dependencies: {\"lib-a\": {platforms: {android: null}}, ...(extra ? {\"lib-b\": {root: \
         path.dirname(require.resolve(\"lib-b/package.json\"))}} : {})}};",
    ),
    (
        "require('path') and a root by path.join",
        "const path = require('path');\nmodule.exports = {dependencies: {x: {root: path.join(__dirname, 'libs/x')}}};",
    ),
    (
        "an inline require('path')",
        "module.exports = {dependencies: {x: {root: require('path').resolve(__dirname, 'libs/x')}}};",
    ),
    (
        "require.resolve of one argument",
        "module.exports = {dependencies: {x: {root: require.resolve('x/package.json')}}};",
    ),
    (
        "require.resolve with paths",
        "const path = require('path');\nmodule.exports = {dependencies: {x: {root: path.dirname(require.resolve(\
         'x/package.json', {paths: [__dirname]}))}}};",
    ),
    (
        "a member assignment into dependencies",
        "const config = {dependencies: {}};\nif (process.env.HYBRID) { config.dependencies['x'] = {platforms: \
         {ios: null}}; }\nmodule.exports = config;",
    ),
    (
        "an entry's platform chosen by the environment",
        "module.exports = {dependencies: {x: {platforms: {ios: process.env.NO_X ? null : {}}}}};",
    ),
    (
        "a root by require.resolve of a template in a helper whose every call names a package (corpus row 80)",
        "const path = require('path');\nconst rootOf = (name) => path.dirname(require.resolve(\
         `${name}/package.json`, {paths: [__dirname]}));\nmodule.exports = {dependencies: {'lib-b': {root: \
         rootOf('lib-b')}}};",
    ),
];

#[test]
fn what_adds_only_the_environment_and_what_is_installed_is_recipe_rn() {
    for (construct, body) in RN {
        assert_eq!(answer(body), Ok(None), "{construct}");
    }
    // Recipe RN under the text scan, a doubt now: a member of a const, a name nothing binds. With the names bound the
    // same constructs, a computed key and spreads inside dependencies, are recipe RN.
    for (body, why) in [
        (
            "const pkg = {name: 'x'};\nmodule.exports = {dependencies: {[pkg.name]: {root: __dirname}}};",
            "line 2: `.` after a value, which the reader does not read",
        ),
        (
            "const phases = [];\nmodule.exports = {dependencies: {x: {platforms: {ios: {...extra, scriptPhases: \
             [...phases]}}}}};",
            "line 2: `extra`, a name no const binds",
        ),
    ] {
        assert_eq!(answer(body), Ok(Some(format!("{CONFIG} {why}"))), "{body}");
    }
    for body in [
        "const name = 'x';\nmodule.exports = {dependencies: {[name]: {root: __dirname}}};",
        "const extra = {};\nconst phases = [];\nmodule.exports = {dependencies: {x: {platforms: {ios: {...extra, \
         scriptPhases: [...phases]}}}}};",
    ] {
        assert_eq!(answer(body), Ok(None), "{body}");
    }
}

#[test]
fn what_reads_a_file_the_scan_does_not_keys_the_tree() {
    for (construct, body) in [
        (
            "require of a file",
            "const b = require('./base');\nmodule.exports = {};",
        ),
        (
            "require of fs",
            "const fs = require('fs');\nmodule.exports = {};",
        ),
        (
            "require of a package",
            "module.exports = require('some-pkg/react-native.config');",
        ),
        (
            "require of a package.json",
            "const pkg = require('../package.json');\nmodule.exports = {};",
        ),
        (
            "a static import",
            "import base from './base';\nexport default base;",
        ),
        (
            "an import of types",
            "import type {Config} from 'x';\nexport default {};",
        ),
        (
            "a dynamic import of a literal",
            "module.exports = {}; import('fs');",
        ),
        ("import.meta", "export default {at: import.meta.url};"),
        (
            "a spread at the top",
            "const base = {};\nmodule.exports = {...base};",
        ),
        ("a spread in project", "module.exports = {project: {...p}};"),
        (
            "a spread in project.ios",
            "module.exports = {project: {ios: {...p}}};",
        ),
        (
            "a spread in commands",
            "module.exports = {commands: [...c]};",
        ),
        ("a computed key at the top", "module.exports = {[k]: {}};"),
        (
            "a computed key in project",
            "module.exports = {project: {[k]: {}}};",
        ),
        (
            "a spread in a const passed whole",
            "const dependencies = {...a};\nmodule.exports = {dependencies};",
        ),
    ] {
        let got = answer(body);
        assert!(matches!(got, Ok(Some(_))), "{construct}: {got:?}");
    }
    assert_eq!(
        because(&[(CONFIG, "const fs = require('fs');\nmodule.exports = {};")]).as_deref(),
        Some("react-native.config.js line 1: require('fs'), a module the reader does not read")
    );
}

#[test]
fn what_can_reach_the_environment_or_code_unnamed_is_no_key() {
    // Recipe tree keys no environment and no code outside the checkout either, so each is refused.
    for (construct, body) in [
        (
            "an aliased require",
            "const r = require;\nr('fs');\nmodule.exports = {};",
        ),
        ("a require of a name", "module.exports = require(name);"),
        (
            "module.require",
            "module.require('fs');\nmodule.exports = {};",
        ),
        (
            "require.main.require",
            "require.main.require('fs');\nmodule.exports = {};",
        ),
        (
            "require.cache",
            "delete require.cache[k];\nmodule.exports = {};",
        ),
        (
            "require['resolve']",
            "module.exports = {dependencies: {x: {root: require['resolve']('x')}}};",
        ),
        (
            "require.resolve as a value",
            "const r = require.resolve;\nmodule.exports = {};",
        ),
        (
            "process.getBuiltinModule",
            "const fs = process.getBuiltinModule('fs');\nmodule.exports = {};",
        ),
        (
            "process.binding",
            "process.binding('fs');\nmodule.exports = {};",
        ),
        ("eval", "module.exports = eval('({})');"),
        (
            "new Function",
            "module.exports = new Function('return {}')();",
        ),
        (
            "createRequire",
            "const r = createRequire(__filename);\nmodule.exports = {};",
        ),
        ("globalThis", "module.exports = globalThis.config;"),
        ("global", "module.exports = global.config;"),
        (
            "this",
            "module.exports = (function () { return this; })().config;",
        ),
        (
            "fetch",
            "fetch('https://example.invalid/c');\nmodule.exports = {};",
        ),
        (
            "module.constructor",
            "module.constructor._load('fs');\nmodule.exports = {};",
        ),
        ("arguments", "module.exports = arguments[0];"),
        (
            "child_process",
            "require('child_process').execSync('env');\nmodule.exports = {};",
        ),
        (
            "the process module",
            "const p = require('node:process');\nmodule.exports = {};",
        ),
        (
            "a dynamic import of a name",
            "module.exports = {}; import(name);",
        ),
        (
            "process.env by a name in a variable",
            "module.exports = {x: process.env[k]};",
        ),
        (
            "process.env destructured",
            "const {A} = process.env;\nmodule.exports = {};",
        ),
        (
            "process.env passed whole",
            "f(process.env);\nmodule.exports = {};",
        ),
        ("process passed whole", "f(process);\nmodule.exports = {};"),
        // Inside a template's `${...}`, which the string mask hides: the scan reads it as code.
        (
            "eval in a substitution",
            "const s = `${eval(x)}`;\nmodule.exports = {};",
        ),
        (
            "a require in a substitution",
            "const s = `${require(name)}`;\nmodule.exports = {};",
        ),
    ] {
        let got = answer(body);
        assert!(got.is_err(), "{construct}: {got:?}");
    }
    assert_eq!(
        answer("module.exports = {x: process.env[k]};"),
        Err(
            "react-native.config.js line 1: reads process.env by a name the reader cannot read: no key can hold \
             what it reads"
                .to_string()
        )
    );
    // The environment in a template's substitution was `off` to the text scan, which hid the substitution: the
    // tokenizer reads it, so the variable is named (and keyed) and the template, no string the reader knows, a doubt.
    let sub =
        pick(&[(CONFIG, "module.exports = {x: `${process.env.SECRET}`};")]).expect("no refusal");
    assert_eq!(
        sub.tree_because.as_deref(),
        Some("react-native.config.js line 1: a template whose substitution is no string the reader knows")
    );
    assert_eq!(sub.env, ["SECRET".to_string()].into());
}

#[test]
fn every_environment_variable_a_config_names_is_named_for_the_key() {
    let named = env(
        "module.exports = {a: process.env.A, b: process.env['B'], c: process.env[\"C\"], d: process.env?.D, e: \
         process.env?.['E']};",
    );
    let want: BTreeSet<String> = ["A", "B", "C", "D", "E"].map(String::from).into();
    assert_eq!(named, want);
    // Under recipe tree too: the tree keys the files, never the environment.
    let tree = pick(&[(
        CONFIG,
        "const fs = require('fs');\nmodule.exports = {x: process.env.F};",
    )])
    .expect("tree");
    assert!(tree.tree_because.is_some());
    assert_eq!(tree.env, ["F".to_string()].into());
}

#[test]
fn a_path_a_config_names_outside_the_checkout_is_no_key() {
    // The CLI reads a dependency from its root (cli-config loadConfig.ts 141-148 at v20.2.0), codegen reads its
    // package.json and specs, and neither recipe keys a file outside the checkout.
    for root in ["../outside/x", "/opt/shared/x", "libs/../../x"] {
        let body = format!("module.exports = {{dependencies: {{x: {{root: '{root}'}}}}}};");
        let got = answer(&body);
        assert!(
            got.as_ref()
                .is_err_and(|why| why.contains("dependencies.x.root") && why.contains("outside")),
            "{root}: {got:?}"
        );
    }
    let inside = "module.exports = {dependencies: {x: {root: './libs/x'}}};";
    assert_eq!(answer(inside), Ok(None));
    // A path the grammar evaluates is placed as a literal is: from `__dirname`, React Native's path, where
    // `require.resolve` looks packages up.
    for (body, why) in [
        (
            "const path = require('path');\nmodule.exports = {dependencies: {x: {root: path.join(__dirname, '..', 'x')}}};",
            "dependencies.x.root ../x is outside the workspace",
        ),
        (
            "module.exports = {dependencies: {x: {root: process.env.A ? 'libs/x' : '/opt/x'}}};",
            "dependencies.x.root /opt/x is outside the workspace",
        ),
        (
            "module.exports = {reactNativePath: '../react-native'};",
            "reactNativePath ../react-native is outside the workspace",
        ),
        (
            "const path = require('path');\nmodule.exports = {dependencies: {x: {root: require.resolve('x/package.json', \
             {paths: [path.resolve(__dirname, '..')]})}}};",
            "require.resolve's paths .. is outside the workspace",
        ),
    ] {
        assert_eq!(answer(body), Err(why.to_string()), "{body}");
    }
    let installed = "const path = require('path');\nmodule.exports = {dependencies: {x: {root: \
                     path.dirname(require.resolve('x/package.json'))}}};";
    assert_eq!(answer(installed), Ok(None));
}
