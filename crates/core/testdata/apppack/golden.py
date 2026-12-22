#!/usr/bin/env python3
"""The reference results recipe RN's Rust port is checked against.

    python3 -I crates/core/testdata/apppack/golden.py > crates/core/testdata/apppack/recipe-golden.json
    python3 -I crates/core/testdata/apppack/golden.py config > crates/core/testdata/apppack/config-golden.json

Runs reference/recipe.py beside it, the recipes' reference, over the fixtures of its own table test
(recipe.test.py) and over seeded random texts for the text scans and the strict config reader, and prints what it
answered: the recipe's part, or with `config` the config reader's (every config text and its answer, split off so each
file stays under check.py's size cap). The Rust tests (apppack/recipe_rn/tests.rs, tests_scans.rs) load both: every
fixture's files, and for each the recipe, the two digests, each rule's digest and paths, and each config's answer. Run it
again when the reference changes; a diff in the JSON is a change the port must follow.
"""
import hashlib
import importlib.util
import json
import posixpath
import random
import sys
from pathlib import Path


def _load(name):
    path = Path(__file__).resolve().parent / "reference" / name
    spec = importlib.util.spec_from_file_location(path.stem.replace(".", "_"), path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _text(files):
    return {p: b.decode() for p, b in files.items()}


# The table test's own fixtures, as text: the JSON holds each file's body for the Rust tests to write.
r, _t, configs_test = _load("recipe.py"), _load("recipe.test.py"), _load("configreader.test.py")
LOCK, CFG = _t.LOCK.decode(), _t.CFG.decode()
BASE, APP_M, BROWN = _text(_t.BASE), _text(_t.APP_M), _text(_t.BROWN)
MX = dict(_text(_t.MX), **{
    "packages/z/package.json": '{"name": "z", "dependencies": {"q": "patch:q@npm%3A1#~/zp/q.patch"}}',
    "packages/z/zp/q.patch": "p",
    "ios/App.xcodeproj/xcuserdata/me.xcuserdatad/x.plist": "u",
})
NO_POD = {p: b for p, b in BASE.items() if p != "ios/Podfile"}
# podfile() over bare path lists: (paths, root, nested package roots).
PODFILES = [(["ios/Podfile", "ios/App.swift"], "", []), (["Podfile", "ios/Podfile"], "", []), (["Podfile"], "", []),
            (["a/Podfile", "b/Podfile"], "", []), (["z/Podfile", "a/b/Podfile"], "", []), (["b/Podfile", "a/Podfile"], "", []),
            (["macos/Podfile", "ios/Podfile", "a/Podfile"], "", []), (["a/b/c/d/e/f/g/h/i/Podfile"], "", []),
            (["a/b/c/d/e/f/g/h/i/j/Podfile"], "", []), (["x/.hid/y/Podfile", ".hid/Podfile", "Pods/Podfile"], "", []),
            (["node_modules/x/Podfile", "Carthage/Podfile", "vendor/Podfile", "android/Podfile"], "", []),
            (["example/Podfile", "MyTests/Podfile", "sample/ios/Podfile", "latest/Podfile", "contest/Podfile"], "", []),
            (["IOS/Podfile", "podfile", "x/PODFILE", "Vendor/Podfile", "pods/Podfile"], "", []),
            (["Podfile/x", "a/Podfile/y", "b/Podfile"], "", []), (["iosx/Podfile", "xios/Podfile"], "", []),
            (["ExampleApp/Podfile", "SAMPLE/Podfile", "Testing/Podfile", "prod/Podfile"], "", []),
            (["te\u017ft/Podfile", "\u017fample/Podfile", "x/Podfile.lock", "a/.Podfile"], "", []), (["my app/Podfile"], "", []),
            (["apps/m/ios/Podfile"], "apps/m", []), (["apps/m/Podfile"], "apps/m", []), (["apps/m/x/Podfile", "apps/m/y/Podfile"], "apps/m", []),
            (["pkg/ios/Podfile"], "", ["pkg"]), (["pkg/ios/Podfile"], "", []), (["pkg/ios/Podfile", "ios/Podfile"], "", ["pkg"]),
            (["pkg/a/Podfile", "pkgs/a/Podfile", "b/Podfile"], "", ["pkg"]), ([], "", [])]
ROCK_HEAD = ("import { platformIOS } from '@rock-js/platform-ios';\nimport { platformAndroid } from "
             "'@rock-js/platform-android';\nimport { pluginMetro } from '@rock-js/plugin-metro';\n")
FIXTURES = {
    "base": BASE,
    "mx": MX,
    "rn-config": dict(BASE, **{"package-lock.json": LOCK.replace(
        '}\n  }', '},\n    "node_modules/react-native-config": {}\n  }')}),
    "no-rn": dict(BASE, **{"package-lock.json": '{"packages": {"node_modules/left-pad": {}}}'}),
    "source-dir": dict(BASE, **{"react-native.config.js": CFG % "./native/ios", "native/ios/App.swift": "s"}),
    "source-dir-ts-wins": dict(BASE, **{"react-native.config.js": CFG % "a/ios", "react-native.config.ts": CFG % "b/ios",
                                        "a/ios/A.swift": "s", "b/ios/B.swift": "s"}),
    "dependency-source-dir": dict(BASE, **{"react-native.config.js":
        "module.exports = {project: {android: {}}, dependencies: {foo: {platforms: {ios: {sourceDir: 'v/ios'}}}}};"}),
    "computed-source-dir": dict(BASE, **{"react-native.config.js":
        "const path = require('path');\nmodule.exports = {project: {ios: {sourceDir: path.join(__dirname, 'n/ios')}}};"}),
    "outside-up": dict(BASE, **{"react-native.config.js": CFG % "../native/ios"}),
    "outside-abs": dict(BASE, **{"react-native.config.js": CFG % "/abs/ios"}),
    "empty-source-dir": dict(BASE, **{"react-native.config.js": CFG % "./nowhere/ios", "ios/App.swift": "s"}),
    "root-dot": dict(BASE, **{"react-native.config.js": CFG % "."}),
    "root-dot-slash": dict(BASE, **{"react-native.config.js": CFG % "./"}),
    "root-ios-up": dict(BASE, **{"react-native.config.js": CFG % "ios/.."}),
    "package-dot": dict(BASE, **APP_M, **{"apps/m/react-native.config.js": CFG % "."}),
    "package-own": dict(BASE, **APP_M, **{"apps/m/react-native.config.js": CFG % "../m"}),
    "package-to-root": {"package.json": '{"name": "mono"}', "package-lock.json": LOCK, "Podfile": "pod", **APP_M,
                        "apps/m/react-native.config.js": CFG % "../.."},
    "nested-project": {"package.json": BASE["package.json"], "package-lock.json": LOCK, "src/App.tsx": "app",
                       "ios/App/App.xcodeproj/project.pbxproj": "p", "ios/App/Info.plist": "i"},
    "hostile-json": dict(BASE, **{"packages/h/package.json": '{"pnpm": "x", "dependencies": "react-native"}',
                                  "packages/h/ios/Podfile": "pod", "packages/n/package.json": "[1, 2",
                                  "packages/n/ios/N.m": "m", "packages/o/package.json": "null"}),
    "library": {"package.json": '{"name": "rn-lib", "peerDependencies": {"react-native": "*"}}',
                "package-lock.json": LOCK, "RNLib.podspec": "spec", "ios/RNLib.mm": "mm", "src/index.ts": "js",
                "example/package.json": '{"name": "ex", "dependencies": {"react-native": "0.87.1"}}',
                "example/ios/Podfile": "pod"},
    "expo": dict(BASE, **{"app.json": '{"expo": {"name": "x"}}'}),
    "expo-config-file": dict(BASE, **APP_M, **{"apps/m/app.config.ts": "export default {};"}),
    "bare-app-json": dict(BASE, **{"app.json": '{"name": "x", "displayName": "X"}'}),
    # where the rules cannot name every native input, the tree is keyed or the recipe off.
    "expo-no-ios": {p: b for p, b in dict(BASE, **{"app.json": '{"expo": {}}'}).items() if not p.startswith("ios/")},
    "expo-at-a-package-that-is-no-app": dict(BASE, **{"apps/x/package.json": '{"name": "x"}',
                                                      "apps/x/app.config.ts": "export default {};"}),
    "app-json-not-strict": dict(BASE, **{"app.json": "{expo: {}}"}),
    "workspace-patches-on-one-line": dict(BASE, **{"pnpm-workspace.yaml": "patchedDependencies: {a@1: p.patch}\n"}),
    # every name @expo/config resolves, a config that reads another file, and a
    # lockfile naming expo with no config.
    **{f"expo-config-{ext}": dict(BASE, **{f"app.config.{ext}": "export default {};"})
       for ext in ("mjs", "cjs", "mts", "cts")},
    "config-spreads-a-require": dict(BASE, **{"react-native.config.js": "module.exports = { ...require('./base') };"}),
    "config-imports": dict(BASE, **APP_M, **{"apps/m/react-native.config.mjs": "import b from './b';\nexport default b;"}),
    "config-names-require-in-a-string": dict(BASE, **{"react-native.config.js":
        "module.exports = {assets: ['./require/...'], /* ...x */ project: {ios: {}}};"}),
    "expo-in-the-lockfile": dict(BASE, **{"package-lock.json": LOCK.replace(
        '}\n  }', '},\n    "node_modules/expo": {}\n  }')}),
    "expo-in-the-lockfile-with-a-config": dict(BASE, **{"app.config.js": "x", "package-lock.json": LOCK.replace(
        '}\n  }', '},\n    "node_modules/expo": {}\n  }')}),
    # expo named only by a package.json, by each key that installs and by one that
    # does not, and a native extension in upper case outside the iOS folder.
    **{f"expo-in-package-json-{key}": dict(BASE, **{"package.json":
        '{"name": "app", "%s": {"react-native": "0.87.1", "expo": "56"}}' % key})
       for key in ("dependencies", "devDependencies", "optionalDependencies", "peerDependencies")},
    "native-extension-in-upper-case": dict(BASE, **{"config/S.XCCONFIG": "x", "shared/Images.XCAssets/a.png": "p",
                                                    "config/notes.TXT": "t"}),
    # One fixture for each rule clause a change to the port once dropped unseen.
    "outside-dotdot": dict(BASE, **{"react-native.config.js": CFG % ".."}),
    "outside-abs-in-a-package": dict(BASE, **APP_M, **{"apps/m/react-native.config.js": CFG % "/abs/ios"}),
    "podspec-under-pods": dict(BASE, **{"ios/Pods/Foo/Foo.podspec": "spec", "ios/Pods/Foo/Foo.m": "m",
                                        "vendor/Pods/Bar/Bar.podspec": "spec", "vendor/Pods/Bar/Bar.m": "m"}),
    "app-with-only-a-project": dict(BASE, **{"apps/x/package.json": '{"dependencies": {"react-native": "0.87.1"}}',
                                             "apps/x/ios/X.xcodeproj/project.pbxproj": "p", "apps/x/App.tsx": "js",
                                             "apps/y/package.json": '{"dependencies": {"react-native": "0.87.1"}}',
                                             "apps/y/ios/Sources/Y.swift": "s", "apps/y/App.tsx": "js"}),
    "spec-names": dict(BASE, **{"src/NativeComponent.ts": "s", "src/Native.ts": "s", "src/XNativeComponent.tsx": "s",
                                "src/NativeComponentX.js": "s", "src/Nativ.ts": "s", "src/aNative.ts": "s"}),
    "no-ios-folder": {p: b for p, b in BASE.items() if not p.startswith(("ios/", "packages/lib/example/"))},
    "per-user-state": dict(BASE, **{"ios/App.xcodeproj/xcuserdata/me.xcuserdatad/x.plist": "u", "ios/.DS_Store": "d",
                                    "ios/xcuserdata": "a file of that name", "packages/cam/xcuserdata/s.xcscheme": "u"}),
    "native-outside-the-folders": dict(BASE, **{"modules/NSE/NotificationService.swift": "s",
                                                "assets/App.xcassets/AppIcon.appiconset/Contents.json": "{}",
                                                "shared/Base.xcconfig": "x", "fastlane/utility_fastlane.rb": "r",
                                                "Pods/Local/Local.m": "m", "Sources/Pods/PodList.swift": "s"}),
    # Rule 1 finds the iOS project as the CLI does: the Podfile's directory, `<package>/ios` and the sourceDir.
    "podfile-at-the-root": BROWN,
    "podfiles-the-disk-orders": dict(BROWN, **{"macos/Podfile": "pod"}),
    "podfile-ios-first": dict(BASE, **{"macos/Podfile": "pod", "a/Podfile": "pod"}),
    "podfile-outside-ios-keeps-ios": dict(NO_POD, **{"macos/Podfile": "pod", "macos/App.swift": "s"}),
    "podfile-in-folders-the-cli-skips": dict(NO_POD, **{
        "Pods/Podfile": "pod", "vendor/Podfile": "pod", ".hid/Podfile": "pod", "android/Podfile": "pod",
        "Carthage/Podfile": "pod", "sample/ios/Podfile": "pod", "MyTests/Podfile": "pod", "te\u017ft/Podfile": "pod",
        "a/b/c/d/e/f/g/h/i/j/Podfile": "pod"}),
    "podfile-at-the-depth-bound": dict(NO_POD, **{"a/b/c/d/e/f/g/h/i/Podfile": "pod", "a/b/c/d/e/f/g/h/i/A.swift": "s"}),
    "source-dir-above-the-podfile": dict(BASE, **{"react-native.config.js": CFG % "native", "native/ios/Podfile": "pod",
                                                  "native/ios/App.swift": "s", "native/docs/notes.md": "n"}),
    "podfile-of-a-nested-package": dict(NO_POD, **{"tools/package.json": '{"name": "tools"}', "tools/Podfile": "pod",
                                                   "tools/T.swift": "s"}),
    "app-package-with-a-podfile-at-its-root": dict(BASE, **{
        "apps/n/package.json": '{"name": "n", "dependencies": {"react-native": "0.87.1"}}', "apps/n/Podfile": "pod",
        "apps/n/App/AppDelegate.swift": "s", "apps/n/App.tsx": "js"}),
    # another platform's sourceDir is no doubt, a key JavaScript may read as ios is never
    # another platform's, and a config the scans cannot delimit keys the tree.
    "android-source-dir": dict(BASE, **{"react-native.config.js":
        "module.exports = {project: {android: {sourceDir: './android', appName: 'a'}}};"}),
    "android-computed-source-dir-beside-ios": dict(BASE, **{"react-native.config.js":
        "module.exports = {project: {android: {sourceDir: path.join(a, 'x')}, ios: {sourceDir: './native/ios'}}};",
        "native/ios/App.swift": "s"}),
    "escaped-platform-key": dict(BASE, **{"react-native.config.js":
        "module.exports = {project: {i\\u006fs: {sourceDir: path.join(a, 'b')}}};"}),
    "config-with-a-regular-expression": dict(BASE, **{"react-native.config.js":
        "module.exports = {re: /'/, project: {ios: {sourceDir: dir}}, s: 'x'};"}),
    "config-with-a-plain-template": dict(BASE, **{"react-native.config.js":
        "const at = (n) => `${n}/package.json`;\nmodule.exports = {project: {android: {sourceDir: 'a'}}};"}),
    # The narrowed decision 3 (session 3c): what adds only the environment and what is installed is recipe RN; another
    # Apple platform's sourceDir, Rock and a root outside are not; firebase.json is keyed; the CLI reads .js first.
    "no-flipper-spread": dict(BASE, **{"react-native.config.js": "module.exports = {dependencies: {...(process.env."
        "NO_FLIPPER ? {'react-native-flipper': {platforms: {ios: null}}} : {})}};"}),
    # Corpus rows 27 and 43: a root by require.resolve of a package's name; row 80: of a template in a helper whose
    # every call names a package.
    "path-and-resolved-roots": dict(BASE, **{"react-native.config.cjs": "const path = require(\"node:path\");\n"
        "const extra = process.env.EXTRA_LIBS === \"1\";\nmodule.exports = {project: {android: {sourceDir: "
        "\"./android\"}}, dependencies: {\"lib-a\": {platforms: {android: null}}, ...(extra ? {\"lib-b\": {root: "
        "path.dirname(require.resolve(\"lib-b/package.json\"))}} : {})}};"}),
    "root-resolved-by-template": dict(BASE, **{"react-native.config.js": "const path = require('path');\nconst rootOf = "
        "(name) => path.dirname(require.resolve(`${name}/package.json`, {paths: [__dirname]}));\nmodule.exports = "
        "{dependencies: {'lib-b': {root: rootOf('lib-b')}}};"}),
    "visionos-source-dir": dict(BASE, **{"react-native.config.js":
        "module.exports = {project: {visionos: {sourceDir: './visionos'}}};"}),
    "rock-config": dict(BASE, **{"rock.config.mjs": "export default {};"}),
    "firebase-json": dict(BASE, **{"firebase.json": "{}", "src/firebase.json": "{}"}),
    "dependency-root-outside": dict(BASE, **{"react-native.config.js":
        "module.exports = {dependencies: {x: {root: '../shared/x'}}};"}),
    "env-read-whole": dict(BASE, **{"react-native.config.js": "module.exports = {x: process.env[k]};"}),
    "config-js-then-others": dict(BASE, **{"react-native.config.cjs": CFG % "c/ios", "react-native.config.mjs":
        "export default " + (CFG % "m/ios").split("= ", 1)[1], "c/ios/C.swift": "s", "m/ios/M.swift": "s"}),
    # Rock (session 3c): a literal platformIOS sourceDir joins rule 1; one the scan cannot read is a doubt.
    "rock-literal-source-dir": dict(BASE, **{"rock.config.mjs": ROCK_HEAD + "export default {\n  bundler: pluginMetro(),"
        "\n  platforms: {\n    ios: platformIOS({ sourceDir: './native/ios' }),\n  },\n  usePrebuiltRNCore: false,\n};\n",
        "native/ios/Podfile": "pod", "native/ios/App.swift": "s"}),
    "rock-computed-source-dir": dict(BASE, **{"rock.config.mjs": ROCK_HEAD + "export default {\n  platforms: {\n    "
        "ios: platformIOS({ sourceDir: path.join('a', 'ios') }),\n  },\n};\n"}),
    "rn-config-env": dict(BASE, **{"package-lock.json": LOCK.replace('}\n  }', '},\n    "node_modules/react-native-config": '
        '{}\n  }'), "react-native.config.js": "module.exports = {dependencies: {x: {platforms: {ios: process.env.NO_X "
        "? null : {}}}}};"}),
}
# Rows a file's bytes do not give: a submodule's commit, and the install markers the tool's manifest adds.
EXTRA = {
    "gitlink-and-markers": [("Mobile-Expensify", "c" * 40, "160000"), ("node_modules/sub", "d" * 40, "160000"),
                            ("node_modules/.package-lock.json", "1" * 40, "100644"),
                            ("node_modules/.pnpm/lock.yaml", "2" * 40, "100644"),
                            ("node_modules/x/node_modules/.yarn-state.yml", "3" * 40, "100644"),
                            ("packages/cam/node_modules/.yarn-integrity", "4" * 40, "100644"),
                            ("node_modules/.modules.yaml", "5" * 40, "100644"),
                            ("my_node_modules/.yarn-integrity", "6" * 40, "100644"),
                            ("ios/Pods/Manifest.lock", "7" * 40, "100644"), ("Pods/Manifest.lock", "8" * 40, "100644"),
                            ("ios/link", "9" * 40, "120000")],
}


LOCK_NAMES = ("react-native", "react-native-config", "expo")


def rows(files, exec_path=None):
    return [(p, hashlib.sha256(b.encode()).hexdigest(), "100755" if p == exec_path else "100644")
            for p, b in files.items()]


def run(files, exec_path=None, extra=()):
    rs = rows(files, exec_path) + list(extra)
    out, sel = r.recipe(rs, lambda p: files[p].encode() if p in files else None)
    f = out["facts"]
    return {"recipe": out["recipe"], "rn": out["rn"], "tree": out["tree"], "rules": out["rules"],
            "paths": {k: sorted(v) for k, v in sel.items()}, "ios_dirs": f["ios_dirs"],
            "native_packages": f.get("native_packages", []), "expo_config": f["expo_config"], "off": f.get("off"),
            "tree_because": f["tree_because"], "env": f.get("env", [])}


def soup(rng, tokens, n):
    return "".join(rng.choice(tokens) for _ in range(rng.randint(1, n)))


def main():
    rng = random.Random(20261113)
    lock_tokens = ["react-native", "react-native-config", "@", '"', " ", "\n", ":", "/", "0", "7", "node_modules/",
                   '": {', '"version"', "\t", "-svg", "\x00", '": ["', ".", "x", "{\n  ", "  ", "\r", "_", "-"]
    locks = [LOCK, '"react-native@npm:0.87.1":\n  version: 0.87.1\n', '"react-native-svg@npm:1":\n',
             "importers:\n  .:\n    dependencies:\n      react-native:\n        specifier: 0.87.1\n",
             "packages:\n\n  /react-native@0.87.1:\n", "packages:\n  react-native@0.87.1(react@19):\n",
             '{\n  "dependencies": {\n    "react-native": {\n      "version": "0.60.0"\n    }\n  }\n}',
             '"react-native": ["react-native@0.87.1", "", {}, "sha"]', "react-native@^0.70.0:\n  version \"0.70.1\"\n",
             "#!/usr/bin/env bun\nbun-lockfile-format-v0\n\x02\x00\x00\x00\x00react-native@0.87.1\x00",
             "#!/usr/bin/env bun\nbun-lockfile-format-v0\n\x02\x00\x00\x00\x00react-native-svg@15.16.0\x00",
             "  react-native: \n", "  react-native: 1\n", "react-native:\n", "\n react-native:", "", "react-native",
             "x  react-native@0.87.1\n", "importers:\nreact-native:\n"]  # spaces with no line start; a start, no space
    locks += [soup(rng, lock_tokens, 14) for _ in range(600)]
    locks += [soup(rng, lock_tokens, 4) + "react-native" + soup(rng, lock_tokens, 4) for _ in range(600)]
    sd_tokens = ["sourceDir", ":", " ", "{", "}", "'", '"', "`", "project", "ios", "dependencies", "dependency", "//",
                 "/*", "*/", "\n", "\\", "a/b", ",", "_", "$", "x", "'sourceDir'", '"sourceDir"', "project: {",
                 "ios: {", "é", "1"]
    configs = [CFG % "./native/ios", "module.exports = {'project': {'ios': {'sourceDir': 'native/ios'}}};",
               "module.exports = {project: {ios: {sourceDir: 'a\\'b/ios'}}};",
               "module.exports = {project: {ios: {\n  // sourceDir: './legacy/ios',\n  /* sourceDir: './old/ios' */\n}}};",
               "module.exports = {project: {ios: {sourceDir: `t/ios`}}};", "module.exports = {project: {ios: {sourceDir: ''}}};",
               "module.exports = {project: {ios: {sourceDir: 'a\\\\b'}}};", "module.exports = {project: {ios: {sourceDir}}};",
               "const sourceDir = 'x';", "module.exports = {project: {android: {sourceDir: 'android'}}};",
               "module.exports = {project: {ios: {sourceDir: 'one'}, x: {ios: {sourceDir: 'two'}}}};",
               "module.exports = {project: {ios: {sourceDir: 'one'}}, project: {ios: {sourceDir: 'two'}}};",
               "module.exports = {project: {ios: {sourceDir: 'a\\\nb'}}};", "x = {mysourceDir: 1, sourceDirs: 2};", ""]
    configs += [soup(rng, sd_tokens, 16) for _ in range(900)]
    configs += ["x = {project: {ios: {" + soup(rng, sd_tokens, 3) + "sourceDir" + soup(rng, sd_tokens, 6) + "}}}"
                for _ in range(900)]
    lit_tokens = ["a", "/", ".", "\\'", "\\\\", "b", " ", '"', "}", "{", "//", "/*", "\\n", "é"]
    configs += [pre + "x = {project: {ios: {sourceDir: '" + soup(rng, lit_tokens, 6) + "'}}}"
                for pre in ("", "// {\n", "y = {a: '}'};", "/* { */") for _ in range(100)]
    configs += ["x = {" + soup(rng, sd_tokens, 5) + "sourceDir: 'v/ios'" + soup(rng, sd_tokens, 5) + "}"
                for _ in range(600)]
    yamls = ["patchedDependencies: {a@1: p.patch}\n", "patchedDependencies:   # ours\n  a@1: p.patch\n",
             "patchedDependencies: #x\r\n  a@1: p.patch\r\n", "  patchedDependencies:\n  a@1: p.patch\n",
             "packages:\n  - apps/*\npatchedDependencies:\n  foo@1.0.0: patches/foo@1.0.0.patch\nother: 1\n",
             "patchedDependencies: \n  'a@1': \"p/a.patch\"\n\n  b@2: ./q/../r.patch\n# done\n  c@3: never.patch\n",
             "patchedDependencies:\n  nocolon\n  empty:\n", "patchedDependencies: {}\n  a: b\n", ""]
    yaml_tokens = ["patchedDependencies:", "\n", " ", "  ", "a@1", ":", "p/x.patch", "'", '"', "#", "../", "./", "other:"]
    yamls += [soup(rng, yaml_tokens, 12) for _ in range(300)]
    norm_tokens = ["/", ".", "..", "a", "b", "//", "./", "../"]
    norms = ["", ".", "/", "//", "///", "a/../..", "/..", "//..", "a//b/./c/..", "../a", "a/b/../../.."]
    norms += [soup(rng, norm_tokens, 8) for _ in range(300)]
    # Drawn last, so the cases above stay the ones the file has held.
    re_tokens = ["...", "..", ".", "require", "import", "required", "$require", "_import", "(", ")", " ", "\n", "'",
                 '"', "`", "//", "/*", "*/", "\\", "x", "{", "}", "é", "1"]
    elsewhere = ["module.exports = { ...require('./base') };", "import base from './base';", "const x = 'require';",
                 "// require('x')\n", "/* ... */", "x = [...y]", "x = '...'", "requires = 1", "a.require(1)", "re\nquire",
                 "import('x')", "x.important", "`${require}`", "1..2", ""]
    elsewhere += [soup(rng, re_tokens, 10) for _ in range(900)]
    # Drawn after every list above so those stay the cases the file has held: another
    # platform's sourceDir, keys the scan cannot read whole, and texts the scans cannot delimit (plain).
    p_tokens = ["sourceDir", ": ", ":", "{", "}", "project", "android", "ios", "macos", "'", '"', "`", "${", "/", "//",
                "/*", "*/", "\\", "\\u006f", "x", "\n", ",", "\u00e9", "[", "]", " ", "$", "dependencies", "a/b"]
    platform = ["module.exports = {project: {android: {sourceDir: './android'}}};",
                "module.exports = {project: {android: {sourceDir: x}, ios: {sourceDir: 'n/ios'}}};",
                "module.exports = {project: {i\\u006fs: {sourceDir: x}}};", "module.exports = {project: {'i\\x6fs': {sourceDir: x}}};",
                "module.exports = {project: {ios:" + " " * 197 + "{sourceDir: x}}};",
                "module.exports = {project: {ios:" + " " * 196 + "{sourceDir: x}}};",
                "module.exports = {project: {\u00e9ios: {sourceDir: 'x'}}};", "module.exports = {project: {1ios: {sourceDir: 'x'}}};",
                "module.exports = {project: {[p]: {sourceDir: x}}};", "module.exports = {sourceDir: 'x'};",
                "module.exports = {project: {ios: {sourceDir}}};", "x = `${a}/b`; y = `${ {a: 1}.a }`; z = `\\${`;",
                "x = `${ '`' }`", "x = `${`a`}`", "x = /re/", "x = 1 / 2", "/* open", "'open", "`${", "`${}`", "`$${a}`"]
    platform += ["x = {project: {" + soup(rng, p_tokens, 4) + ": {sourceDir: " + soup(rng, p_tokens, 3) + "}}}"
                 for _ in range(600)]
    platform += [soup(rng, p_tokens, 14) for _ in range(600)]
    # Drawn after every list above: each lockfile format's own shapes, and the places a name
    # appears without being installed (a peer's meta, a catalog, an override, a patch's key, a nested install).
    y_tokens = ["packages:", "snapshots:", "importers:", "dependencies:", "devDependencies:", "peerDependencies:",
                "peerDependenciesMeta:", "catalogs:", "overrides:", "patchedDependencies:", "\n", "  ", "    ", "  - ",
                "react-native", "expo", "react-native-config", ":", ": ", "/", "@", "0", "7", "'", '"', ",", "#",
                "\r", "\t", "node_modules/", '": ["', '": {', '"version"', "{\n  ", "\x00", "x"]
    locks += [soup(rng, y_tokens, 18) for _ in range(900)]
    # what a config reads, by position, over the old reads_elsewhere texts, the made-up
    # corpus shapes and a batch of the words that reach outside, drawn after every list above.
    c = r.configrules
    shapes = [t for t in (configs_test.RN + configs_test.TREE + configs_test.OFF)]
    r_tokens = ["require", "(", ")", "'path'", "'node:path'", "'fs'", "'process'", ".resolve", "import", "process",
                ".env", ".A", "['B']", "?.", "module", ".exports", "dependencies", ": {", "{", "}", "...", "[", "]",
                ":", ",", " ", "\n", "eval", "this", "global", "root", "'x'", "x", "=", ";", "\\u0041", "'a\\u0041'",
                "process.env.A", "process.env['B']", "process.env?.C", "process.env[k]"]
    roots = ["module.exports = {dependencies: {x: {root: '../outside/x'}, 'y-z': {root: \"libs/y\"}, w: {root: p}}};",
             "module.exports = {dependencies: {x: {platforms: {root: 'no'}}}, root: 'no'};"]
    reads_texts = elsewhere + shapes + roots + [soup(rng, r_tokens, 16) for _ in range(900)]
    # Rock configs: the made-up shapes of tests_rock.rs, then a batch of their tokens, drawn after every list above.
    k_tokens = ["import", "{", "}", "platformIOS", "platformAndroid", "pluginMetro", "custom", ",", "from",
                "'@rock-js/platform-ios'", "'@rock-js/plugin-metro'", "'my-plugin'", ";", "\n", " ", "export", "default",
                "platforms", "ios", "android", ":", "(", ")", "sourceDir", "'./native/ios'", "root", "'./app'", "plugins",
                "[", "]", "bundler", "true", "null", "usePrebuiltRNCore", "...", "x", "as", "1"]
    rocks = [ROCK_HEAD + "export default {\n  bundler: pluginMetro(),\n  platforms: {\n    ios: platformIOS({ sourceDir: "
             "'./native/ios' }),\n    android: platformAndroid({ sourceDir: 'droid', appName: 'a' }),\n  },\n  "
             "remoteCacheProvider: null,\n  usePrebuiltRNCore: false,\n  fingerprint: { extraSources: ['x'] },\n};\n",
             ROCK_HEAD + "export default { platforms: { ios: platformIOS() } };",
             ROCK_HEAD + "export default { root: './app', platforms: { ios: platformIOS({ sourceDir: 'ios' }) } };",
             ROCK_HEAD + "export default { platforms: { ios: platformIOS({ ...base }) } };",
             ROCK_HEAD + "export default { platforms: { ios: platformIOS(), tv: platformIOS() } };",
             "import { platformIOS as apple } from '@rock-js/platform-ios';\nexport default { platforms: { ios: apple() } };",
             ROCK_HEAD + "const x = 1;\nexport default {};", "module.exports = {};", "export default {}", ""]
    rocks += [ROCK_HEAD + soup(rng, k_tokens, 20) for _ in range(500)]
    rocks += ["export default {" + soup(rng, k_tokens, 12) + "}" for _ in range(300)]
    locks += [  # each format's real shape, made up: the project's install, a peer's meta, a catalog, a nested install
        "lockfileVersion: 5.4\n\nspecifiers:\n  react-native: 0.71.3\n\ndependencies:\n  react-native: 0.71.3_react@18.2.0\n"
        "\npackages:\n\n  /react-native-config/1.5.0:\n    dev: false\n\n  /lib/8.0.5:\n    peerDependenciesMeta:\n"
        "      expo:\n        optional: true\n",
        "lockfileVersion: '6.0'\n\ndependencies:\n  react-native:\n    specifier: 0.72.4\n    version: 0.72.4\n\npackages:\n\n"
        "  /lib@5.0.0:\n    dependencies:\n      expo: 49.0.0\n",
        "lockfileVersion: '9.0'\n\ncatalogs:\n  default:\n    expo:\n      specifier: 52.0.0\n\noverrides:\n  expo@51.0.0: 52.0.0\n"
        "\npatchedDependencies:\n  react-native-config@1.5.3:\n    hash: 01\n\nimporters:\n\n  apps/m:\n    dependencies:\n"
        "      react-native:\n        specifier: 0.76.1\n        version: 0.76.1\n\nsnapshots:\n\n  'react-native@0.76.1':\n"
        "    dependencies:\n      react: 18.3.1\n",
        "# yarn lockfile v1\n\n\n\"@scope/x@1.0.0\", react-native@^0.70.0:\n  version \"0.70.1\"\n\n\"rn@npm:expo@49\":\n  version \"49\"\n",
        "__metadata:\n  version: 8\n\n\"react-native-config@npm:1.5.3\":\n  peerDependenciesMeta:\n    react-native:\n      optional: true\n"
        "  dependenciesMeta:\n    expo:\n      built: false\n",
        '{\n  "lockfileVersion": 3,\n  "packages": {\n    "": {"peerDependencies": {"expo": "*"}},\n'
        '    "node_modules/react-native": {"version": "0.76.1"},\n    "node_modules/a/node_modules/react-native-config": {}\n  }\n}\n',
        '{\n  "lockfileVersion": 1,\n  "dependencies": {\n    "expo": {\n      "version": "49.0.0"\n    }\n  }\n}\n',
        '{\n  "lockfileVersion": 1,\n  "workspaces": {"": {"optionalPeers": ["expo"]}},\n  "packages": {\n'
        '    "react-native": ["react-native@0.76.1", "", {}, "sha"],\n    "a/react-native-config": ["react-native-config@1.5.3"],\n  }\n}\n']
    # its adversarial configs, lockfiles and rock configs, as the reference tests hold them,
    # after every list above.
    hidden = [t for _, t, _ in configs_test.HIDDEN]
    reads_texts += hidden + [t for _, t, _ in _load("confighelper.test.py").HELPER]
    locks += [t for _, t, *_ in _load("scans.test.py").TABLE]
    rocks += [t for t, _ in _load("rockconfig.test.py").EXACT]
    # The strict reader: each production of the grammar and its nearest negative, and the review fixtures' configs.
    grammar = [t for g in configs_test.GRAMMAR for t in (g["accept"], g["reject"])]
    reviews = [t for f in configs_test.REVIEWS for t in f["configs"].values()]
    rocks += [t for f in configs_test.REVIEWS for t in f.get("rock", {}).values()]
    # And the places: each way a folder is spelled, configplaces.test.py's, after every list above.
    config_texts = list(dict.fromkeys(configs + elsewhere + platform + reads_texts + grammar + reviews
                                      + _load("configplaces.test.py").TEXTS))
    out = {
        "fixtures": {name: {"files": files, "expect": run(files)} for name, files in FIXTURES.items()},
        "extra": {name: {"rows": [list(row) for row in extra], "expect": run(BASE, extra=extra)}
                  for name, extra in EXTRA.items()},
        "exec": {"path": "ios/Podfile", "expect": run(BASE, "ios/Podfile")},
        # Each text read as each lockfile: [react-native, react-native-config, expo], a lockfile left out answering no
        # for all three.
        "lock_names": [[t, {f: a for f, a in ((f, [r.lock_names(f, t.encode(), n) for n in LOCK_NAMES])
                                              for f in sorted(r.LOCKFILES)) if any(a)}] for t in locks],
        "config": [[t, {"doubts": got["doubts"], "offs": got["offs"], "env": sorted(got["env"]), "sd": got["ios_source"],
                        "places": [[what, list(where)] for what, where in got["places"]], "resolves": sorted(got["resolves"]),
                        **({"podspecs": got["podspecs"]} if got["podspecs"] else {})}] for t, got in ((t, c.read(t)) for t in config_texts)],
        "rock": [[t, (lambda g: g if isinstance(g, str) else list(g))(r.rockconfig.rock(t))] for t in rocks],
        "podfile": [[ps, root, nested, list(r.podfile(sorted(ps), root, set(nested)))] for ps, root, nested in PODFILES],
        "workspace_patches": [[t, None if r.workspace_patches(t) is None else sorted(r.workspace_patches(t))]
                              for t in yamls],
        "normpath": [[t, posixpath.normpath(t)] for t in norms],
        "patched_paths": [[d, p, sorted(r.patched_paths(d, json.loads(p)))] for d, p in (
            ("", MX["packages/x/package.json"]), ("packages/y", MX["packages/y/package.json"]),
            ("packages/z", MX["packages/z/package.json"]),
            ("b", '{"dependencies": {"q": "patch:q@1#~/a/~/b.patch", "r": "patch:r@1#x~/y.patch"}}'),
            ("a", '{"resolutions": {"x": "patch:x@1#./p.patch", "y": "patch:#no", "z": "patch:z#", "w": 1},'
                  ' "overrides": {"v": "patch:v@1#../../up.patch"}, "pnpm": {"patchedDependencies": {"k": 2}}}'))],
    }
    config = {"config": out.pop("config")}
    json.dump(config if sys.argv[1:] == ["config"] else out, sys.stdout, indent=0, sort_keys=True, ensure_ascii=True)
    print()


if __name__ == "__main__":
    main()
