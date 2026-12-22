//! The tokenizer and the scan over its tokens, exactly: every kind of token read to its end (a loop of the tokenizer
//! that stalled stops the first test at its progress guard, `lex.rs`' `moved!`), and what the scan names or passes
//! over where a near reading still passed the golden cases.

use super::lex::{lex, Tok, Token};
use super::scan::scan;

fn tokens(text: &str) -> (Vec<Token>, usize) {
    lex(&text.chars().collect::<Vec<_>>()).expect("tokens")
}

/// The scan's refusals of `text`, each `line N: <why>`.
fn offs(text: &str) -> Vec<String> {
    let found = scan(&tokens(text).0);
    found
        .offs
        .into_iter()
        .map(|(line, why)| format!("line {line}: {why}"))
        .collect()
}

#[test]
fn each_kind_of_token_is_read_to_its_end() {
    let text = "// a line\r\n/* a\nblock */ a1_$ 'q\\'\\n\\\nx' \"d\" `t${b}m${'c'}\r\nl` 12.5 0 >>>= x?.y {}\n";
    let (toks, lines) = tokens(text);
    let s = |v: &str| v.to_string();
    let want = [
        (Tok::Ident(s("a1_$")), 3, true),
        (Tok::Str(s("q'\nx")), 3, false),
        (Tok::Str(s("d")), 4, false),
        (Tok::Head(s("t")), 4, false),
        (Tok::Ident(s("b")), 4, false),
        (Tok::Mid(s("m")), 4, false),
        (Tok::Str(s("c")), 4, false),
        (Tok::Tail(s("\nl")), 4, false),
        (Tok::Num, 5, false),
        (Tok::Num, 5, false),
        (Tok::P(">>>="), 5, false),
        (Tok::Ident(s("x")), 5, false),
        (Tok::P("?."), 5, false),
        (Tok::Ident(s("y")), 5, false),
        (Tok::P("{"), 5, false),
        (Tok::P("}"), 5, false),
    ];
    let got: Vec<(Tok, usize, bool)> = toks.into_iter().map(|t| (t.tok, t.line, t.nl)).collect();
    assert_eq!(got, want);
    assert_eq!(lines, 6);
}

/// Where the tokenizer stops on `text`: the line and the reason.
fn refused(text: &str) -> (usize, String) {
    match lex(&text.chars().collect::<Vec<_>>()) {
        Ok(read) => panic!("{text:?} read: {:?}", read.0),
        Err(fail) => fail,
    }
}

#[test]
fn a_string_s_escapes_are_cooked_and_an_octal_one_is_not_read() {
    let (toks, _) = tokens("'\\t\\f\\b\\v\\0\\r\\n\\\\' \"\\'\\\"\"");
    let cooked: Vec<Tok> = toks.into_iter().map(|t| t.tok).collect();
    let want = ["\t\u{c}\u{8}\u{b}\0\r\n\\", "'\""].map(|s| Tok::Str(s.to_string()));
    assert_eq!(cooked, want);
    for text in ["'\\01'", "'\\x41'", "'\\u0041'", "'\\a'"] {
        let (_, why) = refused(text);
        assert!(
            why.starts_with("an escape the reader does not read"),
            "{text}: {why}"
        );
    }
}

#[test]
fn a_line_separator_in_a_string_or_a_template_counts_a_line() {
    let (toks, lines) = tokens("'a\u{2028}b' x `c\u{2029}d` y");
    let at: Vec<usize> = toks.iter().map(|t| t.line).collect();
    assert_eq!(at, [1, 2, 2, 3]);
    assert_eq!(lines, 3);
}

#[test]
fn a_number_is_digits_with_one_fraction_and_no_leading_zero() {
    let (toks, _) = tokens("0 10 0.5 120");
    assert_eq!(toks.len(), 4);
    for text in [
        "017",
        "abcdef = 017",
        "a?.5:1",
        "1e5",
        "0x1",
        "1.",
        ".5",
        "1_0",
    ] {
        let (_, why) = refused(text);
        assert_eq!(why, "a number the reader does not read", "{text}");
    }
}

#[test]
fn a_reaching_name_as_a_member_or_a_key_is_passed_over() {
    for text in [
        "a.eval;",
        "a?.fetch;",
        "a.process;",
        "a.import;",
        "x = {eval: 1, fetch: 2};",
    ] {
        assert_eq!(offs(text), Vec::<String>::new(), "{text}");
    }
    assert_eq!(offs("x = eval;"), ["line 1: uses eval"]);
    assert_eq!(
        offs("x = a.require;"),
        ["line 1: uses a require of an object"]
    );
}

#[test]
fn an_import_or_a_re_export_names_its_module_and_one_it_cannot_read_is_off() {
    let cases: [(&str, &[&str]); 9] = [
        (
            "import('vm');",
            &["line 1: imports vm, which can reach the environment"],
        ),
        (
            "a; import(name);",
            &["line 1: imports a name the reader cannot read"],
        ),
        (
            "import x from 'http';",
            &["line 1: imports http, which can reach the network"],
        ),
        ("const u = import.meta.resolve('vm');", &[]),
        (
            "export * from 'node:vm';",
            &["line 1: re-exports node:vm, which can reach the environment"],
        ),
        (
            "export { a } from 'dns';",
            &["line 1: re-exports dns, which can reach the network"],
        ),
        ("export const a = 'vm';", &[]),
        ("export { a };\nconst b = 'vm';", &[]),
        ("export { a }\n'vm';", &[]),
    ];
    for (text, want) in cases {
        assert_eq!(offs(text), want, "{text}");
    }
}

#[test]
fn a_string_in_brackets_is_a_member_only_after_a_value_or_as_a_computed_key() {
    let member =
        "line 1: reads the member env by a string, which can reach code or the environment";
    let inherited = |w: &str| format!("line 1: uses {w}, which reaches what every object inherits");
    let cases: [(&str, Vec<String>); 12] = [
        ("x = ['env'];", vec![]),
        ("x = c ? ['env'] : 1;", vec![]),
        ("x = c ? '__proto__' : 1;", vec![]),
        ("x = a['env'];", vec![member.to_string()]),
        ("x = {['env']: 1};", vec![member.to_string()]),
        ("x = {a: 1, ['env']: 2};", vec![member.to_string()]),
        ("x = 'a'['env'];", vec![member.to_string()]),
        ("x = 1['env'];", vec![member.to_string()]),
        ("x = `a`['env'];", vec![member.to_string()]),
        ("x = `${a}`['env'];", vec![member.to_string()]),
        ("x = {'__proto__': p};", vec![inherited("__proto__")]),
        (
            "x = {a: 1, 'constructor': 2};",
            vec![inherited("constructor")],
        ),
    ];
    for (text, want) in cases {
        assert_eq!(offs(text), want, "{text}");
    }
}
