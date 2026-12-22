//! The grammar of one xcconfig file, as swift-build's `MacroConfigFileParser.swift` (9222a8ad) reads it: lines end at
//! `\n`, `\r`, `\r\n`, U+2028 or U+2029; `//` starts a comment anywhere, a value too; a value's part ending in `\`
//! continues on the next line. Every input ends in lines or an error, never a panic or an endless loop. Checked
//! against the Swift parser itself, compiled, over 2.2 million generated inputs: no difference left in what a line
//! becomes or which line is an error.

/// `NAME[parameter=pattern]... = value`, the value as Xcode keeps it: a `//` comment, the line continuations and one
/// trailing `;` gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Assignment {
    pub name: String,
    pub conditions: Vec<(String, String)>,
    pub value: String,
}

/// One line of a file, as `parse` reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Line {
    Include {
        name: String,
        optional: bool,
        line: usize,
    },
    Assign(Assignment),
}

/// One file's lines in order; an error is the first line Xcode calls one, `line <n>: <what>`.
pub(super) fn parse(bytes: &[u8]) -> Result<Vec<Line>, String> {
    let mut c = Cursor {
        b: bytes,
        i: 0,
        line: 1,
    };
    let mut out = Vec::new();
    while !c.end() {
        let at = c.i;
        c.skip_space();
        if c.eol() {
        } else if c.at(0) == b'#' {
            out.push(directive(&mut c)?);
        } else if name_start(c.at(0)) {
            out.push(Line::Assign(assignment(&mut c)?));
        } else {
            return Err(c.error(&format!("unexpected character ‘{}’", c.ch())));
        }
        // Every arm ends at the line's end; this keeps each turn moving if one ever did not.
        c.rest_of_line();
        c.next_line();
        // A progress guard: a turn that did not move would turn for ever, as a mutant of `Cursor::eol` did.
        debug_assert!(at < c.i, "the parse stalled at byte {at}");
    }
    Ok(out)
}

fn directive(c: &mut Cursor) -> Result<Line, String> {
    let line = c.line;
    c.advance(1);
    c.skip_space();
    if c.eol() {
        return Err(c.error("unexpected end-of-line after ‘#’"));
    }
    let word = c.until(|c| is_whitespace(c.at(0)));
    let optional = match word {
        b"include?" => true,
        b"include" => false,
        _ => {
            let word = String::from_utf8_lossy(word);
            return Err(c.error(&format!("unsupported preprocessor directive ‘{word}’")));
        }
    };
    c.skip_space();
    if c.at(0) != b'"' {
        return Err(c.error(&format!("unexpected character ‘{}’", c.ch())));
    }
    c.advance(1);
    let name = String::from_utf8_lossy(c.until(|c| c.eol() || c.at(0) == b'"')).into_owned();
    if c.at(0) != b'"' {
        return Err(c.error("unterminated file name"));
    }
    c.advance(1);
    c.skip_space();
    if !c.eol() {
        return Err(c.error(&format!(
            "unexpected character at end of line: ‘{}’",
            c.ch()
        )));
    }
    Ok(Line::Include {
        name,
        optional,
        line,
    })
}

fn assignment(c: &mut Cursor) -> Result<Assignment, String> {
    let name = String::from_utf8_lossy(c.until(|c| !name_char(c.at(0)))).into_owned();
    c.skip_space();
    let mut conditions = Vec::new();
    while c.at(0) == b'[' {
        c.advance(1);
        let param = c.until(|c| c.eol() || matches!(c.at(0), b'=' | b']'));
        if c.eol() {
            return Err(c.error("unterminated macro condition"));
        } else if c.at(0) == b']' {
            return Err(c.error("expected to find ‘=’ in macro condition"));
        }
        c.advance(1);
        let pattern = c.until(|c| c.eol() || c.at(0) == b']');
        if c.eol() {
            return Err(c.error("unterminated macro condition"));
        }
        c.advance(1);
        let lossy = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        conditions.push((lossy(param), lossy(pattern)));
        c.skip_space();
    }
    if c.at(0) != b'=' {
        return Err(c.error(&format!("expected a ‘=’, but found {}", c.ch())));
    }
    c.advance(1);
    Ok(Assignment {
        name,
        conditions,
        value: value(c),
    })
}

/// The value after the `=`: a part ending in `\` continues on the next line, the parts joined by a space.
fn value(c: &mut Cursor) -> String {
    let mut parts: Vec<String> = Vec::new();
    while let Some(part) = rhs(c) {
        let Some(head) = continued(&part) else {
            parts.push(part);
            break;
        };
        let head = head.trim_matches(foundation_whitespace);
        if !head.is_empty() {
            parts.push(head.to_string());
        }
        c.next_line();
    }
    parts.join(" ")
}

/// `part` less its final `\\` when Swift's `hasSuffix("\\\\")` holds: Swift compares whole characters, and a Prepend
/// character before the `\\` makes one character of the two (Unicode's grapheme rule GB9b).
fn continued(part: &str) -> Option<&str> {
    let head = part.strip_suffix('\\')?;
    (!head.chars().next_back().is_some_and(is_prepend)).then_some(head)
}

/// One line's part of a value: to the line's end or a `//`, less the trailing spaces and one `;`.
fn rhs(c: &mut Cursor) -> Option<String> {
    c.skip_space();
    if c.eol() {
        return None;
    }
    let part = trim_end(c.until(|c| c.eol() || c.comment()));
    if c.comment() {
        c.rest_of_line();
    }
    let part = part.strip_suffix(b";").map_or(part, trim_end);
    Some(String::from_utf8_lossy(part).into_owned())
}

/// `b` less its trailing spaces.
fn trim_end(b: &[u8]) -> &[u8] {
    let keep = b.iter().rposition(|&x| !is_space(x)).map_or(0, |i| i + 1);
    b.get(..keep).unwrap_or_default()
}

/// A position in one file's bytes; past the end every byte reads as 0, as swift-build's `currChar`.
struct Cursor<'a> {
    b: &'a [u8],
    i: usize,
    line: usize,
}

impl<'a> Cursor<'a> {
    fn at(&self, k: usize) -> u8 {
        self.b.get(self.i + k).copied().unwrap_or(0)
    }

    /// The byte at the cursor for a message, escaped, so the message stays one line.
    fn ch(&self) -> String {
        char::from(self.at(0)).escape_default().to_string()
    }

    fn end(&self) -> bool {
        self.i >= self.b.len()
    }

    /// At the end, or at a line end: `\n`, `\r`, `\r\n`, U+2028 or U+2029.
    fn eol(&self) -> bool {
        self.end() || self.eol_len() > 0
    }

    /// The bytes of the line end at the cursor, 0 where there is none.
    fn eol_len(&self) -> usize {
        match (self.at(0), self.at(1), self.at(2)) {
            (b'\r', b'\n', _) => 2,
            (b'\n' | b'\r', _, _) => 1,
            (0xE2, 0x80, 0xA8 | 0xA9) => 3,
            _ => 0,
        }
    }

    fn comment(&self) -> bool {
        self.at(0) == b'/' && self.at(1) == b'/'
    }

    fn advance(&mut self, n: usize) {
        self.i = (self.i + n).min(self.b.len());
    }

    fn until(&mut self, stop: impl Fn(&Self) -> bool) -> &'a [u8] {
        let start = self.i;
        while !self.end() && !stop(self) {
            let at = self.i;
            self.advance(1);
            debug_assert!(at < self.i, "the cursor stalled at byte {at}"); // a progress guard
        }
        self.b.get(start..self.i).unwrap_or_default()
    }

    fn rest_of_line(&mut self) {
        self.until(Self::eol);
    }

    /// Spaces, then a `//` comment, never past the line's end: a comment runs to it, so nothing follows one to skip.
    /// No loop around the comment, which a cursor that stopped moving would turn for ever.
    fn skip_space(&mut self) {
        self.until(|c| !is_space(c.at(0)));
        if self.comment() {
            self.rest_of_line();
        }
    }

    /// Past the line end at the cursor, if there is one.
    fn next_line(&mut self) {
        let n = self.eol_len();
        if n == 0 {
            return;
        }
        self.advance(n);
        self.line += 1;
    }

    fn error(&self, what: &str) -> String {
        format!("line {}: {what}", self.line)
    }
}

/// swift-build's `isASCIISpace`: space, tab, vertical tab, form feed.
pub(super) fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | 0x0B | 0x0C)
}

/// `isspace`: the above, the line feed and the carriage return; it ends a directive's word.
fn is_whitespace(b: u8) -> bool {
    b == b' ' || (b'\t'..=b'\r').contains(&b)
}

fn name_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn name_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn foundation_whitespace(ch: char) -> bool {
    matches!(
        ch,
        '\t' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200b}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

/// The characters Swift on macOS 26.7.2 joins with a `\\` after them, so `hasSuffix("\\\\")` fails: Unicode 16's
/// Grapheme_Cluster_Break=Prepend (`GraphemeBreakProperty.txt`) but U+11A3A, which that runtime does not join.
fn is_prepend(ch: char) -> bool {
    matches!(
        ch,
        '\u{600}'..='\u{605}'
            | '\u{6dd}'
            | '\u{70f}'
            | '\u{890}'..='\u{891}'
            | '\u{8e2}'
            | '\u{d4e}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{111c2}'..='\u{111c3}'
            | '\u{113d1}'
            | '\u{1193f}'
            | '\u{11941}'
            | '\u{11a84}'..='\u{11a89}'
            | '\u{11d46}'
            | '\u{11f02}'
    )
}
