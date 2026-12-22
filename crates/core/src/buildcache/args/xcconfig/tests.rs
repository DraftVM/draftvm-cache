//! The xcconfig grammar against swift-build's and Xcode 27.2's measured behaviour: what each line becomes, what
//! `render` writes back, and inputs an agent could hand it that must end in lines or an error; the includes and the
//! bounds in `tests_read.rs`.

use super::*;

fn a(name: &str, conditions: &[(&str, &str)], value: &str) -> Assignment {
    Assignment {
        name: name.into(),
        conditions: conditions
            .iter()
            .map(|(p, v)| (p.to_string(), v.to_string()))
            .collect(),
        value: value.into(),
    }
}

fn assigned(text: &str) -> Vec<Assignment> {
    parse(text.as_bytes())
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Assign(x) => Some(x),
            Line::Include { .. } => None,
        })
        .collect()
}

/// Each line as Xcode 27.2 resolved it in `-showBuildSettings`: a comment goes, a continuation joins with a space,
/// one trailing `;` goes, a condition stays with its name, `$(inherited)` is the value's text.
#[test]
fn a_line_is_read_as_xcode_reads_it() {
    let text = "// a comment line\n  FOO = a // comment\nBAR = x \\\n  y\nSEMI = v;;\n\
                C[sdk=iphonesimulator*][arch=arm64] = NO\n\
                F = $(inherited) -DX\r\nEMPTY =\nE2 = ;\nURL = https://example.com\n";
    assert_eq!(
        assigned(text),
        [
            a("FOO", &[], "a"),
            a("BAR", &[], "x y"),
            a("SEMI", &[], "v;"),
            a("C", &[("sdk", "iphonesimulator*"), ("arch", "arm64")], "NO"),
            a("F", &[], "$(inherited) -DX"),
            a("EMPTY", &[], ""),
            a("E2", &[], ""),
            a("URL", &[], "https:"),
        ]
    );
    // A continuation's part loses Foundation's whitespace at both ends (the tab, U+00A0, U+200B), never a vertical
    // tab; a `\\` after a Prepend character is one character with it, so no continuation, as Swift's `hasSuffix`
    // reads it, but U+11A3A, which Swift on macOS does not join.
    assert_eq!(
        assigned("A = x\t\\\n y\nB = \u{a0}x\u{200b}\\\n\nC = x\u{b}\\\n\nD = x\u{600}\\\nE = 1\nF = x\u{11a3a}\\\n y\n"),
        [
            a("A", &[], "x y"),
            a("B", &[], "x"),
            a("C", &[], "x\u{b}"),
            a("D", &[], "x\u{600}\\"),
            a("E", &[], "1"),
            a("F", &[], "x\u{11a3a} y"),
        ]
    );
    // Spaces before the `;` go too; a UTF-8 character led by 0xE2 is no line end unless it is U+2028 or U+2029.
    assert_eq!(
        assigned("S = x ;\nE = 5\u{20ac} \u{2068}a\u{202a}\n"),
        [a("S", &[], "x"), a("E", &[], "5\u{20ac} \u{2068}a\u{202a}")]
    );
}

#[test]
fn includes_are_lines_in_place_and_every_line_end_counts() {
    let lines =
        parse(b"A = 1\r#include \"x.xcconfig\"\xE2\x80\xA8#include? \"y\" // why\nB = 2").unwrap();
    assert_eq!(
        lines,
        [
            Line::Assign(a("A", &[], "1")),
            Line::Include {
                name: "x.xcconfig".into(),
                optional: false,
                line: 2
            },
            Line::Include {
                name: "y".into(),
                optional: true,
                line: 3
            },
            Line::Assign(a("B", &[], "2")),
        ]
    );
}

/// Every line swift-build reports as an error, which fails the build in Xcode (`expected a ‘=’`, BUILD FAILED, exit
/// 65): the reader stops at the first with its line.
#[test]
fn a_line_xcode_calls_an_error_is_an_error_with_its_line() {
    for (text, want) in [
        (
            "A = 1\nthis is bad\n",
            "line 2: expected a ‘=’, but found i",
        ),
        ("#include \"x", "line 1: unterminated file name"),
        ("#include x", "line 1: unexpected character ‘x’"),
        (
            "#include \"x\" y",
            "line 1: unexpected character at end of line: ‘y’",
        ),
        (
            "#import \"x\"",
            "line 1: unsupported preprocessor directive ‘import’",
        ),
        ("#\n", "line 1: unexpected end-of-line after ‘#’"),
        ("A[sdk=x = 1", "line 1: unterminated macro condition"),
        (
            "A[sdk] = 1",
            "line 1: expected to find ‘=’ in macro condition",
        ),
        ("A[sdk\n] = 1", "line 1: unterminated macro condition"),
        ("\n\n= 1", "line 3: unexpected character ‘=’"),
        ("1A = 1", "line 1: unexpected character ‘1’"),
        (
            "A = 1\r\nB = 2\r\nC\r\n",
            "line 3: expected a ‘=’, but found \\r",
        ),
        ("A = 1\u{2029}B C", "line 2: expected a ‘=’, but found C"),
    ] {
        assert_eq!(parse(text.as_bytes()), Err(want.to_string()), "{text:?}");
    }
}

#[test]
fn an_empty_file_or_one_of_comments_and_spaces_has_no_lines() {
    for text in ["", "\n\n", "   \t\n// only\n  // more", "\r\n\r"] {
        assert_eq!(parse(text.as_bytes()), Ok(vec![]), "{text:?}");
    }
}

/// A value as Xcode evaluates it, for the few `render` writes between two `$()`.
fn evaluated(rows: Vec<Assignment>) -> Vec<Assignment> {
    rows.into_iter()
        .map(|a| Assignment {
            value: a.value.replace("$()", ""),
            ..a
        })
        .collect()
}

/// What the build writes reads back to the same assignments, as Xcode evaluates them: a value ending in `;`, a
/// condition holding `//`, a value with a space separator, an empty value, and the values only continuation lines
/// make (ending in a space, a `\\` or a vertical tab, starting with one).
#[test]
fn rendered_assignments_read_back_the_same() {
    let rows = vec![
        a("SEMI", &[], "v ;"),
        a("C", &[("sdk", "a//b"), (" p ", " q ")], "x"),
        a("NBSP", &[], "\u{a0}x"),
        a("EMPTY", &[], ""),
        a("I", &[], "$(inherited) -DX"),
        a("TAIL", &[], "x\\ "),
        a("SLASH", &[], "x\\"),
        a("VT", &[], "x\x0b"),
        a("VT2", &[], "\x0cx"),
    ];
    assert_eq!(evaluated(assigned(&render(&rows))), rows);
    let text = render(&rows);
    for line in [
        "\nSEMI = v ;;\n",
        "\nTAIL = x\\ $();\n",
        "\nSLASH = $()x\\ \\\n\n",
        "\nVT2 = $()\x0cx;\n",
    ] {
        assert!(text.contains(line), "{line:?} in {text}");
    }
}

/// A tiny generator over the pieces that steer the grammar, lines mostly opening with a name: no input panics, and
/// whatever parses with no include renders and reads back to the same assignments.
#[test]
fn any_bytes_end_in_lines_or_an_error_and_what_parses_round_trips() {
    const PIECES: &[&[u8]] = &[
        b"A",
        b"B_9",
        b" ",
        b"\t",
        b"\x0b",
        b"=",
        b" = ",
        b"x",
        b"\\",
        b";",
        b"//",
        b"/",
        b"[c=d]",
        b"[",
        b"]",
        b"$(inherited)",
        b"\"",
        b"#include \"x\"",
        b"#",
        b"?",
        b"\xE2\x80\xA8",
        b"\xff",
        b"\xC2\xA0",
        b"\x00",
        b"\r",
    ];
    const ENDS: &[&[u8]] = &[b"\n", b"\r\n", b"\r", b"\xE2\x80\xA9"];
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let (mut errors, mut round_trips) = (0, 0);
    for _ in 0..20_000 {
        let mut bytes = Vec::new();
        for _ in 0..1 + next(5) {
            if next(5) > 0 {
                bytes.extend_from_slice(b"N = ");
            }
            for _ in 0..next(9) {
                bytes.extend_from_slice(PIECES[next(PIECES.len())]);
            }
            bytes.extend_from_slice(ENDS[next(ENDS.len())]);
        }
        let Ok(lines) = parse(&bytes) else {
            errors += 1;
            continue;
        };
        let rows: Vec<Assignment> = lines
            .iter()
            .filter_map(|l| match l {
                Line::Assign(x) => Some(x.clone()),
                Line::Include { .. } => None,
            })
            .collect();
        if !rows.is_empty() && rows.len() == lines.len() {
            round_trips += 1;
            assert_eq!(evaluated(assigned(&render(&rows))), rows, "{bytes:?}");
        }
    }
    // The sweep reaches both ends: inputs refused and inputs whose assignments round-trip.
    assert!(
        errors > 1_000 && round_trips > 1_000,
        "{errors} errors, {round_trips} round trips"
    );
}
