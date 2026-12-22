//! What `path.<f>(args)` gives over the reader's values: Node's string over strings the text spells (`posix.rs`), a
//! path from `__dirname`, an absolute path or a path in an installed package over those, and `Unknown` for a result
//! the reader cannot follow, which no place may be (`strict.rs`' `spot`).

use super::posix;
use super::value::Value;

/// `segs` taken from `base`'s segments: `.` and empty ones dropped, `..` taking one back. `root` for an absolute
/// path, where `..` at the top stays at the top.
fn walk(base: &str, segs: &[&str], root: bool) -> String {
    let mut out: Vec<&str> = Vec::new();
    for seg in std::iter::once(base)
        .chain(segs.iter().copied())
        .flat_map(|s| s.split('/'))
    {
        match seg {
            "" | "." => {}
            ".." if out.last().is_some_and(|l| *l != "..") => drop(out.pop()),
            ".." if root => {}
            seg => out.push(seg),
        }
    }
    out.join("/")
}

/// The absolute path `/a` with `segs` after it.
fn absolute(a: &str, segs: &[&str]) -> String {
    format!("/{}", walk(a, segs, true))
}

/// What `path.<f>(args)` gives, as Node's posix `path` does over these values; None for a call with the wrong number
/// of arguments. Over strings the text spells it is Node's string (`posix.rs`); a result the reader cannot follow (a
/// path from the working folder, a string joined to `__dirname`'s) is `Unknown`, which no place may be (`strict.rs`).
pub(in super::super) fn path_call(f: &str, args: &[Value]) -> Option<Value> {
    if let Some(all) = strings(args) {
        return literal_call(f, &all);
    }
    let strs = args.get(1..).and_then(strings);
    let climbs = |segs: &[&str]| segs.iter().any(|s| s.split('/').any(|x| x == ".."));
    Some(match (f, args.len()) {
        ("join", 1..) => match (&args[0], strs) {
            (Value::Path(p), Some(segs)) => Value::Path(walk(p, &segs, false)),
            (Value::Abs(a), Some(segs)) => Value::Abs(absolute(a, &segs)),
            (Value::Installed(_), Some(segs)) if !climbs(&segs) => Value::Installed(false),
            _ => Value::Unknown,
        },
        ("resolve", 1..) => resolve(args),
        ("dirname", 1) => match &args[0] {
            Value::Path(p) => Value::Path(walk(p, &[".."], false)),
            Value::Abs(a) => Value::Abs(absolute(a, &[".."])),
            Value::Installed(true) => Value::Installed(false),
            _ => Value::Unknown,
        },
        ("basename", 1 | 2) | ("relative", 2) => Value::Unknown,
        _ => return None,
    })
}

/// The strings `args` are, when every one is a string the text spells.
fn strings(args: &[Value]) -> Option<Vec<&str>> {
    args.iter()
        .map(|a| match a {
            Value::Str(s) => Some(s.as_str()),
            _ => None,
        })
        .collect()
}

/// `path.<f>(args)` over strings, as Node gives it; `Unknown` when it needs the working folder.
fn literal_call(f: &str, args: &[&str]) -> Option<Value> {
    let found = |s: Option<String>| s.map_or(Value::Unknown, Value::Str);
    Some(match (f, args) {
        ("join", [_, ..]) => Value::Str(posix::join(args)),
        ("resolve", [_, ..]) => found(posix::resolve(args)),
        ("dirname", [p]) => Value::Str(posix::dirname(p)),
        ("basename", [p]) => Value::Str(posix::basename(p, None)),
        ("basename", [p, suffix]) => Value::Str(posix::basename(p, Some(suffix))),
        ("relative", [from, to]) => found(posix::relative(from, to)),
        _ => return None,
    })
}

/// `path.resolve(args)`: from the last argument that is absolute, the strings after it; with none, from the working
/// folder, which the reader does not know.
fn resolve(args: &[Value]) -> Value {
    let anchored = |a: &Value| match a {
        Value::Path(_) | Value::Abs(_) | Value::Installed(_) => true,
        Value::Str(s) => s.starts_with('/'),
        _ => false,
    };
    let Some(k) = args.iter().rposition(anchored) else {
        return Value::Unknown;
    };
    let Some(segs) = strings(&args[k + 1..]) else {
        return Value::Unknown;
    };
    match &args[k] {
        Value::Path(p) => Value::Path(walk(p, &segs, false)),
        Value::Abs(a) | Value::Str(a) => Value::Abs(absolute(a, &segs)),
        Value::Installed(_) if !segs.iter().any(|s| s.split('/').any(|x| x == "..")) => {
            Value::Installed(false)
        }
        _ => Value::Unknown,
    }
}
