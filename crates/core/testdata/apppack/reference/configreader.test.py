#!/usr/bin/env python3
"""The table test of configreader.py: python3 -I configreader.test.py (exit 1 on any failing case).

Made-up configs, one per construct of the corpus of real ones, the
reviews' adversarial configs (crates/core/testdata/apppack/review-fixtures.json, review2-fixtures.json), and each
production of the grammar with its nearest negative (grammar-cases.json), each with the answer the strict reader gives
: recipe RN, the tree (a doubt naming its line), or off. The Rust port answers the same tables in
apppack/recipe_rn/tests_reads.rs, tests_hidden.rs and strict/tests.rs (the helper's is confighelper.test.py), and the
golden files hold both readers' answers to every text here, reason for reason.
"""
import hashlib
import importlib.util
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
TESTDATA = HERE.parent


def _load(name):
    spec = importlib.util.spec_from_file_location(name.replace(".", "_"), HERE / name)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


_c, _r, _t = _load("configreader.py"), _load("recipe.py"), _load("recipe.test.py")
_rules = _load("configrules.py")
CFG = "react-native.config.js"

RN = [  # past the keyed text, only the environment (keyed by name) and what is installed
    "module.exports = {dependencies: {...(process.env.NO_FLIPPER ? {'react-native-flipper': {platforms: {ios: null}}} "
    ": {})}};",
    # require('node:path'), a root by require.resolve of a package's name (corpus rows 27 and 43), a conditional spread
    "const path = require(\"node:path\");\nconst extra = process.env.EXTRA_LIBS === \"1\";\nmodule.exports = "
    "{dependencies: {\"lib-a\": {platforms: {android: null}}, ...(extra ? {\"lib-b\": {root: "
    "path.dirname(require.resolve(\"lib-b/package.json\"))}} : {})}};",
    "const path = require('path');\nmodule.exports = {dependencies: {x: {root: path.join(__dirname, 'libs/x')}}};",
    "module.exports = {dependencies: {x: {root: require('path').resolve(__dirname, 'libs/x')}}};",
    "const name = 'x';\nmodule.exports = {dependencies: {[name]: {root: __dirname}}};",
    "const extra = {};\nconst phases = [];\nmodule.exports = {dependencies: {x: {platforms: {ios: {...extra, "
    "scriptPhases: [...phases]}}}}};",
    "module.exports = {dependencies: {x: {root: require.resolve('x/package.json')}}};",
    "module.exports = {dependencies: {x: {root: require.resolve('x/package.json', {paths: [__dirname]})}}};",
    "const path = require('path');\nmodule.exports = {dependencies: {x: {root: path.dirname(require.resolve("
    "'x/package.json', {paths: [__dirname]}))}}};",
    # Another platform's sourceDir, whatever its value, and a top-level sourceDir, which the CLI's schema ignores.
    "const path = require('path');\nmodule.exports = {project: {android: {sourceDir: path.join(__dirname, 'android')}}};",
    "const x = 'w';\nmodule.exports = {project: {'windows': {sourceDir: x}, android: {appName: 'a', sourceDir: 'android'}}};",
    "module.exports = {sourceDir: './ios'};",
    "const config = {dependencies: {}};\nif (process.env.HYBRID) { config.dependencies['x'] = {platforms: {ios: null}}; "
    "}\nmodule.exports = config;",
    "module.exports = {dependencies: {x: {platforms: {ios: process.env.NO_X ? null : {}}}}};",
    "module.exports = {project: {android: {sourceDir: './android'}, windows: {sourceDir: 'w'}}};",
    # a root by require.resolve of a template in a helper whose every call names a package (corpus row 80)
    "const path = require('path');\nconst rootOf = (name) => path.dirname(require.resolve(`${name}/package.json`, "
    "{paths: [__dirname]}));\nmodule.exports = {dependencies: {'lib-b': {root: rootOf('lib-b')}}};",
]
TREE = [  # reads a file the reader does not, or what the grammar does not hold
    "const b = require('./base');\nmodule.exports = {};", "const fs = require('fs');\nmodule.exports = {};",
    "module.exports = require('some-pkg/react-native.config');", "const pkg = require('../package.json');\nmodule.exports = {};",
    "import base from './base';\nexport default base;", "import type {Config} from 'x';\nexport default {};",
    "module.exports = {}; import('fs');", "export default {at: import.meta.url};",
    "const base = {};\nmodule.exports = {...base};", "module.exports = {project: {...p}};",
    "module.exports = {project: {ios: {...p}}};", "module.exports = {commands: [...c]};", "module.exports = {[k]: {}};",
    "module.exports = {project: {[k]: {}}};", "const dependencies = {...a};\nmodule.exports = {dependencies};",
    "module.exports = {project: {macos: {sourceDir: './macos'}}};", "module.exports = {project: {visionos: {sourceDir: 'v'}}};",
    "module.exports = {project: {ios: {['sourceDir']: 'native/ios'}}};",
    "module.exports = {project: {ios: {sourc\\u0065Dir: 'native/ios'}}};",
    "module.exports = {project: {ios: {'sourc\\u0065Dir': 'native/ios'}}};",
    "const project = {ios: {}};\nmodule.exports = {project, dependencies: {x: (() => { project.ios.sourceDir = "
    "'native/ios'; return {}; })()}};",
    "const project = {ios: {}};\nmodule.exports = {project, dependencies: {x: Object.assign(project.ios, {sourceDir: "
    "'native/ios'})}};",
    "const project = {ios: {}};\nmodule.exports = {project, dependencies: {x: {root: (project.ios.sourceDir = "
    "'native/ios')}}};",
    # Recipe RN under the text scan: a member of a const, a name nothing binds.
    "module.exports = {project: {android: {sourceDir: path.join(a, 'android')}}};",
    "module.exports = {project: {'windows': {sourceDir: x}, android: {appName: 'a', sourceDir: 'android'}}};",
    "const pkg = {name: 'x'};\nmodule.exports = {dependencies: {[pkg.name]: {root: __dirname}}};",
    "const phases = [];\nmodule.exports = {dependencies: {x: {platforms: {ios: {...extra, scriptPhases: [...phases]}}}}};",
    # `off` to the text scan, which hid the substitution: the variable is named, the template no string the reader knows.
    "module.exports = {x: `${process.env.SECRET}`};",
]
OFF = [  # can reach the environment or code the text does not show; recipe tree keys neither
    "const r = require;\nr('fs');\nmodule.exports = {};", "module.exports = require(name);",
    "module.require('fs');\nmodule.exports = {};", "require.main.require('fs');\nmodule.exports = {};",
    "delete require.cache[k];\nmodule.exports = {};",
    "module.exports = {dependencies: {x: {root: require['resolve']('x')}}};",
    "const r = require.resolve;\nmodule.exports = {};",
    "const fs = process.getBuiltinModule('fs');\nmodule.exports = {};", "process.binding('fs');\nmodule.exports = {};",
    "module.exports = eval('({})');", "module.exports = new Function('return {}')();",
    "const r = createRequire(__filename);\nmodule.exports = {};", "module.exports = globalThis.config;",
    "module.exports = global.config;", "module.exports = (function () { return this; })().config;",
    "fetch('https://example.invalid/c');\nmodule.exports = {};", "module.constructor._load('fs');\nmodule.exports = {};",
    "module.exports = arguments[0];", "require('child_process').execSync('env');\nmodule.exports = {};",
    "const p = require('node:process');\nmodule.exports = {};", "module.exports = {}; import(name);",
    "module.exports = {x: process.env[k]};", "const {A} = process.env;\nmodule.exports = {};",
    "f(process.env);\nmodule.exports = {};", "f(process);\nmodule.exports = {};",
    "module.exports = {re: /x/, x: process.env.A};", "const s = `${eval(x)}`;\nmodule.exports = {};",
    "const s = `${require(name)}`;\nmodule.exports = {};",
]

SECRET = ("module.exports = {project: {ios: {sourceDir: 'apple'}}, dependencies: {x: {platforms: {ios: process.env.SECRET ? "
          "null : {}}}}};")
LINKED_UNLESS_ON = "module.exports = {dependencies: {x: {platforms: {ios: on ? null : {}}}}};\n"
ESCAPED = "which may find a file of the checkout"

# What a config can hide from a reader: (construct, text, want), want one of
# ("rn", variables named, sourceDir 'apple' read), ("tree", reasons it holds), ("off", what its reason starts with).
HIDDEN = [
    ("a re-export of the default", "export { default } from './base.config.js';\n",
     ("tree", ["line 1: a named export or a re-export"])),
    ("a re-export of everything", "export * from './base.config.js';\n", ("tree", ["line 1: a named export or a re-export"])),
    ("require.resolve of a relative file", "let on = false;\ntry { require.resolve('./feature.js'); on = true; } catch "
     "(e) {}\nmodule.exports = {dependencies: {x: {platforms: {ios: on ? {} : null}}}};",
     ("tree", ["line 1: a `let` declaration", "line 2: a `try` statement"])),
    ("require.resolve of a template", "module.exports = {dependencies: {x: {root: require.resolve(`${n}/package.json`)}}};",
     ("tree", ["line 1: require.resolve of a name the reader cannot read"])),
    ("require.resolve of a package's path that climbs out", "module.exports = {dependencies: {x: {root: "
     "require.resolve('x/../../feature.js')}}};", ("tree", [f"line 1: require.resolve('x/../../feature.js'), {ESCAPED}"])),
    ("require.resolve of an absolute path", "module.exports = {dependencies: {x: {root: require.resolve('/opt/x.js', "
     "{paths: [__dirname]})}}};", ("tree", [f"line 1: require.resolve('/opt/x.js'), {ESCAPED}"])),
    ("require.resolve of a concatenation", "module.exports = {dependencies: {x: {root: require.resolve('x' + tail)}}};",
     ("tree", [f"line 1: require.resolve('x'), {ESCAPED}"])),
    ("two sourceDirs in project.ios", "module.exports = {project: {ios: {sourceDir: 'apple', sourceDir: 'ios'}}};",
     ("tree", ["line 1: the key `sourceDir` twice"])),
    ("two project keys, each with a sourceDir", "module.exports = {project: {ios: {sourceDir: 'apple'}}, project: {ios: "
     "{sourceDir: 'ios'}}};", ("tree", ["line 1: the key `project` twice"])),
    ("an export chosen by the environment", "module.exports = process.env.ALT ? {project: {ios: {sourceDir: 'alt-ios'}}} "
     ": {project: {ios: {sourceDir: 'ios'}}};", ("tree", ["line 1: the export is no object literal"])),
    ("module.exports assigned twice", "module.exports = {project: {ios: {sourceDir: 'ios'}}};\nmodule.exports = "
     "{project: {ios: {sourceDir: 'apple'}}};", ("tree", ["line 2: `module` after the export; the export comes last"])),
    ("a comment a carriage return ends", "// note\r" + SECRET, ("rn", {"SECRET"}, True)),
    ("a comment a line separator ends", "// note\u2028" + SECRET, ("rn", {"SECRET"}, True)),
    ("a comment a paragraph separator ends", "// note\u2029" + SECRET, ("rn", {"SECRET"}, True)),
    ("an HTML-like comment", "module.exports = {\n  <!-- dependencies: {\n  project: {ios: {sourceDir: 'apple'}},\n};",
     ("tree", ["line 2: an HTML-like comment (`<!--` or `-->`)"])),
    ("an HTML-like closing comment", "--> x\nmodule.exports = {};", ("tree", ["line 1: an HTML-like comment (`<!--` or `-->`)"])),
    ("constructor by a string", "const f = (() => 0)['constructor'];\nmodule.exports = {dependencies: {x: {platforms: "
     "{ios: f('return process.env.SECRET')() ? null : {}}}}};",
     ("off", "line 1: reads the member constructor by a string, which can reach code or the environment")),
    ("process by a string member", "const p = globalObject['process'];\nmodule.exports = {};",
     ("off", "line 1: reads the member process by a string, which can reach code or the environment")),
    ("env by a string key", "const {['env']: e} = p;\nmodule.exports = {};",
     ("off", "line 1: reads the member env by a string, which can reach code or the environment")),
    ("constructor as a destructuring key", "const {constructor: F} = () => 0;\nmodule.exports = {x: F('return 1')()};",
     ("off", "line 1: uses constructor, which reaches the code of any function")),
    ("__proto__ as a key", "module.exports = {project: {ios: {__proto__: base}}};",
     ("off", "line 1: uses __proto__, which reaches what every object inherits")),
    ("__proto__ as a string key", "module.exports = {project: {ios: {'__proto__': base}}};",
     ("off", "line 1: uses __proto__, which reaches what every object inherits")),
    ("prototype written", "Object.prototype[k] = 'apple';\nmodule.exports = {};",
     ("off", "line 1: uses prototype, which reaches what every object inherits")),
    ("getPrototypeOf", "Object.getPrototypeOf({})[k] = 'apple';\nmodule.exports = {};",
     ("off", "line 1: uses getPrototypeOf, which reaches what every object inherits")),
    ("a WebSocket", "const s = new WebSocket('ws://x');\nmodule.exports = {};", ("off", "line 1: uses WebSocket")),
    ("an export of another object's dependencies", "const c = {dependencies: {project: {ios: {sourceDir: 'apple'}}}};\n"
     "module.exports = c.dependencies;", ("tree", ["line 2: `.` after a value, which the reader does not read"])),
    ("a computed sourceDir in another object's dependencies", "const c = {dependencies: {project: {ios: {['source' + "
     "'Dir']: 'apple'}}}};\nmodule.exports = c.dependencies;",
     ("tree", ["line 1: a spread or a computed key outside the exported dependencies"])),
    ("project.ios as a shorthand set by a member", "const ios = {};\nios['source' + 'Dir'] = 'apple';\nmodule.exports = "
     "{project: {ios}};", ("tree", ["line 2: `+` where `]` should come"])),
    ("project as a shorthand aliasing android", "const project = {android: {sourceDir: 'apple'}};\nproject.ios = "
     "project.android;\nmodule.exports = {project};", ("tree", ["line 2: `.` after a value, which the reader does not read"])),
    ("project.ios as a conditional", "const android = null;\nmodule.exports = {project: {ios: flag ? android : "
     "{sourceDir: 'apple'}}};", ("tree", ["line 2: `flag`, a name no const binds"])),
    ("project.ios from Object.fromEntries", "module.exports = {project: {ios: Object.fromEntries([['source' + 'Dir', "
     "'apple']])}};", ("tree", ["line 1: `Object`, a name no const binds"])),
    ("project as a getter", "module.exports = {get project() { return {ios: {sourceDir: 'apple'}}; }};",
     ("tree", ["line 1: `get` with no value, as a method or an accessor"])),
    ("project as a string key's value", "module.exports = {'project': p};", ("tree", ["line 1: `p`, a name no const binds"])),
    ("module.exports given a property", "module.exports = {};\nObject.defineProperty(module.exports, 'project', {value: "
     "{ios: {sourceDir: 'apple'}}});", ("tree", ["line 2: `Object` after the export; the export comes last"])),
    ("module.exports' project set after", "module.exports = {};\nmodule.exports.project = {ios: {sourceDir: 'apple'}};",
     ("tree", ["line 2: `module` after the export; the export comes last"])),
    ("a function exported", "module.exports = () => ({project: {ios: {sourceDir: 'apple'}}});",
     ("tree", ["line 1: an arrow function"])),
    ("exports used", "exports = module.exports = {project: {ios: {}}};\nexports.project.ios.x = 1;",
     ("tree", ["line 1: an expression statement (`exports`)"])),
    ("both module.exports and export", "module.exports = {};\nexport default {};",
     ("tree", ["line 2: `export` after the export; the export comes last"])),
    ("an exported const used beyond its dependencies", "const config = {project: {ios: {}}};\nconfig.project.ios['source'"
     " + 'Dir'] = 'apple';\nmodule.exports = config;", ("tree", ["line 2: `.` where `=` should come"])),
    ("an exported const in a template's substitution", "const config = {project: {ios: {}}};\nconst s = "
     "`${config.project.ios.x = 1}`;\nmodule.exports = config;", ("tree", ["line 2: `.` after a value, which the reader does not read"])),
    ("an exported let", "let config = {};\nmodule.exports = config;", ("tree", ["line 1: a `let` declaration"])),
    ("a spread in another object's dependencies", "const extra = {dependencies: {...more}};\nmodule.exports = "
     "{dependencies: {}};", ("tree", ["line 1: a spread or a computed key outside the exported dependencies",
                                      "line 1: `more`, a name no const binds"])),
    ("a spread in a const the exported dependencies name (corpus row 22's shape: the position rule)",
     "const dependencies = {...(process.env.X ? {x: {}} : {})};\nmodule.exports = {dependencies};",
     ("tree", ["line 1: a spread or a computed key outside the exported dependencies"])),
    ("a carriage return in a quoted string", "module.exports = {a: 'x\ry'};", ("tree", ["line 1: a string left open"])),
    ("require.resolve of the package's own imports", "module.exports = {dependencies: {x: {root: "
     "require.resolve('#lib/x')}}};", ("tree", [f"line 1: require.resolve('#lib/x'), {ESCAPED}"])),
    ("require.resolve of a path with a drive", "module.exports = {dependencies: {x: {root: require.resolve('c:/x')}}};",
     ("tree", [f"line 1: require.resolve('c:/x'), {ESCAPED}"])),
    ("a module that reaches the network", "const h = require('http');\nmodule.exports = {};",
     ("off", "line 1: requires http, which can reach the network")),
    # Each a wrong hit of the text scan.
    ("an HTML-like comment in a substitution",
     "const x = `${1 <!-- }`\n}`; const on = process.env.NO_X; const y = `/* `; /* */\n" + LINKED_UNLESS_ON,
     ("off", "line 1: an HTML-like comment (`<!--` or `-->`), and the text names process")),
    ("an HTML-like closing comment in a substitution",
     "const x = `${1\n--> }`\n}`; const on = process.env.NO_X; const y = `/* `; /* */\n" + LINKED_UNLESS_ON,
     ("off", "line 2: an HTML-like comment (`<!--` or `-->`), and the text names process")),
    ("a hashbang holding a backtick", "#!`\nconst on = process.env.NO_X; const t = ``; // `\n" + LINKED_UNLESS_ON,
     ("off", "line 1: a `#` (a hashbang or a private name), and the text names process")),
    ("a member taken of the exported literal",
     "module.exports = {dependencies: {project: {ios: {sourceDir: 'apple'}}}}.dependencies;",
     ("tree", ["line 1: `.` after a value, which the reader does not read"])),
    ("an index taken of the exported literal",
     "module.exports = {dependencies: {project: {ios: {sourceDir: 'apple'}}}}['dependencies'];",
     ("tree", ["line 1: `[` after a value, which the reader does not read"])),
    ("require.resolve of a workspace package's file", "const on = require.resolve('flags/on.js');\nmodule.exports = {};",
     ("tree", [f"line 1: require.resolve('flags/on.js'), {ESCAPED}"])),
    ("require.resolve of a package's main file", "const on = require.resolve('flags');\nmodule.exports = {};",
     ("tree", [f"line 1: require.resolve('flags'), {ESCAPED}"])),
    ("a helper over a file of the package", "const has = (n) => require.resolve(`${n}/on.js`);\nmodule.exports = "
     "{dependencies: {x: {root: has('flags')}}};", ("tree", ["line 1: require.resolve of a name the reader cannot read"])),
    ("a duplicate project, the last of which JavaScript keeps",
     "module.exports = {project: {ios: {sourceDir: 'decoy'}}, project: {}};\n", ("tree", ["line 1: the key `project` twice"])),
    ("an export that never runs", "if (0) module.exports = {project: {ios: {sourceDir: 'decoy'}}};\n",
     ("tree", ["line 1: `module` after an `if`"])),
    ("a top-level return", "if (!process.env.DECOY) return;\nmodule.exports = {project: {ios: {sourceDir: 'apple'}}};\n",
     ("tree", ["line 1: `return` after an `if`"])),
    # What stays recipe RN: the corpus's own shapes.
    ("an import of node:path", "import path from 'node:path';\nexport default {};", ("rn", set(), False)),
    ("an export as const", "export default {project: {ios: {sourceDir: 'apple'}}} as const;", ("rn", set(), True)),
    ("an exported const whose dependencies are set after (corpus row 01)", "const config = {project: {ios: {sourceDir: "
     "'apple'}}, dependencies: {}};\nif (process.env.HYBRID) {\n  config.dependencies['x'] = {platforms: {ios: null}};\n}"
     "\nmodule.exports = config;", ("rn", {"HYBRID"}, True)),
    ("a const exported by default, typed", "const config: Config = {project: {ios: {sourceDir: 'apple'}}};\nexport "
     "default config satisfies Config;", ("rn", set(), True)),
    ("dependencies built in a const passed by name (corpus row 02)", "const path = require('path');\nconst "
     "dependencies = {};\nif (process.env.EXTRA_LIBS === '1') {\n  dependencies['lib-b'] = {root: path.resolve(__dirname, "
     "'libraries/lib-b')};\n}\nmodule.exports = {dependencies, assets: ['./assets/fonts']};", ("rn", {"EXTRA_LIBS"}, False)),
    ("a spread in the export's dependencies", "module.exports = {dependencies: {...(process.env.NO_X ? {} : {x: "
     "{platforms: {ios: null}}})}};", ("rn", {"NO_X"}, False)),
    ("require.resolve of a package's file", "module.exports = {dependencies: {x: {root: "
     "require.resolve('@s/x/package.json', {paths: [__dirname]})}}};", ("rn", {"NODE_PATH"}, False)),
]

GRAMMAR = json.load(open(TESTDATA / "grammar-cases.json"))
REVIEWS = [json.load(open(TESTDATA / name)) for name in ("review-fixtures.json", "review2-fixtures.json")]


def run(extra):
    """recipe.py over recipe.test.py's base checkout with `extra` written over it: (recipe, why, env, ios_dirs)."""
    files = dict(_t.BASE, **{p: b.encode() for p, b in extra.items()})
    rows = [(p, hashlib.sha256(b).hexdigest(), "100644") for p, b in files.items()]
    out, _ = _r.recipe(rows, lambda p: files.get(p))
    f = out["facts"]
    return out["recipe"], f.get("tree_because") or f.get("off") or "", set(f.get("env", [])), f["ios_dirs"]


def kind(text):
    got = _c.read(text)
    return "off" if got["offs"] else "tree" if got["doubts"] else "rn"


def hidden(text, want):
    recipe, why, env, ios = run({CFG: text, "apple/Podfile": "pod", "apple/App.swift": "s"})
    if want[0] == "rn":
        return recipe == "rn" and env == want[1] and ("apple" in ios) == want[2]
    if want[0] == "off":
        return recipe == "off" and why.startswith(f"{CFG} {want[1]}") and why.endswith(": no key can hold what it reads")
    return recipe == "tree" and all(f"{CFG} {w}" in why for w in want[1])


def grammar(case):
    a, r = _c.read(case["accept"]), _c.read(case["reject"])
    reasons = r["offs"] if case["kind"] == "off" else r["doubts"]
    return not a["offs"] and not a["doubts"] and kind(case["reject"]) == case["kind"] and any(
        case["why"] in x for x in reasons)


def main():
    cases = [(f"{want}: {t[:70]!r}", kind(t) == want) for want, texts in (("rn", RN), ("tree", TREE), ("off", OFF))
             for t in texts]
    env = _c.read("module.exports = {a: process.env.A, b: process.env['B'], c: process.env[\"C\"], d: process.env?.D, e: "
                  "process.env?.['E']};")["env"]
    cases.append(("every environment variable the text names, and only those", env == {"A", "B", "C", "D", "E"}))
    places = _c.read("module.exports = {dependencies: {x: {root: '../outside/x'}, 'y-z': {root: \"libs/y\"}}};")["places"]
    cases.append(("a dependency's root is a place, relative to the config's folder",
                  places == [("dependencies.x.root", ("rel", "../outside/x")), ("dependencies.y-z.root", ("rel", "libs/y"))]))
    off = _rules.read_config(CFG, "module.exports = {dependencies: {x: {root: '/opt/x'}}};", "")["off"]
    cases.append(("a root outside the workspace is off", off == "dependencies.x.root /opt/x is outside the workspace"))
    cases += [(f"hidden: {c}", hidden(t, w)) for c, t, w in HIDDEN]
    cases += [(f"grammar: {g['production']}", grammar(g)) for g in GRAMMAR]
    # A doubt whose config names a variable: recipe tree, and the variable is a field of the key under it too.
    recipe, _, named, _ = run({CFG: "module.exports = {x: `${process.env.NO_X}`};"})
    cases.append(("a variable a doubtful config names is keyed under recipe tree", (recipe, named) == ("tree", {"NO_X"})))
    # The caps: past each, a doubt.
    consts = "".join(f"const c{i} = 1;\n" for i in range(4097)) + "module.exports = {};"
    cases.append(("more than 4096 consts", "line 4097: more than 4096 const declarations" in _c.read(consts)["doubts"]))
    long_text = "module.exports = {};" + " " * (1 << 20)
    cases.append(("more than 1048576 characters",
                  _c.read(long_text)["doubts"] == ["line 1: a config of more than 1048576 characters"]))
    # The review fixtures: every config once a wrong hit is no longer recipe RN.
    wrong_hits = ("exp_const_deps_set", "exp_const_instanceof", "exp_deps_member_alias", "exp_dup_ios", "exp_dup_project",
                  "exp_early_return", "exp_if_zero", "exp_in_unused_function", "exp_trailing_and", "exp_trailing_index",
                  "exp_trailing_member", "exp_trailing_member_esm", "hlp_call_then_call", "hlp_called_before",
                  "hlp_getter", "hlp_inner_default_arrow", "hlp_nul", "hlp_rest_percent", "lex_hashbang_tick",
                  "lex_html_close_in_subst", "lex_html_open_in_subst", "res_helper_probe", "res_paths_local",
                  "res_workspace_file", "res_workspace_main")
    for name in wrong_hits:
        cases.append((f"review 3b289982: {name} is no recipe RN", kind(REVIEWS[1]["configs"][name]) != "rn"))
    # A package of the checkout resolved by its name whose exports map sends package.json elsewhere: a doubt.
    resolved = "module.exports = {dependencies: {x: {root: require.resolve('flags/package.json')}}};"
    plain = run({CFG: resolved, "packages/flags/package.json": '{"name": "flags"}'})
    mapped = run({CFG: resolved, "packages/flags/package.json": '{"name": "flags", "exports": {"./package.json": "./on.json"}}'})
    cases.append(("a workspace package's own package.json is recipe RN", plain[0] == "rn"))
    cases.append(("an exports map over it is a doubt",
                  mapped[0] == "tree" and "packages/flags/package.json: an exports map, which may send flags/package.json "
                  "to another file" in mapped[1]))
    bad = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("ok   " if ok else "FAIL ") + name)
    print(f"{len(cases) - len(bad)} of {len(cases)} passed")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
