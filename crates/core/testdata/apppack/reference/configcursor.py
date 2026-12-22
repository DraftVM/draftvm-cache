#!/usr/bin/env python3
"""The strict reader's cursor over the tokens: what is next, taking it, and skipping past a part the reader does not read
(to the end of its item or statement, by how many brackets the tokens taken leave open); a mixin of configreader.py's
reader. The Rust port is crates/core/src/apppack/recipe_rn/strict/cursor.rs."""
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


_lex = _beside("configlex")
Fail, describe = _lex.Fail, _lex.describe

OPENERS, CLOSERS = ("(", "[", "{"), (")", "]", "}")


class Cursor:
    """The cursor; the reader holds toks, at, open and lines."""

    def tok(self, k):
        i = self.at + k
        return self.toks[i] if i < len(self.toks) else None

    def is_(self, k, p):
        t = self.tok(k)
        return t is not None and t[0] == "p" and t[1] == p

    def is_word(self, k, w):
        t = self.tok(k)
        return t is not None and t[0] == "ident" and t[1] == w

    def line(self):
        t = self.tok(0)
        return self.lines if t is None else t[2]

    def end(self):
        return Fail(self.lines, "the text ends inside a statement")

    def bump(self):
        t = self.tok(0)
        if t is None:
            raise self.end()
        self.at += 1
        if (t[0] == "p" and t[1] in OPENERS) or t[0] == "head":
            self.open += 1
        elif (t[0] == "p" and t[1] in CLOSERS) or t[0] == "tail":
            self.open = max(0, self.open - 1)
        return t

    def eat(self, p):
        if self.is_(0, p):
            self.bump()
            return True
        return False

    def expect(self, p):
        if self.eat(p):
            return
        t = self.tok(0)
        if t is None:
            raise self.end()
        raise Fail(t[2], f"{describe(t)} where `{p}` should come")

    def name(self):
        t = self.bump()
        if t[0] == "ident":
            return t[1], t[2]
        raise Fail(t[2], f"{describe(t)} where a name should come")

    def string(self):
        t = self.tok(0)
        if t is not None and t[0] == "str":
            self.at += 1
            return t[1]
        return None

    def doubt(self, fail):
        self.doubts.append((fail.line, fail.what))

    def skip_item(self, opened):
        while self.at < len(self.toks):
            t = self.toks[self.at]
            closes = (t[0] == "p" and t[1] in CLOSERS) or t[0] == "tail"
            if self.open < opened or (self.open == opened and ((t[0] == "p" and t[1] == ",") or closes)):
                return
            self.bump()

    def skip_statement(self, start):
        while self.at < len(self.toks):
            t = self.toks[self.at]
            if self.open == 0 and self.at > start and t[3] and t[0] == "ident":
                return
            semicolon = self.open == 0 and t[0] == "p" and t[1] == ";"
            self.bump()
            if semicolon:
                return

    def terminator(self, in_block):
        t = self.tok(0)
        if t is None:
            return
        if t[0] == "p" and t[1] == ";":
            self.bump()
            return
        if in_block and t[0] == "p" and t[1] == "}":
            return
        if t[0] == "ident" and t[3] and t[1] not in ("in", "instanceof"):
            return
        raise Fail(t[2], f"{describe(t)} where a statement should end")
