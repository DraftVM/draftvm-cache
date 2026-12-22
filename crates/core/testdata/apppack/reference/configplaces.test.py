#!/usr/bin/env python3
"""The places test of configreader.py: python3 -I configplaces.test.py (exit 1 on any failing case).

Every value a config gives as a folder is placed: a dependency's root written, spread or set, a
path function of strings the text spells (Node's answers in crates/core/testdata/apppack/path-cases.json),
reactNativePath, require.resolve's paths and a project.ios.sourceDir that is no string literal each end inside the
checkout, in what is installed, outside it (off) or none the reader can name (off). Also: what of process is not its
environment is off, NODE_PATH is named by every config that calls require.resolve, an entry set through a second name
of an object is a doubt, and the reader's time is linear on the shapes that were not. The Rust port answers the
same in apppack/recipe_rn/tests_places.rs.
"""
import hashlib
import importlib.util
import json
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
TESTDATA = HERE.parent


def _load(name):
    spec = importlib.util.spec_from_file_location(name.replace(".", "_"), HERE / name)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


_c, _r, _t, _v = _load("configreader.py"), _load("recipe.py"), _load("recipe.test.py"), _load("configvalue.py")
CFG = "react-native.config.js"
PATH = "const path = require('path');\n"


def recipe_files(extra):
    """recipe.py over recipe.test.py's base checkout with these files written over it: rn, tree or off."""
    files = dict(_t.BASE, **{p: b.encode() for p, b in extra.items()})
    rows = [(p, hashlib.sha256(b).hexdigest(), "100644") for p, b in files.items()]
    return _r.recipe(rows, lambda p: files.get(p))[0]["recipe"]


def recipe(text):
    """recipe.py over the base checkout with this config."""
    return recipe_files({CFG: text})


def path_case(c):
    got = _v.path_call(c["f"], [("str", a) for a in c["args"]])
    return got == (_v.UNKNOWN if c["node"] is None else ("str", c["node"]))


def seconds(text):
    best = None
    for _ in range(3):
        start = time.perf_counter()
        assert not _c.read(text)["offs"]
        took = time.perf_counter() - start
        best = took if best is None else min(best, took)
    return best


SHAPES = [
    ("entries set, each a spread",
     lambda n: "const Y={};const D={};" + "".join(f"D.a{i}={{...Y}};" for i in range(n))
     + "module.exports={dependencies:D};"),
    ("keys before entries set in C.dependencies",
     lambda n: "const C={dependencies:{}," + "".join(f"k{i}:1," for i in range(n)) + "};"
     + "".join(f"C.dependencies.a{i}=1;" for i in range(n)) + "module.exports=C;"),
    ("one large object spread into every entry",
     lambda n: "const Y={" + "".join(f"k{i}:1," for i in range(n)) + "root:'x'};const D={};"
     + "".join(f"D.a{i}={{...Y}};" for i in range(n)) + "module.exports={dependencies:D};"),
    ("one root chosen through a chain of consts, in every entry",
     lambda n: "const R0=process.env.A?'a':'b';"
     + "".join(f"const R{i}=process.env.A?R{i - 1}:R{i - 1};" for i in range(1, min(n // 8, 4000)))
     + "module.exports={dependencies:{" + "".join(f"a{i}:{{root:R{min(n // 8, 4000) - 1}}}," for i in range(n)) + "}};"),
    ("a value chosen through a chain of consts, in every path call",
     lambda n: "const path=require('path');const R0=process.env.A?'a':'b';"
     + "".join(f"const R{i}=process.env.A?R{i - 1}:R{i - 1};" for i in range(1, min(n // 8, 4000)))
     + "module.exports={x:[" + "".join(f"path.join(R{min(n // 8, 4000) - 1})," for _ in range(n)) + "]};"),
]

# Each way a folder is spelled, with its answer; TEXTS joins golden.py's config texts.
SPREAD = ["const Y = {root: '/outside/lib'};\nmodule.exports = {dependencies: {x: {...Y}}};",
          "const Y = {root: '/outside/lib'};\nconst D = {};\nD.x = {...Y};\nmodule.exports = {dependencies: D};",
          "const Y = {root: '/outside/lib'};\nmodule.exports = {dependencies: {x: {...(process.env.A ? Y : {})}}};"]
UNSEEN = [("module.exports = {dependencies: {x: {['root']: '/outside/lib'}}};", "holds a computed key"),
          ("const k = 'root';\nmodule.exports = {dependencies: {x: {[k]: 'libs/x'}}};", "holds a computed key"),
          ("module.exports = {dependencies: {x: {...(process.env.A), platforms: {ios: null}}}};",
           "a spread the reader cannot list"),
          ("module.exports = {dependencies: {x: process.env.A}};", "a spread the reader cannot list"),
          ("module.exports = {dependencies: {...process.env.A}};",
           "dependencies spreads a value whose entries the reader cannot list")]
LITERAL = ["{dependencies: {x: {root: path.dirname('/outside/lib/package.json')}}}",
           "{dependencies: {x: {root: path.join('', '/outside/lib')}}}",
           "{dependencies: {x: {root: path.relative('/a', '/outside')}}}",
           "{dependencies: {x: {root: path.join('..', '..', '..', 'outside')}}}",
           "{reactNativePath: path.dirname('/outside/rn/package.json')}",
           "{dependencies: {x: {root: path.dirname(require.resolve('pkg/package.json', "
           "{paths: [path.dirname('/outside/a/b')]}))}}}",
           "{project: {ios: {sourceDir: path.join(__dirname, '..', '..', 'outside')}}}"]
INSIDE = ["{dependencies: {x: {root: path.join('libs', 'x')}}}",
          "{dependencies: {x: {root: path.dirname('libs/x/package.json')}}}",
          "{project: {ios: {sourceDir: path.join('ios', '.')}}}"]
GIVEN = ["{dependencies: {x: {root: process.env.LIB_ROOT}}}",
         "{dependencies: {x: {root: path.join(__dirname, process.env.LIB || 'libs/x')}}}",
         "{reactNativePath: process.env.RN_PATH}",
         "{project: {ios: {sourceDir: process.env.IOS_DIR || 'ios'}}}",
         "{dependencies: {x: {root: path.dirname(require.resolve('x/package.json', {paths: [process.env.P]}))}}}",
         "{dependencies: {x: {root: path.resolve('libs/x')}}}"]
POD_OFF = ["{dependencies: {x: {platforms: {ios: {podspecPath: '/outside/X.podspec'}}}}}",
           "{dependencies: {x: {platforms: {ios: {podspecPath: path.join(__dirname, '..', '..', 'X.podspec')}}}}}",
           "{dependencies: {x: {platforms: {ios: {podspecPath: 'libs/x/X.podspec'}}}}}",
           "{dependencies: {x: {platforms: {ios: {podspecPath: process.env.SPEC}}}}}",
           "{dependencies: {x: {platforms: {ios: {...(process.env.A)}}}}}",
           "{dependencies: {x: {platforms: {['ios']: {podspecPath: '/outside/X.podspec'}}}}}",
           "{dependencies: {x: {platforms: {ios: {scriptPhases: [{name: 's', path: '/outside/s.sh'}]}}}}}",
           "{dependencies: {x: {platforms: {ios: {scriptPhases: [{name: 's', path: '../../s.sh'}]}}}}}",
           "{dependencies: {x: {platforms: {ios: {scriptPhases: [{path: process.env.S}]}}}}}",
           "{dependencies: {x: {platforms: {ios: {scriptPhases: [...(process.env.P)]}}}}}",
           "{dependency: {platforms: {ios: {scriptPhases: [{name: 's', path: '../s.sh'}]}}}}"]
POD_DOUBT = ["{dependencies: {x: {root: path.join(__dirname, 'libs/x'), platforms: {ios: {scriptPhases: "
             "[{name: 's', path: './gen.sh'}]}}}}}",
             "{dependencies: {x: {platforms: {ios: {scriptPhases: [{name: 'a', script: 'echo'}, {name: 's', path: "
             "'gen.sh'}]}}}}}",
             "{dependency: {platforms: {ios: {scriptPhases: [{name: '[RNFB] Core Configuration', path: "
             "'./ios_config.sh'}]}}}}"]
POD_RN = ["{dependencies: {x: {platforms: {ios: {scriptPhases: [{name: 'a', script: 'echo', path: null}], "
          "configurations: ['Debug'], version: '1'}}}}}",
          "{dependencies: {x: {platforms: {ios: {podspecPath: path.resolve(__dirname, 'node_modules/x/x.podspec')}}}}}",
          "{dependencies: {x: {platforms: {ios: null, android: {sourceDir: '/outside/android'}}}}}"]
LOCAL_POD = PATH + ("module.exports = {dependencies: {x: {platforms: {ios: {podspecPath: path.join(__dirname, "
                   "'vendor/x/X.podspec')}}}}};")
TEXTS = SPREAD + [t for t, _ in UNSEEN] + [f"{PATH}module.exports = {t};" for t in LITERAL + INSIDE + GIVEN + POD_OFF
                                           + POD_DOUBT + POD_RN] + [LOCAL_POD]



def main():
    cases = [(f"path.{c['f']}{tuple(c['args'])} is Node's", path_case(c))
             for c in json.load(open(TESTDATA / "path-cases.json"))]
    cases += [(f"a spread root outside is off: {t[:60]!r}", recipe(t) == "off") for t in SPREAD]
    for t, why in UNSEEN:
        offs = _c.read(t)["offs"]
        cases.append((f"what may set a root unseen is off: {t[:50]!r}",
                      recipe(t) == "off" and any(why in o for o in offs)))
    cases += [(f"a path function of strings outside is off: {t[:60]!r}",
               recipe(f"{PATH}module.exports = {t};") == "off") for t in LITERAL]
    cases += [(f"a path function of strings inside is rn: {t[:60]!r}",
               recipe(f"{PATH}module.exports = {t};") == "rn") for t in INSIDE]
    for t in GIVEN:
        text = f"{PATH}module.exports = {t};"
        offs = _c.read(text)["offs"]
        cases.append((f"a folder the environment gives is off: {t[:60]!r}",
                      recipe(text) == "off" and any("a path the reader cannot place" in o for o in offs)))
    cases += [(f"a podspec or a phase's file that may be outside is off: {t[:60]!r}",
               recipe(f"{PATH}module.exports = {t};") == "off") for t in POD_OFF]
    for t in POD_DOUBT:
        got = _c.read(f"{PATH}module.exports = {t};")
        cases.append((f"a phase's file inside its package is a doubt: {t[:60]!r}",
                      not got["offs"] and any("a phase's path" in d for d in got["doubts"])))
    cases += [(f"no phase's file, a podspec installed: rn: {t[:60]!r}",
               recipe(f"{PATH}module.exports = {t};") == "rn") for t in POD_RN]
    cases.append(("a podspec inside the checkout names its folder", _c.read(LOCAL_POD)["podspecs"] == ["vendor/x"]))
    files = {CFG: LOCAL_POD, "vendor/x/x.h": "h"}
    out = _r.recipe([(p, hashlib.sha256(b).hexdigest(), "100644") for p, b in
                     dict(_t.BASE, **{p: b.encode() for p, b in files.items()}).items()],
                    lambda p: dict(_t.BASE, **{p: b.encode() for p, b in files.items()}).get(p))[0]
    cases.append(("its folder is a native package's, the podspec no row",
                  out["recipe"] == "rn" and "vendor/x" in out["facts"]["native_packages"]))
    chosen = "module.exports = {dependencies: {x: {root: process.env.A ? 'libs/a' : 'libs/b'}}};"
    cases.append(("a folder the environment chooses among spelled ones is placed",
                  recipe(chosen) == "rn" and len(_c.read(chosen)["places"]) == 2))
    for m in ("platform", "arch", "argv.length", "cwd()", "version", "versions.node"):
        t = f"module.exports = {{dependencies: {{x: {{platforms: {{ios: process.{m} === 'x' ? null : {{}}}}}}}}}};"
        cases.append((f"process.{m} is off", bool(_c.read(t)["offs"]) and recipe(t) == "off"))
    for t in ("module.exports = {dependencies: {x: {root: require('path').dirname(require.resolve('x/package.json'))}}};",
              "module.exports = {dependencies: {x: {root: require.resolve('x/lib/index.js')}}};"):
        cases.append((f"require.resolve names NODE_PATH: {t[:60]!r}", "NODE_PATH" in _c.read(t)["env"]))
    head = "import { platformIOS } from '@rock-js/platform-ios';\n"
    app = '{"name": "m", "dependencies": {"react-native": "0.80.0"}}'
    for at, root in (("", "/outside/app"), ("", "../../outside"), ("apps/m/", "/outside/app"),
                     ("apps/m/", "../../../outside")):
        rock = f"{head}export default {{ root: '{root}', platforms: {{ ios: platformIOS() }} }};\n"
        files = {f"{at}rock.config.mjs": rock, "apps/m/package.json": app, "apps/m/ios/Podfile": "pod",
                 "apps/m/ios/A.swift": "s"}
        cases.append((f"a rock root outside the checkout is off: {at}{root}", recipe_files(files) == "off"))
    alias = "const D = {};\nconst E = D;\nE.ios = {sourceDir: 'ios2'};\nmodule.exports = {dependencies: E, project: D};"
    cases.append(("an entry set through a second name of an object is a doubt",
                  any("cannot tie to the exported dependencies" in d for d in _c.read(alias)["doubts"])))
    for name, make in SHAPES:
        small, large = seconds(make(1000)), seconds(make(8000))
        print(f"time  {name}: 1,000 in {small:.3f}s, 8,000 in {large:.3f}s, ratio {large / small:.1f}")
        cases.append((f"linear: {name}", large / small <= 16))
    bad = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("ok   " if ok else "FAIL ") + name)
    print(f"{len(cases) - len(bad)} of {len(cases)} passed")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
