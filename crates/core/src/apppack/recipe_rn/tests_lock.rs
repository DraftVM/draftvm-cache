//! Does a lockfile name a package as installed, in each format and version the recipe reads, and never where a name
//! appears without being installed: a peer, an optional peer's meta, a catalog, an override, a patch's key, a
//! dependency's meta, a time stamp. An alias installs its target under the alias's name, which counts. Made-up lockfiles, each in its format's real shape. The
//! reference's answers over random texts are `tests.rs`' golden cases.

use super::tests::{fixture, rows_of};
use super::*;

fn named(file: &str, text: &str, name: &str) -> bool {
    lock::names(file, text.as_bytes(), name)
}

/// (lockfile, its text, the name asked, installed, why).
const TABLE: &[(&str, &str, &str, bool, &str)] = &[
    // pnpm 5.4: `name: version` under a dependencies block, `/name/version` under packages.
    (
        "pnpm-lock.yaml",
        "lockfileVersion: 5.4\n\nspecifiers:\n  react-native: 0.71.3\n\ndependencies:\n  react-native: 0.71.3_react@18.2.0\n",
        "react-native",
        true,
        "pnpm 5.4: a dependency of the project",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: 5.4\n\npackages:\n\n  /react-native-config/1.5.0:\n    resolution: {integrity: sha512-A}\n    dev: false\n",
        "react-native-config",
        true,
        "pnpm 5.4: a package's key",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: 5.4\n\nimporters:\n\n  apps/m:\n    specifiers:\n      expo: ^49.0.0\n    dependencies:\n      expo: 49.0.0_react@18.2.0\n",
        "expo",
        true,
        "pnpm 5.4: a dependency of a workspace importer",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: 5.4\n\nspecifiers:\n  react-native: 0.71.3\n",
        "react-native",
        false,
        "pnpm 5.4: a specifier alone is asked for, not installed",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: 5.4\n\ndependencies:\n \t\n# a comment\n  react-native: 0.71.3_react@18.2.0\n",
        "react-native",
        true,
        "pnpm 5.4: a line of white space or a comment is no parent",
    ),
    (
        "pnpm-lock.yaml",
        "dependencies:\n  react-native:0.71.3\n",
        "react-native",
        false,
        "pnpm: a colon with no space after it makes no key",
    ),
    (
        "pnpm-lock.yaml",
        "dependencies:\n  react-native:\t0.71.3\n",
        "react-native",
        true,
        "pnpm: a tab after the colon does",
    ),
    // pnpm 6: importers' `name:` with a specifier, `/name@version(peers)` under packages.
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '6.0'\n\ndependencies:\n  react-native:\n    specifier: 0.72.4\n    version: 0.72.4(react@18.2.0)\n",
        "react-native",
        true,
        "pnpm 6: a dependency of the project",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '6.0'\n\npackages:\n\n  /react-native@0.72.4(react@18.2.0):\n    resolution: {integrity: sha512-B}\n",
        "react-native",
        true,
        "pnpm 6: a package's key",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '6.0'\n\npackages:\n\n  /crash-rn@5.0.0:\n    dependencies:\n      react-native: 0.72.4(react@18.2.0)\n",
        "react-native",
        true,
        "pnpm 6: a package's resolved dependency is installed",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '6.0'\n\npackages:\n\n  /crash-rn@5.0.0:\n    peerDependencies:\n      expo: '>=49.0.0'\n    peerDependenciesMeta:\n      expo:\n        optional: true\n    transitivePeerDependencies:\n      - expo\n",
        "expo",
        false,
        "pnpm 6: an optional peer, its meta and a transitive peer are not installed",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '6.0'\n\ntime:\n  /react-native@0.72.4: '2023-08-01T00:00:00.000Z'\n",
        "react-native",
        false,
        "pnpm 6: a time stamp is no install",
    ),
    // pnpm 9: importers always, `name@version` under packages and snapshots.
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      react-native:\n        specifier: 0.76.1\n        version: 0.76.1(react@18.3.1)\n",
        "react-native",
        true,
        "pnpm 9: a dependency of an importer",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '9.0'\n\npackages:\n\n  'react-native@0.76.1':\n    resolution: {integrity: sha512-C}\n",
        "react-native",
        true,
        "pnpm 9: a package's key, quoted",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '9.0'\n\nsnapshots:\n\n  react-native@0.76.1(react@18.3.1):\n    dependencies:\n      react: 18.3.1\n",
        "react-native",
        true,
        "pnpm 9: a snapshot's key",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '9.0'\n\ncatalogs:\n  default:\n    react-native:\n      specifier: 0.76.1\n      version: 0.76.1\n",
        "react-native",
        false,
        "pnpm 9: a catalog's entry is no install",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '9.0'\n\noverrides:\n  react-native: 0.76.1\n  expo@51.0.0: 52.0.0\n",
        "expo",
        false,
        "pnpm 9: an override, by name or by selector, is no install",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '9.0'\n\npatchedDependencies:\n  react-native@0.76.1:\n    hash: 0123\n    path: patches/react-native@0.76.1.patch\n",
        "react-native",
        false,
        "pnpm 9: a patch's key is no install",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '9.0'\n\nimporters:\n\n  apps/web:\n    dependenciesMeta:\n      expo:\n        injected: true\n",
        "expo",
        false,
        "pnpm 9: a dependency's meta is no install",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '9.0'\n\npackages:\n\n  some-state-lib@8.0.5:\n    peerDependencies:\n      react-native: '>=0.59'\n    peerDependenciesMeta:\n      react-native:\n        optional: true\n",
        "react-native",
        false,
        "pnpm 9: an optional peer and its meta are not installed",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      rn:\n        specifier: npm:react-native@0.76.1\n        version: react-native@0.76.1\n",
        "react-native",
        true,
        "pnpm 9: an alias installs its target, under the alias's name",
    ),
    // yarn 1: entries at a line's start, several descriptors on one line.
    (
        "yarn.lock",
        "# yarn lockfile v1\n\n\nreact-native@^0.70.0:\n  version \"0.70.1\"\n",
        "react-native",
        true,
        "yarn 1: an entry",
    ),
    (
        "yarn.lock",
        "# yarn lockfile v1\n\n\n\"@scope/x@1.0.0\", react-native-config@^1.5.0:\n  version \"1.5.0\"\n",
        "react-native-config",
        true,
        "yarn 1: the second descriptor of an entry line",
    ),
    (
        "yarn.lock",
        "# yarn lockfile v1\n\n\n\"rn@npm:react-native@0.70.0\":\n  version \"0.70.0\"\n",
        "react-native",
        true,
        "yarn 1: an alias installs its target",
    ),
    // yarn berry: quoted entries; peers and metas indented inside them.
    (
        "yarn.lock",
        "__metadata:\n  version: 8\n\n\"react-native@npm:0.76.1\":\n  version: 0.76.1\n",
        "react-native",
        true,
        "berry: an entry",
    ),
    (
        "yarn.lock",
        "__metadata:\n  version: 8\n\n\"some-state-lib@npm:8.0.5\":\n  peerDependencies:\n    react-native: \">=0.59\"\n  peerDependenciesMeta:\n    react-native:\n      optional: true\n",
        "react-native",
        false,
        "berry: an optional peer and its meta are not installed",
    ),
    (
        "yarn.lock",
        "__metadata:\n  version: 8\n\n\"app@workspace:.\":\n  dependenciesMeta:\n    expo:\n      built: false\n",
        "expo",
        false,
        "berry: a dependency's meta is no install",
    ),
    (
        "yarn.lock",
        "__metadata:\n  version: 8\n\n\"react-native-config@patch:react-native-config@npm%3A1.5.3#~/.yarn/patches/a.patch\":\n  version: 1.5.3\n",
        "react-native-config",
        true,
        "berry: a patched entry is installed",
    ),
    // package-lock.json 1, 2 and 3.
    (
        "package-lock.json",
        "{\n  \"lockfileVersion\": 3,\n  \"packages\": {\n    \"node_modules/react-native\": {\n      \"version\": \"0.76.1\"\n    }\n  }\n}\n",
        "react-native",
        true,
        "npm 3: a package's key",
    ),
    (
        "package-lock.json",
        "{\n  \"lockfileVersion\": 3,\n  \"packages\": {\n    \"node_modules/foo/node_modules/expo\": {\n      \"version\": \"52.0.0\"\n    }\n  }\n}\n",
        "expo",
        true,
        "npm 3: a package installed nested under another",
    ),
    (
        "package-lock.json",
        "{\n  \"lockfileVersion\": 3,\n  \"packages\": {\n    \"\": {\n      \"peerDependencies\": {\"react-native\": \"*\"},\n      \"peerDependenciesMeta\": {\"react-native\": {\"optional\": true}}\n    }\n  }\n}\n",
        "react-native",
        false,
        "npm 3: the project's peer and its meta are not installed",
    ),
    (
        "package-lock.json",
        "{\n  \"lockfileVersion\": 1,\n  \"dependencies\": {\n    \"react-native\": {\n      \"version\": \"0.60.0\"\n    }\n  }\n}\n",
        "react-native",
        true,
        "npm 1: a dependency with its version",
    ),
    (
        "package-lock.json",
        "{\n  \"lockfileVersion\": 1,\n  \"dependencies\": {\n    \"foo\": {\n      \"version\": \"1.0.0\",\n      \"requires\": {\"react-native\": \"^0.60\"}\n    }\n  }\n}\n",
        "react-native",
        false,
        "npm 1: a package's requirement is no install",
    ),
    // bun.lock: `"name": ["name@...`, nested keys too.
    (
        "bun.lock",
        "{\n  \"lockfileVersion\": 1,\n  \"packages\": {\n    \"react-native\": [\"react-native@0.76.1\", \"\", {}, \"sha512-D\"],\n  }\n}\n",
        "react-native",
        true,
        "bun: a package",
    ),
    (
        "bun.lock",
        "{\n  \"lockfileVersion\": 1,\n  \"packages\": {\n    \"foo/expo\": [\"expo@52.0.0\", \"\", {}, \"sha512-E\"],\n  }\n}\n",
        "expo",
        true,
        "bun: a package installed nested under another",
    ),
    (
        "bun.lock",
        "{\n  \"lockfileVersion\": 1,\n  \"workspaces\": {\n    \"\": {\n      \"peerDependencies\": {\"react-native\": \"*\"},\n      \"optionalPeers\": [\"react-native\"],\n    },\n  },\n  \"patchedDependencies\": {\n    \"react-native@0.76.1\": \"patches/rn.patch\",\n  },\n}\n",
        "react-native",
        false,
        "bun: a peer, an optional peer and a patch's key are not installed",
    ),
    (
        "bun.lock",
        "{\n  \"lockfileVersion\": 1,\n  \"packages\": {\n    \"rn\": [\"react-native@0.76.1\", \"\", {}, \"sha512-F\"],\n  }\n}\n",
        "react-native",
        true,
        "bun: an alias installs its target",
    ),
    // One format's shape in another's file is not read by that format's rule.
    (
        "yarn.lock",
        "dependencies:\n  react-native: 0.71.3\n",
        "react-native",
        false,
        "a pnpm dependency's shape in a yarn.lock",
    ),
    (
        "package-lock.json",
        "lockfileVersion: '9.0'\n\npackages:\n\n  react-native@0.76.1:\n    resolution: {}\n",
        "react-native",
        false,
        "a pnpm package's shape in a package-lock.json",
    ),
    (
        "pnpm-lock.yaml",
        "react-native@^0.70.0:\n  version \"0.70.1\"\n",
        "react-native",
        false,
        "a yarn entry's shape in a pnpm-lock.yaml",
    ),
];

#[test]
fn a_lockfile_names_a_package_only_where_its_format_says_it_is_installed() {
    let wrong: Vec<&str> = TABLE
        .iter()
        .filter(|(file, text, name, want, _)| named(file, text, name) != *want)
        .map(|(.., why)| *why)
        .collect();
    assert!(wrong.is_empty(), "{} rows wrong: {wrong:#?}", wrong.len());
}

#[test]
fn an_optional_peer_alone_neither_picks_recipe_rn_nor_adds_a_doubt() {
    // A checkout with no React Native whose pnpm lockfile names react-native and expo only as someone's optional
    // peers is keyed by the tree for having no react-native, never by recipe RN.
    let peer = "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      some-state-lib:\n        \
                specifier: ^8.0.5\n        version: 8.0.5\n\npackages:\n\n  some-state-lib@8.0.5:\n    \
                peerDependencies:\n      expo: '>=49'\n      react-native: '>=0.59'\n    peerDependenciesMeta:\n      \
                expo:\n        optional: true\n      react-native:\n        optional: true\n";
    let mut files = fixture("base");
    files.remove("package-lock.json");
    files.insert("pnpm-lock.yaml".to_string(), peer.to_string());
    let rows = rows_of(&files);
    let read = |p: &str| {
        files
            .get(p)
            .map(|b| b.clone().into_bytes())
            .ok_or(format!("{p}: absent"))
    };
    let chosen = select(&rows, &read).expect("no refusal");
    assert_eq!(
        chosen.tree_because.as_deref(),
        Some("no lockfile names react-native")
    );
    // With react-native installed beside them, the optional expo peer adds no doubt: recipe RN.
    files.insert(
        "pnpm-lock.yaml".to_string(),
        format!("{peer}\n  react-native@0.76.1:\n    resolution: {{integrity: sha512-B}}\n"),
    );
    let rows = rows_of(&files);
    let read = |p: &str| {
        files
            .get(p)
            .map(|b| b.clone().into_bytes())
            .ok_or(format!("{p}: absent"))
    };
    assert_eq!(select(&rows, &read).expect("no refusal").tree_because, None);
}
