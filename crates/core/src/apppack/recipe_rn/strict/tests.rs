//! The strict reader's own tests: each production of the grammar read and its nearest negative refused
//! (`testdata/apppack/grammar-cases.json`, which the reference reads too), the caps, the reasons, and the corpus run
//! (ignored: its texts are third-party files kept out of the repo). The property test is `tests_property.rs`.

use super::*;
use serde_json::{json, Value as Json};

mod edges;

/// The reader's answer as one JSON value, as `configreader.py`'s golden cases and corpus script print it.
pub(in super::super) fn answer(r: &Read) -> Json {
    let kind = if !r.offs.is_empty() {
        "off"
    } else if !r.doubts.is_empty() {
        "tree"
    } else {
        "rn"
    };
    let places: Vec<Json> = r
        .places
        .iter()
        .map(|(what, p)| match p {
            Place::Rel(p) => json!([what, ["rel", p]]),
            Place::Abs(p) => json!([what, ["abs", p]]),
        })
        .collect();
    let mut out = json!({"kind": kind, "offs": r.offs, "doubts": r.doubts, "env": r.env, "sd": r.source_dir,
                         "places": places, "resolves": r.resolves});
    if !r.podspecs.is_empty() {
        out["podspecs"] = json!(r.podspecs);
    }
    out
}

pub(super) fn accepted(r: &Read) -> bool {
    r.offs.is_empty() && r.doubts.is_empty()
}

#[test]
fn each_production_of_the_grammar_is_read_and_its_nearest_negative_is_not() {
    let cases: Json = serde_json::from_str(include_str!(
        "../../../../testdata/apppack/grammar-cases.json"
    ))
    .expect("the table");
    let cases = cases.as_array().expect("cases");
    assert!(cases.len() > 60, "{}", cases.len());
    for case in cases {
        let production = case["production"].as_str().expect("a production");
        let accept = read(case["accept"].as_str().expect("accept"));
        assert!(accepted(&accept), "{production}: {accept:?}");
        let reject = read(case["reject"].as_str().expect("reject"));
        let got = answer(&reject);
        let kind = case["kind"].as_str().expect("kind");
        assert_eq!(got["kind"], kind, "{production}: {got}");
        let reasons = if kind == "off" {
            &reject.offs
        } else {
            &reject.doubts
        };
        let why = case["why"].as_str().expect("why");
        assert!(
            reasons.iter().any(|r| r.contains(why)),
            "{production}: {reasons:?}"
        );
    }
}

// Slow by design: each cap read to one past it in a debug build; 3.2 s at the shards' 4 threads.
#[test]
fn past_each_cap_the_config_is_a_doubt() {
    let consts: String = (0..MAX_CONSTS + 1)
        .map(|i| format!("const c{i} = 1;\n"))
        .collect::<String>()
        + "module.exports = {};";
    let r = read(&consts);
    assert!(
        r.doubts.contains(&format!(
            "line {}: more than {MAX_CONSTS} const declarations",
            MAX_CONSTS + 1
        )),
        "{:?}",
        r.doubts.first()
    );
    let under: String = (0..MAX_CONSTS)
        .map(|i| format!("const c{i} = 1;\n"))
        .collect::<String>()
        + "module.exports = {};";
    assert!(accepted(&read(&under)));
    let long = format!("module.exports = {{}};{}", " ".repeat(MAX_CHARS));
    assert_eq!(
        read(&long).doubts,
        [format!(
            "line 1: a config of more than {MAX_CHARS} characters"
        )]
    );
    let long_off = format!(
        "module.exports = {{a: process.env.A}};{}",
        " ".repeat(MAX_CHARS)
    );
    assert!(read(&long_off).offs[0]
        .ends_with("and the text names process, which may reach code or the environment"));
    let deep = |n: usize| {
        format!(
            "module.exports = {{a: {}{}}};",
            "[".repeat(n),
            "]".repeat(n)
        )
    };
    assert!(accepted(&read(&deep(MAX_DEPTH - 2))));
    assert!(read(&deep(MAX_DEPTH + 2))
        .doubts
        .contains(&format!("line 1: nesting deeper than {MAX_DEPTH}")));
    // Deeper than a thread's stack would hold, were the parser not to stop.
    assert!(!accepted(&read(&deep(200_000))));
}

#[test]
fn every_reason_names_its_line_and_each_is_given_once_in_order() {
    let r = read(
        "const a = f();\nconst b = g();\nlet c = 1;\nmodule.exports = {x: a, y: a, z: f()};\n",
    );
    assert_eq!(
        r.doubts,
        [
            "line 1: `f`, a name no const binds",
            "line 2: `g`, a name no const binds",
            "line 3: a `let` declaration; the reader reads const declarations, imports of path, entries set in the \
             exported dependencies and one export, last",
            "line 4: `a`, a name no const binds",
            "line 4: `f`, a name no const binds",
        ]
    );
    let off = read("eval('1');\nconst x = globalThis;\nmodule.exports = {};");
    assert_eq!(off.offs, ["line 1: uses eval", "line 2: uses globalThis"]);
}

/// Each config of `DRAFTVM_CONFIG_CORPUS` (a folder of `<n>-<repo>.<ext>`), one JSON line each, for a diff against
/// the reference's (`configreader.py`). Row 23 is left out of the corpus's count, row 77 is a template.
#[test]
#[ignore = "reads the corpus kept outside the repo"]
fn the_corpus_through_the_reader() {
    let Ok(dir) = std::env::var("DRAFTVM_CONFIG_CORPUS") else {
        return;
    };
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .expect("the corpus")
        .map(|e| e.expect("an entry").path())
        .filter(|p| p.is_file())
        .collect();
    names.sort();
    for path in names {
        let name = path
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .to_string();
        if name.starts_with("23-") {
            continue;
        }
        let text = String::from_utf8_lossy(&std::fs::read(&path).expect("a config")).to_string();
        let mut line = answer(&read(&text));
        line["n"] = json!(&name[..2]);
        println!("CORPUS {line}");
    }
}

#[test]
fn each_path_function_of_strings_gives_what_node_gives() {
    let cases: Json =
        serde_json::from_str(include_str!("../../../../testdata/apppack/path-cases.json"))
            .expect("the table");
    let cases = cases.as_array().expect("cases");
    assert!(cases.len() > 70, "{}", cases.len());
    for case in cases {
        let f = case["f"].as_str().expect("a function");
        let args: Vec<Value> = case["args"]
            .as_array()
            .expect("arguments")
            .iter()
            .map(|a| Value::Str(a.as_str().expect("a string").to_string()))
            .collect();
        let got = match paths::path_call(f, &args) {
            Some(Value::Str(s)) => Some(s),
            Some(Value::Unknown) => None,
            other => panic!("path.{f}{args:?}: {other:?}"),
        };
        assert_eq!(got.as_deref(), case["node"].as_str(), "path.{f}{args:?}");
    }
}
