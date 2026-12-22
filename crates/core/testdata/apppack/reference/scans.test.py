#!/usr/bin/env python3
"""The table test of scans.py's lock_names: python3 -I scans.test.py (exit 1 on any failing case).

Each row is a made-up lockfile in its format's real shape: installed where the format records an install, and never
where a name appears without one; an alias installs its target. The Rust port is checked on the same shapes by
apppack/recipe_rn/tests_lock.rs.
"""
import importlib.util
import sys
from pathlib import Path

_spec = importlib.util.spec_from_file_location("scans", Path(__file__).with_name("scans.py"))
_s = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_s)

PNPM, YARN, NPM, BUN = "pnpm-lock.yaml", "yarn.lock", "package-lock.json", "bun.lock"
TABLE = [
    (PNPM, "lockfileVersion: 5.4\n\ndependencies:\n  react-native: 0.71.3_react@18.2.0\n", "react-native", True,
     "pnpm 5.4: a dependency of the project"),
    (PNPM, "lockfileVersion: 5.4\n\npackages:\n\n  /react-native-config/1.5.0:\n    dev: false\n", "react-native-config",
     True, "pnpm 5.4: a package's key"),
    (PNPM, "lockfileVersion: 5.4\n\nspecifiers:\n  react-native: 0.71.3\n", "react-native", False,
     "pnpm 5.4: a specifier alone"),
    (PNPM, "lockfileVersion: '6.0'\n\ndependencies:\n  react-native:\n    specifier: 0.72.4\n", "react-native", True,
     "pnpm 6: a dependency of the project"),
    (PNPM, "lockfileVersion: '6.0'\n\npackages:\n\n  /react-native@0.72.4(react@18.2.0):\n    dev: false\n",
     "react-native", True, "pnpm 6: a package's key"),
    (PNPM, "packages:\n\n  /lib@5.0.0:\n    peerDependenciesMeta:\n      expo:\n        optional: true\n", "expo", False,
     "pnpm 6: an optional peer's meta"),
    (PNPM, "time:\n  /react-native@0.72.4: '2023-08-01'\n", "react-native", False, "pnpm 6: a time stamp"),
    (PNPM, "importers:\n\n  .:\n    dependencies:\n      react-native:\n        specifier: 0.76.1\n", "react-native",
     True, "pnpm 9: a dependency of an importer"),
    (PNPM, "snapshots:\n\n  react-native@0.76.1(react@18.3.1):\n    dependencies:\n      react: 18.3.1\n",
     "react-native", True, "pnpm 9: a snapshot's key"),
    (PNPM, "catalogs:\n  default:\n    react-native:\n      specifier: 0.76.1\n", "react-native", False,
     "pnpm 9: a catalog's entry"),
    (PNPM, "overrides:\n  react-native: 0.76.1\n  expo@51.0.0: 52.0.0\n", "expo", False, "pnpm 9: an override"),
    (PNPM, "patchedDependencies:\n  react-native@0.76.1:\n    hash: 01\n", "react-native", False,
     "pnpm 9: a patch's key"),
    (PNPM, "importers:\n\n  .:\n    dependencies:\n      rn:\n        specifier: npm:react-native@0.76.1\n",
     "react-native", True, "pnpm 9: an alias installs its target, its specifier names it"),
    (YARN, "react-native@^0.70.0:\n  version \"0.70.1\"\n", "react-native", True, "yarn 1: an entry"),
    (YARN, "\"@scope/x@1.0.0\", react-native-config@^1.5.0:\n  version \"1.5.0\"\n", "react-native-config", True,
     "yarn 1: the second descriptor of an entry line"),
    (YARN, "\"rn@npm:react-native@0.70.0\":\n  version \"0.70.0\"\n", "react-native", True, "yarn 1: an alias installs its target"),
    (YARN, "\"lib@npm:8.0.5\":\n  peerDependenciesMeta:\n    react-native:\n      optional: true\n", "react-native",
     False, "berry: an optional peer's meta"),
    (YARN, "\"app@workspace:.\":\n  dependenciesMeta:\n    expo:\n      built: false\n", "expo", False,
     "berry: a dependency's meta"),
    (NPM, "{\n  \"packages\": {\n    \"node_modules/a/node_modules/expo\": {}\n  }\n}\n", "expo", True,
     "npm 3: a nested install"),
    (NPM, "{\n  \"packages\": {\n    \"\": {\"peerDependenciesMeta\": {\"react-native\": {\"optional\": true}}}\n  }\n}\n",
     "react-native", False, "npm 3: the project's optional peer"),
    (NPM, "{\n  \"dependencies\": {\n    \"react-native\": {\n      \"version\": \"0.60.0\"\n    }\n  }\n}\n",
     "react-native", True, "npm 1: a dependency with its version"),
    (BUN, "{\n  \"packages\": {\n    \"a/expo\": [\"expo@52.0.0\", \"\", {}, \"s\"],\n  }\n}\n", "expo", True,
     "bun: a nested install"),
    (BUN, "{\n  \"workspaces\": {\"\": {\"optionalPeers\": [\"react-native\"]}},\n}\n", "react-native", False,
     "bun: an optional peer"),
    (YARN, "dependencies:\n  react-native: 0.71.3\n", "react-native", False, "a pnpm shape in a yarn.lock"),
    (PNPM, "react-native@^0.70.0:\n  version \"0.70.1\"\n", "react-native", False, "a yarn shape in a pnpm-lock.yaml"),
    # An alias installs its target's code under the alias's name: autolinking links it and its build phases run
    # (react-native-config's reads .env), so the target counts in every format.
    (PNPM, "lockfileVersion: 5.4\n\ndependencies:\n  rnc: /react-native-config/1.5.0\n", "react-native-config", True,
     "pnpm 5.4: an alias's value is its target's path"),
    (PNPM, "lockfileVersion: '6.0'\n\ndependencies:\n  rnc:\n    specifier: npm:react-native-config@1.5.0\n    version: "
     "/react-native-config@1.5.0\n", "react-native-config", True, "pnpm 6: an alias's version is its target's path"),
    (PNPM, "importers:\n  .:\n    dependencies:\n      rnc:\n        specifier: npm:react-native-config@1.5.0\n        "
     "version: react-native-config@1.5.0\n", "react-native-config", True, "pnpm 9: an alias's version is its target's"),
    (YARN, "\"rnc@npm:react-native-config@1.5.0\":\n  version: 1.5.0\n  resolution: \"react-native-config@npm:1.5.0\"\n",
     "react-native-config", True, "berry: an alias's descriptor names its target"),
    (YARN, "# yarn lockfile v1\n\n\nrnc@npm:react-native-config@^1.5.0:\n  version \"1.5.0\"\n", "react-native-config",
     True, "yarn 1: an unquoted alias's descriptor names its target"),
    (NPM, "{\n  \"packages\": {\n    \"node_modules/rnc\": {\n      \"name\": \"react-native-config\",\n      \"version\": "
     "\"1.5.0\"\n    }\n  }\n}\n", "react-native-config", True, "package-lock 3: an alias's entry names its target"),
    (NPM, "{\n  \"dependencies\": {\n    \"rnc\": {\n      \"version\": \"npm:react-native-config@1.5.0\"\n    }\n  }\n}\n",
     "react-native-config", True, "package-lock 1: an alias's version names its target"),
    (BUN, "{\n  \"packages\": {\n    \"rnc\": [\"react-native-config@1.5.0\", \"\", {}, \"sha512-x\"],\n  }\n}\n",
     "react-native-config", True, "bun: an alias's entry names its target"),
    # A package named `dependencies` under a peer's meta is no dependencies block.
    (PNPM, "packages:\n  foo@1.0.0:\n    peerDependenciesMeta:\n      dependencies:\n        react-native: x\n",
     "react-native", False, "pnpm: a peer's meta for a package named dependencies"),
    (PNPM, "importers:\n  .:\n    dependencies:\n      packages:\n        specifier: 1.0.0\n        version: 1.0.0\n    "
     "peerDependencies:\n      react-native@0.76.0: x\n", "react-native", False, "pnpm: a dependency named packages, and a peer"),
    # A flow mapping the line scan does not read counts: a missed react-native-config would leave .env unkeyed.
    (PNPM, "importers:\n  .:\n    dependencies: {react-native-config: {specifier: 1.5.0, version: 1.5.0}}\n",
     "react-native-config", True, "pnpm: a dependencies block as a flow mapping"),
]


def main():
    cases = [(f"{why}: {'installed' if want else 'not installed'}", _s.lock_names(f, t.encode(), n) == want)
             for f, t, n, want, why in TABLE]
    bad = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("ok   " if ok else "FAIL ") + name)
    print(f"{len(cases) - len(bad)} of {len(cases)} passed")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
