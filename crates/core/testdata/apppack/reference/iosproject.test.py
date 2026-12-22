#!/usr/bin/env python3
"""Tests for iosproject.py's podfile, with no checkout: the layouts the CLI's own search was run over. What a config
tells the rules is configreader.test.py's.

    python3 -I crates/core/testdata/apppack/reference/iosproject.test.py
"""
import importlib.util
import sys
from pathlib import Path

_spec = importlib.util.spec_from_file_location("iosproject", Path(__file__).with_name("iosproject.py"))
_ios = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_ios)


def podfile_dir(under, root, nested):
    """podfile()'s directory alone."""
    return _ios.podfile(under, root, nested)[0]


def main():
    cases = []
    # The Podfile the CLI finds, as the real findPodfilePath of cli-config-apple v20.2.0 answers on each layout (its
    # directory, None for no Podfile; run over these trees with node, a symlinked directory the one it
    # reads and this does not: the manifest holds a link as one row): the exclusions, the depth, ios/Podfile first.
    table = [
        (["ios/Podfile", "ios/App.swift"], "ios"), (["Podfile", "App/x.swift"], ""), (["Podfile", "ios/Podfile"], "ios"),
        (["macos/Podfile", "ios/Podfile", "a/Podfile"], "ios"),
        (["a/b/c/d/e/f/g/h/Podfile"], "a/b/c/d/e/f/g/h"), (["a/b/c/d/e/f/g/h/i/Podfile"], "a/b/c/d/e/f/g/h/i"),
        (["a/b/c/d/e/f/g/h/i/j/Podfile"], None),
        (["Pods/Podfile", "node_modules/x/Podfile", "Carthage/Podfile", "vendor/Podfile", "android/Podfile", ".hid/Podfile",
          "x/.hid/y/Podfile"], None),
        (["example/Podfile", "MyTests/Podfile", "sample/ios/Podfile", "latest/Podfile", "contest/Podfile"], None),
        (["ios/Podfile", "example/ios/Podfile"], "ios"), (["IOS/Podfile", "podfile", "x/PODFILE", "Vendor/Podfile", "pods/Podfile"], "IOS"),
        (["app/ios/Podfile", "zz/Podfile"], "zz"), (["b/Podfile", "a/Podfile"], "a"), (["z/Podfile", "a/b/Podfile"], "z"),
        (["Podfile/x", "a/Podfile/y", "b/Podfile"], "b"), (["iosx/Podfile", "xios/Podfile"], "iosx"),
        (["myvendor/Podfile", "vendored/Podfile"], "myvendor"), (["x/android/y/Podfile", "androidx/Podfile"], "androidx"),
        (["a/.Podfile", "a/Podfile.lock"], None), (["ExampleApp/Podfile", "SAMPLE/Podfile", "Testing/Podfile", "prod/Podfile"], "prod"),
        (["protest/ios/Podfile"], None), (["my app/Podfile"], "my app"), (["Vendor/Podfile", "pods/Podfile"], "Vendor"),
    ]
    bad = [(ps, want, podfile_dir(sorted(ps), "", set())) for ps, want in table if podfile_dir(sorted(ps), "", set()) != want]
    cases.append(("podfile_dir answers as the CLI's findPodfilePath does on 23 layouts", not bad))
    if bad:
        print("  podfile_dir:", bad)
    cases.append(("podfile_dir under a root: the root joins the Podfile's directory, a nested package's Podfile is skipped",
                  (podfile_dir(["apps/m/ios/Podfile"], "apps/m", set()), podfile_dir(["apps/m/Podfile"], "apps/m", set()),
                   podfile_dir(["pkg/ios/Podfile"], "", {"pkg"}), podfile_dir(["pkg/ios/Podfile"], "", set()),
                   podfile_dir(["pkg/ios/Podfile", "ios/Podfile"], "", {"pkg"}))
                  == ("apps/m/ios", "apps/m", None, "pkg/ios", "ios")))
    by_disk = [_ios.podfile(sorted(ps), "", set())[1] for ps in (
        ["a/Podfile", "b/Podfile"], ["Podfile", "macos/Podfile"], ["ios/Podfile", "macos/Podfile"], ["a/Podfile"], [])]
    cases.append(("podfile says when the disk's order picks: several Podfiles and none in ios/",
                  by_disk == [True, True, False, False, False]))
    bad = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("ok   " if ok else "FAIL ") + name)
    print(f"{len(cases) - len(bad)} of {len(cases)} passed")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
