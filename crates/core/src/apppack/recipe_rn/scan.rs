//! What reaches code or the environment past the names a config's text gives: any one is `off`, since recipe tree
//! keys neither. It runs over every token of every config, read by the grammar (`strict.rs`) or not: a text the
//! grammar reads whole holds none of these by construction (a test holds the two to that), and a text it does not
//! read keys the whole tree unless one is here. It also names each environment variable read as `process.env.NAME` or
//! `process.env['NAME']`. The port of `configreader.py`'s `scan`, step for step.

use super::lex::{Tok, Token};
use std::collections::BTreeSet;

/// Names that reach code or the environment wherever the text uses them as a name; `require`, `import`, `process`
/// and `module` have readers below, the rest are `off` as they stand.
pub(super) const REACH: [&str; 22] = [
    "require",
    "import",
    "process",
    "module",
    "eval",
    "Function",
    "constructor",
    "prototype",
    "__proto__",
    "getPrototypeOf",
    "setPrototypeOf",
    "globalThis",
    "global",
    "this",
    "arguments",
    "createRequire",
    "fetch",
    "WebSocket",
    "XMLHttpRequest",
    "EventSource",
    "Bun",
    "Deno",
];
/// Members of `process` and `require` that reach the environment or a module's loader: as a string member they reach
/// it whatever object holds them.
pub(super) const MEMBERS: [&str; 6] = [
    "env",
    "binding",
    "_linkedBinding",
    "getBuiltinModule",
    "mainModule",
    "dlopen",
];
/// What reaches what every object inherits, so a `sourceDir` set on it is read through any `project.ios`: `off` as a
/// name, a member or a key, with `constructor`.
pub(super) const INHERITED: [&str; 4] =
    ["prototype", "__proto__", "getPrototypeOf", "setPrototypeOf"];
/// Modules that can reach the environment or run other code.
const MODULES: [&str; 8] = [
    "process",
    "child_process",
    "vm",
    "worker_threads",
    "module",
    "inspector",
    "repl",
    "cluster",
];
/// Modules that reach the network, which no key holds.
const NETWORK: [&str; 7] = ["http", "https", "http2", "net", "tls", "dgram", "dns"];
/// The variable that changes where `require.resolve` looks (Node's global folders): keyed for every config that
/// calls it.
pub(super) const RESOLVE_ENV: &str = "NODE_PATH";
/// Words after which a `[` opens an array, not a member.
const BEFORE_A_VALUE: [&str; 15] = [
    "return",
    "typeof",
    "void",
    "delete",
    "in",
    "of",
    "new",
    "case",
    "do",
    "else",
    "instanceof",
    "yield",
    "await",
    "throw",
    "extends",
];

/// True for a name `REACH`, `MEMBERS` or `INHERITED` holds.
pub(super) fn reaching(name: &str) -> bool {
    REACH.contains(&name) || MEMBERS.contains(&name) || INHERITED.contains(&name)
}

/// What the scan found: each reason no key can hold the config, with its line, and the variables it names.
#[derive(Debug, Default)]
pub(super) struct Found {
    pub offs: Vec<(usize, String)>,
    pub env: BTreeSet<String>,
    pub steps: usize,
}

struct Scanner<'t> {
    toks: &'t [Token],
    /// For each token, the first at or after it that is a string or a `;`: a statement's module, found in one pass.
    ends: Vec<usize>,
    out: Found,
}

pub(super) fn scan(toks: &[Token]) -> Found {
    let mut ends = vec![toks.len(); toks.len() + 1];
    for i in (0..toks.len()).rev() {
        let stop = matches!(toks[i].tok, Tok::Str(_) | Tok::P(";"));
        ends[i] = if stop { i } else { ends[i + 1] };
    }
    let mut s = Scanner {
        toks,
        ends,
        out: Found::default(),
    };
    for (i, t) in toks.iter().enumerate() {
        match &t.tok {
            Tok::Ident(w) => s.word(i, w),
            Tok::Str(v) => s.string(i, v),
            _ => {}
        }
    }
    s.out.steps = 3 * toks.len();
    s.out
}

impl Scanner<'_> {
    fn tok(&self, i: usize) -> Option<&Tok> {
        self.toks.get(i).map(|t| &t.tok)
    }

    fn is(&self, i: usize, p: &str) -> bool {
        matches!(self.tok(i), Some(Tok::P(q)) if *q == p)
    }

    fn ident(&self, i: usize) -> Option<&str> {
        match self.tok(i) {
            Some(Tok::Ident(w)) => Some(w),
            _ => None,
        }
    }

    fn off(&mut self, i: usize, why: impl Into<String>) {
        self.out.offs.push((self.toks[i].line, why.into()));
    }

    fn word(&mut self, i: usize, w: &str) {
        let member = i > 0 && (self.is(i - 1, ".") || self.is(i - 1, "?."));
        let key = i > 0 && (self.is(i - 1, "{") || self.is(i - 1, ",")) && self.is(i + 1, ":");
        if w == "constructor" {
            return self.off(
                i,
                "uses constructor, which reaches the code of any function",
            );
        }
        if INHERITED.contains(&w) {
            return self.off(
                i,
                format!("uses {w}, which reaches what every object inherits"),
            );
        }
        if key {
            return;
        }
        if member {
            if w == "require" {
                self.off(i, "uses a require of an object");
            }
            return;
        }
        match w {
            "require" => self.require(i),
            "import" => self.import(i),
            "export" => self.export(i),
            "process" => self.process(i),
            "module" if !(self.is(i + 1, ".") && self.ident(i + 2) == Some("exports")) => {
                self.off(i, "uses module beyond module.exports")
            }
            "module" => {}
            _ if REACH.contains(&w) => self.off(i, format!("uses {w}")),
            _ => {}
        }
    }

    /// A string as a member or a computed key (`x['constructor']`, `{['env']: e}`), or a key (`{'__proto__': p}`).
    fn string(&mut self, i: usize, v: &str) {
        let bracketed = i > 0 && self.is(i - 1, "[") && self.is(i + 1, "]");
        if bracketed && self.bracket_reads(i - 1) && reaching(v) {
            return self.off(
                i,
                format!(
                    "reads the member {v} by a string, which can reach code or the environment"
                ),
            );
        }
        let key = i > 0 && (self.is(i - 1, "{") || self.is(i - 1, ",")) && self.is(i + 1, ":");
        if key && (v == "constructor" || INHERITED.contains(&v)) {
            self.off(
                i,
                format!("uses {v}, which reaches what every object inherits"),
            );
        }
    }

    /// True when the `[` at `open` reads a member or opens a computed key, not an array: a value ends right before it,
    /// or it follows a `{` or `,` and its `]` (two tokens on) comes before a `:`.
    fn bracket_reads(&self, open: usize) -> bool {
        let computed = open > 0
            && (self.is(open - 1, "{") || self.is(open - 1, ","))
            && self.is(open + 3, ":");
        let after_value = open > 0
            && match self.tok(open - 1) {
                Some(Tok::Ident(w)) => !BEFORE_A_VALUE.contains(&w.as_str()),
                Some(Tok::Str(_) | Tok::Num | Tok::Tmpl(_) | Tok::Tail(_)) => true,
                Some(Tok::P(p)) => matches!(*p, ")" | "]" | "}" | "?."),
                _ => false,
            };
        computed || after_value
    }

    fn module(&mut self, i: usize, name: &str, verb: &str) {
        let bare = name.strip_prefix("node:").unwrap_or(name);
        if MODULES.contains(&bare) {
            self.off(i, format!("{verb} {name}, which can reach the environment"));
        } else if NETWORK.contains(&bare) {
            self.off(i, format!("{verb} {name}, which can reach the network"));
        }
    }

    fn require(&mut self, i: usize) {
        if self.is(i + 1, "(") {
            match (self.tok(i + 2), self.is(i + 3, ")")) {
                (Some(Tok::Str(name)), true) => {
                    let name = name.clone();
                    self.module(i, &name, "requires");
                }
                _ => self.off(i, "requires a name the reader cannot read"),
            }
        } else if self.is(i + 1, ".") && self.ident(i + 2) == Some("resolve") {
            if self.is(i + 3, "(") {
                self.out.env.insert(RESOLVE_ENV.to_string());
            } else {
                self.off(i, "uses require.resolve as a value");
            }
        } else {
            self.off(i, "uses require as a value");
        }
    }

    fn import(&mut self, i: usize) {
        if self.is(i + 1, "(") {
            match self.tok(i + 2) {
                Some(Tok::Str(name)) => {
                    let name = name.clone();
                    self.module(i, &name, "imports");
                }
                _ => self.off(i, "imports a name the reader cannot read"),
            }
        } else if !self.is(i + 1, ".") {
            // A static import's module is the first string before the statement ends (the word itself is neither).
            if let Some(Tok::Str(name)) = self.tok(self.ends[i]) {
                let name = name.clone();
                self.module(i, &name, "imports");
            }
        }
    }

    /// `export {...} from '<module>'` and `export * from '<module>'` read that module as an import does.
    fn export(&mut self, i: usize) {
        if !(self.is(i + 1, "*") || self.is(i + 1, "{")) {
            return;
        }
        // The first string or `;` after the word, so never the first token.
        let end = self.ends[i];
        if let (Some(Tok::Str(name)), true) = (self.tok(end), self.ident(end - 1) == Some("from")) {
            let name = name.clone();
            self.module(i, &name, "re-exports");
        }
    }

    /// `.name` or `?.name` at `j`: the name and the token after it.
    fn member(&self, j: usize) -> Option<(String, usize)> {
        let dot = self.is(j, ".") || self.is(j, "?.");
        let name = self.ident(j + 1).filter(|_| dot)?;
        Some((name.to_string(), j + 2))
    }

    /// `['NAME']` or `?.['NAME']` at `j`.
    fn indexed(&self, j: usize) -> Option<String> {
        let at = if self.is(j, "?.") { j + 1 } else { j };
        match (self.is(at, "["), self.tok(at + 1), self.is(at + 2, "]")) {
            (true, Some(Tok::Str(name)), true) => Some(name.clone()),
            _ => None,
        }
    }

    /// `process.env.NAME` and `process.env['NAME']` name a variable; anything else of `process` is `off`: what
    /// `process.platform`, `process.cwd()` or `process.argv` gives is in no key, so a value it chooses can change with
    /// no key changing.
    fn process(&mut self, i: usize) {
        let Some((m, after)) = self.member(i + 1) else {
            return self.off(i, "uses process whole");
        };
        if m != "env" {
            return self.off(i, format!("uses process.{m}"));
        }
        match self
            .member(after)
            .map(|(n, _)| n)
            .or_else(|| self.indexed(after))
        {
            Some(name) => drop(self.out.env.insert(name)),
            None => self.off(i, "reads process.env by a name the reader cannot read"),
        }
    }
}
