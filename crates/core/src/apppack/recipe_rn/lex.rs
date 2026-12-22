//! The tokens of a config's JavaScript: a tokenizer that knows every token it gives and fails on anything else, so a
//! string, a comment or a template ends exactly where JavaScript ends it or the text is not read at all. It fails on
//! a `/` outside a comment (a regular expression or a division, which only a parser tells apart), an HTML-like
//! comment (`<!--`, `-->`), a `#` (a hashbang, a private name), a backslash outside a string (an escape in a name), a
//! character outside ASCII outside a string or a comment, a number other than digits with one optional fraction, and
//! an escape in a string other than `\\ \' \" \n \r \t \b \f \v \0` and a line continuation (a template takes `` \`
//! \$ \{ \} `` too). A template's substitutions are tokens like any other, so the code in them is read. The port of
//! `configreader.py`'s `lex`, step for step.

/// One token. A template with no substitution is `Tmpl`; one with substitutions is `Head`, then the substitution's
/// tokens, then a `Mid` before each next substitution and a `Tail`. Every string is cooked: its escapes applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Tok {
    Ident(String),
    Str(String),
    Num,
    Tmpl(String),
    Head(String),
    Mid(String),
    Tail(String),
    P(&'static str),
}

/// A token, the line it starts on (from 1), and whether a line terminator comes between it and the token before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Token {
    pub tok: Tok,
    pub line: usize,
    pub nl: bool,
}

/// Where the text cannot be read and what is there.
pub(super) type Fail = (usize, String);

/// Punctuators, longest first; `{` and `}` are read apart, since a `}` may close a template's substitution.
const PUNCTS: [&str; 52] = [
    ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=", "=>", "==", "!=",
    "<=", ">=", "&&", "||", "??", "?.", "++", "--", "+=", "-=", "*=", "%=", "&=", "|=", "^=", "**",
    "<<", ">>", "(", ")", "[", "]", ";", ",", "<", ">", "+", "-", "*", "%", "&", "|", "^", "!",
    "~", "?", ":", "=",
];

/// JavaScript's line terminators.
pub(super) fn line_end(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c == '$'
}

fn ident_part(c: char) -> bool {
    ident_start(c) || c.is_ascii_digit()
}

/// A character as a reason names it.
pub(super) fn shown(c: char) -> String {
    format!("U+{:04X}", u32::from(c))
}

/// The progress guard of every loop here: the turn that began at `$before` moved `at` on and kept it within the text,
/// or a test build stops there at once rather than turning forever (compiled out of release). A macro, not a function:
/// it never fires on correct code, so a mutation run that emptied a function's body would find no test that tells.
macro_rules! moved {
    ($lx:expr, $before:expr, $what:expr) => {
        debug_assert!(
            $before < $lx.at && $lx.at <= $lx.text.len(),
            "{} stalled at {} (now {})",
            $what,
            $before,
            $lx.at
        )
    };
}

struct Lexer<'t> {
    text: &'t [char],
    at: usize,
    line: usize,
    nl: bool,
    /// One entry for each `{` and `${` not yet closed: true for a template's substitution.
    braces: Vec<bool>,
    out: Vec<Token>,
}

/// The tokens of `text` and the number of its last line, or where it cannot be read and why.
pub(super) fn lex(text: &[char]) -> Result<(Vec<Token>, usize), Fail> {
    let mut lx = Lexer {
        text,
        at: 0,
        line: 1,
        nl: false,
        braces: Vec::new(),
        out: Vec::new(),
    };
    while lx.at < text.len() {
        let before = lx.at;
        lx.step()?;
        moved!(lx, before, "the tokenizer");
    }
    Ok((lx.out, lx.line))
}

impl Lexer<'_> {
    fn peek(&self, k: usize) -> Option<char> {
        self.text.get(self.at + k).copied()
    }

    fn fail<T>(&self, what: impl Into<String>) -> Result<T, Fail> {
        Err((self.line, what.into()))
    }

    fn push(&mut self, tok: Tok, line: usize) {
        self.out.push(Token {
            tok,
            line,
            nl: self.nl,
        });
        self.nl = false;
    }

    /// Past one line terminator at `at`, a CR LF as one.
    fn newline(&mut self) {
        let crlf = self.peek(0) == Some('\r') && self.peek(1) == Some('\n');
        self.at += if crlf { 2 } else { 1 };
        self.line += 1;
    }

    fn step(&mut self) -> Result<(), Fail> {
        let c = self.text[self.at];
        match c {
            ' ' | '\t' | '\u{b}' | '\u{c}' => self.at += 1,
            c if line_end(c) => {
                self.newline();
                self.nl = true;
            }
            '/' => self.comment()?,
            '\'' | '"' => self.string(c)?,
            '`' => {
                let line = self.line;
                self.at += 1;
                self.template(line, true)?;
            }
            '{' => {
                self.braces.push(false);
                self.at += 1;
                self.push(Tok::P("{"), self.line);
            }
            '}' => {
                let line = self.line;
                self.at += 1;
                if self.braces.pop() == Some(true) {
                    self.template(line, false)?;
                } else {
                    self.push(Tok::P("}"), line);
                }
            }
            '0'..='9' => self.number()?,
            '.' if self.peek(1).is_some_and(|d| d.is_ascii_digit()) => {
                return self.fail("a number the reader does not read")
            }
            c if ident_start(c) => self.ident(),
            '#' => return self.fail("a `#` (a hashbang or a private name)"),
            '\\' => return self.fail("a backslash outside a string (an escape in a name)"),
            _ => self.punct(c)?,
        }
        Ok(())
    }

    fn comment(&mut self) -> Result<(), Fail> {
        match self.peek(1) {
            Some('/') => {
                // To the line's end, which the next turn takes.
                let rest = &self.text[self.at..];
                self.at += rest.iter().position(|&c| line_end(c)).unwrap_or(rest.len());
                Ok(())
            }
            Some('*') => {
                self.at += 2;
                loop {
                    let before = self.at;
                    match self.peek(0) {
                        None => return self.fail("a comment left open"),
                        Some('*') if self.peek(1) == Some('/') => {
                            self.at += 2;
                            return Ok(());
                        }
                        Some(c) if line_end(c) => {
                            self.newline();
                            self.nl = true;
                        }
                        Some(_) => self.at += 1,
                    }
                    moved!(self, before, "a comment");
                }
            }
            _ => self.fail("a `/` outside a comment (a regular expression or a division)"),
        }
    }

    /// The escape at `at` (a backslash): the character it stands for, None for a line continuation.
    fn escape(&mut self, template: bool) -> Result<Option<char>, Fail> {
        let Some(e) = self.peek(1) else {
            return self.fail(if template {
                "a template left open"
            } else {
                "a string left open"
            });
        };
        if line_end(e) {
            self.at += 1;
            self.newline();
            return Ok(None);
        }
        let out = match e {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'b' => '\u{8}',
            'f' => '\u{c}',
            'v' => '\u{b}',
            '0' if !self.peek(2).is_some_and(|d| d.is_ascii_digit()) => '\0',
            '\\' | '\'' | '"' => e,
            '`' | '$' | '{' | '}' if template => e,
            _ => return self.fail(format!("an escape the reader does not read (`\\{e}`)")),
        };
        self.at += 2;
        Ok(Some(out))
    }

    fn string(&mut self, quote: char) -> Result<(), Fail> {
        let line = self.line;
        self.at += 1;
        let mut out = String::new();
        loop {
            let before = self.at;
            match self.peek(0) {
                None | Some('\n' | '\r') => return self.fail("a string left open"),
                Some(c) if c == quote => {
                    self.at += 1;
                    break;
                }
                Some('\\') => out.extend(self.escape(false)?),
                Some(c) => {
                    if line_end(c) {
                        self.line += 1;
                    }
                    out.push(c);
                    self.at += 1;
                }
            }
            moved!(self, before, "a string");
        }
        self.push(Tok::Str(out), line);
        Ok(())
    }

    /// A template's characters from `at` to its end or its next `${`; `first` when it opened with a backtick (else
    /// it goes on after a substitution's `}`). A CR or CR LF in it reads as LF, as JavaScript cooks it.
    fn template(&mut self, line: usize, first: bool) -> Result<(), Fail> {
        let mut out = String::new();
        loop {
            let before = self.at;
            match self.peek(0) {
                None => return self.fail("a template left open"),
                Some('`') => {
                    self.at += 1;
                    let tok = if first {
                        Tok::Tmpl(out)
                    } else {
                        Tok::Tail(out)
                    };
                    self.push(tok, line);
                    return Ok(());
                }
                Some('$') if self.peek(1) == Some('{') => {
                    self.at += 2;
                    self.braces.push(true);
                    let tok = if first { Tok::Head(out) } else { Tok::Mid(out) };
                    self.push(tok, line);
                    return Ok(());
                }
                Some('\\') => out.extend(self.escape(true)?),
                Some('\r') => {
                    self.newline();
                    out.push('\n');
                }
                Some(c) => {
                    if line_end(c) {
                        self.line += 1;
                    }
                    out.push(c);
                    self.at += 1;
                }
            }
            moved!(self, before, "a template");
        }
    }

    /// Digits, then a `.` and digits: nothing else (no `0x`, `1e5`, `1_000`, `1n`, `017`, `.5`, `1.`).
    fn number(&mut self) -> Result<(), Fail> {
        let line = self.line;
        let start = self.at;
        let digits = |lx: &mut Self| {
            lx.at += lx.text[lx.at..]
                .iter()
                .take_while(|d| d.is_ascii_digit())
                .count();
        };
        digits(self);
        let leading_zero = self.text[start] == '0' && self.at - start > 1;
        if self.peek(0) == Some('.') && self.peek(1).is_some_and(|d| d.is_ascii_digit()) {
            self.at += 1;
            digits(self);
        }
        if leading_zero || self.peek(0).is_some_and(|c| ident_part(c) || c == '.') {
            return Err((line, "a number the reader does not read".to_string()));
        }
        self.push(Tok::Num, line);
        Ok(())
    }

    fn ident(&mut self) {
        let start = self.at;
        self.at += self.text[start..]
            .iter()
            .take_while(|&&c| ident_part(c))
            .count();
        let name: String = self.text[start..self.at].iter().collect();
        self.push(Tok::Ident(name), self.line);
    }

    fn punct(&mut self, c: char) -> Result<(), Fail> {
        let at = |lit: &str| {
            let n = lit.chars().count();
            self.text
                .get(self.at..self.at + n)
                .is_some_and(|s| s.iter().copied().eq(lit.chars()))
        };
        if at("<!--") || at("-->") {
            return self.fail("an HTML-like comment (`<!--` or `-->`)");
        }
        // `?.` before a digit is `?` and a number (`a?.5:1`).
        let optional = at("?.") && !self.peek(2).is_some_and(|d| d.is_ascii_digit());
        let found = PUNCTS
            .iter()
            .copied()
            .find(|p| (*p != "?." || optional) && at(p));
        let found = match found {
            Some(p) => p,
            None if c == '.' => ".",
            None => {
                return self.fail(format!(
                    "a character the reader does not read ({})",
                    shown(c)
                ))
            }
        };
        self.at += found.chars().count();
        self.push(Tok::P(found), self.line);
        Ok(())
    }
}
