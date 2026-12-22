//! What a `react-native.config.*` can hide from a reader: each with the answer it must give through the rules. A
//! doubt or `off` names its line and construct; the reference gives the same answers, every reason in full, for the
//! same texts (`configreader.test.py`'s `HIDDEN` and `REVIEW`, and the golden file's `config` cases).

use super::tests_config::{pick, CONFIG};
use std::collections::BTreeSet;

/// What the rules must answer.
#[derive(Debug)]
pub(super) enum Want {
    /// Recipe RN, naming these variables, `apple/` in rule 1 or not.
    Rn(&'static [&'static str], bool),
    /// The whole tree, its reasons holding each of these after the config's name.
    Tree(&'static [&'static str]),
    /// No key, the reason holding this after the config's name.
    Off(&'static str),
}
use Want::{Off, Rn, Tree};

const SECRET: &str =
    "module.exports = {project: {ios: {sourceDir: 'apple'}}, dependencies: {x: {platforms: {ios: \
                      process.env.SECRET ? null : {}}}}};";
/// What reads `NO_X` unseen when a string or a template ends where JavaScript does not end it.
const LINKED_UNLESS_ON: &str =
    "module.exports = {dependencies: {x: {platforms: {ios: on ? null : {}}}}};\n";

pub(super) fn cases() -> Vec<(&'static str, String, Want)> {
    vec![
        ("a re-export of the default", "export { default } from './base.config.js';\n".into(),
         Tree(&["line 1: a named export or a re-export"])),
        ("a re-export of everything", "export * from './base.config.js';\n".into(),
         Tree(&["line 1: a named export or a re-export"])),
        ("require.resolve of a relative file",
         "let on = false;\ntry { require.resolve('./feature.js'); on = true; } catch (e) {}\nmodule.exports = \
          {dependencies: {x: {platforms: {ios: on ? {} : null}}}};".into(),
         Tree(&["line 1: a `let` declaration", "line 2: a `try` statement"])),
        ("require.resolve of a template",
         "module.exports = {dependencies: {x: {root: require.resolve(`${n}/package.json`)}}};".into(),
         Tree(&["line 1: require.resolve of a name the reader cannot read"])),
        ("require.resolve of a package's path that climbs out",
         "module.exports = {dependencies: {x: {root: require.resolve('x/../../feature.js')}}};".into(),
         Tree(&["line 1: require.resolve('x/../../feature.js'), which may find a file of the checkout"])),
        ("require.resolve of an absolute path",
         "module.exports = {dependencies: {x: {root: require.resolve('/opt/x.js', {paths: [__dirname]})}}};".into(),
         Tree(&["line 1: require.resolve('/opt/x.js'), which may find a file of the checkout"])),
        ("require.resolve of a concatenation",
         "module.exports = {dependencies: {x: {root: require.resolve('x' + tail)}}};".into(),
         Tree(&["line 1: require.resolve('x'), which may find a file of the checkout"])),
        ("two sourceDirs in project.ios",
         "module.exports = {project: {ios: {sourceDir: 'apple', sourceDir: 'ios'}}};".into(),
         Tree(&["line 1: the key `sourceDir` twice"])),
        ("two project keys, each with a sourceDir",
         "module.exports = {project: {ios: {sourceDir: 'apple'}}, project: {ios: {sourceDir: 'ios'}}};".into(),
         Tree(&["line 1: the key `project` twice"])),
        ("an export chosen by the environment",
         "module.exports = process.env.ALT ? {project: {ios: {sourceDir: 'alt-ios'}}} : {project: {ios: {sourceDir: \
          'ios'}}};".into(),
         Tree(&["line 1: the export is no object literal"])),
        ("module.exports assigned twice",
         "module.exports = {project: {ios: {sourceDir: 'ios'}}};\nmodule.exports = {project: {ios: {sourceDir: \
          'apple'}}};".into(),
         Tree(&["line 2: `module` after the export; the export comes last"])),
        ("a comment a carriage return ends", format!("// note\r{SECRET}"), Rn(&["SECRET"], true)),
        ("a comment a line separator ends", format!("// note\u{2028}{SECRET}"), Rn(&["SECRET"], true)),
        ("a comment a paragraph separator ends", format!("// note\u{2029}{SECRET}"), Rn(&["SECRET"], true)),
        ("an HTML-like comment",
         "module.exports = {\n  <!-- dependencies: {\n  project: {ios: {sourceDir: 'apple'}},\n};".into(),
         Tree(&["line 2: an HTML-like comment (`<!--` or `-->`)"])),
        ("an HTML-like closing comment", "--> x\nmodule.exports = {};".into(),
         Tree(&["line 1: an HTML-like comment (`<!--` or `-->`)"])),
        ("constructor by a string",
         "const f = (() => 0)['constructor'];\nmodule.exports = {dependencies: {x: {platforms: {ios: f('return \
          process.env.SECRET')() ? null : {}}}}};".into(),
         Off("line 1: reads the member constructor by a string, which can reach code or the environment")),
        ("process by a string member",
         "const p = globalObject['process'];\nmodule.exports = {};".into(),
         Off("line 1: reads the member process by a string, which can reach code or the environment")),
        ("env by a string key", "const {['env']: e} = p;\nmodule.exports = {};".into(),
         Off("line 1: reads the member env by a string, which can reach code or the environment")),
        ("constructor as a destructuring key",
         "const {constructor: F} = () => 0;\nmodule.exports = {x: F('return 1')()};".into(),
         Off("line 1: uses constructor, which reaches the code of any function")),
        ("__proto__ as a key", "module.exports = {project: {ios: {__proto__: base}}};".into(),
         Off("line 1: uses __proto__, which reaches what every object inherits")),
        ("__proto__ as a string key", "module.exports = {project: {ios: {'__proto__': base}}};".into(),
         Off("line 1: uses __proto__, which reaches what every object inherits")),
        ("prototype written", "Object.prototype[k] = 'apple';\nmodule.exports = {};".into(),
         Off("line 1: uses prototype, which reaches what every object inherits")),
        ("getPrototypeOf", "Object.getPrototypeOf({})[k] = 'apple';\nmodule.exports = {};".into(),
         Off("line 1: uses getPrototypeOf, which reaches what every object inherits")),
        ("a WebSocket", "const s = new WebSocket('ws://x');\nmodule.exports = {};".into(), Off("line 1: uses WebSocket")),
        ("an export of another object's dependencies",
         "const c = {dependencies: {project: {ios: {sourceDir: 'apple'}}}};\nmodule.exports = c.dependencies;".into(),
         Tree(&["line 2: `.` after a value, which the reader does not read"])),
        ("a computed sourceDir in another object's dependencies",
         "const c = {dependencies: {project: {ios: {['source' + 'Dir']: 'apple'}}}};\nmodule.exports = \
          c.dependencies;".into(),
         Tree(&["line 1: a spread or a computed key outside the exported dependencies"])),
        ("project.ios as a shorthand set by a member",
         "const ios = {};\nios['source' + 'Dir'] = 'apple';\nmodule.exports = {project: {ios}};".into(),
         Tree(&["line 2: `+` where `]` should come"])),
        ("project as a shorthand aliasing android",
         "const project = {android: {sourceDir: 'apple'}};\nproject.ios = project.android;\nmodule.exports = \
          {project};".into(),
         Tree(&["line 2: `.` after a value, which the reader does not read"])),
        ("project.ios as a conditional",
         "const android = null;\nmodule.exports = {project: {ios: flag ? android : {sourceDir: 'apple'}}};".into(),
         Tree(&["line 2: `flag`, a name no const binds"])),
        ("project.ios from Object.fromEntries",
         "module.exports = {project: {ios: Object.fromEntries([['source' + 'Dir', 'apple']])}};".into(),
         Tree(&["line 1: `Object`, a name no const binds"])),
        ("project as a getter",
         "module.exports = {get project() { return {ios: {sourceDir: 'apple'}}; }};".into(),
         Tree(&["line 1: `get` with no value, as a method or an accessor"])),
        ("project as a string key's value", "module.exports = {'project': p};".into(),
         Tree(&["line 1: `p`, a name no const binds"])),
        ("module.exports given a property",
         "module.exports = {};\nObject.defineProperty(module.exports, 'project', {value: {ios: {sourceDir: \
          'apple'}}});".into(),
         Tree(&["line 2: `Object` after the export; the export comes last"])),
        ("module.exports' project set after",
         "module.exports = {};\nmodule.exports.project = {ios: {sourceDir: 'apple'}};".into(),
         Tree(&["line 2: `module` after the export; the export comes last"])),
        ("a function exported",
         "module.exports = () => ({project: {ios: {sourceDir: 'apple'}}});".into(),
         Tree(&["line 1: an arrow function"])),
        ("exports used",
         "exports = module.exports = {project: {ios: {}}};\nexports.project.ios.x = 1;".into(),
         Tree(&["line 1: an expression statement (`exports`)"])),
        ("both module.exports and export", "module.exports = {};\nexport default {};".into(),
         Tree(&["line 2: `export` after the export; the export comes last"])),
        ("an exported const used beyond its dependencies",
         "const config = {project: {ios: {}}};\nconfig.project.ios['source' + 'Dir'] = 'apple';\nmodule.exports = \
          config;".into(),
         Tree(&["line 2: `.` where `=` should come"])),
        ("an exported const in a template's substitution",
         "const config = {project: {ios: {}}};\nconst s = `${config.project.ios.x = 1}`;\nmodule.exports = \
          config;".into(),
         Tree(&["line 2: `.` after a value, which the reader does not read"])),
        ("an exported let", "let config = {};\nmodule.exports = config;".into(),
         Tree(&["line 1: a `let` declaration"])),
        ("a spread in another object's dependencies",
         "const extra = {dependencies: {...more}};\nmodule.exports = {dependencies: {}};".into(),
         Tree(&["line 1: a spread or a computed key outside the exported dependencies", "line 1: `more`, a name no const binds"])),
        ("a spread in a const the exported dependencies name (corpus row 22's shape: the position rule)",
         "const dependencies = {...(process.env.X ? {x: {}} : {})};\nmodule.exports = {dependencies};".into(),
         Tree(&["line 1: a spread or a computed key outside the exported dependencies"])),
        ("a carriage return in a quoted string", "module.exports = {a: 'x\ry'};".into(),
         Tree(&["line 1: a string left open"])),
        ("require.resolve of the package's own imports",
         "module.exports = {dependencies: {x: {root: require.resolve('#lib/x')}}};".into(),
         Tree(&["line 1: require.resolve('#lib/x'), which may find a file of the checkout"])),
        ("require.resolve of a path with a drive",
         "module.exports = {dependencies: {x: {root: require.resolve('c:/x')}}};".into(),
         Tree(&["line 1: require.resolve('c:/x'), which may find a file of the checkout"])),
        ("a module that reaches the network", "const h = require('http');\nmodule.exports = {};".into(),
         Off("line 1: requires http, which can reach the network")),
        ("an HTML-like comment in a substitution",
         format!("const x = `${{1 <!-- }}`\n}}`; const on = process.env.NO_X; const y = `/* `; /* */\n{LINKED_UNLESS_ON}"),
         Off("line 1: an HTML-like comment (`<!--` or `-->`), and the text names process")),
        ("an HTML-like closing comment in a substitution",
         format!("const x = `${{1\n--> }}`\n}}`; const on = process.env.NO_X; const y = `/* `; /* */\n{LINKED_UNLESS_ON}"),
         Off("line 2: an HTML-like comment (`<!--` or `-->`), and the text names process")),
        ("a hashbang holding a backtick",
         format!("#!`\nconst on = process.env.NO_X; const t = ``; // `\n{LINKED_UNLESS_ON}"),
         Off("line 1: a `#` (a hashbang or a private name), and the text names process")),
        ("a member taken of the exported literal",
         "module.exports = {dependencies: {project: {ios: {sourceDir: 'apple'}}}}.dependencies;".into(),
         Tree(&["line 1: `.` after a value, which the reader does not read"])),
        ("an index taken of the exported literal",
         "module.exports = {dependencies: {project: {ios: {sourceDir: 'apple'}}}}['dependencies'];".into(),
         Tree(&["line 1: `[` after a value, which the reader does not read"])),
        ("require.resolve of a workspace package's file",
         "const on = require.resolve('flags/on.js');\nmodule.exports = {};".into(),
         Tree(&["line 1: require.resolve('flags/on.js'), which may find a file of the checkout"])),
        ("require.resolve of a package's main file",
         "const on = require.resolve('flags');\nmodule.exports = {};".into(),
         Tree(&["line 1: require.resolve('flags'), which may find a file of the checkout"])),
        ("a helper over a file of the package",
         "const has = (n) => require.resolve(`${n}/on.js`);\nmodule.exports = {dependencies: {x: {root: \
          has('flags')}}};".into(),
         Tree(&["line 1: require.resolve of a name the reader cannot read"])),
        ("a duplicate project, the last of which JavaScript keeps",
         "module.exports = {project: {ios: {sourceDir: 'decoy'}}, project: {}};\n".into(),
         Tree(&["line 1: the key `project` twice"])),
        ("an export that never runs", "if (0) module.exports = {project: {ios: {sourceDir: 'decoy'}}};\n".into(),
         Tree(&["line 1: `module` after an `if`"])),
        ("a top-level return",
         "if (!process.env.DECOY) return;\nmodule.exports = {project: {ios: {sourceDir: 'apple'}}};\n".into(),
         Tree(&["line 1: `return` after an `if`"])),
        // What stays recipe RN: the corpus's own shapes.
        ("an import of node:path", "import path from 'node:path';\nexport default {};".into(), Rn(&[], false)),
        ("an export as const", "export default {project: {ios: {sourceDir: 'apple'}}} as const;".into(),
         Rn(&[], true)),
        ("an exported const whose dependencies are set after (corpus row 01)",
         "const config = {project: {ios: {sourceDir: 'apple'}}, dependencies: {}};\nif (process.env.HYBRID) {\n  \
          config.dependencies['x'] = {platforms: {ios: null}};\n}\nmodule.exports = config;".into(),
         Rn(&["HYBRID"], true)),
        ("a const exported by default, typed",
         "const config: Config = {project: {ios: {sourceDir: 'apple'}}};\nexport default config satisfies \
          Config;".into(),
         Rn(&[], true)),
        ("dependencies built in a const passed by name (corpus row 02)",
         "const path = require('path');\nconst dependencies = {};\nif (process.env.EXTRA_LIBS === '1') {\n  \
          dependencies['lib-b'] = {root: path.resolve(__dirname, 'libraries/lib-b')};\n}\nmodule.exports = \
          {dependencies, assets: ['./assets/fonts']};".into(),
         Rn(&["EXTRA_LIBS"], false)),
        ("a spread in the export's dependencies",
         "module.exports = {dependencies: {...(process.env.NO_X ? {} : {x: {platforms: {ios: null}}})}};".into(),
         Rn(&["NO_X"], false)),
        ("require.resolve of a package's file",
         "module.exports = {dependencies: {x: {root: require.resolve('@s/x/package.json', {paths: \
          [__dirname]})}}};".into(),
         Rn(&["NODE_PATH"], false)),
    ]
}

#[test]
fn every_way_a_config_hides_a_read_has_its_answer() {
    for (construct, body, want) in cases() {
        let got = pick(&[
            (CONFIG, &body),
            ("apple/Podfile", "pod"),
            ("apple/App.swift", "s"),
        ]);
        let prefix = |why: &str| format!("{CONFIG} {why}");
        match (&want, got) {
            (Rn(env, apple), Ok(s)) => {
                assert_eq!(s.tree_because, None, "{construct}");
                let want: BTreeSet<String> = env.iter().map(|v| v.to_string()).collect();
                assert_eq!(s.env, want, "{construct}");
                assert_eq!(
                    s.ios_dirs.contains("apple"),
                    *apple,
                    "{construct}: {:?}",
                    s.ios_dirs
                );
            }
            (Tree(why), Ok(s)) => {
                let got = s.tree_because.unwrap_or_default();
                for w in *why {
                    assert!(got.contains(&prefix(w)), "{construct}: {got}");
                }
            }
            (Off(why), Err(got)) => {
                assert!(got.starts_with(&prefix(why)), "{construct}: {got}");
                assert!(
                    got.ends_with(": no key can hold what it reads"),
                    "{construct}: {got}"
                );
            }
            (want, got) => panic!(
                "{construct}: wanted {want:?}, got {:?}",
                got.map(|s| s.tree_because)
            ),
        }
    }
}

/// Texts of about `size` characters made of `unit`, after an opening export.
fn repeated(unit: &str, size: usize) -> String {
    format!("module.exports = {{{}", unit.repeat(size / unit.len()))
}

// Slow by design: the reader's steps at the production cap, `MAX_CHARS`, in a debug build; a smaller text would check
// less.
#[test]
fn the_reader_s_steps_grow_with_the_text_not_its_square() {
    use super::strict::{steps, MAX_CHARS};
    let sizes = [80 * 1024, MAX_CHARS - 64];
    let bound = |what: &str, text: &str| {
        let n = text.chars().count();
        let steps = steps(text);
        assert!(n <= MAX_CHARS, "{what}: {n} characters, past the cap");
        assert!(steps <= 64 * n, "{what}: {steps} steps for {n} characters");
    };
    // Each unit repeated opens what a scan once followed to the text's end from every copy: an unclosed computed key,
    // a static import's search for its module, a spread deep in objects, a re-export's search for its `from`.
    for unit in [
        ",[",
        "import ",
        "{...",
        "export {",
        "[",
        "{a: ",
        "require.resolve(x, ",
        "`${",
        "(",
        "!",
    ] {
        for size in sizes {
            bound(&format!("{unit:?} to {size}"), &repeated(unit, size));
        }
    }
    for size in sizes {
        // Helpers nested in one another's bodies, each template at the end.
        let (mut heads, mut tails) = (String::new(), String::new());
        for i in 0.. {
            if heads.len() + tails.len() > size {
                break;
            }
            heads.push_str(&format!("const f{i} = (p{i}) => ("));
            tails.push_str(&format!("require.resolve(`${{p{i}}}/x`), "));
        }
        bound("nested helpers", &format!("{heads}{tails}"));
        // K calls of `f` before K helpers named `f` (each call once walked every helper), and N requires of N names
        // (each doubt once compared with every doubt before it).
        let k = size / 80;
        let mut text = "f('a');".repeat(k);
        for i in 0..k {
            text.push_str(&format!(
                "const f = (p{i}) => require.resolve(`${{p{i}}}/x`);"
            ));
        }
        bound("helpers of one name", &text);
        let requires: String = (0..size / 20)
            .map(|i| format!("require('m{i}');"))
            .collect();
        bound("requires of many names", &requires);
        // A chain of consts, each choosing between the last twice: a value shared, never copied.
        let mut chain = String::from("const c0 = {root: '../x'};\n");
        for i in 1..size / 48 {
            chain.push_str(&format!(
                "const c{i} = process.env.A ? c{} : c{};\n",
                i - 1,
                i - 1
            ));
        }
        let last = size / 48 - 1;
        chain.push_str(&format!(
            "module.exports = {{dependencies: {{x: c{last}}}}};"
        ));
        bound("a chain of choices", &chain);
    }
}

#[test]
fn one_list_of_names_that_reach_code_or_the_environment_serves_every_check() {
    use super::scan::{MEMBERS, REACH};
    use super::strict::read;
    for name in REACH {
        // In a template's substitution, whose tokens the scan reads as any other: `off`, but `import`, which a
        // substitution cannot hold (JavaScript refuses the text, so no build reads it): a doubt.
        let sub = format!("const s = `${{{name}}}`;\nmodule.exports = {{}};");
        let got = read(&sub);
        assert_eq!(
            got.offs.is_empty(),
            name == "import",
            "{name} in a substitution: {got:?}"
        );
        assert!(!got.doubts.is_empty() || !got.offs.is_empty(), "{name}");
        // In a text the tokenizer cannot read, but `module`, which every CommonJS config names.
        let unplain = format!("const r = /x/;\n{name};\nexports.a = 1;");
        let off = pick(&[(CONFIG, &unplain)]).is_err();
        assert_eq!(
            off,
            name != "module",
            "{name} in a text plain does not delimit"
        );
    }
    for name in REACH.iter().chain(&MEMBERS) {
        // As a string member or a computed key.
        let member = format!("const s = x['{name}'];\nmodule.exports = {{}};");
        assert_eq!(
            read(&member).offs,
            [format!(
                "line 1: reads the member {name} by a string, which can reach code or the environment"
            )],
            "{name} as a string member"
        );
    }
}
