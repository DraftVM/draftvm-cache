#!/usr/bin/env python3
"""What one package's react-native.config.* give rule 1, read by recipe.py: source_dirs() gives the
sourceDirs a CLI may take, each config read by configreader.py's strict reader, with its doubts, its variables and the
packages it resolves; a path it names outside the checkout refuses the recipe; exports_maps() names a package of the
checkout a config resolves whose exports map sends its package.json elsewhere. The Rust port is
crates/core/src/apppack/recipe_rn/rules.rs' read_config, source_dirs and exports_maps."""
import importlib.util
import sys
from pathlib import Path
from posixpath import basename, join, normpath


def _beside(name):
    """A module beside this file, loaded once per process by path (`python3 -I` leaves the script's folder off sys.path),
    so every module shares one Fail."""
    key = f"draftvm_reference_{name}"
    if key not in sys.modules:
        spec = importlib.util.spec_from_file_location(key, Path(__file__).with_name(f"{name}.py"))
        sys.modules[key] = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(sys.modules[key])
    return sys.modules[key]


_reader = _beside("configreader")
read, RN_CONFIGS, MAX_CHARS = _reader.read, _reader.RN_CONFIGS, _reader.MAX_CHARS


def joined(d, p):
    """p joined to package d as posixpath.join does (an absolute p stands alone); the repo root is "", never None."""
    j = normpath(join(d, p))
    return "" if j == "." else j


def outside(p):
    return p.startswith("/") or p == ".." or p.startswith("../")


def read_config(cfg, text, d):
    """What the config at `cfg` in package `d` says to recipe.py: {"off": why no key can hold what it reads, or None;
    "doubts": sentences that each key the whole tree; "env"; "resolves"; "ios_source": joined to d, or None}."""
    found = read(text)
    out = {"off": None, "doubts": [], "env": found["env"], "resolves": found["resolves"], "ios_source": None,
           "podspecs": {joined(d, p) for p in found["podspecs"]},
           "raw": "unreadable" if found["unreadable"] else found["ios_source"]}
    if found["offs"]:
        out["off"] = f"{cfg} {'; '.join(found['offs'])}: no key can hold what it reads"
        return out
    out["doubts"] = [f"{cfg} {why}" for why in found["doubts"]]
    for what, (kind, p) in found["places"]:
        at = joined(d, p) if kind == "rel" else p
        if outside(at):
            out["off"] = f"{what} {at} is outside the workspace"
            return out
    sd = found["ios_source"]
    out["ios_source"] = None if sd is None else joined(d, sd)
    return out


def source_dirs(d, present, read_file):
    """(the sourceDirs a CLI may take for package d, each joined to it or None for "no sourceDir"; the refusal or None;
    {"doubts", "env", "resolves", "ios_source": {config: its sourceDir}}). react-native.config.js's alone when it is
    there, since every CLI reads it first; with none, a CLI reads one of the others by its version or none at all, so
    each one's and none. A sourceDir outside the workspace, or holding no file, is the refusal."""
    found, got = [], {"doubts": [], "env": set(), "resolves": set(), "ios_source": {}, "podspecs": set()}
    for name in RN_CONFIGS:
        cfg = f"{d}/{name}" if d else name
        if cfg not in present:
            continue
        one = read_config(cfg, (read_file(cfg) or b"").decode("utf-8", "replace"), d)
        if one["off"]:
            return [], one["off"], got
        got["doubts"] += one["doubts"]
        got["env"] |= one["env"]
        got["resolves"] |= one["resolves"]
        got["podspecs"] |= one["podspecs"]
        if one["raw"] is not None:
            got["ios_source"][cfg] = one["raw"]
        found.append((name, one["ios_source"]))
    js = [src for name, src in found if name == RN_CONFIGS[0]]
    srcs = js if js else [None] + [src for _, src in found if src is not None]
    within = lambda p: any(p == "" or q.startswith(p + "/") for q in present)  # noqa: E731
    for src in srcs:
        if src is not None and outside(src):
            return [], f"project.ios.sourceDir {src} is outside the workspace", got
        if src is not None and not within(src):
            return [], f"project.ios.sourceDir {src} holds no file", got
    return srcs, None, got


def exports_maps(paths, resolves, load_json):
    """A doubt for each package.json of the checkout (`paths`) whose name a config resolves and whose exports map does not
    send ./package.json to itself: Node finds another file of it, which no rule keys."""
    out = []
    for p in paths if resolves else ():
        if basename(p) == "package.json":
            pkg = load_json(p)
            name, exports = pkg.get("name"), pkg.get("exports")
            own = "exports" not in pkg or (isinstance(exports, dict) and exports.get("./package.json") == "./package.json")
            if isinstance(name, str) and name in resolves and not own:
                out.append(f"{p}: an exports map, which may send {name}/package.json to another file")
    return out
