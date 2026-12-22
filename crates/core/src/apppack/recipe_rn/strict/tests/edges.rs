//! The reader's answers exactly, at the edges where a near answer still passed the tables, the golden cases and the
//! property test: each test here fails against a change to the reader that the mutation run found no other test to
//! tell (a survivor is a test to write or code to delete).

use super::super::super::lex::lex;
use super::super::*;
use super::accepted;

const HEAD: &str = "const path = require('path');\nconst c = process.env.C;\n";

/// The doubts of `HEAD` and `body`, `body` on line 3.
fn doubts(body: &str) -> Vec<String> {
    read(&format!("{HEAD}{body}")).doubts
}

#[test]
fn a_text_with_nothing_to_walk_takes_a_step_a_character_and_four_a_token() {
    // One for each character the tokenizer takes, three for each token the scan visits and one for each the parser
    // takes; no const, place, entry or spread adds a walk's.
    for text in [
        "module.exports = {};",
        "'use strict';\nexport default {a: 'b', c: [1, 2], d: !true};\n",
    ] {
        let chars: Vec<char> = text.chars().collect();
        let tokens = lex(&chars).expect("tokens").0.len();
        assert!(accepted(&read(text)), "{text}");
        assert_eq!(steps(text), chars.len() + 4 * tokens, "{text}");
    }
}

#[test]
fn the_walks_step_bound_is_past_every_read_s() {
    const { assert!(value::STEPS_MAX > 64 * (MAX_CHARS + 1)) };
}

#[test]
fn a_walk_takes_a_step_for_each_value_it_visits_and_each_key_it_lists() {
    // Each object a visit and a step per key, each list a visit and a step per item, each path a visit; the position
    // rule a step per span (the exported `dependencies`).
    let phases =
        "module.exports = {dependencies: {a: {platforms: {ios: {scriptPhases: [{path: '/x'}]}}}}};";
    for (text, walks) in [
        (
            "module.exports = {dependencies: {a: {root: 'x'}}};",
            2 + 2 + 1 + 1,
        ),
        (phases, 2 + 2 + 2 + 2 + 2 + 2 + 1 + 1 + 1),
        // A spread: a step on the entry and a visit to what it spreads, a step of the position rule; the const, one of
        // the entries set by statements.
        (
            "const b = {root: 'x'};\nmodule.exports = {dependencies: {a: {...b}}};",
            2 + 2 + 2 + 2 + 1 + 1,
        ),
    ] {
        let chars: Vec<char> = text.chars().collect();
        let tokens = lex(&chars).expect("tokens").0.len();
        assert!(accepted(&read(text)), "{text}");
        assert_eq!(steps(text) - chars.len() - 4 * tokens, walks, "{text}");
    }
}

#[test]
fn a_value_that_may_be_no_string_in_a_path_call_or_no_array_in_a_spread_is_a_doubt() {
    let in_path = "line 3: path.join of a value that is no string (argument 2), which throws";
    let in_spread = "line 3: a spread of what is no array or string, which throws";
    // Each kind of value the grammar gives, and a value the environment chooses among two kinds.
    let throws = [
        ("1", true, true),
        ("{}", true, true),
        ("[]", true, false),
        ("path", true, true),
        ("require.resolve('a/package.json')", false, true),
        ("'ab'", false, false),
        ("__dirname", false, false),
        ("path.resolve(__dirname, '/opt')", false, false),
        ("c", false, false),
        ("(c ? 'x' : {})", true, true),
        ("(c ? 'x' : [])", true, false),
        ("(c ? 'x' : 'y')", false, false),
        // A negation gives a boolean, whatever it negates.
        ("!'x'", true, true),
        ("!!'x'", true, true),
    ];
    for (value, path, spread) in throws {
        let called = doubts(&format!(
            "module.exports = {{a: path.join(__dirname, {value})}};"
        ));
        assert_eq!(
            called.iter().any(|d| d == in_path),
            path,
            "path.join of {value}: {called:?}"
        );
        let spread_in = doubts(&format!("module.exports = {{a: [...{value}]}};"));
        assert_eq!(
            spread_in.iter().any(|d| d == in_spread),
            spread,
            "a spread of {value}: {spread_in:?}"
        );
    }
}

#[test]
fn an_environment_variable_is_keyed_by_its_name_alone() {
    let r = read(&format!(
        "{HEAD}const a = process.env._A;\nconst b = process.env.B_1;\nconst d = process.env['D'];\nconst e = \
         process.env?.['E'];\nmodule.exports = {{}};"
    ));
    assert!(accepted(&r), "{r:?}");
    let env: Vec<&str> = r.env.iter().map(String::as_str).collect();
    assert_eq!(env, ["B_1", "C", "D", "E", "_A"]);
    for name in ["1X", "A-B", "", "binding"] {
        let r = read(&format!(
            "{HEAD}const a = process.env['{name}'];\nmodule.exports = {{}};"
        ));
        let why = format!("line 3: process.env.{name}, a name the reader does not read");
        assert_eq!(r.doubts, [why], "{name}");
    }
}

#[test]
fn require_resolve_s_options_are_read_only_as_paths_and_an_array() {
    let why = "line 3: require.resolve's options other than {paths: [...]}";
    for options in [
        "{other: ['/x']}",
        "{paths: __dirname}",
        "(paths: ['/x'])",
        "{paths, ['/x']}",
    ] {
        let got = doubts(&format!(
            "module.exports = {{reactNativePath: require.resolve('a/package.json', {options})}};"
        ));
        assert_eq!(got, [why], "{options}");
    }
    let r = read(&format!(
        "{HEAD}module.exports = {{reactNativePath: require.resolve('a/package.json', {{paths: ['/x', '/y',],}})}};"
    ));
    assert!(accepted(&r), "{r:?}");
    let at = |p: &str| {
        (
            "require.resolve's paths".to_string(),
            Place::Abs(p.to_string()),
        )
    };
    assert_eq!(r.places, [at("/x"), at("/y")]);
}

#[test]
fn a_statement_ends_only_at_a_semicolon_a_block_s_end_or_a_name_on_a_new_line() {
    for (rest, why) in [
        (" b\n", "line 3: `b` where a statement should end"),
        ("\nin c\n", "line 4: `in` where a statement should end"),
        (
            "\ninstanceof c\n",
            "line 4: `instanceof` where a statement should end",
        ),
        (" }\n", "line 3: `}` where a statement should end"),
    ] {
        let got = doubts(&format!("const a = 'x'{rest}module.exports = {{}};"));
        assert!(got.iter().any(|d| d == why), "{rest:?}: {got:?}");
    }
    assert!(accepted(&read(&format!(
        "{HEAD}const a = 'x'\nmodule.exports = {{}}"
    ))));
    // A block's `}` ends the last entry set in it.
    let block = "const D = {};\nif (c) { D['x'] = {} }\nmodule.exports = {dependencies: D};";
    assert!(accepted(&read(&format!("{HEAD}{block}"))));
}

#[test]
fn an_if_holds_entries_set_on_a_const_and_nothing_else() {
    let got =
        doubts("const D = {};\nif (c) { foo['a'] = 1; }\nmodule.exports = {dependencies: D};");
    assert_eq!(
        got,
        ["line 4: `foo` in an `if`, which the reader reads only with entries set in the exported dependencies"]
    );
}

#[test]
fn a_path_joined_to_an_absolute_one_stays_absolute() {
    let r = read(&format!(
        "{HEAD}module.exports = {{dependencies: {{a: {{root: path.join(path.resolve(__dirname, '/opt'), 'x')}}}}}};"
    ));
    assert!(accepted(&r), "{r:?}");
    assert_eq!(
        r.places,
        [(
            "dependencies.a.root".to_string(),
            Place::Abs("/opt/x".to_string())
        )]
    );
}

#[test]
fn dirname_gives_what_node_gives_for_a_bare_name() {
    for (p, node) in [
        ("a", "."),
        ("a/", "."),
        ("/a", "/"),
        ("a/b", "a"),
        ("/", "/"),
    ] {
        assert_eq!(posix::dirname(p), node, "{p}");
    }
}

#[test]
fn a_list_spread_twice_at_every_level_is_walked_once_per_list() {
    // Each level spreads the one below twice, or chooses it either way: walked again each time, 2^19 visits.
    for link in ["[...L{p}, ...L{p}]", "c ? L{p} : L{p}"] {
        let mut text = String::from("const c = process.env.C;\nconst L0 = [{path: '/x'}];\n");
        for i in 1..20 {
            let p = (i - 1).to_string();
            text += &format!("const L{i} = {};\n", link.replace("{p}", &p));
        }
        text += "module.exports = {dependencies: {a: {platforms: {ios: {scriptPhases: L19}}}}};";
        let r = read(&text);
        assert!(r.offs.is_empty(), "{r:?}");
        let n = text.chars().count();
        assert!(
            steps(&text) <= 64 * n,
            "{link}: {} steps for {n} characters",
            steps(&text)
        );
    }
    // A list the environment chooses: each choice's phases.
    let r = read(&format!(
        "{HEAD}module.exports = {{dependencies: {{a: {{platforms: {{ios: {{scriptPhases: c ? [{{path: '/x'}}] : \
         [{{path: '/y'}}]}}}}}}}}}};"
    ));
    let what = "dependencies.a.platforms.ios.scriptPhases path";
    let at = |p: &str| (what.to_string(), Place::Abs(p.to_string()));
    assert_eq!(r.places, [at("/x"), at("/y")]);
}

#[test]
fn the_longest_config_the_reader_reads_is_read_and_one_character_more_is_not() {
    let text = "module.exports = {};";
    let full = format!("{text}{}", " ".repeat(MAX_CHARS - text.len()));
    assert!(accepted(&read(&full)));
    let why = format!("line 1: a config of more than {MAX_CHARS} characters");
    assert_eq!(read(&format!("{full} ")).doubts, [why]);
}

#[test]
fn a_relative_place_is_kept_normalised_from_the_config_s_folder() {
    let r = read(
        "module.exports = {dependencies: {a: {root: './libs/../x/'}, b: {root: '../up/./y'}, c: {root: '.'}}};",
    );
    let rel = |what: &str, p: &str| {
        (
            format!("dependencies.{what}.root"),
            Place::Rel(p.to_string()),
        )
    };
    assert_eq!(r.places, [rel("a", "x"), rel("b", "../up/y"), rel("c", "")]);
}

#[test]
fn a_text_that_ends_inside_a_statement_says_so_at_its_last_line() {
    for text in ["const a = 'x';\nconst b =", "const a = 'x';\nconst b = [\n"] {
        let r = read(text);
        let last = text.lines().count() + usize::from(text.ends_with('\n'));
        let why = format!("line {last}: the text ends inside a statement");
        assert!(r.doubts.contains(&why), "{text:?}: {:?}", r.doubts);
    }
}

#[test]
fn expressions_nest_to_the_cap_and_no_deeper() {
    // The export is one level and its key's value another; each array opens one more.
    let deep = |n: usize| {
        format!(
            "module.exports = {{a: {}{}}};",
            "[".repeat(n),
            "]".repeat(n)
        )
    };
    assert!(accepted(&read(&deep(MAX_DEPTH - 1))));
    let why = format!("line 1: nesting deeper than {MAX_DEPTH}");
    assert!(read(&deep(MAX_DEPTH)).doubts.contains(&why));
}

#[test]
fn an_arrow_function_is_told_apart_from_a_name_before_one() {
    let arrow = "line 3: an arrow function, which the reader reads only as a const helper of require.resolve";
    for value in ["() => 1", "(x) => 1", "x => 1"] {
        let got = doubts(&format!("module.exports = {{a: {value}}};"));
        assert_eq!(got, [arrow], "{value}");
    }
    let got = doubts("module.exports = {a: async x => 1};");
    assert_eq!(got, ["line 3: `async`, which the reader does not read"]);
}

#[test]
fn a_path_from_the_config_s_folder_climbs_as_node_s_does() {
    let roots = [
        (
            "path.join(__dirname, 'libs', '..', 'x')",
            Place::Rel("x".to_string()),
        ),
        (
            "path.join(__dirname, '..', '..', 'up')",
            Place::Rel("../../up".to_string()),
        ),
        (
            "path.dirname(path.join(__dirname, 'a', 'b'))",
            Place::Rel("a".to_string()),
        ),
        (
            "path.resolve(__dirname, '/opt', '..', '..', 'y')",
            Place::Abs("/y".to_string()),
        ),
        (
            "path.dirname(path.resolve(__dirname, '/opt/x'))",
            Place::Abs("/opt".to_string()),
        ),
    ];
    for (root, place) in roots {
        let r = read(&format!(
            "{HEAD}module.exports = {{dependencies: {{a: {{root: {root}}}}}}};"
        ));
        assert!(accepted(&r), "{root}: {r:?}");
        assert_eq!(
            r.places,
            [("dependencies.a.root".to_string(), place)],
            "{root}"
        );
    }
}

#[test]
fn a_path_below_an_installed_package_stays_installed_and_one_climbing_out_is_unplaced() {
    let pkg = "path.dirname(require.resolve('a/package.json'))";
    let root = |r: &str| {
        read(&format!(
            "{HEAD}module.exports = {{dependencies: {{a: {{root: {r}}}}}}};"
        ))
    };
    let unplaced = "line 3: dependencies.a.root is a path the reader cannot place, which may be a folder outside the \
                    checkout that no key holds";
    for f in ["join", "resolve"] {
        let below = root(&format!("path.{f}({pkg}, 'ios', 'x')"));
        assert!(accepted(&below), "{f}: {below:?}");
        assert!(below.places.is_empty(), "{f}: {below:?}");
        let out = root(&format!("path.{f}({pkg}, 'ios/../..', 'x')"));
        assert_eq!(out.offs, [unplaced], "{f}");
    }
}

#[test]
fn an_import_named_type_is_not_read() {
    // TypeScript's `import type`, and JavaScript's default import named `type`, which the reader does not tell apart.
    for import in [
        "import type from 'path';",
        "import type { join } from 'path';",
    ] {
        let got = doubts(&format!("{import}\nmodule.exports = {{}};"));
        let why = "line 3: an import the reader does not read; it reads imports of path alone";
        assert_eq!(got, [why], "{import}");
    }
}

#[test]
fn a_statement_the_reader_does_not_read_is_named_by_its_first_word() {
    for (statement, kind) in [
        ("let a = 1;", "a `let` declaration"),
        ("var a = 1;", "a `var` declaration"),
        ("function f() {}", "a function declaration"),
        ("async function f() {}", "a function declaration"),
        ("class A {}", "a class"),
        ("while (c) {}", "a `while` statement"),
        ("foo;", "an expression statement (`foo`)"),
    ] {
        let got = doubts(&format!("{statement}\nmodule.exports = {{}};"));
        let why = format!("line 3: {kind}; {ACCEPTS}");
        assert!(got.contains(&why), "{statement}: {got:?}");
    }
}

#[test]
fn a_package_s_name_starts_with_a_letter_a_digit_a_dash_or_a_tilde() {
    for name in ["a", "1a", "-a", "~a", "@s/-a", "@~s/a"] {
        let r = read(&format!(
            "module.exports = {{reactNativePath: require.resolve('{name}/package.json')}};"
        ));
        assert!(accepted(&r), "{name}: {r:?}");
        assert!(r.resolves.contains(name), "{name}");
    }
    for name in [".a", "_a", "@s/.a", "@_s/a"] {
        let r = read(&format!(
            "module.exports = {{reactNativePath: require.resolve('{name}/package.json')}};"
        ));
        assert!(!accepted(&r), "{name}");
    }
}
