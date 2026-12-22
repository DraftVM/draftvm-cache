//! What an expression of the grammar evaluates to: values with no code in them, so evaluating one twice, or sharing it,
//! can change nothing. Each a union of what the config may hold when it runs (`Alt` for what the environment chooses),
//! never a guess at one of them.

use std::collections::HashSet;
use std::rc::Rc;

/// More steps than any read takes: the tests hold a read to 64 steps a character, its text to `MAX_CHARS`, and this
/// above their product. A walk past it has gone exponential (a shared value walked again each time it is met), and a
/// test build stops there at once rather than walking for minutes (compiled out of release).
pub(super) const STEPS_MAX: usize = 1 << 27;

#[derive(Debug, Clone)]
pub(in super::super) enum Value {
    /// A string the text spells: a literal, a template of literals.
    Str(String),
    /// A number, a boolean, `null` or `undefined`.
    Lit,
    Obj(Rc<Obj>),
    /// An array literal: its items and what it spreads.
    Arr(Rc<Arr>),
    /// A path relative to the config's folder (`__dirname`), normalised: "" for the folder, `..` first when it climbs.
    Path(String),
    /// An absolute path.
    Abs(String),
    /// A path in an installed package: what `require.resolve('<package>/package.json')` finds (true), or its folder
    /// or a path below it (false).
    Installed(bool),
    /// One of these, by what the environment holds when the config runs.
    Alt(Rc<Alt>),
    /// A value the reader follows no further: an environment variable, a path that needs the working folder.
    Unknown,
    /// The `path` module, and one of its functions.
    PathModule,
    PathFn(&'static str),
    /// A helper: what every call of it gives.
    Helper(Rc<Value>),
}

/// An object literal: its keys in order, what it spreads and its computed keys' values, each with its line.
#[derive(Debug, Default)]
pub(in super::super) struct Obj {
    entries: Vec<Entry>,
    spreads: Vec<(Value, usize)>,
    computed: Vec<(Value, usize)>,
}

impl Obj {
    pub(in super::super) fn key(&mut self, e: Entry) {
        self.entries.push(e);
    }

    pub(in super::super) fn spread(&mut self, v: Value, line: usize) {
        self.spreads.push((v, line));
    }

    pub(in super::super) fn computed(&mut self, v: Value, line: usize) {
        self.computed.push((v, line));
    }

    /// The keys written in it, not what it spreads: for an object where a spread or a computed key is a doubt.
    pub(in super::super) fn written(&self) -> &[Entry] {
        &self.entries
    }
}

/// An array literal: its items and what it spreads, each with its line; private, read through `members`.
#[derive(Debug, Default)]
pub(in super::super) struct Arr {
    items: Vec<(Value, usize)>,
    spreads: Vec<(Value, usize)>,
}

impl Arr {
    pub(in super::super) fn item(&mut self, v: Value, line: usize) {
        self.items.push((v, line));
    }

    pub(in super::super) fn spread(&mut self, v: Value, line: usize) {
        self.spreads.push((v, line));
    }
}

/// An `Alt`'s values, and where one of them may throw (`throws`), worked out once when it is made, so asking that of
/// a value a chain of consts chooses costs nothing however often it is used.
#[derive(Debug)]
pub(in super::super) struct Alt {
    values: Vec<Value>,
    throws: Throws,
}

impl std::ops::Deref for Alt {
    type Target = [Value];

    fn deref(&self) -> &[Value] {
        &self.values
    }
}

/// Where JavaScript throws on a value, so the config never loads: the two places the grammar asks.
#[derive(Debug, Clone, Copy, Default)]
pub(in super::super) struct Throws {
    /// Given to a function of `path`, which takes strings alone: an object, an array, a number, a boolean, `null`,
    /// `undefined`, the `path` module, one of its functions or a helper.
    pub in_path: bool,
    /// Spread into an array, which spreads what iterates: anything but an array, a string or a value the reader
    /// follows no further; and a path in an installed package, which the reader does not spread.
    pub in_spread: bool,
}

/// Where `v` may throw: an `Alt` wherever one of its values may, worked out when it was made.
pub(in super::super) fn throws(v: &Value) -> Throws {
    let (in_path, in_spread) = match v {
        Value::Alt(a) => return a.throws,
        Value::Str(_) | Value::Path(_) | Value::Abs(_) | Value::Unknown => (false, false),
        Value::Arr(_) => (true, false),
        Value::Installed(_) => (false, true),
        Value::Lit | Value::Obj(_) | Value::PathModule | Value::PathFn(_) | Value::Helper(_) => {
            (true, true)
        }
    };
    Throws { in_path, in_spread }
}

/// A key and its value; `ident` when the value was one bound name (`dependencies: deps`, or a shorthand), `inline`
/// when it was an object literal written there, `span` the tokens of the value (`[start, end)`).
#[derive(Debug)]
pub(in super::super) struct Entry {
    pub key: String,
    pub value: Value,
    pub line: usize,
    pub ident: Option<String>,
    pub inline: bool,
    pub span: (usize, usize),
}

/// One of the values, as one value.
pub(in super::super) fn alt(mut values: Vec<Value>) -> Value {
    if values.len() == 1 {
        values.pop().unwrap_or(Value::Unknown)
    } else {
        let throws = values
            .iter()
            .map(throws)
            .fold(Throws::default(), |t, u| Throws {
                in_path: t.in_path || u.in_path,
                in_spread: t.in_spread || u.in_spread,
            });
        Value::Alt(Rc::new(Alt { values, throws }))
    }
}

/// The values `v` may be, each once: an `Alt`'s members, followed through every `Alt` they hold, those walked already
/// in `seen` passed over (several values share it, so a shared `Alt` is walked once); `steps` counts each visit.
pub(in super::super) fn each_in<'v>(
    v: &'v Value,
    seen: &mut HashSet<usize>,
    steps: &mut usize,
) -> Vec<&'v Value> {
    let (mut out, mut todo) = (Vec::new(), vec![v]);
    while let Some(v) = todo.pop() {
        *steps += 1;
        debug_assert!(*steps <= STEPS_MAX, "a walk past {STEPS_MAX} steps");
        match v {
            Value::Alt(vs) if seen.insert(Rc::as_ptr(vs) as usize) => todo.extend(vs.iter().rev()),
            Value::Alt(_) => {}
            v => out.push(v),
        }
    }
    out
}

/// What an object value may hold, as `fields` reads it.
#[derive(Debug, Default)]
pub(in super::super) struct Fields<'v> {
    /// Each key, its value and its line: the keys written, the computed ones (None, a name the reader does not
    /// follow), then what each spread holds, through every `Alt`.
    pub keys: Vec<(Option<&'v str>, &'v Value, usize)>,
    /// The line of a value whose keys the reader cannot list (one it follows no further, a function, the `path`
    /// module), spread or given whole.
    pub unlisted: Option<usize>,
    /// True when a string or an array is spread or given whole: its indices are its keys.
    pub indexed: bool,
}

/// Every key `v` (given at `line`) may hold, through what it spreads and every `Alt`: the one way the exported
/// `dependencies` and each entry in it are read. Each shared object and `Alt` is walked once per `seen`, which a reader
/// shares across one kind of read, so a value spread into every entry is walked once; `steps` counts each visit.
pub(in super::super) fn fields<'v>(
    v: &'v Value,
    line: usize,
    seen: &mut HashSet<usize>,
    steps: &mut usize,
) -> Fields<'v> {
    let mut out = Fields::default();
    let mut todo = vec![(v, line)];
    while let Some((v, line)) = todo.pop() {
        *steps += 1;
        debug_assert!(*steps <= STEPS_MAX, "a walk past {STEPS_MAX} steps");
        match v {
            Value::Obj(o) if seen.insert(Rc::as_ptr(o) as usize) => {
                *steps += o.entries.len() + o.computed.len() + o.spreads.len();
                let written = o
                    .entries
                    .iter()
                    .map(|e| (Some(e.key.as_str()), &e.value, e.line));
                out.keys.extend(written);
                out.keys
                    .extend(o.computed.iter().map(|(c, at)| (None, c, *at)));
                todo.extend(o.spreads.iter().rev().map(|(s, at)| (s, *at)));
            }
            Value::Alt(vs) if seen.insert(Rc::as_ptr(vs) as usize) => {
                todo.extend(vs.iter().rev().map(|x| (x, line)));
            }
            Value::Obj(_) | Value::Alt(_) => {}
            // `null`, `undefined`, a number or a boolean holds no key.
            Value::Lit => {}
            Value::Str(_)
            | Value::Arr(_)
            | Value::Path(_)
            | Value::Abs(_)
            | Value::Installed(_) => {
                out.indexed = true;
            }
            Value::Unknown | Value::PathModule | Value::PathFn(_) | Value::Helper(_) => {
                out.unlisted.get_or_insert(line);
            }
        }
    }
    out
}

/// What an array value may hold, as `members` reads it: each item, through what it spreads and every `Alt`, and the
/// line of a value whose items the reader cannot list.
#[derive(Debug, Default)]
pub(in super::super) struct Members<'v> {
    pub items: Vec<(&'v Value, usize)>,
    pub unlisted: Option<usize>,
}

/// Every item `v` (given at `line`) may hold: the one way a list a config gives is read (`scriptPhases`). Each shared
/// array and `Alt` is walked once per `seen`; `steps` counts each visit.
pub(in super::super) fn members<'v>(
    v: &'v Value,
    line: usize,
    seen: &mut HashSet<usize>,
    steps: &mut usize,
) -> Members<'v> {
    let mut out = Members::default();
    let mut todo = vec![(v, line)];
    while let Some((v, line)) = todo.pop() {
        *steps += 1;
        debug_assert!(*steps <= STEPS_MAX, "a walk past {STEPS_MAX} steps");
        match v {
            Value::Arr(a) if seen.insert(Rc::as_ptr(a) as usize) => {
                *steps += a.items.len() + a.spreads.len();
                out.items.extend(a.items.iter().map(|(x, at)| (x, *at)));
                todo.extend(a.spreads.iter().rev().map(|(s, at)| (s, *at)));
            }
            Value::Alt(vs) if seen.insert(Rc::as_ptr(vs) as usize) => {
                todo.extend(vs.iter().rev().map(|x| (x, line)));
            }
            Value::Arr(_) | Value::Alt(_) => {}
            // `null` or `undefined` holds no item (a spread of one throws, and the grammar refuses it); a string's
            // items are its characters.
            Value::Lit | Value::Str(_) | Value::Path(_) | Value::Abs(_) | Value::Installed(_) => {}
            Value::Obj(_)
            | Value::Unknown
            | Value::PathModule
            | Value::PathFn(_)
            | Value::Helper(_) => {
                out.unlisted.get_or_insert(line);
            }
        }
    }
    out
}

/// True for a package's name as npm writes one: a name, or `@scope/name`, each of ASCII letters, digits and `-._~`,
/// none starting with `.` or `_`, at most 214 characters. So `<name>/package.json` is that package's own
/// `package.json`, which no `..`, `./`, `/`, `#`, `%`, `:` or backslash can turn into another file.
pub(in super::super) fn package_name(name: &str) -> bool {
    let segment = |s: &str| {
        s.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '~')
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~'))
    };
    let ok = match name.strip_prefix('@') {
        Some(scoped) => scoped
            .split_once('/')
            .is_some_and(|(scope, rest)| segment(scope) && segment(rest)),
        None => segment(name),
    };
    ok && name.len() <= 214
}

/// The package whose `package.json` `spec` names, when it names one.
pub(in super::super) fn package_json(spec: &str) -> Option<&str> {
    spec.strip_suffix("/package.json")
        .filter(|p| package_name(p))
}
