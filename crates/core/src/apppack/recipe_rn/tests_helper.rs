//! A helper whose every call names a package: `const f = (name) =>
//! path.dirname(require.resolve(`${name}/package.json`))` called only as `f('<package>')` is recipe RN; each
//! condition it rests on, broken, is a doubt naming its line and construct. The reference answers the same table in
//! `configreader.test.py` (`HELPER`).

use super::tests_config::{pick, CONFIG};

/// The helper of corpus row 80, made up: `decl` declares it, `deps` holds the calls.
fn config(decl: &str, deps: &str) -> String {
    format!("const path = require('path');\n{decl}\nmodule.exports = {{dependencies: {{{deps}}}}};")
}

const ARROW: &str =
    "const rootOf = (name) => path.dirname(require.resolve(`${name}/package.json`, {paths: [__dirname]}));";
const CALLS: &str = "'lib-b': {root: rootOf('lib-b')}, '@s/c': {root: rootOf('@s/c')}";

/// What the rules must answer: recipe RN, the tree with a reason holding this, or no key for a reason holding this.
#[derive(Debug)]
pub(super) enum Want {
    Rn,
    Tree(&'static str),
    Off(&'static str),
}
use Want::{Off, Rn, Tree};

const OTHER: &str = "the helper `rootOf` used other than called with one package's name";
const TEMPLATE: &str = "require.resolve of a name the reader cannot read";
const NOT_A_PACKAGE: &str =
    "which may find a file of the checkout; the reader reads only a package's name there";

pub(super) fn cases() -> Vec<(&'static str, String, Want)> {
    let with = |decl: &str| config(decl, CALLS);
    let call = |c: &str| config(ARROW, &format!("x: {{root: {c}}}"));
    vec![
        // Recipe RN: every call names a package.
        ("an arrow with parentheses (corpus row 80)", with(ARROW), Rn),
        ("a bare arrow", with("const rootOf = name => path.dirname(require.resolve(`${name}/package.json`));"), Rn),
        ("a block arrow", with("const rootOf = (name) => {\n  return path.dirname(require.resolve(`${name}/package.json`));\n};"), Rn),
        ("a scoped package", call("rootOf('@a/b')"), Rn),
        ("an arrow's expression within 512 characters", with(&format!("const rootOf = (name) => path.dirname({}require.resolve(`${{name}}/package.json`));", " ".repeat(450))), Rn),
        // The old scan's window was a limit of the text, not a meaning: the grammar reads the body whole.
        ("an arrow's expression past 512 characters", with(&format!("const rootOf = (name) => path.dirname({}require.resolve(`${{name}}/package.json`));", " ".repeat(500))), Rn),
        ("a block comment between the name and its call", call("rootOf /* lib */ ('lib-b')"), Rn),
        ("a line comment between the name and its call", call("rootOf // lib\n('lib-b')"), Rn),
        ("a call across a line break, still a call", call("rootOf\n('lib-b')"), Rn),
        // Recipe RN under the text scan, a doubt now: no package's name, or no arrow.
        ("a builtin's name", call("rootOf('node:fs')"), Tree(NOT_A_PACKAGE)),
        ("a percent sign", call("rootOf('%2e%2e')"), Tree(NOT_A_PACKAGE)),
        ("a function expression", with("const rootOf = function (name) { return path.dirname(require.resolve(`${name}/package.json`)); };"), Tree("line 2: `function`, which the reader does not read")),
        // Each condition broken.
        ("a .. segment in the middle", call("rootOf('a/../../x')"), Tree(NOT_A_PACKAGE)),
        ("a scoped name that climbs", call("rootOf('@a/../x')"), Tree(NOT_A_PACKAGE)),
        ("a name ending in ..", call("rootOf('a/..')"), Tree(NOT_A_PACKAGE)),
        ("a relative name", call("rootOf('./x')"), Tree(NOT_A_PACKAGE)),
        ("an absolute name", call("rootOf('/opt/x')"), Tree(NOT_A_PACKAGE)),
        ("a drive's colon", call("rootOf('C:/x')"), Tree(NOT_A_PACKAGE)),
        ("a backslash", call("rootOf('C:\\\\x')"), Tree(NOT_A_PACKAGE)),
        ("a file: URL", call("rootOf('file:x')"), Tree(NOT_A_PACKAGE)),
        ("an empty name, which makes an absolute path", call("rootOf('')"), Tree(NOT_A_PACKAGE)),
        ("a second argument", call("rootOf('lib-b', 'x')"), Tree(OTHER)),
        ("a spread argument", call("rootOf(...names)"), Tree(OTHER)),
        ("a name the scan cannot read", call("rootOf(n)"), Tree(OTHER)),
        ("a template argument", call("rootOf(`lib-b`)"), Tree(OTHER)),
        ("an optional call", call("rootOf?.('lib-b')"), Tree(OTHER)),
        ("a tagged template", call("rootOf`lib-b`"), Tree(OTHER)),
        ("call", call("rootOf.call(null, 'lib-b')"), Tree(OTHER)),
        ("passed to map", call("['lib-b'].map(rootOf)[0]"), Tree("line 3: `.` after a value")),
        ("new", call("new rootOf('lib-b')"), Tree("line 3: `new`, which the reader does not read")),
        ("aliased", config(&format!("{ARROW}\nconst g = rootOf;"), CALLS), Tree(OTHER)),
        ("assigned", config(&format!("{ARROW}\nrootOf = null;"), CALLS), Tree("line 3: an expression statement (`rootOf`)")),
        ("exported", format!("const path = require('path');\n{ARROW}\nmodule.exports = {{rootOf, dependencies: {{{CALLS}}}}};"), Tree(OTHER)),
        ("shadowed by a parameter", config(&format!("{ARROW}\nconst g = (rootOf) => rootOf('./x');"), CALLS), Tree("line 3: the helper's parameter `rootOf`, a name the reader does not bind")),
        ("shadowed by a var", config(&format!("{ARROW}\nfunction h() {{ var rootOf = (n) => n; return 1; }}"), CALLS), Tree("line 3: a function declaration")),
        ("shadowed by a function", config(&format!("{ARROW}\n{{ function rootOf(n) {{ return n; }} }}"), CALLS), Tree("line 3: a block")),
        ("shadowed by a catch binding", config(&format!("{ARROW}\ntry {{}} catch (rootOf) {{}}"), CALLS), Tree("line 3: a `try` statement")),
        ("in a template's substitution", config(&format!("{ARROW}\nconst s = `${{rootOf}}`;"), CALLS), Tree(OTHER)),
        ("a let", with("let rootOf = (name) => require.resolve(`${name}/package.json`);"), Tree("line 2: a `let` declaration")),
        ("two parameters", with("const rootOf = (name, more) => require.resolve(`${name}/package.json`);"), Tree("line 2: `name`, a name no const binds")),
        ("a default", with("const rootOf = (name = 'x') => require.resolve(`${name}/package.json`);"), Tree("line 2: `name`, a name no const binds")),
        ("a rest parameter", with("const rootOf = (...name) => require.resolve(`${name}/package.json`);"), Tree("line 2: `...`, which the reader does not read here")),
        ("a destructured parameter", with("const rootOf = ({name}) => require.resolve(`${name}/package.json`);"), Tree("line 2: `=>` where a statement should end")),
        ("a named function expression", with("const rootOf = function g(name) { return require.resolve(`${name}/package.json`); };"), Tree("line 2: `function`, which the reader does not read")),
        ("an async arrow", with("const rootOf = async (name) => require.resolve(`${name}/package.json`);"), Tree("line 2: `async`, which the reader does not read")),
        ("the parameter used again", with("const rootOf = (name) => name && require.resolve(`${name}/package.json`);"), Tree("line 2: the helper's parameter `name` used other than as `${name}/package.json` in require.resolve")),
        ("another name in the template", with("const rootOf = (name) => require.resolve(`${name}/${dir}/package.json`);"), Tree(TEMPLATE)),
        ("the parameter twice in the template", with("const rootOf = (name) => require.resolve(`${name}/${name}`);"), Tree(TEMPLATE)),
        ("a .. segment after the parameter", with("const rootOf = (name) => require.resolve(`${name}/../package.json`);"), Tree(TEMPLATE)),
        ("no slash after the parameter", with("const rootOf = (name) => require.resolve(`${name}-native/package.json`);"), Tree(TEMPLATE)),
        ("the parameter not first", with("const rootOf = (name) => require.resolve(`node_modules/${name}/package.json`);"), Tree(TEMPLATE)),
        ("a parameter the module names", with("const rootOf = (__dirname) => require.resolve(`${__dirname}/package.json`);"), Tree("line 2: the helper's parameter `__dirname`, a name the reader does not bind")),
        ("the template after the helper's body", with("const rootOf = (name) => 0;\nconst r = require.resolve(`${name}/package.json`);"), Tree(TEMPLATE)),
        ("the body ended by a line break", with("const rootOf = (name) => 0\nrequire.resolve(`${name}/package.json`);"), Tree("line 3: an expression statement (`require`)")),
        ("the parameter declared again", with(&format!("{ARROW}\nvar name = './x';")), Tree("line 3: a `var` declaration")),
        ("a concatenation after the template", with("const rootOf = (name) => require.resolve(`${name}/package.json` + tail);"), Tree("line 2: `+` where `)` should come")),
        ("the template after a block body", with("const rootOf = (name) => { return 1; };\nconst r = require.resolve(`${name}/package.json`);"), Tree(TEMPLATE)),
        ("a member of the same name", call("lib.rootOf('lib-b') || rootOf('lib-b')"), Tree("line 3: `lib`, a name no const binds")),
        ("passed beside a string", call("[].concat(rootOf, 'lib-b')[1]"), Tree("line 3: `.` after a value")),
        ("the parameter set in another substitution", with("const rootOf = (name) => [`${name = dir}`, require.resolve(`${name}/package.json`)][1];"), Tree("line 2: `[` after a value")),
        ("exported as a const", format!("import path from 'path';\nexport const rootOf = (name) => path.dirname(require.resolve(`${{name}}/package.json`));\nexport default {{dependencies: {{{CALLS}}}}};"), Tree("line 2: a named export or a re-export")),
        ("a regular expression beside it", config(&format!("{ARROW}\nconst re = /x/;"), CALLS), Off("line 3: a `/` outside a comment (a regular expression or a division), and the text names require")),
        ("a regular expression with no word that reaches", format!("const re = /x/;\n{ARROW}").replace("require.resolve", "resolveIt"), Tree("line 1: a `/` outside a comment (a regular expression or a division)")),
        ("a second argument through arguments", with("const rootOf = function (name) { return require.resolve(`${name}/package.json`, arguments[1]); };"), Off("line 2: uses arguments")),
        ("a key named as the helper", call("rootOf('lib-b'), rootOf: 1"), Rn),
        ("spaces in the substitution", with("const rootOf = (name) => require.resolve(`${ name }/package.json`);"), Rn),
        ("called before it is declared", "const path = require('path');\nconst r = rootOf('lib-b');\nconst rootOf = (name) => path.dirname(require.resolve(`${name}/package.json`));\nmodule.exports = {dependencies: {x: {root: r}}};".to_string(), Tree("line 2: `rootOf`, a name no const binds")),
        ("its result called", call("rootOf('lib-b')('./x')"), Tree("line 3: `(` after a value")),
    ]
}

#[test]
fn a_helper_whose_every_call_names_a_package_is_read_and_anything_else_stays_a_doubt() {
    for (construct, body, want) in cases() {
        let got = pick(&[(CONFIG, &body)]);
        let prefix = |why: &str| format!("{CONFIG} {why}");
        match (&want, got) {
            (Rn, Ok(s)) => assert_eq!(s.tree_because, None, "{construct}"),
            (Tree(why), Ok(s)) => {
                let got = s.tree_because.unwrap_or_default();
                let found = got.contains(&prefix(why)) || got.contains(why);
                assert!(found, "{construct}: {got}");
            }
            (Off(why), Err(got)) => assert!(got.starts_with(&prefix(why)), "{construct}: {got}"),
            (want, got) => panic!(
                "{construct}: wanted {want:?}, got {:?}",
                got.map(|s| s.tree_because)
            ),
        }
    }
}
