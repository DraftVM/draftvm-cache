#!/usr/bin/env python3
"""What an expression of the strict grammar evaluates to: values with no code in them, `Alt` for what the
environment chooses, and Node's posix path over them. The Rust port is
crates/core/src/apppack/recipe_rn/strict/value.rs."""

# A value is a tuple: ("str", s), ("lit",), ("obj", Obj), ("arr", Arr), ("path", rel), ("abs", a), ("installed", file),
# ("alt", [values], kinds), ("unknown",), ("pathmodule",), ("pathfn", name), ("helper", value).

LIT, UNKNOWN, PATHMODULE = ("lit",), ("unknown",), ("pathmodule",)
# One bit for each kind of value kinds() gives; the Rust port keeps only the two checks ITERATES and path's
# no_string make of them (value.rs' `throws`).
KIND = {k: 1 << i for i, k in enumerate(("str", "lit", "obj", "arr", "path", "abs", "installed", "unknown", "pathmodule",
                                          "pathfn", "helper"))}


class Arr:
    """An array literal: (value, line) of each item and of what it spreads; read through members()."""

    def __init__(self):
        self.items, self.spreads = [], []


def kinds(v):
    """The kinds of value v may be, a bit each: an alt's were worked out when it was made."""
    return v[2] if v[0] == "alt" else KIND[v[0]]


class Obj:
    """An object literal: its keys, and (value, line) of what it spreads and of each computed key. The exported
    dependencies and each entry in it are read through fields(); written() is for an object where the position rule
    makes a spread or a computed key a doubt already (the export, project, project.ios)."""

    def __init__(self):
        self.entries, self.spreads, self.computed = [], [], []

    def written(self):
        return self.entries


class Entry:
    def __init__(self, key, value, line, ident, inline, span):
        self.key, self.value, self.line, self.ident, self.inline, self.span = key, value, line, ident, inline, span


def alt(values):
    if len(values) == 1:
        return values[0]
    k = 0
    for v in values:
        k |= kinds(v)
    return ("alt", values, k)


def each(v, seen=None):
    """The values v may be, through every alt; `seen` shared by several values walks a shared alt once."""
    seen = set() if seen is None else seen
    out, todo = [], [v]
    while todo:
        v = todo.pop()
        if v[0] == "alt":
            if id(v[1]) not in seen:
                seen.add(id(v[1]))
                todo.extend(reversed(v[1]))
        else:
            out.append(v)
    return out


def fields(v, line, seen):
    """(each key v may hold as (name, or None for a computed key; value; line): the keys written, the computed ones,
    then what each spread holds, through every alt; the line of a value whose keys the reader cannot list, or None;
    whether a string or an array gives its indices), each shared object and alt walked once per `seen`."""
    keys, unlisted, indexed, todo = [], None, False, [(v, line)]
    while todo:
        v, at = todo.pop()
        kind = v[0]
        if kind in ("obj", "alt"):
            if id(v[1]) in seen:
                continue
            seen.add(id(v[1]))
            if kind == "alt":
                todo.extend((x, at) for x in reversed(v[1]))
                continue
            o = v[1]
            keys += [(e.key, e.value, e.line) for e in o.entries]
            keys += [(None, c, cl) for c, cl in o.computed]
            todo.extend(reversed(o.spreads))
        elif kind == "lit":
            pass
        elif kind in ("str", "arr", "path", "abs", "installed"):
            indexed = True
        else:  # unknown, pathmodule, pathfn, helper
            unlisted = at if unlisted is None else unlisted
    return keys, unlisted, indexed


def walk(base, segs, root):
    out = []
    for part in [base] + list(segs):
        for seg in part.split("/"):
            if seg in ("", "."):
                continue
            if seg == ".." and out and out[-1] != "..":
                out.pop()
            elif seg == ".." and root:
                continue
            else:
                out.append(seg)
    return "/".join(out)


def absolute(a, segs):
    return "/" + walk(a, segs, True)


def _strs(values):
    return [v[1] for v in values] if all(v[0] == "str" for v in values) else None


def _climbs(segs):
    return any(x == ".." for s in segs for x in s.split("/"))


def members(v, line, seen):
    """(each item v may hold as (value, line), through what it spreads and every alt; the line of a value whose items the
    reader cannot list, or None), each shared array and alt walked once per `seen`."""
    items, unlisted, todo = [], None, [(v, line)]
    while todo:
        v, at = todo.pop()
        kind = v[0]
        if kind in ("arr", "alt"):
            if id(v[1]) in seen:
                continue
            seen.add(id(v[1]))
            if kind == "alt":
                todo.extend((x, at) for x in reversed(v[1]))
            else:
                items += v[1].items
                todo.extend(reversed(v[1].spreads))
        elif kind in ("lit", "str", "path", "abs", "installed"):
            pass
        else:  # obj, unknown, pathmodule, pathfn, helper
            unlisted = at if unlisted is None else unlisted
    return items, unlisted


def segments(path, above_root):
    out = []
    for seg in path.split("/"):
        if seg in ("", "."):
            continue
        if seg == ".." and out and out[-1] != "..":
            out.pop()
        elif seg == ".." and not above_root:
            continue
        else:
            out.append(seg)
    return "/".join(out)


def posix_normalize(p):
    if p == "":
        return "."
    absolute, trailing = p.startswith("/"), p.endswith("/")
    s = segments(p, not absolute)
    if s == "":
        return "/" if absolute else ("./" if trailing else ".")
    if trailing:
        s += "/"
    return "/" + s if absolute else s


def posix_join(args):
    parts = [a for a in args if a]
    return posix_normalize("/".join(parts)) if parts else "."


def posix_resolve(args):
    """Node's path.resolve over strings; None when no argument is absolute (Node then starts from the working folder)."""
    k = next((i for i in range(len(args) - 1, -1, -1) if args[i].startswith("/")), None)
    if k is None:
        return None
    return "/" + segments("/".join(a for a in args[k:] if a), False)


def posix_dirname(p):
    if p == "":
        return "."
    root, matched, end = p[0] == "/", True, None
    for i in range(len(p) - 1, 0, -1):
        if p[i] == "/":
            if not matched:
                end = i
                break
        else:
            matched = False
    if end is None:
        return "/" if root else "."
    if root and end == 1:
        return "//"
    return p[:end]


def posix_basename(p, suffix=None):
    if not suffix or len(suffix) > len(p):
        ends = [i for i, c in enumerate(p) if c != "/"]
        if not ends:
            return ""
        end = ends[-1] + 1
        start = p.rfind("/", 0, end) + 1
        return p[start:end]
    if suffix == p:
        return ""
    start, end, matched, ext, first_end = 0, None, True, len(suffix) - 1, None
    for i in range(len(p) - 1, -1, -1):
        if p[i] == "/":
            if not matched:
                start = i + 1
                break
            continue
        if first_end is None:
            matched, first_end = False, i + 1
        if ext >= 0:
            if p[i] == suffix[ext]:
                ext -= 1
                if ext == -1:
                    end = i
            else:
                ext, end = -1, first_end
    if end == start:
        end = first_end if first_end is not None else len(p)
    elif end is None:
        end = len(p)
    return p[min(start, end):end]


def posix_relative(a, b):
    if a == b:
        return ""
    f, t = posix_resolve([a]), posix_resolve([b])
    if f is None or t is None:
        return None
    f, t = [x for x in f.split("/") if x], [x for x in t.split("/") if x]
    shared = 0
    while shared < min(len(f), len(t)) and f[shared] == t[shared]:
        shared += 1
    return "/".join([".."] * (len(f) - shared) + t[shared:])


def _literal_call(f, args):
    """path.<f>(args) over strings, as Node gives it; unknown when it needs the working folder; None for the wrong
    number of arguments."""
    def found(s):
        return UNKNOWN if s is None else ("str", s)
    n = len(args)
    if f == "join" and n >= 1:
        return ("str", posix_join(args))
    if f == "resolve" and n >= 1:
        return found(posix_resolve(args))
    if f == "dirname" and n == 1:
        return ("str", posix_dirname(args[0]))
    if f == "basename" and n in (1, 2):
        return ("str", posix_basename(args[0], args[1] if n == 2 else None))
    if f == "relative" and n == 2:
        return found(posix_relative(args[0], args[1]))
    return None


def path_call(f, args):
    """What path.<f>(args) gives over these values; None for the wrong number of arguments. Over strings the text spells
    it is Node's string; a result the reader cannot follow is unknown, which no place may be."""
    strs = _strs(args)
    if strs is not None:
        return _literal_call(f, strs)
    n = len(args)
    if f == "join" and n >= 1:
        first, segs = args[0], _strs(args[1:])
        if segs is None:
            return UNKNOWN
        if first[0] == "path":
            return ("path", walk(first[1], segs, False))
        if first[0] == "abs":
            return ("abs", absolute(first[1], segs))
        if first[0] == "installed" and not _climbs(segs):
            return ("installed", False)
        return UNKNOWN
    if f == "resolve" and n >= 1:
        return _resolve(args)
    if f == "dirname" and n == 1:
        a = args[0]
        if a[0] == "path":
            return ("path", walk(a[1], [".."], False))
        if a[0] == "abs":
            return ("abs", absolute(a[1], [".."]))
        if a == ("installed", True):
            return ("installed", False)
        return UNKNOWN
    if (f == "basename" and n in (1, 2)) or (f == "relative" and n == 2):
        return UNKNOWN
    return None


def _resolve(args):
    def anchored(a):
        return a[0] in ("path", "abs", "installed") or (a[0] == "str" and a[1].startswith("/"))
    k = next((i for i in range(len(args) - 1, -1, -1) if anchored(args[i])), None)
    if k is None:
        return UNKNOWN
    segs = _strs(args[k + 1:])
    if segs is None:
        return UNKNOWN
    a = args[k]
    if a[0] == "path":
        return ("path", walk(a[1], segs, False))
    if a[0] in ("abs", "str"):
        return ("abs", absolute(a[1], segs))
    if a[0] == "installed" and not _climbs(segs):
        return ("installed", False)
    return UNKNOWN


def package_name(name):
    """A package's name as npm writes one: name or @scope/name, ASCII letters, digits and -._~, no . or _ first."""
    def segment(s):
        return bool(s) and (s[0].isascii() and (s[0].isalnum() or s[0] in "-~")) and all(
            c.isascii() and (c.isalnum() or c in "-._~") for c in s)
    if name.startswith("@"):
        scope, sep, rest = name[1:].partition("/")
        ok = bool(sep) and segment(scope) and segment(rest)
    else:
        ok = segment(name)
    return ok and len(name.encode()) <= 214


def package_json(spec):
    if spec.endswith("/package.json") and package_name(spec[:-len("/package.json")]):
        return spec[:-len("/package.json")]
    return None
