//! The statements of the grammar (`strict.rs` lists them): consts, imports of path, the export, and the entries set in
//! the exported `dependencies`; a statement the reader does not read is reported and skipped to its end.

use super::super::lex::Tok;
use super::super::scan::INHERITED;
use super::{bindable, describe, Assign, Binding, Export, Reader, Value, ACCEPTS, MAX_CONSTS, R};

impl Reader<'_> {
    pub(super) fn program(&mut self) {
        if matches!(self.tok(0), Some(Tok::Str(s)) if s == "use strict") {
            let start = self.at;
            self.at += 1;
            if self.terminator(false).is_err() {
                self.at = start;
            }
        }
        while self.at < self.toks.len() {
            let start = self.at;
            if let Err(fail) = self.statement() {
                self.doubt(fail);
                self.skip_statement(start);
            }
            // The progress guard (`cursor.rs`): a statement read or skipped takes a token at least.
            debug_assert!(self.at > start, "a statement stalled at {start}");
        }
        self.exported();
    }

    pub(super) fn statement(&mut self) -> R<()> {
        let toks = self.toks;
        let t = &toks[self.at];
        if self.export.is_some() {
            let what = describe(&t.tok);
            return Err((
                t.line,
                format!("{what} after the export; the export comes last"),
            ));
        }
        match &t.tok {
            Tok::P(";") => self.bump().map(drop),
            Tok::Ident(w) => match w.as_str() {
                "const" => self.declaration(),
                "import" => self.import(),
                "module" => self.module_exports(),
                "export" => self.export_default(),
                "if" => self.if_entries(),
                _ if self.consts.contains_key(w) && (self.is(1, "[") || self.is(1, ".")) => {
                    self.assign(false)
                }
                _ => Err((t.line, format!("{}; {ACCEPTS}", statement_kind(w)))),
            },
            Tok::P("{") => Err((t.line, format!("a block; {ACCEPTS}"))),
            other => Err((
                t.line,
                format!("an expression statement ({}); {ACCEPTS}", describe(other)),
            )),
        }
    }

    pub(super) fn declaration(&mut self) -> R<()> {
        let line = self.bump()?.line;
        if self.is(0, "{") {
            return self.destructure(line);
        }
        let (name, at) = self.name()?;
        self.fresh(&name, at)?;
        if self.eat(":") {
            self.type_name()?;
        }
        self.expect("=")?;
        let value = if self.helper_ahead() {
            self.helper()?
        } else {
            self.expr()?
        };
        self.terminator(false)?;
        self.bind(name, value, line)
    }

    /// An error unless `name` may be declared here.
    pub(super) fn fresh(&self, name: &str, line: usize) -> R<()> {
        if !bindable(name) {
            return Err((
                line,
                format!("`{name}` declared, a name the reader does not bind"),
            ));
        }
        if self.consts.contains_key(name) {
            return Err((line, format!("`{name}` declared twice")));
        }
        Ok(())
    }

    pub(super) fn bind(&mut self, name: String, value: Value, line: usize) -> R<()> {
        if self.consts.len() >= MAX_CONSTS {
            return Err((line, format!("more than {MAX_CONSTS} const declarations")));
        }
        self.consts.insert(name, Binding { value, refs: 0 });
        Ok(())
    }

    /// A TypeScript type the reader passes over: a name, or names joined by dots.
    pub(super) fn type_name(&mut self) -> R<()> {
        self.name()?;
        while self.eat(".") {
            self.name()?;
        }
        Ok(())
    }

    /// `const {join, dirname} = require('path')`: each a function of `path`.
    pub(super) fn destructure(&mut self, line: usize) -> R<()> {
        let names = self.names_in_braces()?;
        self.expect("=")?;
        let from_path = self.is_word(0, "require")
            && self.is(1, "(")
            && matches!(self.tok(2), Some(Tok::Str(m)) if m == "path" || m == "node:path")
            && self.is(3, ")");
        if !from_path {
            return Err((
                line,
                "a destructuring the reader does not read (only of path's functions, from require('path'))"
                    .to_string(),
            ));
        }
        for _ in 0..4 {
            self.bump()?;
        }
        self.terminator(false)?;
        self.bind_path_functions(names, line)
    }

    /// `{a, b}`: the names, each a function of `path` the reader reads.
    pub(super) fn names_in_braces(&mut self) -> R<Vec<(String, usize)>> {
        self.expect("{")?;
        let mut names = Vec::new();
        while !self.eat("}") {
            names.push(self.name()?);
            if !self.eat(",") {
                self.expect("}")?;
                break;
            }
        }
        Ok(names)
    }

    pub(super) fn bind_path_functions(
        &mut self,
        names: Vec<(String, usize)>,
        line: usize,
    ) -> R<()> {
        for (name, at) in names {
            let Some(f) = super::calls::PATH_FNS.iter().find(|f| **f == name) else {
                return Err((at, format!("path.{name}, which the reader does not read")));
            };
            self.fresh(&name, at)?;
            self.bind(name, Value::PathFn(f), line)?;
        }
        Ok(())
    }

    /// `import <name> from 'path'`, `import * as <name> from 'path'` or `import {join} from 'path'`.
    pub(super) fn import(&mut self) -> R<()> {
        let line = self.bump()?.line;
        let bad = || {
            (
                line,
                "an import the reader does not read; it reads imports of path alone".to_string(),
            )
        };
        let module = match self.tok(0) {
            Some(Tok::Ident(w)) if w != "type" => Some(self.name()?),
            Some(Tok::P("*")) => {
                self.bump()?;
                if !self.is_word(0, "as") {
                    return Err(bad());
                }
                self.bump()?;
                Some(self.name()?)
            }
            _ => None,
        };
        let functions = match (&module, self.is(0, "{")) {
            (None, true) => self.names_in_braces()?,
            (None, false) => return Err(bad()),
            (Some(_), _) => Vec::new(),
        };
        if !self.is_word(0, "from") {
            return Err(bad());
        }
        self.bump()?;
        match self.string() {
            Some(m) if m == "path" || m == "node:path" => {}
            Some(m) => {
                return Err((
                    line,
                    format!("an import of {m}, which the reader does not read"),
                ))
            }
            None => return Err(bad()),
        }
        self.terminator(false)?;
        match module {
            Some((name, at)) => {
                self.fresh(&name, at)?;
                self.bind(name, Value::PathModule, line)
            }
            None => self.bind_path_functions(functions, line),
        }
    }

    pub(super) fn module_exports(&mut self) -> R<()> {
        let line = self.line();
        let set = self.is(1, ".") && self.is_word(2, "exports") && self.is(3, "=");
        if !set {
            return Err((
                line,
                "module.exports used other than set once to the config".to_string(),
            ));
        }
        for _ in 0..4 {
            self.bump()?;
        }
        self.export_value(line)
    }

    pub(super) fn export_default(&mut self) -> R<()> {
        let line = self.line();
        if !self.is_word(1, "default") {
            return Err((
                line,
                "a named export or a re-export (`export {`, `export *`, `export const`)"
                    .to_string(),
            ));
        }
        self.bump()?;
        self.bump()?;
        self.export_value(line)
    }

    pub(super) fn export_value(&mut self, line: usize) -> R<()> {
        let start = self.at;
        let value = self.expr()?;
        let name = match (self.at == start + 1, self.toks[start].tok.clone()) {
            (true, Tok::Ident(n)) => Some(n),
            _ => None,
        };
        loop {
            let same_line = self.toks.get(self.at).is_some_and(|t| !t.nl);
            if same_line && self.is_word(0, "as") && self.is_word(1, "const") {
                self.bump()?;
                self.bump()?;
            } else if same_line && self.is_word(0, "satisfies") {
                self.bump()?;
                self.type_name()?;
            } else {
                break;
            }
        }
        self.terminator(false)?;
        self.export = Some(Export { value, line, name });
        Ok(())
    }

    /// `if (<Expr>) {<entries>} [else {<entries>}]`.
    pub(super) fn if_entries(&mut self) -> R<()> {
        self.bump()?;
        self.expect("(")?;
        self.expr()?;
        self.expect(")")?;
        self.entries_block()?;
        if self.is_word(0, "else") {
            self.bump()?;
            self.entries_block()?;
        }
        Ok(())
    }

    pub(super) fn entries_block(&mut self) -> R<()> {
        if !self.is(0, "{") {
            let what = self.tok(0).map_or("the end".to_string(), describe);
            return Err((
                self.line(),
                format!("{what} after an `if`, which the reader reads only with a block of entries set in the exported dependencies"),
            ));
        }
        self.bump()?;
        while !self.eat("}") {
            let before = self.at;
            match self.tok(0) {
                Some(Tok::Ident(w)) if self.consts.contains_key(w) => self.assign(true)?,
                Some(other) => {
                    return Err((
                        self.line(),
                        format!(
                            "{} in an `if`, which the reader reads only with entries set in the exported dependencies",
                            describe(other)
                        ),
                    ))
                }
                None => return Err(self.end()),
            }
            debug_assert!(self.at > before, "an entry stalled at {before}");
        }
        Ok(())
    }

    /// `<dep>[<string>] = <Expr>`, `<dep>.<key> = <Expr>`, or the same on `<config>.dependencies`.
    pub(super) fn assign(&mut self, in_block: bool) -> R<()> {
        let (target, line) = self.name()?;
        let nested = self.is(0, ".")
            && self.is_word(1, "dependencies")
            && (self.is(2, "[") || self.is(2, "."));
        if nested {
            self.bump()?;
            self.bump()?;
        }
        let key = if self.eat("[") {
            let key = self.string().ok_or((
                line,
                "an entry set by a key the reader cannot read".to_string(),
            ))?;
            self.expect("]")?;
            key
        } else {
            self.expect(".")?;
            self.name()?.0
        };
        self.expect("=")?;
        if key == "constructor" || INHERITED.contains(&key.as_str()) {
            return Err((
                line,
                format!("the key `{key}`, which reaches what every object inherits"),
            ));
        }
        let start = self.at;
        let value = self.expr()?;
        let span = (start, self.at);
        self.terminator(in_block)?;
        self.assigns.push(Assign {
            target,
            nested,
            key,
            value,
            line,
            span,
        });
        Ok(())
    }
}

/// How a statement the reader does not read is named, by its first word.
fn statement_kind(w: &str) -> String {
    match w {
        "let" | "var" => format!("a `{w}` declaration"),
        "function" | "async" => "a function declaration".to_string(),
        "class" => "a class".to_string(),
        "return" | "throw" | "try" | "switch" | "with" | "do" | "for" | "while" => {
            format!("a `{w}` statement")
        }
        _ => format!("an expression statement (`{w}`)"),
    }
}
