#!/usr/bin/env python3
"""What reaches code or the environment past the names a config's text gives (a fixed list), read over the
tokens configlex.py gives: any one is off. The Rust port is crates/core/src/apppack/recipe_rn/scan.rs."""


REACH = ("require", "import", "process", "module", "eval", "Function", "constructor", "prototype", "__proto__",
         "getPrototypeOf", "setPrototypeOf", "globalThis", "global", "this", "arguments", "createRequire", "fetch",
         "WebSocket", "XMLHttpRequest", "EventSource", "Bun", "Deno")
MEMBERS = ("env", "binding", "_linkedBinding", "getBuiltinModule", "mainModule", "dlopen")
INHERITED = ("prototype", "__proto__", "getPrototypeOf", "setPrototypeOf")
MODULES = ("process", "child_process", "vm", "worker_threads", "module", "inspector", "repl", "cluster")
NETWORK = ("http", "https", "http2", "net", "tls", "dgram", "dns")
RESOLVE_ENV = "NODE_PATH"  # where require.resolve looks: keyed for every config that calls it
BEFORE_A_VALUE = ("return", "typeof", "void", "delete", "in", "of", "new", "case", "do", "else", "instanceof", "yield",
                  "await", "throw", "extends")


def reaching(name):
    return name in REACH or name in MEMBERS or name in INHERITED


class _Scan:
    def __init__(self, toks):
        self.toks, self.offs, self.env = toks, [], set()
        self.ends = [len(toks)] * (len(toks) + 1)
        for i in range(len(toks) - 1, -1, -1):
            stop = toks[i][0] == "str" or (toks[i][0] == "p" and toks[i][1] == ";")
            self.ends[i] = i if stop else self.ends[i + 1]
        for i, t in enumerate(toks):
            if t[0] == "ident":
                self.word(i, t[1])
            elif t[0] == "str":
                self.string(i, t[1])

    def tok(self, i):
        return self.toks[i] if 0 <= i < len(self.toks) else None

    def is_(self, i, p):
        t = self.tok(i)
        return t is not None and t[0] == "p" and t[1] == p

    def ident(self, i):
        t = self.tok(i)
        return t[1] if t is not None and t[0] == "ident" else None

    def off(self, i, why):
        self.offs.append((self.toks[i][2], why))

    def word(self, i, w):
        member = i > 0 and (self.is_(i - 1, ".") or self.is_(i - 1, "?."))
        key = i > 0 and (self.is_(i - 1, "{") or self.is_(i - 1, ",")) and self.is_(i + 1, ":")
        if w == "constructor":
            self.off(i, "uses constructor, which reaches the code of any function")
        elif w in INHERITED:
            self.off(i, f"uses {w}, which reaches what every object inherits")
        elif key:
            pass
        elif member:
            if w == "require":
                self.off(i, "uses a require of an object")
        elif w == "require":
            self.require(i)
        elif w == "import":
            self.import_(i)
        elif w == "export":
            self.export(i)
        elif w == "process":
            self.process(i)
        elif w == "module":
            if not (self.is_(i + 1, ".") and self.ident(i + 2) == "exports"):
                self.off(i, "uses module beyond module.exports")
        elif w in REACH:
            self.off(i, f"uses {w}")

    def string(self, i, v):
        bracketed = i > 0 and self.is_(i - 1, "[") and self.is_(i + 1, "]")
        if bracketed and self.bracket_reads(i - 1) and reaching(v):
            self.off(i, f"reads the member {v} by a string, which can reach code or the environment")
            return
        key = i > 0 and (self.is_(i - 1, "{") or self.is_(i - 1, ",")) and self.is_(i + 1, ":")
        if key and (v == "constructor" or v in INHERITED):
            self.off(i, f"uses {v}, which reaches what every object inherits")

    def bracket_reads(self, opened):
        computed = opened > 0 and (self.is_(opened - 1, "{") or self.is_(opened - 1, ",")) and self.is_(opened + 3, ":")
        prev = self.tok(opened - 1) if opened > 0 else None
        after_value = prev is not None and (
            (prev[0] == "ident" and prev[1] not in BEFORE_A_VALUE)
            or prev[0] in ("str", "num", "tmpl", "tail")
            or (prev[0] == "p" and prev[1] in (")", "]", "}", "?.")))
        return computed or after_value

    def module(self, i, name, verb):
        bare = name[5:] if name.startswith("node:") else name
        if bare in MODULES:
            self.off(i, f"{verb} {name}, which can reach the environment")
        elif bare in NETWORK:
            self.off(i, f"{verb} {name}, which can reach the network")

    def require(self, i):
        if self.is_(i + 1, "("):
            t = self.tok(i + 2)
            if t is not None and t[0] == "str" and self.is_(i + 3, ")"):
                self.module(i, t[1], "requires")
            else:
                self.off(i, "requires a name the reader cannot read")
        elif self.is_(i + 1, ".") and self.ident(i + 2) == "resolve":
            if self.is_(i + 3, "("):
                self.env.add(RESOLVE_ENV)
            else:
                self.off(i, "uses require.resolve as a value")
        else:
            self.off(i, "uses require as a value")

    def import_(self, i):
        if self.is_(i + 1, "("):
            t = self.tok(i + 2)
            if t is not None and t[0] == "str":
                self.module(i, t[1], "imports")
            else:
                self.off(i, "imports a name the reader cannot read")
        elif not self.is_(i + 1, "."):
            t = self.tok(self.ends[i + 1])
            if t is not None and t[0] == "str":
                self.module(i, t[1], "imports")

    def export(self, i):
        if not (self.is_(i + 1, "*") or self.is_(i + 1, "{")):
            return
        end = self.ends[i + 1]
        t = self.tok(end)
        if t is not None and t[0] == "str" and end > 0 and self.ident(end - 1) == "from":
            self.module(i, t[1], "re-exports")

    def member(self, j):
        dot = self.is_(j, ".") or self.is_(j, "?.")
        name = self.ident(j + 1)
        return (name, j + 2) if dot and name is not None else None

    def indexed(self, j):
        at = j + 1 if self.is_(j, "?.") else j
        t = self.tok(at + 1)
        if self.is_(at, "[") and t is not None and t[0] == "str" and self.is_(at + 2, "]"):
            return t[1]
        return None

    def process(self, i):
        m = self.member(i + 1)
        if m is None:
            self.off(i, "uses process whole")
            return
        if m[0] != "env":
            # What process.platform, process.cwd() or process.argv gives is in no key.
            self.off(i, f"uses process.{m[0]}")
            return
        nm = self.member(m[1])
        name = nm[0] if nm is not None else self.indexed(m[1])
        if name is None:
            self.off(i, "reads process.env by a name the reader cannot read")
        else:
            self.env.add(name)


def scan(toks):
    """(each reason no key can hold the config, as (line, why); the environment variables it names)."""
    s = _Scan(toks)
    return s.offs, s.env
