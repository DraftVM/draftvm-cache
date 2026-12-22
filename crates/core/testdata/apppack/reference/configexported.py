#!/usr/bin/env python3
"""The exported object as the CLI and codegen read it: project.ios.sourceDir, the places of dependencies that
rules check against the checkout, the entries set in it by statements, and the position rule for spreads and
computed keys; a mixin of configreader.py's reader. The Rust port is
crates/core/src/apppack/recipe_rn/strict/exported.rs."""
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
fields, each = _val.fields, _val.each


def kept(entries):
    """The entries JavaScript keeps: of a key named twice, the last (a doubt already)."""
    last = {e.key: i for i, e in enumerate(entries)}
    return [e for i, e in enumerate(entries) if last[e.key] == i]


class Exported:
    """The exported object, after the program is read. The exported dependencies and each entry in it are read through
    fields() alone, which follows what they spread."""

    def exported(self):
        if self.export is None:
            self.doubts.append((1, "no export; the reader reads one `module.exports = {...}` or `export default {...}`"))
        else:
            self.export_object()
        self.positions()

    def positions(self):
        """the position rule, one sweep over the spots and the allowed spans, both sorted."""
        allowed, nxt, reach = sorted(self.allowed), 0, 0
        for at, line in sorted(self.spots):
            while nxt < len(allowed) and allowed[nxt][0] <= at:
                reach = max(reach, allowed[nxt][1])
                nxt += 1
            if at >= reach:
                self.doubts.append((line, "a spread or a computed key outside the exported dependencies"))

    def export_object(self):
        value, line, name = self.export
        if value[0] != "obj":
            self.doubts.append((line, "the export is no object literal"))
            return
        for e in kept(value[1].written()):
            if e.key == "project":
                self.project(e)
            elif e.key == "dependencies":
                self.deps_ident = e.ident
                self.allowed.append(e.span)
                self.roots(e.value, e.line)
            elif e.key == "dependency":
                self.allowed.append(e.span)
                self.library(e.value, e.line)
            elif e.key == "platforms":
                self.doubts.append((e.line, "platforms, which can replace how the CLI finds the iOS project"))
            elif e.key == "reactNativePath":
                self.places.append(("reactNativePath", e.value, e.line))
        self.assigned(name)

    def project(self, e):
        if e.value[0] != "obj":
            self.doubts.append((e.line, "project is no object literal"))
            return
        for x in kept(e.value[1].written()):
            if x.key == "ios":
                self.ios(x)
            elif x.key not in ("android", "windows"):
                self.doubts.append((x.line, f"project.{x.key}, a platform the reader does not read"))

    def ios(self, x):
        if x.value[0] != "obj":
            self.doubts.append((x.line, "project.ios is no object literal"))
            return
        for s in kept(x.value[1].written()):
            if s.key != "sourceDir":
                continue
            if s.value[0] == "str" and s.value[1]:
                self.ios_source = s.value[1]
            else:
                self.doubts.append((s.line, "project.ios.sourceDir is no string literal"))
                self.places.append(("project.ios.sourceDir", s.value, s.line))
                self.ios_source, self.unreadable = None, True

    def assigned(self, export_name):
        held = {}
        for b in self.consts.values():
            if b.value[0] == "obj":
                held[id(b.value[1])] = held.get(id(b.value[1]), 0) + 1
        b = self.consts.get(export_name)
        written = b.value[1].written() if b is not None and b.value[0] == "obj" else []
        deps = [e for e in written if e.key == "dependencies"]
        inline = bool(deps) and deps[-1].inline
        for target, nested, key, val, at, span in self.assigns:
            if self.tied(target, nested, export_name, held, inline):
                self.allowed.append(span)
                self.dependency(f"dependencies.{key}", val, at)
            else:
                self.doubts.append((at, f"an entry set in `{target}`, which the reader cannot tie to the exported "
                                        "dependencies alone"))

    def tied(self, target, nested, export_name, held, inline):
        """Its const used once, as the exported dependencies (nested: as the export, its dependencies written there),
        and no other const holding its object."""
        b = self.consts.get(target)
        if b is None or b.value[0] != "obj" or b.refs != 1 or held.get(id(b.value[1])) != 1:
            return False
        if nested:
            return export_name == target and inline
        return self.deps_ident == target
