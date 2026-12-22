#!/usr/bin/env python3
"""The calls and members the strict grammar reads: process.env, require('path'), require.resolve of a package's
package.json, the functions of path, and the helper; a mixin of configreader.py's reader. The
Rust port is crates/core/src/apppack/recipe_rn/strict/calls.rs."""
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


_lex, _scan, _val, _expr = _beside("configlex"), _beside("configscan"), _beside("configvalue"), _beside("configexpr")
Fail = _lex.Fail
reaching, RESOLVE_ENV = _scan.reaching, _scan.RESOLVE_ENV
UNKNOWN, PATHMODULE, kinds, KIND = _val.UNKNOWN, _val.PATHMODULE, _val.kinds, _val.KIND
path_call, package_json, package_name = _val.path_call, _val.package_json, _val.package_name
bindable = _expr.bindable

PATH_FNS = ("join", "resolve", "dirname", "basename", "relative")


def env_name(name):
    return (bool(name) and name[0].isascii() and (name[0].isalpha() or name[0] == "_")
            and all(c.isascii() and (c.isalnum() or c == "_") for c in name) and not reaching(name))



class Calls:
    """The calls and members, over the reader's cursor (configcursor.py)."""

    def process(self, line):
        m = self.member_name()
        if m is None:
            raise Fail(line, "process used whole")
        if m == "env":
            name = self.member_name()
            if name is None:
                name = self.index_name()
            if name is None:
                raise Fail(line, "process.env read by a name the reader cannot read")
            if not env_name(name):
                raise Fail(line, f"process.env.{name}, a name the reader does not read")
            self.env.add(name)
        else:
            raise Fail(line, f"process.{m}, which the reader does not read")
        self.no_postfix()
        return UNKNOWN

    def member_name(self):
        t = self.tok(1)
        if (self.is_(0, ".") or self.is_(0, "?.")) and t is not None and t[0] == "ident":
            self.at += 2
            return t[1]
        return None

    def index_name(self):
        at = 1 if self.is_(0, "?.") else 0
        t = self.tok(at + 1)
        if self.is_(at, "[") and t is not None and t[0] == "str" and self.is_(at + 2, "]"):
            self.at += at + 3
            return t[1]
        return None

    def require(self, line):
        if self.is_(0, "("):
            t = self.tok(1)
            if not (t is not None and t[0] == "str" and self.is_(2, ")")):
                raise Fail(line, "require of a name the reader cannot read")
            self.at += 3
            if t[1] not in ("path", "node:path"):
                raise Fail(line, f"require('{t[1]}'), a module the reader does not read")
            return self.path_module(line)
        if self.is_(0, ".") and self.is_word(1, "resolve") and self.is_(2, "("):
            for _ in range(3):
                self.bump()
            return self.resolve(line)
        raise Fail(line, "require used other than as require('path') or require.resolve(...)")

    def path_module(self, line):
        if not self.is_(0, "."):
            self.no_postfix()
            return PATHMODULE
        self.bump()
        f = self.name()[0]
        if f == "sep":
            self.no_postfix()
            return ("str", "/")
        if f not in PATH_FNS:
            raise Fail(line, f"path.{f}, which the reader does not read")
        return self.path_call(f, line)

    def path_call(self, f, line):
        self.expect("(")
        args = []
        while not self.eat(")"):
            args.append(self.expr())
            if not self.eat(","):
                self.expect(")")
                break
        no_string = sum(KIND[k] for k in ("obj", "arr", "lit", "helper", "pathmodule", "pathfn"))
        bad = next((i for i, a in enumerate(args) if kinds(a) & no_string), None)
        if bad is not None:
            raise Fail(line, f"path.{f} of a value that is no string (argument {bad + 1}), which throws")
        value = path_call(f, args)
        if value is None:
            raise Fail(line, f"path.{f} with {len(args)} arguments, which the reader does not read")
        self.no_postfix()
        return value

    def resolve(self, line):
        t = self.tok(0)
        package = None
        if t is not None and t[0] == "str":
            self.bump()
            package = package_json(t[1])
            if package is None:
                raise Fail(line, f"require.resolve('{t[1]}'), which may find a file of the checkout; the reader reads "
                                 "only require.resolve('<package>/package.json')")
        elif not (t is not None and t[0] == "head" and t[1] == "" and self.param_template()):
            raise Fail(line, "require.resolve of a name the reader cannot read")
        if self.eat(",") and not self.is_(0, ")"):
            self.options(line)
            self.eat(",")
        self.expect(")")
        if package is not None:
            self.resolves.add(package)
        self.env.add(RESOLVE_ENV)
        self.no_postfix()
        return ("installed", True)

    def param_template(self):
        t1, t2 = self.tok(1), self.tok(2)
        ok = (self.param is not None and t1 is not None and t1[0] == "ident" and t1[1] == self.param
              and t2 is not None and t2[0] == "tail" and t2[1] == "/package.json")
        if ok:
            self.at += 3
        return ok

    def options(self, line):
        t1 = self.tok(1)
        paths = t1 is not None and t1[0] in ("ident", "str") and t1[1] == "paths"
        if not (self.is_(0, "{") and paths and self.is_(2, ":") and self.is_(3, "[")):
            raise Fail(line, "require.resolve's options other than {paths: [...]}")
        for _ in range(4):
            self.bump()
        while not self.eat("]"):
            v = self.expr()
            self.places.append(("require.resolve's paths", v, line))
            if not self.eat(","):
                self.expect("]")
                break
        self.eat(",")
        self.expect("}")

    def helper_call(self, name, value, line):
        t1 = self.tok(1)
        if not (self.is_(0, "(") and self.is_(2, ")") and t1 is not None and t1[0] == "str"):
            raise Fail(line, f"the helper `{name}` used other than called with one package's name")
        self.at += 3
        if not package_name(t1[1]):
            raise Fail(line, f"{name}('{t1[1]}'), which may find a file of the checkout; the reader reads only a "
                             "package's name there")
        self.resolves.add(t1[1])
        self.no_postfix()
        return value

    def helper_ahead(self):
        t0, t1 = self.tok(0), self.tok(1)
        def arrow(k):
            return self.is_(k, "=>") and not self.tok(k)[3]
        paren = self.is_(0, "(") and t1 is not None and t1[0] == "ident" and self.is_(2, ")") and arrow(3)
        return paren or (t0 is not None and t0[0] == "ident" and arrow(1))

    def helper(self):
        paren = self.eat("(")
        param, line = self.name()
        if paren:
            self.expect(")")
        self.expect("=>")
        if not bindable(param) or param in self.consts:
            raise Fail(line, f"the helper's parameter `{param}`, a name the reader does not bind")
        outer, self.param = self.param, param
        try:
            body = self.returned() if self.is_(0, "{") else self.expr()
        finally:
            self.param = outer
        return ("helper", body)

    def returned(self):
        self.expect("{")
        nxt = self.tok(1)
        if not (self.is_word(0, "return") and nxt is not None and not nxt[3]):
            raise Fail(self.line(), "a helper's body other than `return <Expr>`")
        self.bump()
        value = self.expr()
        self.eat(";")
        self.expect("}")
        return value
