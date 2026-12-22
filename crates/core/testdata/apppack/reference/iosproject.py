#!/usr/bin/env python3
"""How the React Native CLI finds an app's iOS project, read by recipe.py: podfile() finds the
Podfile's directory below the package or its sourceDir, as cli-config-apple does. What a config tells the rules
is configreader.py's. The Rust port of the search is crates/core/src/apppack/recipe_rn/podfile.rs,
checked against these answers."""
import re
from posixpath import dirname, join

SKIP_DIRS = {"Pods", "node_modules", "Carthage", "vendor", "android"}
TEST_PROJECTS = re.compile(r"test|example|sample", re.I)


def podfile(under, root, nested):
    """(the directory of the Podfile the React Native CLI finds below `root`, or None; whether it picked by the disk's
    order). `under`: the sorted paths below `root`; `nested`: package roots whose Podfiles are theirs.
    `findPodfilePath` of @react-native-community/cli-config-apple v20.2.0, 9013a480: `**/Podfile` to a depth of 10 left
    out of Pods, node_modules, Carthage, vendor, android and dot directories; a path matching /test|example|sample/i
    dropped; the `ios/Podfile` first. Else the CLI takes the first of fast-glob's unsorted list and warns: among several
    Podfiles and none in `ios/` it picks by the disk's order, so this names the shallowest, then the first by name, and
    says so, and recipe.py keys the whole tree (never a guess)."""
    found = []
    for p in under:
        rel = p[len(root) + 1:] if root else p
        parts = rel.split("/")
        if (parts[-1] != "Podfile" or len(parts) > 10 or any(x in SKIP_DIRS or x.startswith(".") for x in parts[:-1])
                or any(p.startswith(n + "/") for n in nested)):
            continue
        if not TEST_PROJECTS.search(rel):
            found.append((parts[:-1] != ["ios"], len(parts), rel))
    if not found:
        return None, False
    outside_ios, _, first = min(found)
    sub = dirname(first)
    return (join(root, sub) if root and sub else root or sub), outside_ios and len(found) > 1
