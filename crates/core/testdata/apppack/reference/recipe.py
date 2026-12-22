#!/usr/bin/env python3
"""Recipe RN and recipe tree over a manifest of (path, id, mode) rows.

    python3 -I recipe.py --git <repo> <commit>      rows from `git ls-tree -r`, config files by `git cat-file`
    python3 -I recipe.py --dir <root> < rows.tsv    rows as path<TAB>id<TAB>mode (manifest.py), config files from <root>
    python3 -I recipe.test.py                       the table test

Prints one JSON object: the native-input digest of recipe RN, the digest of recipe tree (every row), the paths each
rule selected, and the milliseconds. `recipe` says which keys the checkout: "rn"; "tree" when no lockfile names
react-native, or when the rules cannot be trusted to name every native input (facts.tree_because: an Expo config at
any package root, a doubt configrules.read_config raises over a react-native.config.*, a config that does not parse);
"off" with reason "no_recipe" (facts.off: an iOS project outside the workspace or holding no file, or react-native
with no iOS folder in the manifest). `rn` is null unless recipe is "rn". A row's id is a git blob id or a SHA-256;
either moves when the bytes move. Rules 7 and 8 are left out and named in `left_out`: 7 (`nativeInputs:` globs from the repo's setup file,
which no repo has yet) and 8 (Expo's own hash). The Rust port (crates/core/src/apppack/recipe_rn.rs) is
checked against this file's answers rule by rule: change both together.
"""
import argparse
import bisect
import hashlib
import importlib.util
import json
import re
import subprocess
import sys
import time
from pathlib import Path
from posixpath import basename, dirname, join, normpath

def _beside(name):
    """A module beside this file, loaded by path since `python3 -I` leaves the script's folder off sys.path."""
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(f"{name}.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

# The text scans of lockfiles and patches are scans.py; the Podfile the CLI finds (rule 1) is iosproject.py's, and what
# a config tells the rules configrules.py's, by configreader.py's strict reader.
scans, iosproject, configrules, rockconfig = (_beside(n) for n in ("scans", "iosproject", "configrules", "rockconfig"))
lock_names, obj, patched_paths, workspace_patches = scans.lock_names, scans.obj, scans.patched_paths, scans.workspace_patches
source_dirs, podfile, joined = configrules.source_dirs, iosproject.podfile, configrules.joined
ROCK_CONFIGS, rock_union = rockconfig.ROCK_CONFIGS, rockconfig.rock_union

LOCKFILES = {"pnpm-lock.yaml", "package-lock.json", "yarn.lock", "bun.lock", "bun.lockb"}
# Rule 1 and rule 4: Xcode's per-user state, never an input. A row under Pods/, build/ or DerivedData/ is one the
# manifest lists (committed, or not ignored), so it is keyed like any other: a build's outputs are left out where
# they are ignored, never by a folder's name (a committed pod patched in place hit).
PER_USER = "xcuserdata"
# What each package manager and CocoaPods write to say what they installed (the tool's manifest adds them).
MARKERS = ("node_modules/.package-lock.json", "node_modules/.yarn-integrity", "node_modules/.yarn-state.yml",
           "node_modules/.pnpm/lock.yaml", "Pods/Manifest.lock")
# Rule 6: the config and pin files, at the repo root, a package root or the iOS project directory.
# An Expo config, as @expo/config resolves one: `./app.config` with each of DYNAMIC_CONFIG_EXTS, then
# `app.config.json` (expo/expo packages/@expo/config/src/Config.ts, read 2026-11-14); `app.json` is read for its key.
EXPO_CONFIGS = ("app.config.ts", "app.config.mts", "app.config.cts", "app.config.mjs", "app.config.cjs",
                "app.config.js", "app.config.json")
CONFIGS = {"react-native.config.js", "react-native.config.cjs", "react-native.config.mjs", "react-native.config.ts",
           "app.json", *EXPO_CONFIGS, ".xcode.env", "Gemfile", "Gemfile.lock",
           ".ruby-version", ".xcode-version", ".nvmrc", ".node-version"}
# Rule 5: React Native's own test on the basename (react-native-codegen combine-utils.js L33 at f480836a), a prefix
# test, so `FooNativeComponent.ios.ts` (a platform spec codegen reads) is taken; the anchored
# `^(Native.+|.+NativeComponent)\.(js|jsx|ts|tsx)$` would drop it.
SPEC = re.compile(r"^(Native.+|.+NativeComponent)")
SPEC_EXT = (".js", ".jsx", ".ts", ".tsx")
# Rule 10's native source extensions, one list: `.xcassets/` is a directory, so a file under one
# counts, and its "`.plist` outside `ios/`" is every `.plist` here, since rule 1 takes `ios/` whole. select() does not
# apply rule 10.
NATIVE_EXT = (".swift", ".m", ".mm", ".h", ".hpp", ".c", ".cpp", ".cc", ".podspec", ".xcconfig", ".entitlements",
              ".plist", ".storyboard", ".xib", ".xcassets/", ".modulemap", ".xcprivacy", ".pbxproj")
ASCII_LOWER = {c: c + 32 for c in range(ord("A"), ord("Z") + 1)}
# Where a package.json names what it installs: a dependency added and not yet installed is in no lockfile.
INSTALLS = ("dependencies", "devDependencies", "optionalDependencies")
LEFT_OUT = ["rule 7: the repo's `nativeInputs:` globs (no setup file exists yet)",
            "rule 8: Expo's own fingerprint hash (a Node process): a project with an Expo config is keyed by the tree"]

# unbounded, one entry per (lockfile name, blob, name); one process walks one repo's history, so it holds that
# history's lockfile versions at most; upgrade: the tool holds one manifest, so it memoises one lockfile per hash.
LOCK_MEMO = {}


def native_ext(path):
    """Does the path end in one of NATIVE_EXT, or lie under a directory that does? In any case of ASCII letters: the
    default APFS volume folds case, and Xcode opens S.XCCONFIG as it opens S.xcconfig."""
    path = path.translate(ASCII_LOWER)
    return path.endswith(NATIVE_EXT) or any(e in f"/{path}" for e in NATIVE_EXT if e.endswith("/"))


def per_user(path, root):
    rel = path[len(root) + 1:] if root else path
    parts = rel.split("/")
    return PER_USER in parts[:-1] or parts[-1] == ".DS_Store"


def is_marker(path):
    """An install marker's path: under a node_modules/ or a Pods/ folder, at any depth."""
    return any(path == m or path.endswith("/" + m) for m in MARKERS)


def load_json(read, path, doubt):
    """The JSON object at `path`: an empty one when the file is absent, and an empty one with a doubt noted when it is
    there and is no JSON object (Expo reads app.json as JSON5; a package.json that does not parse says nothing)."""
    raw = read(path)
    if raw is None:
        return {}
    try:
        v = json.loads(raw)
    except (ValueError, UnicodeDecodeError):
        v = None
    if not isinstance(v, dict):
        doubt.append(f"{path} is not a JSON object")
        return {}
    return v


def digest(rows):
    h = hashlib.sha256()
    for path, oid, mode in sorted(rows):
        # 1 for the exec bit, else 0; a symlink and a submodule told apart from a file, which a file holding a link's
        # target (git's blob for a link) would else equal.
        kind = {"100755": "1", "120000": "l", "160000": "g"}.get(mode, "0")
        # surrogateescape gives back the bytes of a non-UTF-8 name that ls_tree decoded the same way.
        h.update(f"{path}\0{oid}\0{kind}\n".encode("utf-8", "surrogateescape"))
    return h.hexdigest()


def select(rows, read):
    """The rules' selections, {rule: set of paths}, and the facts the recipe read; `read(path)` gives bytes or None."""
    paths = sorted(r[0] for r in rows if "node_modules" not in r[0].split("/"))
    present = set(paths)
    ids = {r[0]: r[1] for r in rows}

    def within(d):
        """The paths under directory d: one contiguous run of the sorted list ('0' sorts right after '/')."""
        return paths if d == "" else paths[bisect.bisect_left(paths, d + "/"):bisect.bisect_left(paths, d + "0")]

    pkg_dirs = {dirname(p) for p in paths if basename(p) == "package.json"}
    homes = pkg_dirs | {""}
    sel = {k: set() for k in ("1", "2", "3", "4", "5", "6", "9", "10", "installed")}
    # doubt: what a rule met that it cannot read for sure; any entry keys the whole tree (never a guess).
    doubt = []
    facts = {"react_native": False, "react_native_config": False, "expo": False, "expo_config": False,
             "ios_dirs": [], "ios_source": {}, "doubt": doubt}
    for p in paths:
        if basename(p) in LOCKFILES:
            sel["2"].add(p)
            for name, fact in (("react-native", "react_native"), ("react-native-config", "react_native_config"),
                               ("expo", "expo")):
                # The tool memoises this per lockfile hash; so does the memo here, per blob id.
                key = (basename(p), ids[p], name)
                if key not in LOCK_MEMO:
                    LOCK_MEMO[key] = lock_names(basename(p), read(p) or b"", name)
                facts[fact] |= LOCK_MEMO[key]
        elif basename(p) == "package.json":
            sel["2"].add(p)
    # A repo no lockfile names react-native in is keyed by the tree, and reads its lockfiles only.
    for p in paths if facts["react_native"] else ():
        if basename(p) == "package.json":
            facts["expo"] |= any("expo" in obj(load_json(read, p, doubt).get(k)) for k in INSTALLS)
    # Rule 1, the union of three: the directory of the Podfile the CLI finds below the package, or below its
    # `project.ios.sourceDir` (iosproject.podfile), the `sourceDir` as written, and `<package>/ios` whenever it holds a row. The
    # CLI's answer alone would drop an ios/ it does not name (a Podfile in macos/ or fastlane/): a missed input is a stale
    # app, a wider one a rebuild. The repo root's counts whenever it finds a Podfile or its ios/ holds a row; a package's
    # when it is an app, one that depends on react-native with a Podfile found or an .xcodeproj in its ios/. A library
    # declares react-native as a peer, and an old-style library ships its own .xcodeproj (Expensify's
    # modules/group-ib-fp), so it stays rule 4's, whole.
    ios_dirs, app_dirs = set(), set()
    projects = {dirname(dirname(p)) for p in paths if p.endswith(".xcodeproj/project.pbxproj")}
    env, resolves, podspecs = set(), set(), set()
    for d in sorted(homes):
        srcs, off, got = source_dirs(d, present, read)
        doubt += got["doubts"]
        env, resolves, podspecs = env | got["env"], resolves | got["resolves"], podspecs | got["podspecs"]
        facts["ios_source"].update(got["ios_source"])
        if off:
            facts.setdefault("off", off)
            continue
        ios = f"{d}/ios" if d else "ios"
        # Podfiles of another package are that package's, unless the search starts inside it
        nested = lambda r: {n for n in pkg_dirs if n and not f"{r}/".startswith(f"{n}/")}  # noqa: E731
        pods = [(r, *podfile(within(r), r, nested(r))) for r in (d if src is None else src for src in srcs)]
        pod_found = any(pod is not None for _, pod, _ in pods)
        if any(src is not None for src in srcs):
            app = True
        else:
            rn_dep = d == "" or "react-native" in obj(load_json(read, f"{d}/package.json", doubt).get("dependencies"))
            app = (pod_found or bool(within(ios))) if d == "" else rn_dep and (pod_found or ios in projects)
        if app:   # its folder in the rock config at or above it, when its Podfile runs Rock, joins the union
            rock, rock_pods, why, off = rock_union(d, present, read, homes, within, podfile, nested)
            doubt += [why] if why else []
            if off:
                facts.setdefault("off", off)
                continue
            srcs, pods = srcs + rock, pods + rock_pods
            ios_dirs |= {src for src in srcs if src is not None} | ({ios} if within(ios) else set())
            ios_dirs |= {pod for _, pod, _ in pods if pod is not None}
            app_dirs.add(d)
            doubt += [f"several Podfiles under {r or 'the repo root'} and none in ios/" for r, _, by_disk in pods if by_disk]
    doubt += configrules.exports_maps(paths, resolves, lambda p: load_json(read, p, doubt))
    doubt += [f"{p}: Rock sets the iOS project there, which the scan does not read" for p in paths  # no package's, or two
              if basename(p) in ROCK_CONFIGS and (dirname(p) not in homes
                                                  or sum(joined(dirname(p), n) in present for n in ROCK_CONFIGS) > 1)]
    # react-native-config's Ruby reads the file ENVFILE names into the native build (ReadDotEnv.rb).
    facts["env"] = sorted(env | ({"ENVFILE"} if facts["react_native_config"] else set())) if facts["react_native"] else []
    facts["ios_dirs"] = sorted(ios_dirs)
    for ios in ios_dirs:
        sel["1"] |= {p for p in within(ios) if not per_user(p, ios)}
    # Rule 3: patches/ at every package root, .yarn/patches/, and the paths patchedDependencies names.
    named = set()
    for d in pkg_dirs:
        named |= patched_paths(d, load_json(read, f"{d}/package.json" if d else "package.json", doubt))
    for p in paths:
        if basename(p) == "pnpm-workspace.yaml":
            found = workspace_patches((read(p) or b"").decode("utf-8", "replace"))
            if found is None:
                doubt.append(f"{p} lists patchedDependencies on one line")
            named |= {normpath(f"{dirname(p)}/{x}") if dirname(p) else x for x in found or ()}
    for d in homes:
        sel["3"] |= set(within(f"{d}/patches" if d else "patches"))
    for n in named:
        sel["3"] |= set(within(n)) | ({n} & present)
    sel["3"] |= {p for p in paths if "/.yarn/patches/" in f"/{p}"}
    # Rule 4: workspace packages with native code, whole, minus per-user state; the app packages are rule 1's.
    roots = set()
    for d in pkg_dirs - app_dirs - {""}:
        if (within(f"{d}/ios") or within(f"{d}/apple") or f"{d}/expo-module.config.json" in present
                or any(p.endswith(".podspec") for p in within(d))
                or "codegenConfig" in load_json(read, f"{d}/package.json", doubt)):
            roots.add(d)
    # And every directory outside node_modules/ and Pods/ holding a *.podspec, with or without a package.json (a
    # Podfile :path pod, E-inputs): the root and an app included, so a library repo's root podspec takes it whole; and
    # the folder of each podspec a config names inside the checkout.
    roots |= {dirname(p) for p in paths if p.endswith(".podspec") and "/Pods/" not in f"/{p}"} | podspecs
    facts["native_packages"] = sorted(roots)
    for d in roots:
        sel["4"] |= {p for p in within(d) if not per_user(p, d)}
    # Rule 5: codegen specs outside node_modules, and Nitro specs.
    for p in paths:
        b = basename(p)
        if (SPEC.match(b) and b.endswith(SPEC_EXT)) or b.endswith(".nitro.ts"):
            sel["5"].add(p)
    # Rule 6: config and pins; .env* only when react-native-config is in a lockfile (ReadDotEnv.rb 34, 45).
    config_homes = homes | ios_dirs
    for p in paths:
        b = basename(p)
        # react-native-firebase's build phase finds firebase.json within two folders above the iOS project's
        # (packages/app/ios_config.sh 97-109 at 461659ea): every one is keyed.
        if b == "firebase.json" or (dirname(p) in config_homes and (
                b in CONFIGS or (facts["react_native_config"] and b.startswith(".env")))):
            sel["6"].add(p)
    # Rules 9 and 10, and what the tool's manifest adds to say what is installed.
    sel["9"] = {r[0] for r in rows if r[2] == "160000"}
    sel["10"] = {p for p in paths if native_ext(p)}
    sel["installed"] = {r[0] for r in rows if is_marker(r[0])}
    # An Expo config at the root or any package root, whether or not its ios/ is in the manifest: with continuous
    # native generation the folder is ignored, and the config and its plugins are what the project is made from.
    for d in homes:
        cfg = load_json(read, f"{d}/app.json" if d else "app.json", doubt)
        facts["expo_config"] |= "expo" in cfg or any(
            (f"{d}/{n}" if d else n) in present for n in EXPO_CONFIGS)
    if facts["expo"] and not facts["expo_config"]:
        # Expo is installed, or about to be, and nothing here says how it is configured: a config under a name or in
        # a place this scan does not know would be read by the build all the same.
        doubt.append("a lockfile or a package.json names expo and no Expo config is in the manifest")
    if "off" not in facts and not doubt and not facts["expo_config"] and not ios_dirs:
        facts["off"] = "a lockfile names react-native and no iOS project folder holds a file git lists"
    return sel, facts


def recipe(rows, read):
    """The digests and the selections. ms_read is the config files' reads; ms_recipe is the rest, the in-memory
    work the worker does over a sync manifest it already holds."""
    spent = [0.0]

    def timed(p):
        t = time.perf_counter()
        try:
            return read(p)
        finally:
            spent[0] += time.perf_counter() - t

    t0 = time.perf_counter()
    sel, facts = select(rows, timed)
    chosen = set().union(*sel.values())
    by_path = {r[0]: r for r in rows}
    off = facts["react_native"] and "off" in facts
    # The whole tree is keyed when no lockfile names react-native, and when the rules cannot be trusted here.
    # Every doubt, each once and sorted, so one run shows all that must change.
    why = sorted(set(facts["doubt"]) | ({"an Expo config"} if facts["expo_config"] else set()))
    because = None if off else "no lockfile names react-native" if not facts["react_native"] else "; ".join(why) or None
    facts["tree_because"] = because
    kind = "off" if off else "tree" if because else "rn"
    rn = digest([by_path[p] for p in chosen]) if kind == "rn" else None
    tree = digest(rows)
    # The key needs rn and tree only; the per-rule digests are the experiment's, so they are outside the time.
    ms_recipe = round((time.perf_counter() - t0 - spent[0]) * 1000, 3)
    out = {
        "recipe": kind,
        "reason": "no_recipe" if off else None,
        "rn": rn,
        "tree": tree,
        "rules": {k: digest([by_path[p] for p in v]) for k, v in sel.items()},
        "rows": len(rows),
        "selected": len(chosen),
        "facts": facts,
        "left_out": LEFT_OUT,
        "ms_read": round(spent[0] * 1000, 3),
        "ms_recipe": ms_recipe,
    }
    return out, sel


def ls_tree(repo, commit):
    """(path, blob id, mode) of every entry of a commit's tree; trees only, so a blobless clone serves it."""
    raw = subprocess.run(["git", "-C", repo, "ls-tree", "-r", "-z", "--full-tree", commit],
                         check=True, capture_output=True).stdout
    out = []
    for entry in raw.split(b"\0"):
        if entry:
            meta, path = entry.split(b"\t", 1)
            mode, _kind, oid = meta.decode().split(" ")
            out.append((path.decode("utf-8", "surrogateescape"), oid, mode))
    return out


class GitRepo:
    """Rows from `git ls-tree -r`, and blobs by id from one `git cat-file --batch`, cached by id."""

    def __init__(self, repo):
        self.repo = repo
        # every blob read stays here, unbounded; one process reads one repo's config files
        # holds one manifest and needs none).
        self.cache = {}
        self.cat = subprocess.Popen(["git", "-C", repo, "cat-file", "--batch"], stdin=subprocess.PIPE,
                                    stdout=subprocess.PIPE)

    def rows(self, commit):
        return ls_tree(self.repo, commit)

    def blob(self, oid):
        if oid not in self.cache:
            self.cat.stdin.write(oid.encode() + b"\n")
            self.cat.stdin.flush()
            head = self.cat.stdout.readline().split()
            if len(head) != 3:
                raise RuntimeError(f"git cat-file: no object {oid}: {head!r}")
            data = self.cat.stdout.read(int(head[2]))
            self.cat.stdout.read(1)
            self.cache[oid] = data
        return self.cache[oid]

    def reader(self, rows):
        ids = {p: oid for p, oid, mode in rows if mode != "160000"}
        return lambda p: self.blob(ids[p]) if p in ids else None


def read_tsv(stream):
    rows = []
    for line in stream:
        line = line.rstrip("\n")
        if line:
            path, oid, mode = line.rsplit("\t", 2)  # a path may hold a tab; the id and the mode never do
            rows.append((path, oid, mode))
    return rows


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--git", nargs=2, metavar=("REPO", "COMMIT"))
    ap.add_argument("--dir", metavar="ROOT")
    a = ap.parse_args(argv)
    t0 = time.perf_counter()
    if a.git:
        repo = GitRepo(a.git[0])
        rows = repo.rows(a.git[1])
        read = repo.reader(rows)
    elif a.dir:
        rows = read_tsv(sys.stdin)
        present = {r[0] for r in rows}

        def read(p):
            if p not in present:
                return None
            with open(f"{a.dir}/{p}", "rb") as f:
                return f.read()
    else:
        ap.error("one of --git or --dir")
    t1 = time.perf_counter()
    out, sel = recipe(rows, read)
    out["ms_manifest"] = round((t1 - t0) * 1000, 3)
    out["ms_total"] = round((time.perf_counter() - t0) * 1000, 3)
    out["paths"] = {k: sorted(v) for k, v in sel.items()}
    json.dump(out, sys.stdout, indent=1, sort_keys=True)
    print()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
