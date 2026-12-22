#!/usr/bin/env python3
"""The table test of recipe.py: python3 -I recipe.test.py (exit 1 on any failing case).

Each case names the rule it pins; the expected values come from the written rules, not
from the code's constants.
"""
import hashlib
import importlib.util
import json
import subprocess
import sys
import tempfile
from pathlib import Path

_spec = importlib.util.spec_from_file_location("recipe", Path(__file__).with_name("recipe.py"))
_r = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_r)
recipe, lock_names, workspace_patches, native_ext = _r.recipe, _r.lock_names, _r.workspace_patches, _r.native_ext


# The fixtures golden.py prints the reference's answers over, so the port is checked on the same checkouts.
LOCK = b'{\n  "packages": {\n    "node_modules/react-native": {"version": "0.87.1"}\n  }\n}\n'
BASE = {
    "package.json": b'{"name": "app", "dependencies": {"react-native": "0.87.1"}}',
    "package-lock.json": LOCK,
    "ios/App.xcodeproj/project.pbxproj": b"p",
    "ios/Podfile": b"pod",
    "ios/App.xcworkspace/xcshareddata/swiftpm/Package.resolved": b"{}",
    "ios/Pods/Foo/Foo.h": b"h",
    "ios/build/x.o": b"o",
    "src/App.tsx": b"app",
    "src/specs/NativeFoo.ts": b"spec",
    "src/views/BarNativeComponent.ios.ts": b"spec",
    "src/NotNative.ts": b"js",
    "node_modules/x/NativeBar.ts": b"spec",
    "ios/old_node_modules/Foo.m": b"m",
    "patches/react-native-svg+15.16.0.patch": b"diff",
    "packages/cam/package.json": b'{"name": "cam"}',
    "packages/cam/ios/Cam.mm": b"mm",
    "packages/cam/src/index.ts": b"js",
    "packages/js/package.json": b'{"name": "js"}',
    "packages/js/index.js": b"js",
    "local-pods/Kit/Kit.podspec": b"spec",
    "local-pods/Kit/Sources/Kit.m": b"m",
    ".env": b"A=1",
    "Gemfile": b"gem",
    "packages/lib/package.json": b'{"name": "lib", "peerDependencies": {"react-native": "*"}}',
    "packages/lib/lib.podspec": b"spec",
    "packages/lib/ios/Lib.xcodeproj/project.pbxproj": b"p",
    "packages/lib/example/package.json": b'{"name": "ex", "dependencies": {"react-native": "0.87.1"}}',
    "packages/lib/example/ios/Podfile": b"pod",
}
CFG = b"module.exports = {project: {ios: {sourceDir: '%s'}}};"
APP_M = {"apps/m/package.json": b'{"name": "m", "dependencies": {"react-native": "0.87.1"}}',
         "apps/m/ios/Podfile": b"pod", "apps/m/App.tsx": b"js"}
# One row for each rule clause a change once dropped unseen.
MX = dict(BASE, **APP_M, **{
    "packages/a/package.json": b'{"name": "a"}', "packages/a/apple/A.swift": b"s", "packages/a/src/i.ts": b"js",
    "packages/b/package.json": b'{"name": "b"}', "packages/b/expo-module.config.json": b"{}",
    "packages/b/src/i.ts": b"js",
    "packages/c/package.json": b'{"name": "c", "codegenConfig": {}}', "packages/c/src/i.ts": b"js",
    "packages/d/package.json": b'{"name": "d"}', "packages/d/native/d.podspec": b"spec",
    "packages/d/src/i.ts": b"js", "packages/d/build/out.o": b"o", "packages/d/Pods/P.h": b"h",
    "packages/x/package.json":
        b'{"name": "x", "pnpm": {"patchedDependencies": {"foo@1": "my-patches/foo.patch"}}}',
    "packages/x/my-patches/foo.patch": b"p",
    "packages/y/package.json": b'{"name": "y", "patchedDependencies": {"baz@1": "bp/baz.patch"}}',
    "packages/y/bp/baz.patch": b"p", ".yarn/patches/c.patch": b"p",
    "pnpm-workspace.yaml": b"patchedDependencies:\n  bar@1: ws-patches/bar.patch\n", "ws-patches/bar.patch": b"p",
    "src/Foo.nitro.ts": b"n", ".xcode.env": b"x", "ios/.xcode.env": b"x",
    "ios/.DS_Store": b"d", "ios0/x.m": b"m",
})
# A brownfield app: the Podfile at the package root, no ios/ and no sourceDir.
BROWN = {"package.json": BASE["package.json"], "package-lock.json": LOCK, "Podfile": b"pod", "Podfile.lock": b"lock",
         "App.xcodeproj/project.pbxproj": b"p", "App/AppDelegate.swift": b"s", "src/App.tsx": b"app"}


def main():
    rows = [(p, hashlib.sha256(b).hexdigest(), "100644") for p, b in BASE.items()]

    def run(rs, fs=BASE):
        present = {r[0] for r in rs}
        return recipe(rs, lambda p: fs.get(p) if p in present else None)

    def run_fs(fs):
        return run([(p, hashlib.sha256(b).hexdigest(), "100644") for p, b in fs.items()], fs)

    def cfg_case(text):
        """(ios_dirs, ios_source) of the fixture with this react-native.config.js."""
        facts = run_fs(dict(BASE, **{"react-native.config.js": text}))[0]["facts"]
        return facts["ios_dirs"], facts.get("ios_source")

    def edit(rs, path, mode=None):
        return [(p, hashlib.sha256(o.encode() + b"!").hexdigest() if p == path and not mode else o,
                 mode if p == path and mode else m) for p, o, m in rs]

    base, sel = run(rows)
    chosen = set().union(*sel.values())
    cases = [
        ("an App.tsx edit leaves recipe RN", run(edit(rows, "src/App.tsx"))[0]["rn"] == base["rn"]),
        ("an App.tsx edit moves recipe tree", run(edit(rows, "src/App.tsx"))[0]["tree"] != base["tree"]),
        ("Package.resolved in the workspace is rule 1's",
         "ios/App.xcworkspace/xcshareddata/swiftpm/Package.resolved" in sel["1"]),
        ("an app-level src/specs/NativeFoo.ts is rule 5's", "src/specs/NativeFoo.ts" in sel["5"]),
        ("a platform spec FooNativeComponent.ios.ts is rule 5's", "src/views/BarNativeComponent.ios.ts" in sel["5"]),
        ("NotNative.ts is no spec", "src/NotNative.ts" not in chosen),
        ("a NativeFoo.ts spec edit moves recipe RN", run(edit(rows, "src/specs/NativeFoo.ts"))[0]["rn"] != base["rn"]),
        ("a row under ios/Pods/ or ios/build/ is keyed like any row: the manifest lists what git lists",
         {"ios/Pods/Foo/Foo.h", "ios/build/x.o"} <= sel["1"]),
        ("node_modules is left out", "node_modules/x/NativeBar.ts" not in chosen),
        ("node_modules is a path component: ios/old_node_modules/Foo.m is rule 1's",
         "ios/old_node_modules/Foo.m" in sel["1"]),
        ("a root patches/ file is rule 3's", "patches/react-native-svg+15.16.0.patch" in sel["3"]),
        ("a native workspace package is whole in rule 4", {"packages/cam/ios/Cam.mm", "packages/cam/src/index.ts"}
         <= sel["4"]),
        ("a JavaScript-only package gives only its package.json",
         "packages/js/index.js" not in chosen and "packages/js/package.json" in sel["2"]),
        ("a Podfile :path pod with no package.json is rule 4's", "local-pods/Kit/Sources/Kit.m" in sel["4"]),
        (".env is left out without react-native-config", ".env" not in chosen),
        ("Gemfile is rule 6's", "Gemfile" in sel["6"]),
        ("an exec bit moves recipe RN", run(edit(rows, "ios/Podfile", "100755"))[0]["rn"] != base["rn"]),
        ("rules 7 and 8 are named as left out", len(base["left_out"]) == 2),
        ("a library with its own .xcodeproj is no app: its podspec is rule 4's",
         "packages/lib/lib.podspec" in sel["4"] and "packages/lib/ios" not in base["facts"]["ios_dirs"]),
        ("a library's example app is an app: its ios/ is rule 1's", "packages/lib/example/ios/Podfile" in sel["1"]),
    ]
    with_cfg = dict(BASE, **{"package-lock.json": LOCK.replace(b"}\n  }", b"},\n    \"node_modules/react-native-config\""
                                                                b": {}\n  }")})
    cases.append((".env is rule 6's with react-native-config", ".env" in run_fs(with_cfg)[1]["6"]))
    no_rn = dict(BASE, **{"package-lock.json": b'{"packages": {"node_modules/left-pad": {}}}'})
    cases.append(("no react-native in a lockfile: no recipe RN", run_fs(no_rn)[0]["rn"] is None))
    s_sel = run_fs(dict(BASE, **{"react-native.config.js": CFG % b"./native/ios", "native/ios/App.swift": b"s"}))[1]
    cases.append(("project.ios.sourceDir moves rule 1, and the package's ios/ stays in it", "native/ios/App.swift" in s_sel["1"]
                  and "ios/Podfile" in s_sel["1"]))
    cases.append(("a dependency's sourceDir is not the app's", cfg_case(
        b"module.exports = {project: {android: {}}, dependencies: {foo: {platforms: {ios: {sourceDir: 'v/ios'}}}}};"
    ) == (base["facts"]["ios_dirs"], {})))
    cases.append(("a commented-out sourceDir is not read", cfg_case(
        b"module.exports = {project: {ios: {\n  // sourceDir: './legacy/ios',\n  /* sourceDir: './old/ios' */\n}}};"
    ) == (base["facts"]["ios_dirs"], {})))
    computed = run_fs(dict(BASE, **{"react-native.config.js": b"const path = require('path');\nmodule.exports = "
                                     b"{project: {ios: {sourceDir: path.join(__dirname, 'n/ios')}}};"}))[0]
    cases.append(("a computed sourceDir keys the whole tree, never a guess at <package>/ios; require('path') is no doubt",
                  (computed["recipe"], computed["rn"], computed["facts"]["tree_because"],
                   computed["facts"]["ios_source"])
                  == ("tree", None, "react-native.config.js line 2: project.ios.sourceDir is no string literal",
                      {"react-native.config.js": "unreadable"})))
    outside = [run_fs(dict(BASE, **{"react-native.config.js": CFG % d}))[0] for d in (b"../native/ios", b"/abs/ios")]
    cases.append(("a sourceDir outside the workspace is refused: off, no_recipe",
                  [(o["recipe"], o.get("reason"), o["rn"], o["facts"]["ios_source"]) for o in outside]
                  == [("off", "no_recipe", None, {"react-native.config.js": d})
                      for d in ("../native/ios", "/abs/ios")]))
    empty = run_fs(dict(BASE, **{
        "react-native.config.js": CFG % b"./nowhere/ios",
        "ios/App.swift": b"s"}))[0]
    cases.append(("a sourceDir that holds no file is refused: off, no_recipe",
                  (empty["recipe"], empty.get("reason"), empty["rn"], empty["facts"].get("off"))
                  == ("off", "no_recipe", None, "project.ios.sourceDir nowhere/ios holds no file")))
    # A sourceDir of `.`, or one naming the package's own directory, is the package root, taken whole, and the
    # Podfile the CLI finds below it, `ios/` here, is rule 1's too: the union.
    whole = [run_fs(dict(BASE, **{"react-native.config.js": CFG % d})) for d in (b".", b"./", b"ios/..")]
    cases.append(("a root sourceDir of '.', './' or 'ios/..' is the package root, whole in rule 1, and ios/ too, not refused",
                  [(o["recipe"], {"", "ios"} <= set(o["facts"]["ios_dirs"]), {"src/App.tsx", "ios/Podfile"} <= s["1"],
                    "ios/Pods/Foo/Foo.h" in s["1"]) for o, s in whole] == [("rn", True, True, True)] * 3))
    own = [run_fs(dict(BASE, **APP_M, **{"apps/m/react-native.config.js": CFG % d})) for d in (b".", b"../m")]
    cases.append(("a package's sourceDir of '.' or '../m' (its own directory) is that package's root, whole, and its ios/",
                  [(o["recipe"], {"apps/m", "apps/m/ios"} <= set(o["facts"]["ios_dirs"]), "apps/m/App.tsx" in s["1"])
                   for o, s in own] == [("rn", True, True)] * 2))
    # A package's sourceDir that resolves to the repo root ("" here, never "absent"): the root whole.
    mono = {"package.json": b'{"name": "mono"}', "package-lock.json": LOCK, "Podfile": b"pod", **APP_M,
            "apps/m/react-native.config.js": CFG % b"../.."}
    up, up_sel = run_fs(mono)
    cases.append(("a package's sourceDir of '../..' is the repo root, whole: a root Podfile edit moves recipe RN",
                  ("" in up["facts"]["ios_dirs"], "Podfile" in up_sel["1"],
                   run_fs(dict(mono, Podfile=b"pod 2"))[0]["rn"] != up["rn"]) == (True, True, True)))
    # The recipe holds no state, so the tree from before the refusal gives back its digest once the config is gone.
    # The CLI's search (cli-config-apple v20.2.0 findPodfilePath.ts): a Podfile at the package root with no ios/ and
    # no sourceDir is the iOS project's, the root whole, so an edit to its Podfile, its lock or its Swift moves recipe RN.
    b_out, b_sel = run_fs(BROWN)
    cases.append(("a root Podfile with no ios/ and no sourceDir: the root is the iOS project, and each edit moves recipe RN",
                  (b_out["facts"]["ios_dirs"], {"Podfile", "Podfile.lock", "App/AppDelegate.swift"} <= b_sel["1"],
                   [run_fs(dict(BROWN, **{f: b"changed"}))[0]["rn"] != b_out["rn"]
                    for f in ("Podfile", "Podfile.lock", "App/AppDelegate.swift")]) == ([""], True, [True] * 3)))
    several = run_fs(dict(BROWN, **{"macos/Podfile": b"pod"}))[0]
    cases.append(("several Podfiles and none in ios/: the CLI picks by the disk's order, so the tree is keyed",
                  (several["recipe"], several["facts"]["tree_because"])
                  == ("tree", "several Podfiles under the repo root and none in ios/")))
    # A sourceDir that names a parent of the Podfile's directory: the sourceDir as written and the Podfile's directory.
    parent = dict(BASE, **{"react-native.config.js": CFG % b"native", "native/ios/Podfile": b"pod",
                            "native/ios/App.swift": b"s", "native/docs/notes.md": b"n"})
    p_out, p_sel = run_fs(parent)
    cases.append(("a sourceDir naming a parent of the Podfile's directory: both are rule 1's",
                  ({"native", "native/ios"} <= set(p_out["facts"]["ios_dirs"]), "native/ios/App.swift" in p_sel["1"], "native/docs/notes.md" in p_sel["1"])
                  == (True, True, True)))
    # Rule 1 is the union: the Podfile's directory as the CLI finds it, `<package>/ios` too whenever an app's
    # holds a row, the `sourceDir` as written too when the Podfile is deeper: a missed input is a stale app, a wider one
    # only a rebuild. Each layout is an app whose edit to each file named must move recipe RN.
    def moves_all(fs, dirs, edits):
        o = run_fs(fs)[0]
        return (set(dirs) <= set(o["facts"]["ios_dirs"]), [run_fs(dict(fs, **{f: fs[f] + b"!"}))[0]["rn"] != o["rn"] for f in edits])
    base_app = {"package.json": BASE["package.json"], "package-lock.json": LOCK}
    app_mono = {"package.json": b'{"name": "mono", "workspaces": ["apps/*"]}', "package-lock.json": LOCK,
                "apps/m/package.json": BASE["package.json"], "apps/m/ios/Podfile": b"pod", "apps/m/ios/A.swift": b"s"}
    for name, fs, dirs, edits in (
        ("the project in ios/ with the Podfile in macos/", dict(base_app, **{"ios/App.xcodeproj/project.pbxproj": b"p",
         "ios/App/AppDelegate.swift": b"s", "macos/Podfile": b"pod"}), ["ios", "macos"],
         ["ios/App/AppDelegate.swift", "ios/App.xcodeproj/project.pbxproj", "macos/Podfile"]),
        ("the project in ios/ with a Podfile in fastlane/", dict(base_app, **{"ios/App.xcodeproj/project.pbxproj": b"p",
         "ios/App/AppDelegate.swift": b"s", "fastlane/Podfile": b"pod"}), ["ios", "fastlane"], ["ios/App/AppDelegate.swift"]),
        ("the project in ios/ with a Podfile in tools/pods-cache/", dict(base_app, **{"ios/App.xcodeproj/project.pbxproj": b"p",
         "ios/App/AppDelegate.swift": b"s", "tools/pods-cache/Podfile": b"pod"}), ["ios", "tools/pods-cache"],
         ["ios/App/AppDelegate.swift", "tools/pods-cache/Podfile"]),
        ("a workspace app with the project in apps/n/ios and the Podfile in apps/n/visionos", dict(app_mono, **{
         "apps/n/package.json": BASE["package.json"], "apps/n/ios/N.xcodeproj/project.pbxproj": b"p", "apps/n/ios/N.swift": b"s",
         "apps/n/visionos/Podfile": b"pod"}), ["apps/n/ios", "apps/n/visionos"], ["apps/n/ios/N.swift", "apps/n/visionos/Podfile"]),
        ("a sourceDir of ios with the Podfile in ios/sub", dict(base_app, **{"react-native.config.js": CFG % b"ios",
         "ios/A.swift": b"s", "ios/sub/Podfile": b"pod"}), ["ios", "ios/sub"], ["ios/A.swift", "ios/sub/Podfile"]),
        ("a sourceDir of macos with the project in ios/", dict(base_app, **{"react-native.config.js": CFG % b"macos",
         "macos/Podfile": b"pod", "ios/App.xcodeproj/project.pbxproj": b"p", "ios/A.swift": b"s"}), ["ios", "macos"],
         ["ios/A.swift", "macos/Podfile"]),
        ("a package whose sourceDir names a sibling's ios/, with its own ios/", dict(app_mono, **{
         "apps/m/react-native.config.js": CFG % b"../o/ios", "apps/o/package.json": BASE["package.json"],
         "apps/o/ios/Podfile": b"pod", "apps/o/ios/O.swift": b"s"}), ["apps/m/ios", "apps/o/ios"], ["apps/m/ios/A.swift", "apps/o/ios/O.swift"]),
        ("a workspace app with an .xcodeproj in ios/ and no Podfile", dict(app_mono, **{"apps/n/package.json": BASE["package.json"],
         "apps/n/ios/N.xcodeproj/project.pbxproj": b"p", "apps/n/ios/N.swift": b"s"}), ["apps/n/ios"], ["apps/n/ios/N.swift"]),
    ):
        cases.append((f"rule 1 is the union: {name}", moves_all(fs, dirs, edits) == (True, [True] * len(edits))))
    # the Podfiles under another workspace package are that package's, never the root's: a library holding one is no input
    lib = run_fs(dict(base_app, **{"ios/A.swift": b"s", "packages/lib/package.json": b'{"name": "lib"}', "packages/lib/Podfile": b"pod"}))[0]
    cases.append(("a root with no sourceDir over a non-app package that holds a Podfile: the package's is not rule 1's",
                  lib["facts"]["ios_dirs"] == ["ios"]))
    refused = run_fs(dict(BASE, **{"react-native.config.js": CFG % b"../native/ios"}))[0]
    cases.append(("a refusal leaves no state: off, then the config gone, recipe RN is the one from before",
                  (refused["recipe"], refused["rn"], run_fs(BASE)[0]["rn"]) == ("off", None, base["rn"])))
    quoted = run_fs(dict(BASE, **{"react-native.config.js": b"module.exports = {'project': {'ios': {'sourceDir': "
                                                              b"'native/ios'}}};", "native/ios/App.swift": b"s"}))[0]
    cases.append(("quoted keys: 'sourceDir' under 'project'.'ios' is read",
                  ("native/ios" in quoted["facts"]["ios_dirs"], "ios" in quoted["facts"]["ios_dirs"],
                   quoted["facts"]["ios_source"]) == (True, True, {"react-native.config.js": "native/ios"})))
    escaped = run_fs(dict(BASE, **{"react-native.config.js": b"module.exports = {project: {ios: {sourceDir: "
                                                               b"'a\\'b/ios'}}};", "a'b/ios/App.swift": b"s"}))[0]
    cases.append(("an escaped quote in a sourceDir is unescaped", escaped["facts"]["ios_source"]
                  == {"react-native.config.js": "a'b/ios"} and "a'b/ios" in escaped["facts"]["ios_dirs"]))
    nested = {"package.json": BASE["package.json"], "package-lock.json": LOCK, "src/App.tsx": b"app",
              "ios/App/App.xcodeproj/project.pbxproj": b"p", "ios/App/Info.plist": b"i"}
    cases.append(("the root's ios/ is rule 1's with no Podfile and its project one level down",
                  {"ios/App/App.xcodeproj/project.pbxproj", "ios/App/Info.plist"} <= run_fs(nested)[1]["1"]))
    latin = b"ios/caf\xe9.m".decode("utf-8", "surrogateescape")  # a non-UTF-8 name, as ls_tree decodes it
    try:
        o, s = run(rows + [(latin, hashlib.sha256(b"m").hexdigest(), "100644")])
        ok = latin in s["1"] and o["rn"] != base["rn"]
    except UnicodeEncodeError:
        ok = False
    cases.append(("a non-UTF-8 path is digested by its bytes", ok))
    try:
        hostile = run_fs(dict(BASE, **{"packages/h/package.json": b'{"pnpm": "x", "dependencies": "react-native"}',
                                        "packages/h/ios/Podfile": b"pod"}))[0]
        ok = "packages/h/ios" not in hostile["facts"]["ios_dirs"]
    except AttributeError:
        ok = False
    cases.append(("a package.json whose pnpm or dependencies is a string: no crash, no app", ok))
    with tempfile.TemporaryDirectory() as root:
        tab = {"package.json": BASE["package.json"], "package-lock.json": LOCK, "ios/Podfile": b"pod",
               "ios/A\tB.m": b"m"}
        for path, body in tab.items():
            (Path(root) / path).parent.mkdir(parents=True, exist_ok=True)
            (Path(root) / path).write_bytes(body)
        tsv = "".join(f"{path}\t{hashlib.sha256(body).hexdigest()}\t100644\n" for path, body in tab.items())
        cli = subprocess.run([sys.executable, "-I", str(Path(__file__).with_name("recipe.py")), "--dir", root],
                             input=tsv, capture_output=True, text=True)
    cases.append(("--dir reads a manifest row whose path holds a tab",
                  cli.returncode == 0 and "ios/A\tB.m" in json.loads(cli.stdout)["paths"]["1"]))
    lib = {"package.json": b'{"name": "rn-lib", "peerDependencies": {"react-native": "*"}}', "package-lock.json": LOCK,
           "RNLib.podspec": b"spec", "ios/RNLib.mm": b"mm", "src/index.ts": b"js",
           "example/package.json": b'{"name": "ex", "dependencies": {"react-native": "0.87.1"}}',
           "example/ios/Podfile": b"pod"}
    cases.append(("a root podspec (a library repo) takes the repo whole in rule 4",
                  {"ios/RNLib.mm", "src/index.ts"} <= run_fs(lib)[1]["4"]))
    yarn = b'"react-native@npm:0.87.1":\n  version: 0.87.1\n'
    cases.append(("yarn berry names react-native", lock_names("yarn.lock", yarn, "react-native")))
    cases.append(("react-native-svg alone is not react-native", not lock_names("yarn.lock", b'"react-native-svg@npm:1":\n',
                                                                              "react-native")))
    lockb = b"#!/usr/bin/env bun\nbun-lockfile-format-v0\n\x02\x00\x00\x00"  # bun.lockb's header, then its strings
    cases.append(("a bun.lockb holding react-native@ names react-native",
                  lock_names("bun.lockb", lockb + b"\x00react-native@0.87.1\x00", "react-native")))
    cases.append(("a bun.lockb holding only react-native-svg@ does not",
                  not lock_names("bun.lockb", lockb + b"\x00react-native-svg@15.16.0\x00", "react-native")))
    pnpm = b"importers:\n  .:\n    dependencies:\n      react-native:\n        specifier: 0.87.1\n"
    cases.append(("pnpm importers name react-native", lock_names("pnpm-lock.yaml", pnpm, "react-native")))
    ws = "packages:\n  - apps/*\npatchedDependencies:\n  foo@1.0.0: patches/foo@1.0.0.patch\nother: 1\n"
    cases.append(("pnpm-workspace.yaml patchedDependencies", workspace_patches(ws) == {"patches/foo@1.0.0.patch"}))
    cases.append(("rule 10's list: .swift, .hpp, .modulemap and an .xcassets/ file are native, .rb, .ts, .json not",
                  [native_ext(p) for p in ("a/B.swift", "c/D.hpp", "e/F.xcassets/G.imageset/Contents.json",
                                           "k/module.modulemap", "fastlane/h.rb", "i.ts", "j.json")]
                  == [True, True, True, True, False, False, False]))
    # One row for each rule clause a change once dropped unseen.
    m = run_fs(MX)[1]
    m_chosen = set().union(*m.values())
    shuffled = run(rows[::-1])[0]
    cases += [
        ("rule 2 takes every lockfile", "package-lock.json" in sel["2"]),
        ("rule 3 takes a pnpm.patchedDependencies path, relative to its package",
         "packages/x/my-patches/foo.patch" in m["3"]),
        ("rule 3 takes a top-level patchedDependencies path (bun)", "packages/y/bp/baz.patch" in m["3"]),
        ("rule 3 takes .yarn/patches/", ".yarn/patches/c.patch" in m["3"]),
        ("rule 3 takes pnpm-workspace.yaml's patchedDependencies", "ws-patches/bar.patch" in m["3"]),
        ("rule 4: a *.podspec below a package's root takes the package whole", "packages/d/src/i.ts" in m["4"]),
        ("rule 4: expo-module.config.json marks a native package", "packages/b/src/i.ts" in m["4"]),
        ("rule 4: codegenConfig marks a native package", "packages/c/src/i.ts" in m["4"]),
        ("rule 4: an apple/ directory marks a native package", "packages/a/src/i.ts" in m["4"]),
        ("rule 4 keys a native package's build/ and Pods/ rows like any row",
         {"packages/d/build/out.o", "packages/d/Pods/P.h"} <= m["4"]),
        ("an app package is rule 1's, not rule 4's: its App.tsx is no input",
         "apps/m/App.tsx" not in m_chosen and "apps/m/ios/Podfile" in m["1"]),
        ("rule 5 takes *.nitro.ts", "src/Foo.nitro.ts" in m["5"]),
        ("rule 6 takes .xcode.env", ".xcode.env" in m["6"]),
        ("rule 6 reads the iOS directory as a home: ios/.xcode.env", "ios/.xcode.env" in m["6"]),
        ("the digests are over sorted rows: reversed rows give the same",
         (shuffled["rn"], shuffled["tree"]) == (base["rn"], base["tree"])),
        (".DS_Store is left out of rule 1", "ios/.DS_Store" not in m_chosen),
        ("ios0/ is not under ios/", "ios0/x.m" not in m["1"]),
    ]
    # where the rules cannot name every native input, the tree is keyed or the recipe off.
    def kind(extra, drop=()):
        o = run_fs({p: b for p, b in dict(BASE, **extra).items() if not p.startswith(tuple(drop) or ("\0",))})[0]
        return o["recipe"], o["rn"] is None, o["facts"].get("tree_because") or o["facts"].get("off")
    cases += [
        ("an Expo config at the root keys the tree",
         kind({"app.json": b'{"expo": {}}'}) == ("tree", True, "an Expo config")),
        ("an Expo config at a package that is no app (its ios/ generated and ignored) keys the tree",
         kind({"apps/x/package.json": b'{"name": "x"}', "apps/x/app.config.ts": b"x"})
         == ("tree", True, "an Expo config")),
        ("an app.json that is not strict JSON keys the tree",
         kind({"app.json": b"{expo: {}}"}) == ("tree", True, "app.json is not a JSON object")),
        ("a package.json that does not parse keys the tree",
         kind({"packages/n/package.json": b"[1, 2"}) == ("tree", True, "packages/n/package.json is not a JSON object")),
        ("patchedDependencies on one line keys the tree",
         kind({"pnpm-workspace.yaml": b"patchedDependencies: {a@1: p.patch}\n"})
         == ("tree", True, "pnpm-workspace.yaml lists patchedDependencies on one line")),
        # three shapes that read as recipe RN and were not.
        ("every name @expo/config resolves is an Expo config",
         [kind({n: b"x"}) for n in ("app.config.mjs", "app.config.cjs", "app.config.mts", "app.config.cts")]
         == [("tree", True, "an Expo config")] * 4),
        ("a config that spreads or requires another file keys the tree",
         [kind({"react-native.config.js": t})[2] for t in (
             b"module.exports = { ...require('./base') };", b"import base from './base';\nexport default base;",
             b"module.exports = {assets: ['./require/...'], /* ...x */ project: {ios: {}}};")]
         == ["react-native.config.js line 1: a spread or a computed key outside the exported dependencies; "
             "react-native.config.js line 1: require('./base'), a module the reader does not read",
             "react-native.config.js line 1: an import of ./base, which the reader does not read; react-native.config.js "
             "line 1: no export; the reader reads one `module.exports = {...}` or `export default {...}`; "
             "react-native.config.js line 2: `base`, a name no const binds", None]),
        ("a lockfile naming expo with no Expo config keys the tree, and with one it is the config's doing",
         [kind(dict({"package-lock.json": LOCK.replace(b"}\n  }", b"},\n    \"node_modules/expo\": {}\n  }")}, **x))
          for x in ({}, {"app.config.js": b"x"})]
         == [("tree", True, "a lockfile or a package.json names expo and no Expo config is in the manifest"),
             ("tree", True, "an Expo config")]),
        # expo named only by a package.json, and an extension in upper case.
        ("a package.json naming expo with no Expo config keys the tree, a peer dependency on it does not",
         [kind({"package.json": b'{"name": "app", "%s": {"react-native": "0.87.1", "expo": "56"}}' % k})[0]
          for k in (b"dependencies", b"devDependencies", b"optionalDependencies", b"peerDependencies")]
         == ["tree"] * 3 + ["rn"]),
        ("rule 10 takes an extension in any case",
         [native_ext(p) for p in ("config/S.XCCONFIG", "a/Images.XCAssets/x.png", "a/B.Swift", "a/b.XCCONFIGS")]
         == [True, True, True, False]),
        ("react-native with no iOS folder in the manifest is off",
         kind({}, drop=("ios/", "packages/lib/example/"))
         == ("off", True, "a lockfile names react-native and no iOS project folder holds a file git lists")),
        ("xcuserdata and .DS_Store are left out of rule 1",
         not {"ios/App.xcodeproj/xcuserdata/me.xcuserdatad/x.plist", "ios/.DS_Store"}
         & run_fs(dict(BASE, **{"ios/App.xcodeproj/xcuserdata/me.xcuserdatad/x.plist": b"u",
                                 "ios/.DS_Store": b"d"}))[1]["1"]),
        ("rule 10 takes a native source outside every folder rule, and its edit moves recipe RN",
         "modules/N/S.swift" in run_fs(dict(BASE, **{"modules/N/S.swift": b"s"}))[1]["10"]
         and run_fs(dict(BASE, **{"modules/N/S.swift": b"s"}))[0]["rn"]
         != run_fs(dict(BASE, **{"modules/N/S.swift": b"t"}))[0]["rn"]),
        ("rule 9 takes a gitlink, and an install marker is an input",
         (run(rows + [("vendor/sub", "a" * 40, "160000"), ("node_modules/.package-lock.json", "b" * 40, "100644"),
                      ("ios/Pods/Manifest.lock", "c" * 40, "100644")])[1]["9"],
          run(rows + [("node_modules/.package-lock.json", "b" * 40, "100644"),
                      ("node_modules/x/Pods/Manifest.lock", "c" * 40, "100644"),
                      ("node_modules/.modules.yaml", "d" * 40, "100644")])[1]["installed"])
         == ({"vendor/sub"}, {"node_modules/.package-lock.json", "node_modules/x/Pods/Manifest.lock"})),
        ("a file, a link and a submodule of one id are three digests",
         len({_r.digest([("x", "1" * 40, m)]) for m in ("100644", "100755", "120000", "160000")}) == 4),
        ("patchedDependencies with a trailing comment is still read", workspace_patches(
            "patchedDependencies: # ours\n  a@1: p/a.patch\n") == {"p/a.patch"}),
    ]
    bad = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("ok   " if ok else "FAIL ") + name)
    print(f"{len(cases) - len(bad)} of {len(cases)} passed")
    return 1 if bad else 0

if __name__ == "__main__":
    sys.exit(main())
