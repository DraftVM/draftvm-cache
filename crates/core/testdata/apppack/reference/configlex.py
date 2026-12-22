#!/usr/bin/env python3
"""The tokens of a config's JavaScript, read by configreader.py: lex() gives every token it knows and fails on
anything else (a regular expression, an HTML-like comment, a hashbang, an escape it does not read), so a string, a comment
or a template ends where JavaScript ends it or the text is not read. The Rust port is
crates/core/src/apppack/recipe_rn/lex.rs, checked against these answers."""


PUNCTS = (">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=", "=>", "==", "!=", "<=", ">=",
          "&&", "||", "??", "?.", "++", "--", "+=", "-=", "*=", "%=", "&=", "|=", "^=", "**", "<<", ">>", "(", ")", "[",
          "]", ";", ",", "<", ">", "+", "-", "*", "%", "&", "|", "^", "!", "~", "?", ":", "=")
LINE_ENDS = "\n\r\u2028\u2029"


def line_end(c):
    return c in LINE_ENDS


def ident_start(c):
    return c.isascii() and (c.isalpha() or c in "_$")


def ident_part(c):
    return ident_start(c) or (c.isascii() and c.isdigit())


def digit(c):
    return c is not None and "0" <= c <= "9"


def shown(c):
    return "U+%04X" % ord(c)


class Fail(Exception):
    def __init__(self, line, what):
        super().__init__(what)
        self.line, self.what = line, what


class _Lexer:
    """Tokens are (kind, value, line, nl): kind is "ident", "str", "num", "tmpl", "head", "mid", "tail" or "p"."""

    def __init__(self, text):
        self.text, self.at, self.line, self.nl, self.braces, self.out = text, 0, 1, False, [], []

    def peek(self, k):
        i = self.at + k
        return self.text[i] if i < len(self.text) else None

    def fail(self, what):
        raise Fail(self.line, what)

    def push(self, kind, value, line):
        self.out.append((kind, value, line, self.nl))
        self.nl = False

    def newline(self):
        crlf = self.peek(0) == "\r" and self.peek(1) == "\n"
        self.at += 2 if crlf else 1
        self.line += 1

    def run(self):
        while self.at < len(self.text):
            self.step()
        return self.out, self.line

    def step(self):
        c = self.text[self.at]
        if c in " \t\x0b\x0c":
            self.at += 1
        elif line_end(c):
            self.newline()
            self.nl = True
        elif c == "/":
            self.comment()
        elif c in "'\"":
            self.string(c)
        elif c == "`":
            line = self.line
            self.at += 1
            self.template(line, True)
        elif c == "{":
            self.braces.append(False)
            self.at += 1
            self.push("p", "{", self.line)
        elif c == "}":
            line = self.line
            self.at += 1
            if self.braces and self.braces.pop():
                self.template(line, False)
            else:
                self.push("p", "}", line)
        elif digit(c):
            self.number()
        elif c == "." and digit(self.peek(1)):
            self.fail("a number the reader does not read")
        elif ident_start(c):
            self.ident()
        elif c == "#":
            self.fail("a `#` (a hashbang or a private name)")
        elif c == "\\":
            self.fail("a backslash outside a string (an escape in a name)")
        else:
            self.punct(c)

    def comment(self):
        nxt = self.peek(1)
        if nxt == "/":
            self.at += 2
            while self.peek(0) is not None and not line_end(self.peek(0)):
                self.at += 1
        elif nxt == "*":
            self.at += 2
            while True:
                c = self.peek(0)
                if c is None:
                    self.fail("a comment left open")
                elif c == "*" and self.peek(1) == "/":
                    self.at += 2
                    return
                elif line_end(c):
                    self.newline()
                    self.nl = True
                else:
                    self.at += 1
        else:
            self.fail("a `/` outside a comment (a regular expression or a division)")

    def escape(self, template):
        e = self.peek(1)
        if e is None:
            self.fail("a template left open" if template else "a string left open")
        if line_end(e):
            self.at += 1
            self.newline()
            return ""
        simple = {"n": "\n", "r": "\r", "t": "\t", "b": "\x08", "f": "\x0c", "v": "\x0b"}
        if e in simple:
            out = simple[e]
        elif e == "0" and not digit(self.peek(2)):
            out = "\0"
        elif e in "\\'\"":
            out = e
        elif template and e in "`${}":
            out = e
        else:
            self.fail(f"an escape the reader does not read (`\\{e}`)")
        self.at += 2
        return out

    def string(self, quote):
        line = self.line
        self.at += 1
        out = []
        while True:
            c = self.peek(0)
            if c is None or c in "\n\r":
                self.fail("a string left open")
            if c == quote:
                self.at += 1
                break
            if c == "\\":
                out.append(self.escape(False))
            else:
                if line_end(c):
                    self.line += 1
                out.append(c)
                self.at += 1
        self.push("str", "".join(out), line)

    def template(self, line, first):
        out = []
        while True:
            c = self.peek(0)
            if c is None:
                self.fail("a template left open")
            if c == "`":
                self.at += 1
                self.push("tmpl" if first else "tail", "".join(out), line)
                return
            if c == "$" and self.peek(1) == "{":
                self.at += 2
                self.braces.append(True)
                self.push("head" if first else "mid", "".join(out), line)
                return
            if c == "\\":
                out.append(self.escape(True))
            elif c == "\r":
                self.newline()
                out.append("\n")
            else:
                if line_end(c):
                    self.line += 1
                out.append(c)
                self.at += 1

    def number(self):
        line, start = self.line, self.at
        while digit(self.peek(0)):
            self.at += 1
        leading_zero = self.text[start] == "0" and self.at - start > 1
        if self.peek(0) == "." and digit(self.peek(1)):
            self.at += 1
            while digit(self.peek(0)):
                self.at += 1
        c = self.peek(0)
        if leading_zero or (c is not None and (ident_part(c) or c == ".")):
            raise Fail(line, "a number the reader does not read")
        self.push("num", None, line)

    def ident(self):
        start = self.at
        while self.peek(0) is not None and ident_part(self.peek(0)):
            self.at += 1
        self.push("ident", self.text[start:self.at], self.line)

    def punct(self, c):
        at = lambda lit: self.text.startswith(lit, self.at)  # noqa: E731
        if at("<!--") or at("-->"):
            self.fail("an HTML-like comment (`<!--` or `-->`)")
        optional = at("?.") and not digit(self.peek(2))
        found = next((p for p in PUNCTS if (p != "?." or optional) and at(p)), None)
        if found is None:
            if c != ".":
                self.fail(f"a character the reader does not read ({shown(c)})")
            found = "."
        self.at += len(found)
        self.push("p", found, self.line)


def lex(text):
    """(the tokens of text, the number of its last line); Fail where it cannot be read."""
    return _Lexer(text).run()


def describe(t):
    kind, value = t[0], t[1]
    if kind == "ident":
        return f"`{value}`"
    if kind == "str":
        return f"`'{value}'`"
    if kind == "num":
        return "a number"
    if kind in ("tmpl", "head", "mid", "tail"):
        return "a template"
    return f"`{value}`"
