//! The expressions of the grammar (`strict.rs` lists them), each evaluated to a value as it is read; anything else is
//! an error with its line, which the caller reports and skips past.

use super::super::lex::{Tok, Token};
use super::super::scan::{reaching, INHERITED};
use super::value::{alt, throws, Arr, Entry, Obj, Value};
use super::{describe, Reader, MAX_DEPTH, R, RESERVED};
use std::collections::HashSet;
use std::rc::Rc;

impl Reader<'_> {
    pub(super) fn expr(&mut self) -> R<Value> {
        self.depth += 1;
        let out = if self.depth > MAX_DEPTH {
            Err((self.line(), format!("nesting deeper than {MAX_DEPTH}")))
        } else {
            self.conditional()
        };
        self.depth -= 1;
        out
    }

    pub(super) fn conditional(&mut self) -> R<Value> {
        let test = self.logical()?;
        if !self.eat("?") {
            return Ok(test);
        }
        let yes = self.expr()?;
        self.expect(":")?;
        let no = self.expr()?;
        Ok(alt(vec![yes, no]))
    }

    /// `a || b && c ?? d`: one of the operands, whichever the values choose.
    pub(super) fn logical(&mut self) -> R<Value> {
        let mut values = vec![self.equality()?];
        let mut coalescing = None;
        while let Some(op) = ["||", "&&", "??"].into_iter().find(|op| self.is(0, op)) {
            let line = self.line();
            self.bump()?;
            if *coalescing.get_or_insert(op == "??") != (op == "??") {
                return Err((
                    line,
                    "`??` beside `||` or `&&` with no parentheses".to_string(),
                ));
            }
            values.push(self.equality()?);
        }
        Ok(alt(values))
    }

    pub(super) fn equality(&mut self) -> R<Value> {
        let value = self.unary()?;
        let mut compared = false;
        while ["===", "!==", "==", "!="].iter().any(|op| self.is(0, op)) {
            self.bump()?;
            self.unary()?;
            compared = true;
        }
        // A comparison gives a boolean.
        Ok(if compared { Value::Lit } else { value })
    }

    pub(super) fn unary(&mut self) -> R<Value> {
        // The `!`s before the value, taken at once: no loop turns on a take.
        let start = self.at;
        self.at += self.toks[start..]
            .iter()
            .take_while(|t| t.tok == Tok::P("!"))
            .count();
        let not = self.at > start;
        let value = self.primary()?;
        // A negation gives a boolean.
        Ok(if not { Value::Lit } else { value })
    }

    pub(super) fn primary(&mut self) -> R<Value> {
        let toks = self.toks;
        let t = toks.get(self.at).ok_or_else(|| self.end())?;
        let starts = matches!(
            &t.tok,
            Tok::Str(_)
                | Tok::Tmpl(_)
                | Tok::Head(_)
                | Tok::Num
                | Tok::Ident(_)
                | Tok::P("(" | "{" | "[")
        );
        if !starts {
            return Err((
                t.line,
                format!("{}, which the reader does not read here", describe(&t.tok)),
            ));
        }
        let arrow = self.helper_ahead() || (self.is(0, "(") && self.is(1, ")") && self.is(2, "=>"));
        if arrow {
            let why = "an arrow function, which the reader reads only as a const helper of require.resolve";
            return Err((t.line, why.to_string()));
        }
        self.bump()?;
        let value = match &t.tok {
            Tok::Str(s) | Tok::Tmpl(s) => Value::Str(s.clone()),
            Tok::Head(h) => self.template(h, t.line)?,
            Tok::Ident(w) => return self.word(w, t.line),
            Tok::P("(") => {
                let v = self.expr()?;
                self.expect(")")?;
                v
            }
            Tok::P("{") => self.object()?,
            Tok::P("[") => self.array()?,
            _ => Value::Lit,
        };
        self.no_postfix()?;
        Ok(value)
    }

    /// An error when a member, a call or a tagged template follows a value: JavaScript goes on there, across a line
    /// break too, and the reader does not.
    pub(super) fn no_postfix(&self) -> R<()> {
        match self.toks.get(self.at) {
            Some(t)
                if matches!(
                    t.tok,
                    Tok::P("." | "?." | "[" | "(") | Tok::Tmpl(_) | Tok::Head(_)
                ) =>
            {
                Err((
                    t.line,
                    format!(
                        "{} after a value, which the reader does not read",
                        describe(&t.tok)
                    ),
                ))
            }
            _ => Ok(()),
        }
    }

    /// A template's substitutions, each a string the reader knows, joined with its text.
    pub(super) fn template(&mut self, head: &str, line: usize) -> R<Value> {
        let mut out = head.to_string();
        loop {
            match self.expr()? {
                Value::Str(s) => out.push_str(&s),
                _ => {
                    let why = "a template whose substitution is no string the reader knows";
                    return Err((line, why.to_string()));
                }
            }
            let t = self.bump()?;
            match &t.tok {
                Tok::Mid(m) => out.push_str(m),
                Tok::Tail(m) => {
                    out.push_str(m);
                    return Ok(Value::Str(out));
                }
                other => {
                    let why = format!("{} where a template should go on", describe(other));
                    return Err((t.line, why));
                }
            }
        }
    }

    pub(super) fn word(&mut self, w: &str, line: usize) -> R<Value> {
        let value = match w {
            "true" | "false" | "null" | "undefined" => Value::Lit,
            "__dirname" => Value::Path(String::new()),
            "process" => return self.process(line),
            "require" => return self.require(line),
            _ if self.param.as_deref() == Some(w) => {
                return Err((
                    line,
                    format!("the helper's parameter `{w}` used other than as `${{{w}}}/package.json` in require.resolve"),
                ))
            }
            _ => return self.bound(w, line),
        };
        self.no_postfix()?;
        Ok(value)
    }

    /// A const's value where its name stands; `path`, its functions and a helper go on to their member or call.
    pub(super) fn bound(&mut self, w: &str, line: usize) -> R<Value> {
        let Some(b) = self.consts.get_mut(w) else {
            let what = if RESERVED.contains(&w) || reaching(w) {
                format!("`{w}`, which the reader does not read")
            } else {
                format!("`{w}`, a name no const binds")
            };
            return Err((line, what));
        };
        b.refs += 1;
        match b.value.clone() {
            Value::PathModule => self.path_module(line),
            Value::PathFn(f) => self.path_call(f, line),
            Value::Helper(v) => self.helper_call(w, &v, line),
            v => {
                self.no_postfix()?;
                Ok(v)
            }
        }
    }

    /// An object literal after its `{`; a property the reader does not read is reported and skipped.
    pub(super) fn object(&mut self) -> R<Value> {
        let mut obj = Obj::default();
        let mut keys = HashSet::new();
        let open = self.open;
        loop {
            if self.eat("}") {
                break;
            }
            if let Err(fail) = self.property(&mut obj, &mut keys) {
                self.doubt(fail);
                self.skip_item(open);
            }
            if self.eat(",") {
                continue;
            }
            self.expect("}")?;
            break;
        }
        Ok(Value::Obj(Rc::new(obj)))
    }

    pub(super) fn property(&mut self, obj: &mut Obj, keys: &mut HashSet<String>) -> R<()> {
        let toks = self.toks;
        let t = toks.get(self.at).ok_or_else(|| self.end())?;
        match &t.tok {
            Tok::P("...") => {
                self.spots.push((self.at, t.line));
                self.bump()?;
                let v = self.expr()?;
                obj.spread(v, t.line);
            }
            Tok::P("[") => {
                self.spots.push((self.at, t.line));
                self.bump()?;
                self.expr()?;
                self.expect("]")?;
                self.expect(":")?;
                let v = self.expr()?;
                obj.computed(v, t.line);
            }
            Tok::Ident(k) | Tok::Str(k) => {
                self.bump()?;
                self.keyed(obj, keys, k, t)?;
            }
            other => {
                return Err((
                    t.line,
                    format!(
                        "{}, which the reader does not read as a key",
                        describe(other)
                    ),
                ))
            }
        }
        Ok(())
    }

    /// `key: <Expr>`, or a shorthand `key` of a const.
    pub(super) fn keyed(
        &mut self,
        obj: &mut Obj,
        keys: &mut HashSet<String>,
        k: &str,
        t: &Token,
    ) -> R<()> {
        if k == "constructor" || INHERITED.contains(&k) {
            return Err((
                t.line,
                format!("the key `{k}`, which reaches what every object inherits"),
            ));
        }
        let shorthand = matches!(t.tok, Tok::Ident(_)) && (self.is(0, ",") || self.is(0, "}"));
        let start = self.at;
        let (value, ident, inline) = if self.eat(":") {
            let next = self.toks.get(self.at + 1).map(|n| &n.tok);
            let ident = match (self.tok(0), next) {
                (Some(Tok::Ident(n)), None | Some(Tok::P("," | "}"))) => Some(n.clone()),
                _ => None,
            };
            let inline = self.is(0, "{");
            (self.expr()?, ident, inline)
        } else if shorthand {
            (self.bound(k, t.line)?, Some(k.to_string()), false)
        } else {
            return Err((
                t.line,
                format!("`{k}` with no value, as a method or an accessor, which the reader does not read"),
            ));
        };
        if !keys.insert(k.to_string()) {
            self.doubt((t.line, format!("the key `{k}` twice")));
        }
        obj.key(Entry {
            key: k.to_string(),
            value,
            line: t.line,
            ident,
            inline,
            span: (start, self.at),
        });
        Ok(())
    }

    /// An array literal after its `[`; an item the reader does not read is reported and skipped.
    pub(super) fn array(&mut self) -> R<Value> {
        let (open, mut arr) = (self.open, Arr::default());
        loop {
            if self.eat("]") {
                break;
            }
            let line = self.line();
            let spread = self.is(0, "...");
            if spread {
                self.spots.push((self.at, line));
                self.bump()?;
            }
            match self.expr() {
                // An array spreads what iterates: a spread of an object, a number, a boolean or null throws.
                Ok(v) if spread && throws(&v).in_spread => {
                    let why = "a spread of what is no array or string, which throws";
                    self.doubt((line, why.to_string()));
                }
                Ok(v) if spread => arr.spread(v, line),
                Ok(v) => arr.item(v, line),
                Err(fail) => {
                    self.doubt(fail);
                    self.skip_item(open);
                }
            }
            if self.eat(",") {
                continue;
            }
            self.expect("]")?;
            break;
        }
        Ok(Value::Arr(Rc::new(arr)))
    }
}
