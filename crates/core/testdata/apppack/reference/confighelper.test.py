#!/usr/bin/env python3
"""The helper's table test: python3 -I confighelper.test.py (exit 1 on any failing case).

A helper whose every call names a package (read by the strict grammar): `const f =
(name) => path.dirname(require.resolve(`${name}/package.json`))` called only as `f('<package>')` is recipe RN; each
condition it rests on, broken, is a doubt naming its line and construct. The Rust table is
apppack/recipe_rn/tests_helper.rs, and the golden file holds both readers' answers to every text here.
"""
import hashlib
import importlib.util
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def _load(name):
    spec = importlib.util.spec_from_file_location(name.replace(".", "_"), HERE / name)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


_r, _t = _load("recipe.py"), _load("recipe.test.py")
CFG = "react-native.config.js"

# (construct, text, want), want ("rn",), ("tree", a reason it holds) or ("off", what its reason starts with).
ARROW = "const rootOf = (name) => path.dirname(require.resolve(`${name}/package.json`, {paths: [__dirname]}));"
CALLS = "'lib-b': {root: rootOf('lib-b')}, '@s/c': {root: rootOf('@s/c')}"
OTHER = "the helper `rootOf` used other than called with one package's name"
TEMPLATE = "require.resolve of a name the reader cannot read"
NOT_A_PACKAGE = "which may find a file of the checkout; the reader reads only a package's name there"


def config(decl, deps):
    return f"const path = require('path');\n{decl}\nmodule.exports = {{dependencies: {{{deps}}}}};"


def with_(decl):
    return config(decl, CALLS)


def call(c):
    return config(ARROW, f"x: {{root: {c}}}")


HELPER = [
    ("an arrow with parentheses (corpus row 80)", with_(ARROW), ("rn",)),
    ("a bare arrow", with_("const rootOf = name => path.dirname(require.resolve(`${name}/package.json`));"), ("rn",)),
    ("a block arrow", with_("const rootOf = (name) => {\n  return path.dirname(require.resolve(`${name}/package.json`));\n};"),
     ("rn",)),
    ("a scoped package", call("rootOf('@a/b')"), ("rn",)),
    ("an arrow's expression within 512 characters", with_("const rootOf = (name) => path.dirname(" + " " * 450
                                                          + "require.resolve(`${name}/package.json`));"), ("rn",)),
    ("an arrow's expression past 512 characters", with_("const rootOf = (name) => path.dirname(" + " " * 500
                                                        + "require.resolve(`${name}/package.json`));"), ("rn",)),
    ("a block comment between the name and its call", call("rootOf /* lib */ ('lib-b')"), ("rn",)),
    ("a line comment between the name and its call", call("rootOf // lib\n('lib-b')"), ("rn",)),
    ("a call across a line break, still a call", call("rootOf\n('lib-b')"), ("rn",)),
    ("a builtin's name", call("rootOf('node:fs')"), ("tree", NOT_A_PACKAGE)),
    ("a percent sign", call("rootOf('%2e%2e')"), ("tree", NOT_A_PACKAGE)),
    ("a function expression", with_("const rootOf = function (name) { return path.dirname(require.resolve("
                                    "`${name}/package.json`)); };"), ("tree", "line 2: `function`, which the reader does not read")),
    ("a .. segment in the middle", call("rootOf('a/../../x')"), ("tree", NOT_A_PACKAGE)),
    ("a scoped name that climbs", call("rootOf('@a/../x')"), ("tree", NOT_A_PACKAGE)),
    ("a name ending in ..", call("rootOf('a/..')"), ("tree", NOT_A_PACKAGE)),
    ("a relative name", call("rootOf('./x')"), ("tree", NOT_A_PACKAGE)),
    ("an absolute name", call("rootOf('/opt/x')"), ("tree", NOT_A_PACKAGE)),
    ("a drive's colon", call("rootOf('C:/x')"), ("tree", NOT_A_PACKAGE)),
    ("a backslash", call("rootOf('C:\\\\x')"), ("tree", NOT_A_PACKAGE)),
    ("a file: URL", call("rootOf('file:x')"), ("tree", NOT_A_PACKAGE)),
    ("an empty name, which makes an absolute path", call("rootOf('')"), ("tree", NOT_A_PACKAGE)),
    ("a second argument", call("rootOf('lib-b', 'x')"), ("tree", OTHER)),
    ("a spread argument", call("rootOf(...names)"), ("tree", OTHER)),
    ("a name the scan cannot read", call("rootOf(n)"), ("tree", OTHER)),
    ("a template argument", call("rootOf(`lib-b`)"), ("tree", OTHER)),
    ("an optional call", call("rootOf?.('lib-b')"), ("tree", OTHER)),
    ("a tagged template", call("rootOf`lib-b`"), ("tree", OTHER)),
    ("call", call("rootOf.call(null, 'lib-b')"), ("tree", OTHER)),
    ("passed to map", call("['lib-b'].map(rootOf)[0]"), ("tree", "line 3: `.` after a value")),
    ("new", call("new rootOf('lib-b')"), ("tree", "line 3: `new`, which the reader does not read")),
    ("aliased", config(f"{ARROW}\nconst g = rootOf;", CALLS), ("tree", OTHER)),
    ("assigned", config(f"{ARROW}\nrootOf = null;", CALLS), ("tree", "line 3: an expression statement (`rootOf`)")),
    ("exported", f"const path = require('path');\n{ARROW}\nmodule.exports = {{rootOf, dependencies: {{{CALLS}}}}};",
     ("tree", OTHER)),
    ("shadowed by a parameter", config(f"{ARROW}\nconst g = (rootOf) => rootOf('./x');", CALLS),
     ("tree", "line 3: the helper's parameter `rootOf`, a name the reader does not bind")),
    ("shadowed by a var", config(f"{ARROW}\nfunction h() {{ var rootOf = (n) => n; return 1; }}", CALLS),
     ("tree", "line 3: a function declaration")),
    ("shadowed by a function", config(f"{ARROW}\n{{ function rootOf(n) {{ return n; }} }}", CALLS),
     ("tree", "line 3: a block")),
    ("shadowed by a catch binding", config(f"{ARROW}\ntry {{}} catch (rootOf) {{}}", CALLS),
     ("tree", "line 3: a `try` statement")),
    ("in a template's substitution", config(f"{ARROW}\nconst s = `${{rootOf}}`;", CALLS), ("tree", OTHER)),
    ("a let", with_("let rootOf = (name) => require.resolve(`${name}/package.json`);"), ("tree", "line 2: a `let` declaration")),
    ("two parameters", with_("const rootOf = (name, more) => require.resolve(`${name}/package.json`);"),
     ("tree", "line 2: `name`, a name no const binds")),
    ("a default", with_("const rootOf = (name = 'x') => require.resolve(`${name}/package.json`);"),
     ("tree", "line 2: `name`, a name no const binds")),
    ("a rest parameter", with_("const rootOf = (...name) => require.resolve(`${name}/package.json`);"),
     ("tree", "line 2: `...`, which the reader does not read here")),
    ("a destructured parameter", with_("const rootOf = ({name}) => require.resolve(`${name}/package.json`);"),
     ("tree", "line 2: `=>` where a statement should end")),
    ("a named function expression", with_("const rootOf = function g(name) { return require.resolve(`${name}/package.json`); };"),
     ("tree", "line 2: `function`, which the reader does not read")),
    ("an async arrow", with_("const rootOf = async (name) => require.resolve(`${name}/package.json`);"),
     ("tree", "line 2: `async`, which the reader does not read")),
    ("the parameter used again", with_("const rootOf = (name) => name && require.resolve(`${name}/package.json`);"),
     ("tree", "line 2: the helper's parameter `name` used other than as `${name}/package.json` in require.resolve")),
    ("another name in the template", with_("const rootOf = (name) => require.resolve(`${name}/${dir}/package.json`);"),
     ("tree", TEMPLATE)),
    ("the parameter twice in the template", with_("const rootOf = (name) => require.resolve(`${name}/${name}`);"),
     ("tree", TEMPLATE)),
    ("a .. segment after the parameter", with_("const rootOf = (name) => require.resolve(`${name}/../package.json`);"),
     ("tree", TEMPLATE)),
    ("no slash after the parameter", with_("const rootOf = (name) => require.resolve(`${name}-native/package.json`);"),
     ("tree", TEMPLATE)),
    ("the parameter not first", with_("const rootOf = (name) => require.resolve(`node_modules/${name}/package.json`);"),
     ("tree", TEMPLATE)),
    ("a parameter the module names", with_("const rootOf = (__dirname) => require.resolve(`${__dirname}/package.json`);"),
     ("tree", "line 2: the helper's parameter `__dirname`, a name the reader does not bind")),
    ("the template after the helper's body", with_("const rootOf = (name) => 0;\nconst r = require.resolve("
                                                   "`${name}/package.json`);"), ("tree", TEMPLATE)),
    ("the body ended by a line break", with_("const rootOf = (name) => 0\nrequire.resolve(`${name}/package.json`);"),
     ("tree", "line 3: an expression statement (`require`)")),
    ("the parameter declared again", with_(f"{ARROW}\nvar name = './x';"), ("tree", "line 3: a `var` declaration")),
    ("a concatenation after the template", with_("const rootOf = (name) => require.resolve(`${name}/package.json` + tail);"),
     ("tree", "line 2: `+` where `)` should come")),
    ("the template after a block body", with_("const rootOf = (name) => { return 1; };\nconst r = require.resolve("
                                              "`${name}/package.json`);"), ("tree", TEMPLATE)),
    ("a member of the same name", call("lib.rootOf('lib-b') || rootOf('lib-b')"), ("tree", "line 3: `lib`, a name no const binds")),
    ("passed beside a string", call("[].concat(rootOf, 'lib-b')[1]"), ("tree", "line 3: `.` after a value")),
    ("the parameter set in another substitution", with_("const rootOf = (name) => [`${name = dir}`, require.resolve("
                                                        "`${name}/package.json`)][1];"), ("tree", "line 2: `[` after a value")),
    ("exported as a const", "import path from 'path';\nexport const rootOf = (name) => path.dirname(require.resolve("
     "`${name}/package.json`));\nexport default {dependencies: {" + CALLS + "}};", ("tree", "line 2: a named export or a re-export")),
    ("a regular expression beside it", config(f"{ARROW}\nconst re = /x/;", CALLS),
     ("off", "line 3: a `/` outside a comment (a regular expression or a division), and the text names require")),
    ("a regular expression with no word that reaches", f"const re = /x/;\n{ARROW}".replace("require.resolve", "resolveIt"),
     ("tree", "line 1: a `/` outside a comment (a regular expression or a division)")),
    ("a second argument through arguments", with_("const rootOf = function (name) { return require.resolve("
                                                  "`${name}/package.json`, arguments[1]); };"), ("off", "line 2: uses arguments")),
    ("a key named as the helper", call("rootOf('lib-b'), rootOf: 1"), ("rn",)),
    ("spaces in the substitution", with_("const rootOf = (name) => require.resolve(`${ name }/package.json`);"), ("rn",)),
    ("called before it is declared", "const path = require('path');\nconst r = rootOf('lib-b');\nconst rootOf = (name) => "
     "path.dirname(require.resolve(`${name}/package.json`));\nmodule.exports = {dependencies: {x: {root: r}}};",
     ("tree", "line 2: `rootOf`, a name no const binds")),
    ("its result called", call("rootOf('lib-b')('./x')"), ("tree", "line 3: `(` after a value")),
]



def helper(text, want):
    files = dict(_t.BASE, **{CFG: text.encode()})
    rows = [(p, hashlib.sha256(b).hexdigest(), "100644") for p, b in files.items()]
    out, _ = _r.recipe(rows, lambda p: files.get(p))
    recipe, why = out["recipe"], out["facts"].get("tree_because") or out["facts"].get("off") or ""
    if want[0] == "rn":
        return recipe == "rn"
    if want[0] == "off":
        return recipe == "off" and why.startswith(f"{CFG} {want[1]}")
    return recipe == "tree" and want[1] in why


def main():
    cases = [(f"{w[0]}: {c}", helper(t, w)) for c, t, w in HELPER]
    bad = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("ok   " if ok else "FAIL ") + name)
    print(f"{len(cases) - len(bad)} of {len(cases)} passed")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
