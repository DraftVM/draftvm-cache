//! A lockfile's alias installs its target, in every format, and a dependencies block is one by its place, never a
//! package named `dependencies` under a peer's meta. The reference's answers are `scans.test.py`'s rows of the same
//! names.

use super::lock;

/// (lockfile, its text, the name asked, installed, why).
const TABLE: &[(&str, &str, &str, bool, &str)] = &[
    // An alias installs its target's code under the alias's name: autolinking links it and its build phases run
    // (react-native-config's reads `.env`), so the target counts in every format.
    (
        "pnpm-lock.yaml",
        "lockfileVersion: 5.4\n\ndependencies:\n  rnc: /react-native-config/1.5.0\n",
        "react-native-config",
        true,
        "pnpm 5.4: an alias's value is its target's path",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: '6.0'\n\ndependencies:\n  rnc:\n    specifier: npm:react-native-config@1.5.0\n    version: /react-native-config@1.5.0\n",
        "react-native-config",
        true,
        "pnpm 6: an alias's version is its target's path",
    ),
    (
        "pnpm-lock.yaml",
        "importers:\n  .:\n    dependencies:\n      rnc:\n        specifier: npm:react-native-config@1.5.0\n        version: react-native-config@1.5.0\n",
        "react-native-config",
        true,
        "pnpm 9: an alias's version is its target's",
    ),
    (
        "yarn.lock",
        "\"rnc@npm:react-native-config@1.5.0\":\n  version: 1.5.0\n  resolution: \"react-native-config@npm:1.5.0\"\n",
        "react-native-config",
        true,
        "berry: an alias's descriptor names its target",
    ),
    (
        "yarn.lock",
        "# yarn lockfile v1\n\n\nrnc@npm:react-native-config@^1.5.0:\n  version \"1.5.0\"\n",
        "react-native-config",
        true,
        "yarn 1: an unquoted alias's descriptor names its target",
    ),
    (
        "package-lock.json",
        "{\n  \"packages\": {\n    \"node_modules/rnc\": {\n      \"name\": \"react-native-config\",\n      \"version\": \"1.5.0\"\n    }\n  }\n}\n",
        "react-native-config",
        true,
        "package-lock 3: an alias's entry names its target",
    ),
    (
        "package-lock.json",
        "{\n  \"dependencies\": {\n    \"rnc\": {\n      \"version\": \"npm:react-native-config@1.5.0\"\n    }\n  }\n}\n",
        "react-native-config",
        true,
        "package-lock 1: an alias's version names its target",
    ),
    (
        "bun.lock",
        "{\n  \"packages\": {\n    \"rnc\": [\"react-native-config@1.5.0\", \"\", {}, \"sha512-x\"],\n  }\n}\n",
        "react-native-config",
        true,
        "bun: an alias's entry names its target",
    ),
    // A package named `dependencies` under a peer's meta is no dependencies block.
    (
        "pnpm-lock.yaml",
        "packages:\n  foo@1.0.0:\n    peerDependenciesMeta:\n      dependencies:\n        react-native: x\n",
        "react-native",
        false,
        "pnpm: a peer's meta for a package named dependencies",
    ),
    (
        "pnpm-lock.yaml",
        "importers:\n  .:\n    dependencies:\n      packages:\n        specifier: 1.0.0\n        version: 1.0.0\n    peerDependencies:\n      react-native@0.76.0: x\n",
        "react-native",
        false,
        "pnpm: a dependency named packages, and a peer",
    ),
    // A flow mapping the line scan does not read counts: a missed react-native-config would leave `.env` unkeyed.
    (
        "pnpm-lock.yaml",
        "importers:\n  .:\n    dependencies: {react-native-config: {specifier: 1.5.0, version: 1.5.0}}\n",
        "react-native-config",
        true,
        "pnpm: a dependencies block as a flow mapping",
    ),
];

#[test]
fn an_alias_s_target_is_installed_and_a_block_is_read_by_its_place() {
    let wrong: Vec<&str> = TABLE
        .iter()
        .filter(|(file, text, name, want, _)| lock::names(file, text.as_bytes(), name) != *want)
        .map(|(.., why)| *why)
        .collect();
    assert!(wrong.is_empty(), "{} rows wrong: {wrong:#?}", wrong.len());
}
