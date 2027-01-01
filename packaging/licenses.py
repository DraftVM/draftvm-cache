#!/usr/bin/env python3
"""licenses.py <target> [metadata.json]: prints the licence notices of every crate linked into draftvm-cache for that target, the
THIRD-PARTY-LICENSES file an archive carries. MIT, BSD and Unicode licences ask for their notice in a binary copy.

The crates are the normal dependencies reachable from the binary in `cargo metadata --locked`; build and test
dependencies are not linked and are left out. A crate's notices are the LICENSE, LICENCE, COPYING, NOTICE and UNLICENSE
files its package ships. One that ships none takes those of a linked crate from the same repository, and is refused
when there is none, so a new dependency never enters an archive without its notice.
"""
import json, os, subprocess, sys

NAMES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")


def files(package):
    folder = os.path.dirname(package["manifest_path"])
    return [os.path.join(folder, f) for f in sorted(os.listdir(folder)) if f.upper().startswith(NAMES)]


def main(target, metadata=None):
    if metadata:  # the test's: a metadata file in place of cargo's answer
        with open(metadata, encoding="utf-8") as h:
            meta = json.load(h)
    else:
        meta = json.loads(subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target],
            check=True, capture_output=True, text=True).stdout)
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    seen, todo = set(), [p["id"] for p in meta["packages"] if p["name"] == "draftvm-cache"]
    while todo:
        i = todo.pop()
        if i not in seen:
            seen.add(i)
            todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    linked = sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: (p["name"], p["version"]))
    by_repo = {}
    for p in linked:
        if files(p) and p.get("repository"):
            by_repo.setdefault(p["repository"], p)
    out = ["The licence notices of the open-source crates linked into this binary.", ""]
    for p in linked:
        if not p.get("license"):
            sys.exit(f"licenses.py: {p['name']} {p['version']} names no licence")
        notices = files(p)
        if not notices and p.get("repository") in by_repo:
            notices = files(by_repo[p["repository"]])
        if not notices:
            sys.exit(f"licenses.py: {p['name']} {p['version']} ships no licence file, and no linked crate of its repository does")
        out += ["=" * 80, f"{p['name']} {p['version']}: {p['license']}", p.get("repository") or "", ""]
        for f in notices:
            with open(f, encoding="utf-8", errors="replace") as h:
                out += [f"--- {os.path.basename(f)}", h.read().rstrip(), ""]
    print("\n".join(out))


if __name__ == "__main__":
    main(*sys.argv[1:3])
