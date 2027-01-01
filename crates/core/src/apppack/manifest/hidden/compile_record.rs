//! clang's compile records, the one ignored file under a keyed folder that is no input. With
//! `-gen-cdb-fragment-path <dir>` clang writes one for each file it compiles, `<source>.<4 hex digits>.json`, the
//! digits random, for editor tools (clangd) alone. In an iOS folder each build adds new ones, so the key of the next
//! moved and no build of the app was ever stored. A file is one by its name and its whole content together,
//! never by its folder: anything else there is a row like any other.

use super::split;
use serde::Deserialize;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

/// The most a record is read: one holds one compile's arguments, tens of kilobytes. A larger file is a row.
const MAX: u64 = 1 << 20;
/// The random digits in a record's name (LLVM's `%%%%`).
const DIGITS: usize = 4;

/// All that clang writes, by its names (`Clang::DumpCompilationDatabase`); a field more or less is no record.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompileRecord {
    #[serde(rename = "directory")]
    _directory: String,
    file: String,
    #[serde(rename = "output")]
    _output: Option<String>,
    arguments: Vec<String>,
}

/// The source's name in a record's name, `m.c` in `m.c.53e9.json`, if it is named like one.
fn source(name: &str) -> Option<&str> {
    let (source, digits) = name.strip_suffix(".json")?.rsplit_once('.')?;
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    (!source.is_empty() && digits.len() == DIGITS && digits.bytes().all(hex)).then_some(source)
}

/// True when the ignored file `path` of the checkout at `root` is a compile record clang wrote: a file (never a link)
/// named for the source its content names, holding one record and the comma and line end clang puts after it, which
/// make it no JSON document. One that cannot be read is none, so it is a row, and the key refuses it there.
pub(super) fn is_compile_record(root: &Path, path: &str) -> bool {
    let Some(source) = source(split(path).1) else {
        return false;
    };
    let full = root.join(path);
    if !fs::symlink_metadata(&full).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let mut text = String::new();
    let read = File::open(&full).and_then(|f| f.take(MAX + 1).read_to_string(&mut text));
    read.is_ok_and(|len| len as u64 <= MAX) && record_of(source, &text)
}

fn record_of(source: &str, text: &str) -> bool {
    let record = text
        .strip_suffix(",\n")
        .and_then(json)
        .and_then(|one| serde_json::from_str::<CompileRecord>(&one).ok());
    record.is_some_and(|r| split(&r.file).1 == source && !r.arguments.is_empty())
}

/// `text` with the escapes clang writes and JSON has not (LLVM's `yaml::escape`: a path or a define with an accent, an
/// emoji or a control character) as JSON's or as the character; none when one is neither's.
fn json(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('\\') {
        out.push_str(before);
        let kind = after.chars().next()?;
        let digits = match kind {
            'x' => 2,
            'U' => 8,
            _ => 0,
        };
        let hex = after.get(1..1 + digits)?;
        // `from_str_radix` takes a sign.
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let code = match kind {
            'x' | 'U' => u32::from_str_radix(hex, 16).ok()?,
            '0' => 0,
            'a' => 0x07,
            'v' => 0x0b,
            'e' => 0x1b,
            'N' => 0x85,
            '_' => 0xa0,
            'L' => 0x2028,
            'P' => 0x2029,
            // JSON's own, or no escape at all, which its parser refuses.
            _ => {
                out.push('\\');
                out.push(kind);
                rest = after.get(kind.len_utf8()..)?;
                continue;
            }
        };
        match char::from_u32(code)? {
            c if c < ' ' || c == '"' || c == '\\' => out.push_str(&format!("\\u{code:04x}")),
            c => out.push(c),
        }
        rest = after.get(1 + digits..)?;
    }
    out.push_str(rest);
    Some(out)
}

/// The record parser for `fuzz_parsers`: the source's name up to the first line end, then the text.
pub(in crate::apppack) fn fuzz_compile_record(bytes: &[u8]) -> bool {
    let text = std::str::from_utf8(bytes).ok();
    let input = text.and_then(|t| t.split_once('\n'));
    input.is_some_and(|(source, text)| record_of(source, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As Xcode 27.2's clang writes one, its arguments cut.
    const RECORD: &str = "{ \"directory\": \"/w/ios\", \"file\": \"App/m.c\", \"output\": \"/d/m.o\", \"arguments\": [\"/x/clang\", \"-xc\", \"App/m.c\", \"-DA=\\\"b\\\"\", \"--target=arm64-apple-ios26.5.0-simulator\"]},\n";

    #[test]
    fn a_record_is_named_for_its_source_and_four_lowercase_hex_digits() {
        for (name, want) in [
            ("m.c.53e9.json", Some("m.c")),
            (
                "RuntimeTestObserver.mm.9c7b.json",
                Some("RuntimeTestObserver.mm"),
            ),
            ("a b.0000.json", Some("a b")),
            ("m.c.53e.json", None),
            ("m.c.53e90.json", None),
            ("m.c.53E9.json", None),
            ("m.c.53g9.json", None),
            ("m.c.53e9.JSON", None),
            ("m.c.53e9", None),
            ("53e9.json", None),
            (".53e9.json", None),
        ] {
            assert_eq!(source(name), want, "{name}");
        }
    }

    /// Xcode 27.2's clang on a folder, a define and a source of such characters (its own bytes, the arguments cut), and
    /// one of each escape LLVM has.
    #[test]
    fn clangs_escapes_that_json_has_not_are_read() {
        let named = |file: &str, define: &str| {
            format!("{{ \"directory\": \"/w/Caf\\xE9\", \"file\": \"{file}\", \"output\": \"e.o\", \"arguments\": [\"clang\", \"{define}\"]}},\n")
        };
        assert!(record_of(
            "é.c",
            &named(r"Caf\xE9/\xE9.c", r#"-DN=\"Caf\xE9\""#)
        ));
        assert!(record_of("😀.c", &named(r"\U0001F600.c", "-c")));
        assert!(record_of("中.c", &named(r"\u4E2D.c", "-c")));
        assert!(record_of(
            "m.c",
            &named("m.c", r"\0\a\b\t\n\v\f\r\e\N\_\L\P\x01\\x")
        ));
        for no in [
            r"\xE",
            r"\xZZ",
            r"\x+E",
            r"\U+001F600",
            r"\UFFFFFFFF",
            r"\U0001F6",
            r"\q",
            r"\xé",
            "\\",
        ] {
            assert!(!record_of("m.c", &named("m.c", no)), "{no}");
        }
        assert_eq!(json(r"\x22\x5C\e").as_deref(), Some(r"\u0022\u005c\u001b"));
        assert_eq!(json("a\\"), None);
    }

    #[test]
    fn a_record_holds_clangs_fields_its_comma_and_its_source_and_nothing_more() {
        assert!(record_of("m.c", RECORD));
        // Without an output file, as clang leaves it out when it has none.
        assert!(record_of(
            "m.c",
            &RECORD.replace("\"output\": \"/d/m.o\", ", "")
        ));
        let not = [
            RECORD.trim_end().to_string(),
            RECORD.trim_end().trim_end_matches(',').to_string(),
            format!("{RECORD}{RECORD}"),
            format!("[{RECORD}]"),
            format!("{RECORD}\n"),
            RECORD.replace("\"output\"", "\"api\""),
            RECORD.replace("{ \"directory\": \"/w/ios\", ", "{ "),
            RECORD.replace("{ ", "{ \"file\": \"App/m.c\", "),
            RECORD.replace("[\"/x/clang\", \"-xc\", \"App/m.c\", \"-DA=\\\"b\\\"\", \"--target=arm64-apple-ios26.5.0-simulator\"]", "[]"),
            RECORD.replace("\"-xc\"", "1"),
            String::new(),
            ",\n".to_string(),
        ];
        for text in not {
            assert!(!record_of("m.c", &text), "{text}");
        }
        // One of another source under this name.
        assert!(!record_of("n.c", RECORD));
    }
}
