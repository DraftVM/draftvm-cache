//! The parser's cursor over the tokens: what is next, taking it, and skipping past a part the reader does not read
//! (to the end of its item or statement, by how many brackets the tokens taken leave open).
//!
//! Each take checks that it moved the cursor on (a progress guard, compiled out of release): a take that did not would
//! leave a loop over takes, a skip or an object's items, turning forever; a test build stops at it at once instead.

use super::super::lex::{Fail, Tok, Token};
use super::{describe, Reader, R};

impl<'t> Reader<'t> {
    pub(super) fn tok(&self, k: usize) -> Option<&'t Tok> {
        self.toks.get(self.at + k).map(|t| &t.tok)
    }

    pub(super) fn is(&self, k: usize, p: &str) -> bool {
        matches!(self.tok(k), Some(Tok::P(q)) if *q == p)
    }

    pub(super) fn is_word(&self, k: usize, w: &str) -> bool {
        matches!(self.tok(k), Some(Tok::Ident(x)) if x == w)
    }

    /// The line of the next token, or the last line at the end.
    pub(super) fn line(&self) -> usize {
        self.toks.get(self.at).map_or(self.lines, |t| t.line)
    }

    pub(super) fn end(&self) -> Fail {
        (self.lines, "the text ends inside a statement".to_string())
    }

    /// Takes the next token.
    pub(super) fn bump(&mut self) -> R<&'t Token> {
        let t = self.toks.get(self.at).ok_or_else(|| self.end())?;
        let before = self.at;
        self.at += 1;
        debug_assert!(self.at > before, "a take stalled at {before}");
        match t.tok {
            Tok::P("(" | "[" | "{") | Tok::Head(_) => self.open += 1,
            Tok::P(")" | "]" | "}") | Tok::Tail(_) => self.open = self.open.saturating_sub(1),
            _ => {}
        }
        Ok(t)
    }

    pub(super) fn eat(&mut self, p: &str) -> bool {
        let found = self.is(0, p);
        if found {
            let before = self.at;
            self.at += 1;
            debug_assert!(self.at > before, "a take stalled at {before}");
            if matches!(p, "(" | "[" | "{") {
                self.open += 1;
            } else if matches!(p, ")" | "]" | "}") {
                self.open = self.open.saturating_sub(1);
            }
        }
        found
    }

    pub(super) fn expect(&mut self, p: &str) -> R<()> {
        if self.eat(p) {
            return Ok(());
        }
        match self.toks.get(self.at) {
            Some(t) => Err((
                t.line,
                format!("{} where `{p}` should come", describe(&t.tok)),
            )),
            None => Err(self.end()),
        }
    }

    pub(super) fn name(&mut self) -> R<(String, usize)> {
        let t = self.bump()?;
        match &t.tok {
            Tok::Ident(w) => Ok((w.clone(), t.line)),
            other => Err((
                t.line,
                format!("{} where a name should come", describe(other)),
            )),
        }
    }

    pub(super) fn string(&mut self) -> Option<String> {
        match self.tok(0) {
            Some(Tok::Str(s)) => {
                let before = self.at;
                self.at += 1;
                debug_assert!(self.at > before, "a take stalled at {before}");
                Some(s.clone())
            }
            _ => None,
        }
    }

    pub(super) fn doubt(&mut self, (line, what): Fail) {
        self.doubts.push((line, what));
    }

    /// Past the part that failed: to the next `,` or `close` among the tokens `open` deep, not taken.
    pub(super) fn skip_item(&mut self, open: usize) {
        while let Some(t) = self.toks.get(self.at) {
            let closes = matches!(t.tok, Tok::P(")" | "]" | "}") | Tok::Tail(_));
            if self.open < open || (self.open == open && (t.tok == Tok::P(",") || closes)) {
                return;
            }
            let _ = self.bump();
        }
    }

    /// Past the statement that failed, from `start`: past its `;`, or to a name on a new line, outside brackets.
    pub(super) fn skip_statement(&mut self, start: usize) {
        while let Some(t) = self.toks.get(self.at) {
            if self.open == 0 && self.at > start && t.nl && matches!(t.tok, Tok::Ident(_)) {
                return;
            }
            let semicolon = self.open == 0 && t.tok == Tok::P(";");
            let _ = self.bump();
            if semicolon {
                return;
            }
        }
    }

    /// Where a statement ends: a `;` (taken), the end, a `}` closing a block, or a name on a new line (JavaScript
    /// inserts a `;` there, but before `in` and `instanceof`, which go on).
    pub(super) fn terminator(&mut self, in_block: bool) -> R<()> {
        let Some(t) = self.toks.get(self.at) else {
            return Ok(());
        };
        match &t.tok {
            Tok::P(";") => {
                let _ = self.bump();
                Ok(())
            }
            Tok::P("}") if in_block => Ok(()),
            Tok::Ident(w) if t.nl && w != "in" && w != "instanceof" => Ok(()),
            other => Err((
                t.line,
                format!("{} where a statement should end", describe(other)),
            )),
        }
    }
}
