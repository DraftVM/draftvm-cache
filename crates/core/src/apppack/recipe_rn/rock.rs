//! A Rock app's `rock.config.*`, read by the strict reader's tokenizer in Rock's own grammar: imports of Rock's
//! packages by name, then `export default {...}` whose values are literals or calls of those imports with literal
//! arguments, each key once, nothing after it. Rock's `config` command, which a Rock app's Podfile runs, replaces
//! `project.ios` with what `platformIOS(options)` gives cli-config-apple's `getProjectConfig` against the project
//! root: the config's folder, or its `root` resolved from there (rock `packages/platform-ios/src/lib/platformIOS.ts`,
//! `packages/config/src/lib/config.ts` 183-185 at cb08140c). Anything else is a doubt with its line: a Rock config is
//! evaluated by `pod install` alone, whose result the key holds, so nothing in it is `off`. The port of
//! `rockconfig.py`'s `rock`, step for step.

use super::lex::{lex, Tok, Token};
use super::strict::MAX_CHARS;

/// What a rock config tells rule 1: its literal `root` and the literal `sourceDir` of its `platformIOS`, each when
/// set.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Rock {
    pub root: Option<String>,
    pub source_dir: Option<String>,
    /// True when its platforms hold `ios: platformIOS(...)`.
    pub ios: bool,
}

/// Rock's plugins that add no native code to the app's build: bundlers, and the brownfield packagers, which build
/// a framework of their own. Another (`plugin-expo-config-plugins` rewrites the native project) is a doubt.
const PLUGINS: [&str; 4] = [
    "@rock-js/plugin-metro",
    "@rock-js/plugin-repack",
    "@rock-js/plugin-brownfield-ios",
    "@rock-js/plugin-brownfield-android",
];

const SHAPE: &str =
    "is no shape the reader reads: imports of Rock's packages, then export default {...}";

/// The rock config's root and iOS folder, or why the reader cannot name them (`line N: ...`).
pub(super) fn rock(text: &str) -> Result<Rock, String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > MAX_CHARS {
        return Err(format!(
            "line 1: a config of more than {MAX_CHARS} characters"
        ));
    }
    let (toks, lines) = lex(&chars).map_err(|(line, what)| format!("line {line}: {what}"))?;
    let mut p = Parse {
        toks: &toks,
        at: 0,
        lines,
        imports: Vec::new(),
        out: Rock::default(),
        ios: Vec::new(),
        twice: None,
    };
    if let Err(line) = p.program() {
        return Err(format!("line {line}: {SHAPE}"));
    }
    match (p.twice, p.ios.as_slice()) {
        // JavaScript keeps the last; a key named twice is no shape a config means.
        (Some((key, line)), _) => Err(format!("line {line}: names {key} more than once")),
        (None, [] | [_]) => Ok(Rock {
            ios: p.ios.len() == 1,
            ..p.out
        }),
        (None, [_, second, ..]) => Err(format!("line {second}: calls platformIOS more than once")),
    }
}

/// Where the shape broke: the line of the token there.
type R<T> = Result<T, usize>;

struct Parse<'t> {
    toks: &'t [Token],
    at: usize,
    lines: usize,
    /// Each name imported, with its module.
    imports: Vec<(String, String)>,
    out: Rock,
    /// The line of each `platformIOS` call the platforms hold.
    ios: Vec<usize>,
    /// The first of `root` and `sourceDir` named twice, and where.
    twice: Option<(&'static str, usize)>,
}

impl Parse<'_> {
    fn line(&self) -> usize {
        self.toks.get(self.at).map_or(self.lines, |t| t.line)
    }

    fn need(&self, ok: bool) -> R<()> {
        if ok {
            Ok(())
        } else {
            Err(self.line())
        }
    }

    /// Notes `key` named again when `seen`.
    fn once(&mut self, key: &'static str, seen: bool, line: usize) {
        if seen {
            self.twice.get_or_insert((key, line));
        }
    }

    /// The punctuation `p` next, taken.
    fn eat(&mut self, p: &str) -> bool {
        let found = matches!(self.toks.get(self.at).map(|t| &t.tok), Some(Tok::P(q)) if *q == p);
        self.at += usize::from(found);
        found
    }

    /// The name next, taken.
    fn ident(&mut self) -> Option<String> {
        match self.toks.get(self.at).map(|t| &t.tok) {
            Some(Tok::Ident(w)) => {
                self.at += 1;
                Some(w.clone())
            }
            _ => None,
        }
    }

    fn keyword(&mut self, w: &str) -> bool {
        let found = matches!(self.toks.get(self.at).map(|t| &t.tok), Some(Tok::Ident(x)) if x == w);
        self.at += usize::from(found);
        found
    }

    /// The non-empty string next, taken.
    fn string(&mut self) -> Option<String> {
        match self.toks.get(self.at).map(|t| &t.tok) {
            Some(Tok::Str(s)) if !s.is_empty() => {
                self.at += 1;
                Some(s.clone())
            }
            _ => None,
        }
    }

    fn program(&mut self) -> R<()> {
        while self.keyword("import") {
            self.import()?;
        }
        let export = self.keyword("export") && self.keyword("default");
        self.need(export)?;
        self.object(Self::top)?;
        self.eat(";");
        self.need(self.at == self.toks.len())
    }

    /// `import { a, b } from '@rock-js/...'`: the names as written, no alias.
    fn import(&mut self) -> R<()> {
        let open = self.eat("{");
        self.need(open)?;
        let mut names = Vec::new();
        while !self.eat("}") {
            let name = self.ident();
            names.push(name.ok_or(self.line())?);
            if !self.eat(",") {
                let close = self.eat("}");
                self.need(close)?;
                break;
            }
        }
        let from = self.keyword("from");
        self.need(from)?;
        let module = self.string().filter(|m| m.starts_with("@rock-js/"));
        let module = module.ok_or(self.line())?;
        self.eat(";");
        self.imports
            .extend(names.into_iter().map(|n| (n, module.clone())));
        Ok(())
    }

    /// `{ key: value, ... }`, each pair given to `pair` with its key.
    fn object(&mut self, pair: fn(&mut Self, &str) -> R<()>) -> R<()> {
        let open = self.eat("{");
        self.need(open)?;
        while !self.eat("}") {
            let key = match self.ident() {
                Some(key) => key,
                None => self.string().ok_or(self.line())?,
            };
            let colon = self.eat(":");
            self.need(colon)?;
            pair(self, &key)?;
            if !self.eat(",") {
                let close = self.eat("}");
                return self.need(close);
            }
        }
        Ok(())
    }

    fn top(&mut self, key: &str) -> R<()> {
        let line = self.line();
        match key {
            "root" => {
                let root = self.string().ok_or(line)?;
                self.once("root", self.out.root.is_some(), line);
                self.out.root = Some(root);
            }
            "reactNativePath" | "reactNativeVersion" => drop(self.string().ok_or(line)?),
            "usePrebuiltRNCore" => {
                let flag = self.keyword("true") || self.keyword("false");
                self.need(flag)?;
            }
            "remoteCacheProvider" if self.keyword("null") => {}
            "remoteCacheProvider" if self.string().is_some() => {}
            "remoteCacheProvider" => {
                let taken = self.call(|m| m.starts_with("@rock-js/provider-"))?;
                self.need(taken)?;
            }
            "bundler" => {
                let taken = self.call(|m| PLUGINS.contains(&m))?;
                self.need(taken)?;
            }
            "plugins" => self.list(|p| {
                let taken = p.call(|m| PLUGINS.contains(&m))?;
                p.need(taken)
            })?,
            "fingerprint" => {
                self.object(|p, _| p.list(|p| p.string().map(drop).ok_or(p.line())))?
            }
            "platforms" => self.object(Self::platform)?,
            _ => return Err(line),
        }
        Ok(())
    }

    /// `[ item, ... ]`.
    fn list(&mut self, item: fn(&mut Self) -> R<()>) -> R<()> {
        let open = self.eat("[");
        self.need(open)?;
        while !self.eat("]") {
            item(self)?;
            if !self.eat(",") {
                let close = self.eat("]");
                return self.need(close);
            }
        }
        Ok(())
    }

    /// A call of an imported name with no arguments: true when its module is one `module` takes.
    fn call(&mut self, module: fn(&str) -> bool) -> R<bool> {
        let line = self.line();
        let name = self.ident().ok_or(line)?;
        let from = self.imports.iter().find(|(n, _)| *n == name).ok_or(line)?;
        let taken = module(&from.1);
        let called = self.eat("(") && self.eat(")");
        self.need(called)?;
        Ok(taken)
    }

    /// `name: platformX({ literal options })`, `platformIOS` from `@rock-js/platform-ios` for its sourceDir.
    fn platform(&mut self, key: &str) -> R<()> {
        let line = self.line();
        let name = self.ident().ok_or(line)?;
        let module = self
            .imports
            .iter()
            .find(|(n, _)| *n == name)
            .ok_or(line)?
            .1
            .clone();
        self.need(module.starts_with("@rock-js/platform-"))?;
        // `ios` is platformIOS's and no other key's: Rock's `config -p ios` reads the platform under `ios`.
        let ios = name == "platformIOS" && module == "@rock-js/platform-ios";
        if ios != (key == "ios") {
            return Err(line);
        }
        if ios {
            self.ios.push(line);
        }
        let open = self.eat("(");
        self.need(open)?;
        if self.eat(")") {
            return Ok(());
        }
        self.object(if ios { Self::ios_option } else { Self::option })?;
        let close = self.eat(")");
        self.need(close)
    }

    fn ios_option(&mut self, key: &str) -> R<()> {
        if key == "sourceDir" {
            let line = self.line();
            let dir = self.string().ok_or(line)?;
            self.once("sourceDir", self.out.source_dir.is_some(), line);
            self.out.source_dir = Some(dir);
            return Ok(());
        }
        self.option(key)
    }

    /// A literal: a string, a number, `true`, `false`, `null`, or a list of strings.
    fn option(&mut self, _key: &str) -> R<()> {
        if matches!(self.toks.get(self.at).map(|t| &t.tok), Some(Tok::Num)) {
            self.at += 1;
            return Ok(());
        }
        if self.string().is_some() || ["true", "false", "null"].iter().any(|w| self.keyword(w)) {
            return Ok(());
        }
        self.list(|p| p.string().map(drop).ok_or(p.line()))
    }
}
