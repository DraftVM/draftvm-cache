#!/usr/bin/env python3
"""The expressions of the strict grammar, each evaluated to a value as it is read; a mixin of
configreader.py's reader. The Rust port is crates/core/src/apppack/recipe_rn/strict/expr.rs."""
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
Fail, describe = _lex.Fail, _lex.describe
reaching, INHERITED = _scan.reaching, _scan.INHERITED
LIT, Arr, Obj, Entry, alt, kinds, KIND = _val.LIT, _val.Arr, _val.Obj, _val.Entry, _val.alt, _val.kinds, _val.KIND
ITERATES = KIND["arr"] | KIND["str"] | KIND["unknown"] | KIND["path"] | KIND["abs"]
MAX_DEPTH = 64

RESERVED = ("break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else",
            "enum", "export", "extends", "false", "finally", "for", "function", "if", "import", "in", "instanceof",
            "new", "null", "return", "super", "switch", "this", "throw", "true", "try", "typeof", "var", "void",
            "while", "with", "yield", "let", "static", "await", "async", "undefined", "exports", "__dirname",
            "__filename")


def bindable(name):
    return name not in RESERVED and not reaching(name)



class Expr:
    """The expressions, over the reader's cursor (configcursor.py)."""

    def expr(self):
        self.depth += 1
        try:
            if self.depth > MAX_DEPTH:
                raise Fail(self.line(), f"nesting deeper than {MAX_DEPTH}")
            return self.conditional()
        finally:
            self.depth -= 1

    def conditional(self):
        test = self.logical()
        if not self.eat("?"):
            return test
        yes = self.expr()
        self.expect(":")
        no = self.expr()
        return alt([yes, no])

    def logical(self):
        values, coalescing = [self.equality()], None
        while True:
            op = next((o for o in ("||", "&&", "??") if self.is_(0, o)), None)
            if op is None:
                break
            line = self.line()
            self.bump()
            if coalescing is None:
                coalescing = op == "??"
            elif coalescing != (op == "??"):
                raise Fail(line, "`??` beside `||` or `&&` with no parentheses")
            values.append(self.equality())
        return alt(values)

    def equality(self):
        value = self.unary()
        compared = False
        while any(self.is_(0, op) for op in ("===", "!==", "==", "!=")):
            self.bump()
            self.unary()
            compared = True
        return LIT if compared else value

    def unary(self):
        neg = False
        while self.eat("!"):
            neg = True
        value = self.primary()
        return LIT if neg else value

    def primary(self):
        t = self.tok(0)
        if t is None:
            raise self.end()
        starts = t[0] in ("str", "tmpl", "head", "num", "ident") or (t[0] == "p" and t[1] in ("(", "{", "["))
        if not starts:
            raise Fail(t[2], f"{describe(t)}, which the reader does not read here")
        if self.helper_ahead() or (self.is_(0, "(") and self.is_(1, ")") and self.is_(2, "=>")):
            raise Fail(t[2], "an arrow function, which the reader reads only as a const helper of require.resolve")
        self.bump()
        if t[0] in ("str", "tmpl"):
            value = ("str", t[1])
        elif t[0] == "head":
            value = self.template(t[1], t[2])
        elif t[0] == "ident":
            return self.word(t[1], t[2])
        elif t[1] == "(":
            value = self.expr()
            self.expect(")")
        elif t[1] == "{":
            value = self.object()
        elif t[1] == "[":
            value = self.array()
        else:
            value = LIT
        self.no_postfix()
        return value

    def no_postfix(self):
        t = self.tok(0)
        if t is not None and ((t[0] == "p" and t[1] in (".", "?.", "[", "(")) or t[0] in ("tmpl", "head")):
            raise Fail(t[2], f"{describe(t)} after a value, which the reader does not read")

    def template(self, head, line):
        out = head
        while True:
            v = self.expr()
            if v[0] != "str":
                raise Fail(line, "a template whose substitution is no string the reader knows")
            out += v[1]
            t = self.bump()
            if t[0] == "mid":
                out += t[1]
            elif t[0] == "tail":
                return ("str", out + t[1])
            else:
                raise Fail(t[2], f"{describe(t)} where a template should go on")

    def word(self, w, line):
        if w in ("true", "false", "null", "undefined"):
            value = LIT
        elif w == "__dirname":
            value = ("path", "")
        elif w == "process":
            return self.process(line)
        elif w == "require":
            return self.require(line)
        elif self.param == w:
            raise Fail(line, f"the helper's parameter `{w}` used other than as `${{{w}}}/package.json` in "
                             "require.resolve")
        else:
            return self.bound(w, line)
        self.no_postfix()
        return value

    def bound(self, w, line):
        b = self.consts.get(w)
        if b is None:
            if w in RESERVED or reaching(w):
                raise Fail(line, f"`{w}`, which the reader does not read")
            raise Fail(line, f"`{w}`, a name no const binds")
        b.refs += 1
        v = b.value
        if v[0] == "pathmodule":
            return self.path_module(line)
        if v[0] == "pathfn":
            return self.path_call(v[1], line)
        if v[0] == "helper":
            return self.helper_call(w, v[1], line)
        self.no_postfix()
        return v

    def object(self):
        obj, keys, opened = Obj(), set(), self.open
        while True:
            if self.eat("}"):
                break
            try:
                self.property(obj, keys)
            except Fail as fail:
                self.doubt(fail)
                self.skip_item(opened)
            if self.eat(","):
                continue
            self.expect("}")
            break
        return ("obj", obj)

    def property(self, obj, keys):
        t = self.tok(0)
        if t is None:
            raise self.end()
        if t[0] == "p" and t[1] == "...":
            self.spots.append((self.at, t[2]))
            self.bump()
            v = self.expr()
            obj.spreads.append((v, t[2]))
        elif t[0] == "p" and t[1] == "[":
            self.spots.append((self.at, t[2]))
            self.bump()
            self.expr()
            self.expect("]")
            self.expect(":")
            v = self.expr()
            obj.computed.append((v, t[2]))
        elif t[0] in ("ident", "str"):
            self.bump()
            self.keyed(obj, keys, t[1], t)
        else:
            raise Fail(t[2], f"{describe(t)}, which the reader does not read as a key")

    def keyed(self, obj, keys, k, t):
        if k == "constructor" or k in INHERITED:
            raise Fail(t[2], f"the key `{k}`, which reaches what every object inherits")
        shorthand = t[0] == "ident" and (self.is_(0, ",") or self.is_(0, "}"))
        start = self.at
        if self.eat(":"):
            t0, t1 = self.tok(0), self.tok(1)
            ident = t0[1] if (t0 is not None and t0[0] == "ident"
                              and (t1 is None or (t1[0] == "p" and t1[1] in (",", "}")))) else None
            inline = self.is_(0, "{")
            value = self.expr()
        elif shorthand:
            value, ident, inline = self.bound(k, t[2]), k, False
        else:
            raise Fail(t[2], f"`{k}` with no value, as a method or an accessor, which the reader does not read")
        if k in keys:
            self.doubts.append((t[2], f"the key `{k}` twice"))
        keys.add(k)
        obj.entries.append(Entry(k, value, t[2], ident, inline, (start, self.at)))

    def array(self):
        opened, arr = self.open, Arr()
        while True:
            if self.eat("]"):
                break
            line = self.line()
            spread = self.is_(0, "...")
            if spread:
                self.spots.append((self.at, line))
                self.bump()
            try:
                v = self.expr()
                # An array spreads what iterates: a spread of an object, a number, a boolean or null throws.
                if spread and kinds(v) & ~ITERATES:
                    self.doubt(Fail(line, "a spread of what is no array or string, which throws"))
                elif spread:
                    arr.spreads.append((v, line))
                else:
                    arr.items.append((v, line))
            except Fail as fail:
                self.doubt(fail)
                self.skip_item(opened)
            if self.eat(","):
                continue
            self.expect("]")
            break
        return ("arr", arr)
