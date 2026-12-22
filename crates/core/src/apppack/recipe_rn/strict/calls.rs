//! The calls and members the grammar reads: `process.env`, `require('path')`, `require.resolve` of a package's
//! `package.json`, the functions of `path`, and the helper.

use super::super::lex::Tok;
use super::super::scan::{reaching, RESOLVE_ENV};
use super::paths::path_call;
use super::value::{package_json, package_name, throws, Value};
use super::{Reader, R};
use std::rc::Rc;

/// The functions of `path` the reader evaluates (`value::path_call`).
pub(super) const PATH_FNS: [&str; 5] = ["join", "resolve", "dirname", "basename", "relative"];

/// True for an environment variable's name the reader keys: a name of ASCII letters, digits and `_`, no digit first,
/// none that reaches code (`process.env.constructor` is Object's).
fn env_name(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !reaching(name)
}

impl Reader<'_> {
    /// `process.env.NAME` and `process.env['NAME']` (with `?.`): the variable is keyed. Any other use of `process`
    /// (`process.platform`, `process.cwd()`, `process.argv`) is `off` by the scan and an error here: no key holds what
    /// it gives.
    pub(super) fn process(&mut self, line: usize) -> R<Value> {
        let Some(m) = self.member_name() else {
            return Err((line, "process used whole".to_string()));
        };
        if m == "env" {
            let name = match self.member_name() {
                Some(n) => Some(n),
                None => self.index_name(),
            };
            let Some(name) = name else {
                return Err((
                    line,
                    "process.env read by a name the reader cannot read".to_string(),
                ));
            };
            if !env_name(&name) {
                return Err((
                    line,
                    format!("process.env.{name}, a name the reader does not read"),
                ));
            }
            self.env.insert(name);
        } else {
            return Err((line, format!("process.{m}, which the reader does not read")));
        }
        self.no_postfix()?;
        Ok(Value::Unknown)
    }

    /// `.name` or `?.name`, taken.
    pub(super) fn member_name(&mut self) -> Option<String> {
        let dot = self.is(0, ".") || self.is(0, "?.");
        match (dot, self.tok(1)) {
            (true, Some(Tok::Ident(n))) => {
                let n = n.clone();
                self.at += 2;
                Some(n)
            }
            _ => None,
        }
    }

    /// `['NAME']` or `?.['NAME']`, taken.
    pub(super) fn index_name(&mut self) -> Option<String> {
        let at = usize::from(self.is(0, "?."));
        match (self.is(at, "["), self.tok(at + 1), self.is(at + 2, "]")) {
            (true, Some(Tok::Str(n)), true) => {
                let n = n.clone();
                self.at += at + 3;
                Some(n)
            }
            _ => None,
        }
    }

    /// `require('path')` (`node:path`) and `require.resolve(...)`.
    pub(super) fn require(&mut self, line: usize) -> R<Value> {
        if self.is(0, "(") {
            let module = match (self.tok(1), self.is(2, ")")) {
                (Some(Tok::Str(m)), true) => m.clone(),
                _ => return Err((line, "require of a name the reader cannot read".to_string())),
            };
            self.at += 3;
            if module != "path" && module != "node:path" {
                return Err((
                    line,
                    format!("require('{module}'), a module the reader does not read"),
                ));
            }
            return self.path_module(line);
        }
        if self.is(0, ".") && self.is_word(1, "resolve") && self.is(2, "(") {
            for _ in 0..3 {
                self.bump()?;
            }
            return self.resolve(line);
        }
        let why = "require used other than as require('path') or require.resolve(...)";
        Err((line, why.to_string()))
    }

    /// The `path` module where it stands: alone, `path.sep`, or a call of one of `PATH_FNS`.
    pub(super) fn path_module(&mut self, line: usize) -> R<Value> {
        if !self.is(0, ".") {
            self.no_postfix()?;
            return Ok(Value::PathModule);
        }
        self.bump()?;
        let (f, _) = self.name()?;
        if f == "sep" {
            self.no_postfix()?;
            return Ok(Value::Str("/".to_string()));
        }
        match PATH_FNS.iter().find(|p| **p == f) {
            Some(f) => self.path_call(f, line),
            None => Err((line, format!("path.{f}, which the reader does not read"))),
        }
    }

    pub(super) fn path_call(&mut self, f: &'static str, line: usize) -> R<Value> {
        self.expect("(")?;
        let mut args = Vec::new();
        while !self.eat(")") {
            args.push(self.expr()?);
            if !self.eat(",") {
                self.expect(")")?;
                break;
            }
        }
        let n = args.len();
        // An object, an array, a number, a boolean, null or undefined: Node's path throws, the config never loads.
        if let Some(bad) = args.iter().position(|a| throws(a).in_path) {
            let why = format!(
                "path.{f} of a value that is no string (argument {}), which throws",
                bad + 1
            );
            return Err((line, why));
        }
        let value = path_call(f, &args).ok_or_else(|| {
            (
                line,
                format!("path.{f} with {n} arguments, which the reader does not read"),
            )
        })?;
        self.no_postfix()?;
        Ok(value)
    }

    /// `require.resolve(<arg>[, {paths: [...]}])` after its `(`: the `package.json` of a package named by a string, or
    /// by the helper's parameter in `` `${p}/package.json` ``. Every `package.json` of the checkout is a row of the
    /// key (rule 2) and every installed one is the install's, so what it finds is keyed; anything else under a
    /// package's name (a workspace package's file, its main file) may be a file of the checkout no rule keys. Where
    /// Node looks is the environment's too (`NODE_PATH`), which is keyed.
    pub(super) fn resolve(&mut self, line: usize) -> R<Value> {
        let package = match self.tok(0) {
            Some(Tok::Str(s)) => {
                let s = s.clone();
                self.bump()?;
                match package_json(&s) {
                    Some(p) => Some(p.to_string()),
                    None => {
                        return Err((
                            line,
                            format!("require.resolve('{s}'), which may find a file of the checkout; the reader reads only require.resolve('<package>/package.json')"),
                        ))
                    }
                }
            }
            Some(Tok::Head(h)) if h.is_empty() && self.param_template() => None,
            _ => {
                return Err((
                    line,
                    "require.resolve of a name the reader cannot read".to_string(),
                ))
            }
        };
        if self.eat(",") && !self.is(0, ")") {
            self.options(line)?;
            self.eat(",");
        }
        self.expect(")")?;
        self.resolves.extend(package);
        self.env.insert(RESOLVE_ENV.to_string());
        self.no_postfix()?;
        Ok(Value::Installed(true))
    }

    /// `` `${p}/package.json` ``, `p` the helper's parameter: taken when it is.
    pub(super) fn param_template(&mut self) -> bool {
        let param = matches!(
            (self.param.as_deref(), self.tok(1)),
            (Some(p), Some(Tok::Ident(w))) if p == w
        );
        let ok = param && matches!(self.tok(2), Some(Tok::Tail(t)) if t == "/package.json");
        if ok {
            self.at += 3;
        }
        ok
    }

    /// `{paths: [<Expr>, ...]}`: where installed packages are looked up from, each a place to check.
    pub(super) fn options(&mut self, line: usize) -> R<()> {
        let bad = || {
            (
                line,
                "require.resolve's options other than {paths: [...]}".to_string(),
            )
        };
        let paths = matches!(self.tok(1), Some(Tok::Ident(k) | Tok::Str(k)) if k == "paths");
        if !(self.is(0, "{") && paths && self.is(2, ":") && self.is(3, "[")) {
            return Err(bad());
        }
        for _ in 0..4 {
            self.bump()?;
        }
        while !self.eat("]") {
            let v = self.expr()?;
            let what = "require.resolve's paths".to_string();
            self.places.push((what, v, line));
            if !self.eat(",") {
                self.expect("]")?;
                break;
            }
        }
        self.eat(",");
        self.expect("}")
    }

    /// `f('<package>')`, `f` a helper: what its body gives, the package resolved.
    pub(super) fn helper_call(&mut self, name: &str, value: &Value, line: usize) -> R<Value> {
        let lit = match (self.is(0, "(") && self.is(2, ")"), self.tok(1)) {
            (true, Some(Tok::Str(s))) => s.clone(),
            _ => {
                return Err((
                    line,
                    format!("the helper `{name}` used other than called with one package's name"),
                ))
            }
        };
        self.at += 3;
        if !package_name(&lit) {
            return Err((
                line,
                format!("{name}('{lit}'), which may find a file of the checkout; the reader reads only a package's name there"),
            ));
        }
        self.resolves.insert(lit);
        self.no_postfix()?;
        Ok(value.clone())
    }

    /// `(p) =>` or `p =>` next, no line break before the `=>` (JavaScript allows none there).
    pub(super) fn helper_ahead(&self) -> bool {
        let arrow =
            |k: usize| self.is(k, "=>") && self.toks.get(self.at + k).is_some_and(|t| !t.nl);
        let paren = self.is(0, "(")
            && matches!(self.tok(1), Some(Tok::Ident(_)))
            && self.is(2, ")")
            && arrow(3);
        paren || (matches!(self.tok(0), Some(Tok::Ident(_))) && arrow(1))
    }

    /// `(p) => <Expr>`, `p => <Expr>` or `(p) => { return <Expr>; }`, its body read once, `p` standing only in
    /// `` require.resolve(`${p}/package.json`) ``: every call gives that value.
    pub(super) fn helper(&mut self) -> R<Value> {
        let paren = self.eat("(");
        let (param, line) = self.name()?;
        if paren {
            self.expect(")")?;
        }
        self.expect("=>")?;
        if !super::bindable(&param) || self.consts.contains_key(&param) {
            return Err((
                line,
                format!("the helper's parameter `{param}`, a name the reader does not bind"),
            ));
        }
        let outer = self.param.replace(param);
        let body = if self.is(0, "{") {
            self.returned()
        } else {
            self.expr()
        };
        self.param = outer;
        Ok(Value::Helper(Rc::new(body?)))
    }

    /// `{ return <Expr>; }`, the `return` with its value on its line.
    pub(super) fn returned(&mut self) -> R<Value> {
        self.expect("{")?;
        let value_follows = self.toks.get(self.at + 1).is_some_and(|t| !t.nl);
        if !(self.is_word(0, "return") && value_follows) {
            let why = "a helper's body other than `return <Expr>`";
            return Err((self.line(), why.to_string()));
        }
        self.bump()?;
        let value = self.expr()?;
        self.eat(";");
        self.expect("}")?;
        Ok(value)
    }
}
