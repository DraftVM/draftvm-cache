#!/usr/bin/env python3
"""recipe.py's text scans of lockfiles and patches: whether a lockfile names a package, and the patch paths a
package.json or a pnpm-workspace.yaml names. recipe.py loads this file; the Rust port is
crates/core/src/apppack/recipe_rn/{lock,patches}.rs, checked against these answers. A react-native.config.* is
configreader.py's."""
import re
from posixpath import normpath

PATCH_PROTOCOL = re.compile(r"^patch:[^#]+#(.+)$")


# Where a pnpm lockfile lists what a project or a package installs.
INSTALLS = (b"dependencies", b"devDependencies", b"optionalDependencies")


def lock_names(lockfile, blob, name):
    """Does the text of the lockfile named `lockfile` name the package `name` as installed? Each format is read by its own
    shape. Never counted: a peer, an optional peer's meta, a catalog's entry, an override, a patch's key, a dependency's
    meta, a time stamp, a specifier alone. Counted: an alias's target, whose code the alias
    installs under its own name (react-native-config's build phase reads .env)."""
    n = name.encode()
    if lockfile == "pnpm-lock.yaml":
        return _pnpm(blob, n)
    if lockfile == "yarn.lock":
        return _yarn(blob, n)
    if lockfile == "package-lock.json":   # 2 and 3: a key, nested installs too, an alias's "name"; 1: "name": { "version"
        e = re.escape(n)
        return (re.search(rb'"(?:[^"]*/)?node_modules/' + e + rb'"\s*:', blob) is not None
                or re.search(rb'"' + e + rb'": \{\s*"version"', blob) is not None
                or re.search(rb'"name"\s*:\s*"' + e + rb'"', blob) is not None
                or re.search(rb'"version"\s*:\s*"npm:' + e + rb'@', blob) is not None)
    if lockfile == "bun.lock":   # "<key>": ["name@: its own key, a nested one or an alias's
        return re.search(rb'": \["' + re.escape(n) + rb'@', blob) is not None
    if lockfile == "bun.lockb":
        # bun.lockb is binary and not parsed: the name counts when it stands alone in the bytes (not inside
        # `react-native-svg` or `@x/react-native`), a peer's mention too, and a name packed against another string with no
        # delimiter is missed; harmless while bun writes no install marker: recipe RN refuses a bun lockfile, and a
        # missed react-native is recipe tree; ceiling: a repo whose only lockfile is a bun.lockb; upgrade: the tool
        # reads bun.lockb's format.
        binary = blob[:4] != b"{\n  " and b"\x00" in blob[:64]
        return binary and re.search(rb"(?<![\w@/.-])" + re.escape(n) + rb"(?![\w.-])", blob) is not None
    return False


def _keyed(content, word):
    """`word:`, `'word':` or `"word":`, then the line's end, a space or a tab."""
    for q in (b"", b"'", b'"'):
        k = q + word + q + b":"
        if content.startswith(k) and content[len(k):len(k) + 1] in (b"", b" ", b"\t"):
            return True
    return False


def _package_key(content, n):
    """A pnpm package's key, quoted or not: /name/<digit> (5.4), /name@<digit> (6) or name@<digit> (9)."""
    key = content[1:] if content[:1] in (b"'", b'"') else content
    if key.startswith(b"/"):
        rest = key[1:]
        return rest.startswith(n) and rest[len(n):len(n) + 1] in (b"/", b"@") and rest[len(n) + 1:len(n) + 2].isdigit()
    return key.startswith(n + b"@") and key[len(n) + 1:len(n) + 2].isdigit()


# The top-level keys of pnpm's importers and packages, under each of which a key holds its own dependencies blocks.
OWNERS = (b"importers", b"packages", b"snapshots")


def _pnpm(blob, n):
    """A key under a top-level packages: or snapshots: that is the package's; in a dependencies block, `name:` with or
    without a value, an alias whose value is the target's (`rnc: /name/1.5.0`), or an alias's entry whose `version:` or
    `specifier:` names it; a dependencies block given as a flow mapping holding `name:`. A dependencies block is one at
    the top (5.4 and 6's one project) or right under an importer's or a package's key, never under a peer's meta. A
    line's parent is the nearest line above it indented less."""
    parents = []
    for line in blob.split(b"\n"):
        line = line[:-1] if line.endswith(b"\r") else line
        content = line.lstrip(b" ")
        indent = len(line) - len(content)
        if content.strip(b" \t") == b"" or content.startswith(b"#"):
            continue
        while parents and parents[-1][0] >= indent:
            parents.pop()
        section = len(parents) == 1 and parents[0][0] == 0 and (_keyed(parents[0][1], b"packages")
                                                                 or _keyed(parents[0][1], b"snapshots"))
        if ((section and _package_key(content, n))
                or (_block(parents) and (_keyed(content, n) or _target(_value(content), n)))
                or (len(parents) >= 2 and _block(parents[:-1]) and _named_by(content, n))
                or (_flow(content) and _flow_names(content, n) and _block(parents + [(indent, content)]))):
            return True
        parents.append((indent, content))
    return False


def _block(chain):
    """Do the lines `chain` (a line and its parents, outermost first) end in a dependencies block: one at the top, or
    right under a key of importers:, packages: or snapshots:?"""
    if not chain or not any(_keyed(chain[-1][1], w) for w in INSTALLS):
        return False
    return len(chain) == 1 or (len(chain) == 3 and any(_keyed(chain[0][1], w) for w in OWNERS))


def _value(content):
    """The value after a line's first `: `, its quotes taken off; None for none."""
    at = content.find(b": ")
    if at < 0:
        return None
    v = content[at + 2:].strip(b" \t\n\r\x0c")   # Rust's trim_ascii
    return v[1:] if v[:1] in (b"'", b'"') else v


def _target(v, n):
    """A value that installs n: its package's key (/name/1, /name@1, name@1) or npm:name@."""
    return v is not None and (_package_key(v, n) or v.startswith(b"npm:" + n + b"@"))


def _named_by(content, n):
    return any(_keyed(content, k) for k in (b"version", b"specifier")) and _target(_value(content), n)


def _flow(content):
    v = _value(content)
    return v is not None and v.startswith(b"{")


def _flow_names(content, n):
    """`name:` as a key inside a flow mapping's text: after `{`, `,` or a space, quoted or not."""
    return re.search(rb"[{, ](?:" + re.escape(n) + rb"|'" + re.escape(n) + rb"'|\"" + re.escape(n) + rb"\"):", content) is not None


def _yarn(blob, n):
    """An entry's line, at a line's start and ending with `:`, one of whose comma-separated descriptors, unquoted,
    starts `name@` or is an alias's `<alias>@npm:name@<range>` (yarn 1 and berry)."""
    for line in blob.split(b"\n"):
        if line[:1] in (b"", b" ", b"\t", b"#"):
            continue
        entry = line.rstrip(b" \t\r")
        if not entry.endswith(b":"):
            continue
        for d in entry[:-1].split(b","):
            d = d.lstrip(b" \t")
            d = d[1:] if d.startswith(b'"') else d
            if d.startswith(n + b"@") or re.search(rb"@npm:" + re.escape(n) + rb"@", d):
                return True
    return False


def obj(v):
    """v when it is a JSON object, else an empty one: a package.json key of another type names nothing."""
    return v if isinstance(v, dict) else {}


def patched_paths(pkg_dir, pkg):
    """Paths a package.json names as patches: pnpm's and bun's patchedDependencies, and yarn's patch: protocol."""
    out = set()
    for table in (pkg.get("patchedDependencies"), obj(pkg.get("pnpm")).get("patchedDependencies")):
        if isinstance(table, dict):
            out |= {v for v in table.values() if isinstance(v, str)}
    for key in ("dependencies", "devDependencies", "optionalDependencies", "resolutions", "overrides"):
        for v in obj(pkg.get(key)).values():
            m = PATCH_PROTOCOL.match(v) if isinstance(v, str) else None
            if m:
                out.add(m.group(1).replace("~/", "", 1))
    return {normpath(f"{pkg_dir}/{p}") if pkg_dir else normpath(p) for p in out}


def workspace_patches(text):
    """patchedDependencies in pnpm-workspace.yaml: the indented `name@range: path` lines of its block. None when the
    key holds its map on its own line (`patchedDependencies: {a@1: p.patch}`), which this line scan does not read."""
    out, inside = set(), False
    for line in text.split("\n"):
        line = line[:-1] if line.endswith("\r") else line
        if line.startswith("patchedDependencies:"):
            rest = line[len("patchedDependencies:"):].strip()
            if rest and not rest.startswith("#"):
                return None
            inside = True
        elif inside and re.match(r"^\s+\S", line):
            v = line.split(":", 1)[-1].strip().strip("'\"")
            if v:
                out.add(normpath(v))
        elif inside and line.strip():
            inside = False
    return out
