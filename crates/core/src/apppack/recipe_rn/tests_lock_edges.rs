//! A lockfile's shapes at the edges where a near reading still passed the table and the golden cases: a pnpm
//! dependencies block given as a flow mapping, and a package-lock.json key whose value only looks like an alias's.

use super::lock;

/// (lockfile, its text, the name asked, installed, why).
const TABLE: &[(&str, &str, &str, bool, &str)] = &[
    // A dependencies block given as a flow mapping: its keys quoted or not, never a string that only looks like one.
    (
        "pnpm-lock.yaml",
        "lockfileVersion: 5.4\n\ndependencies: {'react-native-config': 1.5.0}\n",
        "react-native-config",
        true,
        "pnpm: a flow mapping's single-quoted key",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: 5.4\n\ndependencies: {a: 1, \"react-native-config\": 1.5.0}\n",
        "react-native-config",
        true,
        "pnpm: a flow mapping's double-quoted key",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: 5.4\n\ndependencies: {'react-native-config: 1.5.0}\n",
        "react-native-config",
        false,
        "pnpm: a flow mapping's key whose quote never closes",
    ),
    (
        "pnpm-lock.yaml",
        "lockfileVersion: 5.4\n\ndependencies: 'see react-native-config: 1.5.0'\n",
        "react-native-config",
        false,
        "pnpm: a quoted string holding `name:`, no flow mapping",
    ),
    // package-lock.json: an alias's `"name"` or `"version": "npm:..."` names its target, and no other key does.
    (
        "package-lock.json",
        "{\n  \"lockfileVersion\": 3,\n  \"packages\": {\n    \"\": {\"description\": \"react-native\"}\n  }\n}\n",
        "react-native",
        false,
        "npm: the name as another key's value",
    ),
    (
        "package-lock.json",
        "{\n  \"lockfileVersion\": 3,\n  \"packages\": {\n    \"\": {\"surname\": \"react-native\"}\n  }\n}\n",
        "react-native",
        false,
        "npm: the name as the value of a key ending in name",
    ),
    (
        "package-lock.json",
        "{\n  \"lockfileVersion\": 1,\n  \"dependencies\": {\n    \"rn\": {\"version\": \"abc:react-native@0.60.0\"}\n  }\n}\n",
        "react-native",
        false,
        "npm 1: a version naming the package under a prefix other than npm:",
    ),
];

#[test]
fn a_flow_mapping_or_an_alias_s_key_names_a_package_exactly() {
    let wrong: Vec<&str> = TABLE
        .iter()
        .filter(|(file, text, name, want, _)| lock::names(file, text.as_bytes(), name) != *want)
        .map(|(.., why)| *why)
        .collect();
    assert!(wrong.is_empty(), "{} rows wrong: {wrong:#?}", wrong.len());
}
