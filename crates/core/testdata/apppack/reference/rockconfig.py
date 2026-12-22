#!/usr/bin/env python3
"""A Rock app's rock.config.*, read by recipe.py: rock() reads it with configlex.py's tokenizer in Rock's own grammar
, and rock_union() gives an app the rule 1 candidates its nearest rock config adds. The Rust port is
crates/core/src/apppack/recipe_rn/rock.rs and rules.rs' rock_source_dir, checked against these answers."""
import importlib.util
import sys
from pathlib import Path


def _beside(name):
    """A module beside this file, loaded once per process by path, as configreader.py's are."""
    key = f"draftvm_reference_{name}"
    if key not in sys.modules:
        spec = importlib.util.spec_from_file_location(key, Path(__file__).with_name(f"{name}.py"))
        sys.modules[key] = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(sys.modules[key])
    return sys.modules[key]


_lex, _rules = _beside("configlex"), _beside("configrules")
joined, outside, MAX_CHARS = _rules.joined, _rules.outside, _rules.MAX_CHARS


# Rock's config, which a Rock app's Podfile runs: Rock's `config` command replaces project.ios with what platformIOS(...)
# gives cli-config-apple's getProjectConfig against the project root, the config's folder or its `root` resolved from
# there (rock packages/platform-ios/src/lib/platformIOS.ts, packages/config/src/lib/config.ts 116-185 at cb08140c).
ROCK_CONFIGS = ("rock.config.js", "rock.config.ts", "rock.config.mjs")
# Rock's plugins that add no native code to the app's build; another (plugin-expo-config-plugins) is a doubt.
PLUGINS = ("@rock-js/plugin-metro", "@rock-js/plugin-repack", "@rock-js/plugin-brownfield-ios",
           "@rock-js/plugin-brownfield-android")
ROCK_SHAPE = "is no shape the reader reads: imports of Rock's packages, then export default {...}"


def rock(text):
    """(root, sourceDir, has an ios platform) of a rock.config.* in the one shape the reader reads (imports of Rock's
    packages by name, then `export default {...}` of literals and calls of those imports with literal arguments), or
    the doubt as a string, `line N: ...`."""
    if len(text) > MAX_CHARS:
        return f"line 1: a config of more than {MAX_CHARS} characters"
    try:
        toks, lines = _lex.lex(text)
    except _lex.Fail as fail:
        return f"line {fail.line}: {fail.what}"
    p = _Rock(toks, lines)
    try:
        p.program()
    except _No as no:
        return f"line {no.line}: {ROCK_SHAPE}"
    if p.twice:
        return f"line {p.twice[1]}: names {p.twice[0]} more than once"
    if len(p.ios) > 1:
        return f"line {p.ios[1]}: calls platformIOS more than once"
    return (p.root, p.ios_source, len(p.ios) == 1)


class _No(Exception):
    def __init__(self, line):
        super().__init__(line)
        self.line = line


class _Rock:
    def __init__(self, toks, lines):
        self.toks, self.at, self.lines = toks, 0, lines
        self.imports, self.root, self.ios_source, self.ios, self.twice = [], None, None, [], None

    def line(self):
        return self.toks[self.at][2] if self.at < len(self.toks) else self.lines

    def need(self, x):
        if x is None or x is False:
            raise _No(self.line())
        return x

    def once(self, key, seen, line):
        if seen and self.twice is None:
            self.twice = (key, line)

    def tok(self):
        return self.toks[self.at] if self.at < len(self.toks) else None

    def eat(self, p):
        t = self.tok()
        found = t is not None and t[0] == "p" and t[1] == p
        self.at += found
        return found

    def ident(self):
        t = self.tok()
        if t is not None and t[0] == "ident":
            self.at += 1
            return t[1]
        return None

    def keyword(self, w):
        t = self.tok()
        found = t is not None and t[0] == "ident" and t[1] == w
        self.at += found
        return found

    def string(self):
        t = self.tok()
        if t is not None and t[0] == "str" and t[1]:
            self.at += 1
            return t[1]
        return None

    def program(self):
        while self.keyword("import"):
            self.import_()
        self.need(self.keyword("export") and self.keyword("default"))
        self.object(self.top)
        self.eat(";")
        self.need(self.at == len(self.toks))

    def import_(self):
        self.need(self.eat("{"))
        names = []
        while not self.eat("}"):
            names.append(self.need(self.ident()))
            if not self.eat(","):
                self.need(self.eat("}"))
                break
        self.need(self.keyword("from"))
        module = self.need(self.string())
        if not module.startswith("@rock-js/"):
            raise _No(self.line())
        self.eat(";")
        self.imports += [(n, module) for n in names]

    def object(self, pair):
        self.need(self.eat("{"))
        while not self.eat("}"):
            key = self.ident()
            key = self.need(self.string()) if key is None else key
            self.need(self.eat(":"))
            pair(key)
            if not self.eat(","):
                self.need(self.eat("}"))
                return

    def list(self, item):
        self.need(self.eat("["))
        while not self.eat("]"):
            item()
            if not self.eat(","):
                self.need(self.eat("]"))
                return

    def call(self, taken):
        """A call of an imported name with no arguments: whether its module is one `taken` takes."""
        line = self.line()
        name = self.ident()
        module = next((m for n, m in self.imports if n == name), None) if name is not None else None
        if module is None:
            raise _No(line)
        ok = taken(module)
        self.need(self.eat("(") and self.eat(")"))
        return ok

    def top(self, key):
        line = self.line()
        if key == "root":
            root = self.string()
            if root is None:
                raise _No(line)
            self.once("root", self.root is not None, line)
            self.root = root
        elif key in ("reactNativePath", "reactNativeVersion"):
            if self.string() is None:
                raise _No(line)
        elif key == "usePrebuiltRNCore":
            self.need(self.keyword("true") or self.keyword("false"))
        elif key == "remoteCacheProvider":
            if not self.keyword("null") and self.string() is None:
                self.need(self.call(lambda m: m.startswith("@rock-js/provider-")))
        elif key == "bundler":
            self.need(self.call(lambda m: m in PLUGINS))
        elif key == "plugins":
            self.list(lambda: self.need(self.call(lambda m: m in PLUGINS)))
        elif key == "fingerprint":
            self.object(lambda _: self.list(lambda: self.need(self.string())))
        elif key == "platforms":
            self.object(self.platform)
        else:
            raise _No(line)

    def platform(self, key):
        """`name: platformX({literal options})`; `ios` is platformIOS's from @rock-js/platform-ios and no other key's."""
        line = self.line()
        name = self.ident()
        module = next((m for n, m in self.imports if n == name), None) if name is not None else None
        if module is None:
            raise _No(line)
        self.need(module.startswith("@rock-js/platform-"))
        ios = name == "platformIOS" and module == "@rock-js/platform-ios"
        if ios != (key == "ios"):
            raise _No(line)
        if ios:
            self.ios.append(line)
        self.need(self.eat("("))
        if self.eat(")"):
            return
        self.object(self.ios_option if ios else self.option)
        self.need(self.eat(")"))

    def ios_option(self, key):
        if key == "sourceDir":
            line = self.line()
            ios_source = self.string()
            if ios_source is None:
                raise _No(line)
            self.once("sourceDir", self.ios_source is not None, line)
            self.ios_source = ios_source
        else:
            self.option(key)

    def option(self, _key):
        """A literal: a string, a number, true, false, null, or a list of strings."""
        t = self.tok()
        if t is not None and t[0] == "num":
            self.at += 1
            return
        if self.string() is not None or any(self.keyword(w) for w in ("true", "false", "null")):
            return
        self.list(lambda: self.need(self.string()))


def inside(path, folder):
    return folder == "" or path == folder or path.startswith(folder + "/")


def rock_source_dir(d, present, read, homes):
    """(rule 1 candidates, a doubt or None) Rock's config command gives the app at d, from the nearest rock config at d
    or above it among the packages (Rock searches up from where it runs): its platformIOS sourceDir joined to its root,
    or with none the search from that root; no iOS platform adds nothing a CLI would not search."""
    at = lambda h: [c for c in ((f"{h}/{n}" if h else n) for n in ROCK_CONFIGS) if c in present]  # noqa: E731
    nearest = max((h for h in homes if inside(d, h) and at(h)), key=len, default=None)
    if nearest is None or len(at(nearest)) != 1:
        return [], None
    config = at(nearest)[0]
    got = rock((read(config) or b"").decode("utf-8", "replace"))
    if isinstance(got, str):
        return [], f"{config} {got}"
    root = nearest if got[0] is None else joined(nearest, got[0])
    if not got[2]:
        return [None], None
    if got[1] is not None:
        return [joined(root, got[1])], None
    if root == d or inside(root, d):
        return [None if root == d else root], None
    if outside(root):  # a candidate rock_union refuses: no key holds a project outside the checkout
        return [root], None
    return [], f"{config}: names no sourceDir, so Rock searches {root or 'the repo root'}, above the app"


def rock_union(d, present, read, homes, within, podfile, nested):
    """(the candidates, their Podfile searches as (root, Podfile, by disk), a doubt or None, a refusal or None) the rock
    config at or above the app at d adds to rule 1; a candidate outside the workspace or holding no file is refused."""
    rock_srcs, why = rock_source_dir(d, present, read, homes)
    off = next((f"project.ios.sourceDir {s} " + ("is outside the workspace" if outside(s) else "holds no file")
                for s in rock_srcs if s is not None and (outside(s) or not within(s))), None)
    roots = [d if s is None else s for s in rock_srcs]
    return rock_srcs, [(r, *podfile(within(r), r, nested(r))) for r in roots], why, off
