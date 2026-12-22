#!/usr/bin/env python3
"""A react-native.config.* read by a strict grammar, read by recipe.py: read() accepts a config only when the
whole text parses under a small grammar whose every construct has a known meaning and evaluates it to values; whatever
it does not parse is a doubt, and configscan.py's scan over every token says what reaches code or the environment past
the names the text gives (off). This file holds the reader's statements; its tokens are configlex.py's, its values
configvalue.py's, its cursor, expressions, calls and exported object configcursor.py's, configexpr.py's,
configcalls.py's and configexported.py's. The
Rust port is crates/core/src/apppack/recipe_rn/strict.rs and strict/, and rules.rs' read_config, checked
against these answers (the golden file and the tables of configreader.test.py and confighelper.test.py)."""
import importlib.util
import sys
from pathlib import Path

def _beside(name):
    """A module beside this file, loaded once per process by path (`python3 -I` leaves the script's folder off sys.path),
    so every module shares one Fail."""
    key = f"draftvm_reference_{name}"
    if key not in sys.modules:
        spec = importlib.util.spec_from_file_location(key, Path(__file__).with_name(f"{name}.py"))
        sys.modules[key] = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(sys.modules[key])
    return sys.modules[key]


_lex, _scan, _val = _beside("configlex"), _beside("configscan"), _beside("configvalue")
_cursor, _expr, _calls = _beside("configcursor"), _beside("configexpr"), _beside("configcalls")
_exported, _entry = _beside("configexported"), _beside("configentry")
Fail, lex, describe, scan = _lex.Fail, _lex.lex, _lex.describe, _scan.scan
REACH, INHERITED, PATH_FNS = _scan.REACH, _scan.INHERITED, _calls.PATH_FNS
PATHMODULE, each, walk = _val.PATHMODULE, _val.each, _val.walk
bindable = _expr.bindable

# Rule 1: in the order every CLI searches them (cli-config readConfigFromDisk.ts: v13.6.4 .js alone, v14 and v15.0
# .js then .ts, v15.1 .js .cjs .mjs .ts, v20.2.0 .js .cjs .ts .mjs: .js first in every version).
RN_CONFIGS = ["react-native.config.js", "react-native.config.cjs", "react-native.config.ts", "react-native.config.mjs"]
MAX_CHARS = 1 << 20
MAX_CONSTS = 4096


ACCEPTS = ("the reader reads const declarations, imports of path, entries set in the exported dependencies and one "
           "export, last")


def statement_kind(w):
    if w in ("let", "var"):
        return f"a `{w}` declaration"
    if w in ("function", "async"):
        return "a function declaration"
    if w == "class":
        return "a class"
    if w in ("return", "throw", "try", "switch", "with", "do", "for", "while"):
        return f"a `{w}` statement"
    return f"an expression statement (`{w}`)"


class _Binding:
    def __init__(self, value):
        self.value, self.refs = value, 0


class _Reader(_cursor.Cursor, _expr.Expr, _calls.Calls, _exported.Exported, _entry.Entry):
    def __init__(self, toks, lines):
        self.toks, self.at, self.open, self.lines = toks, 0, 0, lines
        self.consts, self.param, self.depth = {}, None, 0
        self.doubts, self.env, self.places, self.resolves = [], set(), [], set()
        self.export, self.assigns, self.deps_ident, self.ios_source = None, [], None, None
        self.unreadable = False  # a sourceDir that is no string literal, for recipe.py's facts
        self.spots, self.allowed = [], []  # the position rule: (token, line) of each spread and computed key
        # What fields() and members() have walked, by kind of read; each podspecPath given; what may name a folder unseen.
        self.seen = {k: set() for k in ("deps", "entries", "platforms", "ios", "phases", "phase")}
        self.podspecs, self.unseen = [], []


    def program(self):
        t = self.tok(0)
        if t is not None and t[0] == "str" and t[1] == "use strict":
            start = self.at
            self.at += 1
            try:
                self.terminator(False)
            except Fail:
                self.at = start
        while self.at < len(self.toks):
            start = self.at
            try:
                self.statement()
            except Fail as fail:
                self.doubt(fail)
                self.skip_statement(start)
        self.exported()

    def statement(self):
        t = self.toks[self.at]
        if self.export is not None:
            raise Fail(t[2], f"{describe(t)} after the export; the export comes last")
        if t[0] == "p" and t[1] == ";":
            self.bump()
        elif t[0] == "ident":
            w = t[1]
            if w == "const":
                self.declaration()
            elif w == "import":
                self.import_()
            elif w == "module":
                self.module_exports()
            elif w == "export":
                self.export_default()
            elif w == "if":
                self.if_entries()
            elif w in self.consts and (self.is_(1, "[") or self.is_(1, ".")):
                self.assign(False)
            else:
                raise Fail(t[2], f"{statement_kind(w)}; {ACCEPTS}")
        elif t[0] == "p" and t[1] == "{":
            raise Fail(t[2], f"a block; {ACCEPTS}")
        else:
            raise Fail(t[2], f"an expression statement ({describe(t)}); {ACCEPTS}")

    def declaration(self):
        line = self.bump()[2]
        if self.is_(0, "{"):
            self.destructure(line)
            return
        name, at = self.name()
        self.fresh(name, at)
        if self.eat(":"):
            self.type_name()
        self.expect("=")
        value = self.helper() if self.helper_ahead() else self.expr()
        self.terminator(False)
        self.bind(name, value, line)

    def fresh(self, name, line):
        if not bindable(name):
            raise Fail(line, f"`{name}` declared, a name the reader does not bind")
        if name in self.consts:
            raise Fail(line, f"`{name}` declared twice")

    def bind(self, name, value, line):
        if len(self.consts) >= MAX_CONSTS:
            raise Fail(line, f"more than {MAX_CONSTS} const declarations")
        self.consts[name] = _Binding(value)

    def type_name(self):
        self.name()
        while self.eat("."):
            self.name()

    def destructure(self, line):
        names = self.names_in_braces()
        self.expect("=")
        t2 = self.tok(2)
        from_path = (self.is_word(0, "require") and self.is_(1, "(") and t2 is not None and t2[0] == "str"
                     and t2[1] in ("path", "node:path") and self.is_(3, ")"))
        if not from_path:
            raise Fail(line, "a destructuring the reader does not read (only of path's functions, from require('path'))")
        for _ in range(4):
            self.bump()
        self.terminator(False)
        self.bind_path_functions(names, line)

    def names_in_braces(self):
        self.expect("{")
        names = []
        while not self.eat("}"):
            names.append(self.name())
            if not self.eat(","):
                self.expect("}")
                break
        return names

    def bind_path_functions(self, names, line):
        for name, at in names:
            if name not in PATH_FNS:
                raise Fail(at, f"path.{name}, which the reader does not read")
            self.fresh(name, at)
            self.bind(name, ("pathfn", name), line)

    def import_(self):
        line = self.bump()[2]
        bad = Fail(line, "an import the reader does not read; it reads imports of path alone")
        t = self.tok(0)
        module = None
        if t is not None and t[0] == "ident" and t[1] != "type":
            module = self.name()
        elif t is not None and t[0] == "p" and t[1] == "*":
            self.bump()
            if not self.is_word(0, "as"):
                raise bad
            self.bump()
            module = self.name()
        functions = []
        if module is None:
            if not self.is_(0, "{"):
                raise bad
            functions = self.names_in_braces()
        if not self.is_word(0, "from"):
            raise bad
        self.bump()
        m = self.string()
        if m is None:
            raise bad
        if m not in ("path", "node:path"):
            raise Fail(line, f"an import of {m}, which the reader does not read")
        self.terminator(False)
        if module is not None:
            self.fresh(module[0], module[1])
            self.bind(module[0], PATHMODULE, line)
        else:
            self.bind_path_functions(functions, line)

    def module_exports(self):
        line = self.line()
        if not (self.is_(1, ".") and self.is_word(2, "exports") and self.is_(3, "=")):
            raise Fail(line, "module.exports used other than set once to the config")
        for _ in range(4):
            self.bump()
        self.export_value(line)

    def export_default(self):
        line = self.line()
        if not self.is_word(1, "default"):
            raise Fail(line, "a named export or a re-export (`export {`, `export *`, `export const`)")
        self.bump()
        self.bump()
        self.export_value(line)

    def export_value(self, line):
        start = self.at
        value = self.expr()
        name = self.toks[start][1] if self.at == start + 1 and self.toks[start][0] == "ident" else None
        while True:
            t = self.tok(0)
            same_line = t is not None and not t[3]
            if same_line and self.is_word(0, "as") and self.is_word(1, "const"):
                self.bump()
                self.bump()
            elif same_line and self.is_word(0, "satisfies"):
                self.bump()
                self.type_name()
            else:
                break
        self.terminator(False)
        self.export = (value, line, name)

    def if_entries(self):
        self.bump()
        self.expect("(")
        self.expr()
        self.expect(")")
        self.entries_block()
        if self.is_word(0, "else"):
            self.bump()
            self.entries_block()

    def entries_block(self):
        if not self.is_(0, "{"):
            t = self.tok(0)
            what = "the end" if t is None else describe(t)
            raise Fail(self.line(), f"{what} after an `if`, which the reader reads only with a block of entries set in "
                                    "the exported dependencies")
        self.bump()
        while not self.eat("}"):
            t = self.tok(0)
            if t is None:
                raise self.end()
            if t[0] == "ident" and t[1] in self.consts:
                self.assign(True)
            else:
                raise Fail(self.line(), f"{describe(t)} in an `if`, which the reader reads only with entries set in the "
                                        "exported dependencies")

    def assign(self, in_block):
        target, line = self.name()
        nested = self.is_(0, ".") and self.is_word(1, "dependencies") and (self.is_(2, "[") or self.is_(2, "."))
        if nested:
            self.bump()
            self.bump()
        if self.eat("["):
            key = self.string()
            if key is None:
                raise Fail(line, "an entry set by a key the reader cannot read")
            self.expect("]")
        else:
            self.expect(".")
            key = self.name()[0]
        self.expect("=")
        if key == "constructor" or key in INHERITED:
            raise Fail(line, f"the key `{key}`, which reaches what every object inherits")
        start = self.at
        value = self.expr()
        span = (start, self.at)
        self.terminator(in_block)
        self.assigns.append((target, nested, key, value, line, span))



def _rel(s):
    return walk("", [s], False)


def _cannot_place(what):
    return f"{what} is a path the reader cannot place, which may be a folder outside the checkout that no key holds"


def _lines(reasons):
    return [f"line {line}: {what}" for line, what in sorted(set(reasons))]


def unread(text, fail):
    w = next((w for w in REACH if w != "module" and w in text), None)
    out = {"doubts": [], "offs": [], "env": set(), "ios_source": None, "places": [], "podspecs": [], "resolves": set(),
           "unreadable": False}
    if w is not None:
        out["offs"] = [f"line {fail.line}: {fail.what}, and the text names {w}, which may reach code or the environment"]
    else:
        out["doubts"] = [f"line {fail.line}: {fail.what}"]
    return out


def read(text):
    """What a config tells the rules: {"doubts", "offs": each "line N: <construct>", by line and each once; "env": the
    variables it names; "ios_source": project.ios.sourceDir or None; "places": [(what, ("rel"|"abs", path))] that
    rules check against the checkout; "resolves": the packages whose package.json it resolves}."""
    if len(text) > MAX_CHARS:
        return unread(text, Fail(1, f"a config of more than {MAX_CHARS} characters"))
    try:
        toks, lines = lex(text)
    except Fail as fail:
        return unread(text, fail)
    offs, env = scan(toks)
    r = _Reader(toks, lines)
    r.program()
    places, seen = [], set()  # a shared alt walked once over all the places
    for what, v, line in r.places:
        for p in each(v, seen):
            kind = p[0]
            if kind == "str":
                places.append((what, ("abs", p[1]) if p[1].startswith("/") else ("rel", _rel(p[1]))))
            elif kind == "path":
                places.append((what, ("rel", p[1])))
            elif kind == "abs":
                places.append((what, ("abs", p[1])))
            elif kind in ("installed", "lit"):
                pass  # in what is installed; the CLI's default (or a value it throws on)
            else:  # none the reader can name: it may be a folder outside the checkout, which no key holds
                offs.append((line, _cannot_place(what)))
    # A podspec: a place, and inside the checkout its folder a native package's; a relative string is read by pod
    # install from its own folder, which the reader does not place.
    podspecs, seen = [], set()
    for what, v, line in r.podspecs:
        for p in each(v, seen):
            kind = p[0]
            if kind == "str" and not p[1].startswith("/"):
                offs.append((line, _cannot_place(what)))
            elif kind == "path":
                places.append((what, ("rel", p[1])))
                if "node_modules" not in p[1].split("/"):
                    podspecs.append(p[1].rsplit("/", 1)[0] if "/" in p[1] else "")
            elif kind in ("str", "abs"):
                places.append((what, ("abs", p[1])))
            elif kind not in ("installed", "lit"):
                offs.append((line, _cannot_place(what)))
    offs += r.unseen
    return {"doubts": _lines(r.doubts), "offs": _lines(offs), "env": r.env | env, "ios_source": r.ios_source,
            "places": places, "podspecs": podspecs, "resolves": r.resolves, "unreadable": r.unreadable and r.ios_source is None}
