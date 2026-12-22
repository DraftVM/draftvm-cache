#!/usr/bin/env python3
"""A dependency entry as pod install and codegen read it (cli-config 20.2.0 schema.ts): its
root, and under platforms.ios its podspecPath and the files its scriptPhases read; each level read whole through
fields() (an array through members()). What may name one of these unseen, a computed key or a spread the reader cannot
list, is off. A library's own config (dependency) is read the same way, its platforms alone. A mixin of configreader.py's
reader; the Rust port is crates/core/src/apppack/recipe_rn/strict/entry.rs."""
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

_val = _beside("configvalue")
fields, members, each, segments = _val.fields, _val.members, _val.each, _val.segments


class Entry:
    """The exported dependencies and each entry in it."""

    def roots(self, deps, line):
        keys, unlisted, _ = fields(deps, line, self.seen["deps"])
        if unlisted is not None:
            self.unseen.append((unlisted, "dependencies spreads a value whose entries the reader cannot list"))
        for name, entry, at in keys:
            self.dependency(f"dependencies.{'?' if name is None else name}", entry, at)

    def dependency(self, what, entry, line):
        keys = self.hidden(what, entry, line, "entries", "its root or its iOS pod")
        for k, v, at in keys:
            if k == "root":
                self.places.append((f"{what}.root", v, at))
            elif k == "platforms":
                self.platforms(what, v, at)

    def library(self, v, line):
        for k, p, at in self.hidden("dependency", v, line, "entries", "its iOS script phases"):
            if k == "platforms":
                self.platforms("dependency", p, at)

    def platforms(self, what, v, line):
        what = f"{what}.platforms"
        for k, ios, at in self.hidden(what, v, line, "platforms", "its iOS pod"):
            if k == "ios":
                self.ios_pod(what, ios, at)

    def ios_pod(self, what, v, line):
        what = f"{what}.ios"
        for k, x, at in self.hidden(what, v, line, "ios", "its podspec or a script phase's file"):
            if k == "podspecPath":
                self.podspecs.append((f"{what}.podspecPath", x, at))
            elif k == "scriptPhases":
                self.phases(what, x, at)

    def phases(self, what, v, line):
        what = f"{what}.scriptPhases"
        items, unlisted = members(v, line, self.seen["phases"])
        if unlisted is not None:
            self.unseen.append((unlisted, f"{what} holds what the reader cannot list, which may name a file a phase reads"))
        for phase, at in items:
            for k, path, pat in self.hidden(what, phase, at, "phase", "a file a phase reads"):
                if k == "path":
                    self.phase_path(what, path, pat)

    def phase_path(self, what, v, line):
        """A phase's path: no path, a doubt (a file no rule keys), or off where it may be outside the checkout."""
        doubt = (line, f"{what}: a phase's path, a file pod install reads into the build that no rule keys")
        for p in each(v, set()):
            kind = p[0]
            if kind == "lit":
                continue
            if kind == "str" and p[1].startswith("/"):
                self.places.append((f"{what} path", p, line))
            elif kind == "str" and segments(p[1], True).split("/")[0] == "..":
                self.unseen.append((line, f"{what}: a phase's path that climbs out of its package's folder"))
            elif kind in ("str", "installed"):
                self.doubts.append(doubt)
            elif kind in ("path", "abs"):
                self.doubts.append(doubt)
                self.places.append((f"{what} path", p, line))
            else:
                self.unseen.append((line, f"{what}: a phase's path the reader cannot place"))

    def hidden(self, what, v, line, seen, may_name):
        """The keys v may hold, read with the walk `seen` names; off when it may hold one the reader cannot see."""
        keys, unlisted, _ = fields(v, line, self.seen[seen])
        computed = next((at for k, _, at in keys if k is None), None)
        at = computed if computed is not None else unlisted
        if at is not None:
            self.unseen.append((at, f"{what} holds a computed key or a spread the reader cannot list, which may name "
                                    f"{may_name}"))
        return keys
