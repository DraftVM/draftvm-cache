//! A `react-native.config.*` read by a strict grammar: the reader accepts a config only when the whole text parses
//! under a small grammar whose every construct has a known meaning, and evaluates it to values (`strict/value.rs`),
//! not flags. Whatever it does not parse, however harmless, is a doubt (the whole tree is keyed); what reaches code
//! or the environment past the names the text gives is `off` (`scan.rs`, over every token). The port of
//! `configreader.py`'s `read`, step for step.
//!
//! `testdata/apppack/grammar-cases.json` holds a row per production and its nearest negative, which this reader and
//! the reference both pass. Every folder a config gives ends in one arm of `spot`.
//!
//! Linear by construction: one pass of the tokenizer, a parser that looks ahead a few tokens and never backtracks
//! (a part it does not read is skipped once, to the end of its item or statement), names in a hash map, shared
//! values walked once per kind of read, the position rule's spans in one sorted sweep; past `MAX_CHARS`, `MAX_DEPTH` or
//! `MAX_CONSTS` the text is a doubt.

mod calls;
mod cursor;
mod entry;
mod exported;
mod expr;
mod paths;
mod posix;
mod statements;
mod value;

use super::lex::{lex, Fail, Tok, Token};
use super::scan::{scan, REACH};
use std::collections::{BTreeSet, HashMap, HashSet};
use value::Value;

/// The longest config the reader reads, in characters.
pub(super) const MAX_CHARS: usize = 1 << 20;
/// How deep expressions may nest.
const MAX_DEPTH: usize = 64;
/// How many consts a config may declare.
const MAX_CONSTS: usize = 4096;
/// What a statement the reader does not read is told.
const ACCEPTS: &str =
    "the reader reads const declarations, imports of path, entries set in the exported \
                       dependencies and one export, last";
/// Words no const may be named: JavaScript's reserved words and the names the module gives.
const RESERVED: [&str; 45] = [
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "new",
    "null",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
    "let",
    "static",
    "await",
    "async",
    "undefined",
    "exports",
    "__dirname",
    "__filename",
];

/// Where a path a config names is, against the config's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Place {
    /// Relative to the config's folder, normalised: "" for the folder, `..` first when it climbs out.
    Rel(String),
    /// An absolute path.
    Abs(String),
}

/// What a config tells the rules: its doubts and refusals, each `line N: <construct>`, sorted by line and each once;
/// the environment variables it names; `project.ios.sourceDir`; the paths it names that `rules.rs` checks against the
/// checkout, each with what it is; and the packages whose `package.json` it resolves.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Read {
    pub doubts: Vec<String>,
    pub offs: Vec<String>,
    pub env: BTreeSet<String>,
    pub source_dir: Option<String>,
    pub places: Vec<(String, Place)>,
    /// The folders of the podspecs a dependency names inside the checkout, from the config's folder: native packages.
    pub podspecs: Vec<String>,
    pub resolves: BTreeSet<String>,
    /// The names the exported `dependencies` may hold, None when any (a computed key, a spread of what the reader
    /// cannot list): the property test holds Node's to them.
    #[cfg(test)]
    pub dep_names: Option<BTreeSet<String>>,
}

pub(super) fn read(text: &str) -> Read {
    counted(text).0
}

/// The reader's steps over `text`: each character the tokenizer takes and each token the parser and the scan visit.
#[cfg(test)]
pub(super) fn steps(text: &str) -> usize {
    counted(text).1
}

fn counted(text: &str) -> (Read, usize) {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > MAX_CHARS {
        let why = (1, format!("a config of more than {MAX_CHARS} characters"));
        return (unread(text, why), chars.len());
    }
    let (toks, lines) = match lex(&chars) {
        Ok(lexed) => lexed,
        Err(fail) => return (unread(text, fail), chars.len()),
    };
    let found = scan(&toks);
    let mut r = Reader::new(&toks, lines);
    r.program();
    let (mut out, unplaced, steps) = r.finish();
    out.offs = lines_of(found.offs.into_iter().chain(unplaced).collect());
    out.env.extend(found.env);
    (out, chars.len() + found.steps + steps)
}

/// A text the tokenizer cannot read: no key when it holds a word of `scan::REACH` anywhere (but `module`, which
/// every CommonJS config names and whose reaching members are words of the list), else a doubt.
fn unread(text: &str, (line, what): Fail) -> Read {
    match REACH.iter().find(|w| **w != "module" && text.contains(**w)) {
        Some(w) => Read {
            offs: vec![format!(
                "line {line}: {what}, and the text names {w}, which may reach code or the environment"
            )],
            ..Read::default()
        },
        None => Read {
            doubts: vec![format!("line {line}: {what}")],
            ..Read::default()
        },
    }
}

/// Reasons as the answer gives them: `line N: <what>`, by line, then text, each once.
fn lines_of(reasons: Vec<(usize, String)>) -> Vec<String> {
    let set: BTreeSet<(usize, String)> = reasons.into_iter().collect();
    set.into_iter()
        .map(|(line, what)| format!("line {line}: {what}"))
        .collect()
}

/// How a token is named in a reason.
fn describe(tok: &Tok) -> String {
    match tok {
        Tok::Ident(w) => format!("`{w}`"),
        Tok::Str(s) => format!("`'{s}'`"),
        Tok::Num => "a number".to_string(),
        Tok::Tmpl(_) | Tok::Head(_) | Tok::Mid(_) | Tok::Tail(_) => "a template".to_string(),
        Tok::P(p) => format!("`{p}`"),
    }
}

/// True for a name a const may take.
fn bindable(name: &str) -> bool {
    !RESERVED.contains(&name) && !super::scan::reaching(name)
}

/// The objects, arrays and `Alt`s walked, one set for each kind of read: a value read as the exported `dependencies`
/// and again as an entry is read once as each.
#[derive(Default)]
struct Seen {
    deps: HashSet<usize>,
    entries: HashSet<usize>,
    platforms: HashSet<usize>,
    ios: HashSet<usize>,
    phases: HashSet<usize>,
    phase: HashSet<usize>,
}

struct Binding {
    value: Value,
    refs: usize,
}

struct Export {
    value: Value,
    line: usize,
    /// The const exported by its name alone.
    name: Option<String>,
}

/// `<target>[<key>] = <value>` (`nested`: `<target>.dependencies[<key>] = <value>`), `span` the value's tokens.
struct Assign {
    target: String,
    nested: bool,
    key: String,
    value: Value,
    line: usize,
    span: (usize, usize),
}

type R<T> = Result<T, Fail>;

struct Reader<'t> {
    toks: &'t [Token],
    at: usize,
    /// How many `(`, `[`, `{` and template heads the tokens taken so far leave open: where a skip stops.
    open: usize,
    lines: usize,
    consts: HashMap<String, Binding>,
    /// A helper's parameter while its body is read.
    param: Option<String>,
    depth: usize,
    /// The walks' steps (`value.rs`); the parser's are its tokens taken: `at` at the end, as it goes back one at most.
    steps: usize,
    doubts: Vec<(usize, String)>,
    env: BTreeSet<String>,
    /// The values a config gives as folders, each with what it is and its line: every one placed by `finish`.
    places: Vec<(String, Value, usize)>,
    resolves: BTreeSet<String>,
    export: Option<Export>,
    assigns: Vec<Assign>,
    /// The name the exported object's `dependencies` was given as, when one bound name.
    deps_ident: Option<String>,
    /// Each spread and computed key, as (its token, its line).
    spots: Vec<(usize, usize)>,
    /// The tokens of the exported `dependencies` (and `dependency`), and of each value set in them.
    allowed: Vec<(usize, usize)>,
    source_dir: Option<String>,
    /// What `value::fields` and `value::members` have walked, by kind of read.
    seen: Seen,
    /// Each `podspecPath` a dependency gives, with what it is and its line (`finish` places it).
    podspecs: Vec<(String, Value, usize)>,
    /// What may name a folder the reader cannot see, each with its line: `off`.
    unseen: Vec<(usize, String)>,
    #[cfg(test)]
    dep_names: Option<BTreeSet<String>>,
}

impl<'t> Reader<'t> {
    fn new(toks: &'t [Token], lines: usize) -> Self {
        Reader {
            toks,
            at: 0,
            open: 0,
            lines,
            consts: HashMap::new(),
            param: None,
            depth: 0,
            steps: 0,
            doubts: Vec::new(),
            env: BTreeSet::new(),
            places: Vec::new(),
            resolves: BTreeSet::new(),
            export: None,
            assigns: Vec::new(),
            deps_ident: None,
            spots: Vec::new(),
            allowed: Vec::new(),
            source_dir: None,
            seen: Seen::default(),
            podspecs: Vec::new(),
            unseen: Vec::new(),
            #[cfg(test)]
            dep_names: Some(BTreeSet::new()),
        }
    }

    /// What the config tells the rules, each place it gives placed (`spot`); with the places none can name, `off`
    /// each with its line, and the steps taken in all.
    fn finish(self) -> (Read, Vec<(usize, String)>, usize) {
        let (mut places, mut unplaced, mut steps) = (Vec::new(), Vec::new(), self.steps + self.at);
        // A shared `Alt` is walked once over all the places.
        let mut seen: HashSet<usize> = HashSet::new();
        for (what, v, line) in &self.places {
            for p in value::each_in(v, &mut seen, &mut steps) {
                match spot(p) {
                    Spot::Path(place) => places.push((what.clone(), place)),
                    Spot::Installed | Spot::Default => {}
                    Spot::Unplaced => unplaced.push((*line, cannot_place(what))),
                }
            }
        }
        // A podspec: a place, and inside the checkout its folder a native package's; a relative string is read by
        // `pod install` from its own folder, which the reader does not place.
        let (mut podspecs, mut seen) = (Vec::new(), HashSet::new());
        for (what, v, line) in &self.podspecs {
            for p in value::each_in(v, &mut seen, &mut steps) {
                match (p, spot(p)) {
                    (Value::Str(s), _) if !s.starts_with('/') => {
                        unplaced.push((*line, cannot_place(what)))
                    }
                    (_, Spot::Path(place)) => {
                        if let Place::Rel(r) = &place {
                            if !r.split('/').any(|s| s == "node_modules") {
                                podspecs
                                    .push(r.rsplit_once('/').map_or("", |(d, _)| d).to_string());
                            }
                        }
                        places.push((what.clone(), place));
                    }
                    (_, Spot::Installed | Spot::Default) => {}
                    (_, Spot::Unplaced) => unplaced.push((*line, cannot_place(what))),
                }
            }
        }
        unplaced.extend(self.unseen);
        let read = Read {
            doubts: lines_of(self.doubts),
            offs: Vec::new(),
            env: self.env,
            source_dir: self.source_dir,
            places,
            podspecs,
            resolves: self.resolves,
            #[cfg(test)]
            dep_names: self.dep_names,
        };
        (read, unplaced, steps)
    }
}

/// Why a place the reader cannot place has no key.
fn cannot_place(what: &str) -> String {
    format!("{what} is a path the reader cannot place, which may be a folder outside the checkout that no key holds")
}

/// Where a value a config gives as a folder is (a dependency's `root` and `podspecPath`, a script phase's `path`,
/// `reactNativePath`, `require.resolve`'s `paths`, a `project.ios.sourceDir` that is no string literal): `spot` names
/// one for every kind of value, so none passes unchecked.
enum Spot {
    /// A path `rules.rs` checks against the checkout: inside, keyed as the rules say; outside, no key holds it.
    Path(Place),
    /// In what is installed: what `require.resolve('<package>/package.json')` finds, its folder, below it.
    Installed,
    /// `null`, `undefined`, `false` or `0`: the CLI's own default; `true` or another number, on which it throws.
    Default,
    /// None the reader can name: a variable's value, a result that needs the working folder, an object. It may be a
    /// folder outside the checkout, which no key holds whichever the recipe, so `off`.
    Unplaced,
}

fn spot(v: &Value) -> Spot {
    match v {
        Value::Str(s) if s.starts_with('/') => Spot::Path(Place::Abs(s.clone())),
        Value::Str(s) => Spot::Path(Place::Rel(rel(s))),
        Value::Path(p) => Spot::Path(Place::Rel(p.clone())),
        Value::Abs(a) => Spot::Path(Place::Abs(a.clone())),
        Value::Installed(_) => Spot::Installed,
        Value::Lit => Spot::Default,
        Value::Unknown
        | Value::Obj(_)
        | Value::Arr(_)
        | Value::Alt(_)
        | Value::PathModule
        | Value::PathFn(_)
        | Value::Helper(_) => Spot::Unplaced,
    }
}

/// A relative path as the reader keeps one: normalised, "" for the folder itself, as `path.join(__dirname, s)` gives
/// it from the folder.
fn rel(s: &str) -> String {
    posix::segments(s, true)
}

#[cfg(test)]
pub(super) mod tests;
#[cfg(test)]
mod tests_node;
#[cfg(test)]
mod tests_property;
