//! Recipe RN: the native inputs of a React Native app, chosen from the manifest by rules 1 to 6, 9 and 10, so an
//! agent's JavaScript edit leaves the key where it was and anything a native build reads moves it. It is a union of
//! coarse rules: a false miss costs a build, a false hit runs the wrong app. The rules are written once;
//! `testdata/apppack/reference/recipe.py` is their reference, which `recipe_rn/tests.rs` is checked against rule by
//! rule. Not built: rule 7 (no repo setup file exists) and rule 8 (Expo's own hash). So wherever the rules cannot be
//! trusted to name every native input, the whole tree is keyed instead. Never a guess: the cost is a build per edit.

mod lex;
mod lock;
mod names;
mod patches;
mod podfile;
mod rock;
mod rules;
mod scan;
mod strict;

use super::manifest::{is_lockfile, is_marker, split, Mode, Row, NODE_MODULES};
use names::{is_spec, per_user};
pub(super) use names::{native_ext, read_anywhere};
use patches::{under, workspace_patches};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

// Rules 1 and 4: Xcode's per-user state (`PER_USER`) is never an input. A row under `Pods/`, `build/` or
// `DerivedData/` is one git lists, so a file somebody committed or did not ignore, and is keyed like any other: the
// build's own outputs are left out where they are ignored (`manifest/hidden.rs`), never by a folder's name.
/// Rule 1: where `project.ios.sourceDir` is read from, in the order every CLI searches them (`rules::source_dirs`).
const RN_CONFIGS: [&str; 4] = [
    "react-native.config.js",
    "react-native.config.cjs",
    "react-native.config.ts",
    "react-native.config.mjs",
];
/// Where Rock, whose `config` command a Rock app's Podfile runs, finds its config, searched up from the app
/// (callstackincubator/rock `packages/config/src/lib/config.ts` at cb08140c): it sets the iOS project there.
const ROCK_CONFIGS: [&str; 3] = ["rock.config.js", "rock.config.ts", "rock.config.mjs"];
/// An Expo config, as `@expo/config` resolves one: `./app.config` with each of its `DYNAMIC_CONFIG_EXTS`, then
/// `app.config.json` (expo/expo `packages/@expo/config/src/Config.ts`, read 2026-11-14); `app.json` is read for its
/// `expo` key.
const EXPO_CONFIGS: [&str; 7] = [
    "app.config.ts",
    "app.config.mts",
    "app.config.cts",
    "app.config.mjs",
    "app.config.cjs",
    "app.config.js",
    "app.config.json",
];
/// Rule 6: the config and pin files, at the repo root, a package root or the iOS project directory; and every
/// Expo config and `react-native.config.*` there.
const CONFIGS: [&str; 8] = [
    "app.json",
    ".xcode.env",
    "Gemfile",
    "Gemfile.lock",
    ".ruby-version",
    ".xcode-version",
    ".nvmrc",
    ".node-version",
];

/// Reads a manifest path's bytes; an error refuses the recipe (a config the rules cannot read is no key).
pub(super) type Read<'r> = &'r dyn Fn(&str) -> Result<Vec<u8>, String>;

/// What the rules chose, by rule, and what they found on the way.
pub(super) struct Selection<'a> {
    pub rules: BTreeMap<&'static str, BTreeSet<&'a str>>,
    /// Why the rules cannot be trusted to name every native input of this checkout, so the whole tree is keyed:
    /// every reason, sorted and joined by `; `.
    pub tree_because: Option<String>,
    /// Rule 1's and rule 4's folders: where a native build's files are, ignored ones included.
    pub ios_dirs: BTreeSet<String>,
    pub native_packages: BTreeSet<String>,
    /// The environment variables the configs name: each one's value is in the key, unset its own value.
    pub env: BTreeSet<String>,
}

/// The manifest's paths outside `node_modules`, sorted, and the questions the rules ask of them.
struct Tree<'a, 'r> {
    paths: Vec<&'a str>,
    read: Read<'r>,
    /// What a rule met that it cannot read for sure; any entry keys the whole tree.
    doubt: RefCell<Vec<String>>,
    /// The environment variables a config names.
    env: RefCell<BTreeSet<String>>,
    /// The packages whose `package.json` a config resolves.
    resolves: RefCell<BTreeSet<String>>,
    /// The folders of the podspecs a config names inside the checkout: rule 4's, whole.
    podspecs: RefCell<BTreeSet<String>>,
}

impl<'a> Tree<'a, '_> {
    /// The path as the manifest holds it, when it does.
    fn held(&self, path: &str) -> Option<&'a str> {
        let at = self.paths.binary_search(&path).ok()?;
        Some(self.paths[at])
    }

    /// The paths under folder `dir`: one run of the sorted list, since `0` sorts right after `/`.
    fn within(&self, dir: &str) -> &[&'a str] {
        if dir.is_empty() {
            return &self.paths;
        }
        let at = |edge: String| {
            let found = self.paths.binary_search(&edge.as_str());
            found.unwrap_or_else(|i| i)
        };
        &self.paths[at(format!("{dir}/"))..at(format!("{dir}0"))]
    }

    /// The JSON object at `path`: an empty one when the file is absent, and an empty one with a doubt noted when it
    /// is there and is no JSON object (Expo reads `app.json` as JSON5; a `package.json` that does not parse says
    /// nothing about what it depends on).
    fn json(&self, path: &str) -> Result<Value, String> {
        let empty = Value::Object(Default::default());
        if self.held(path).is_none() {
            return Ok(empty);
        }
        let parsed = serde_json::from_slice::<Value>(&(self.read)(path)?);
        Ok(parsed.ok().filter(Value::is_object).unwrap_or_else(|| {
            self.doubt
                .borrow_mut()
                .push(format!("{path} is not a JSON object"));
            empty
        }))
    }

    fn text(&self, path: &str) -> Result<String, String> {
        Ok(String::from_utf8_lossy(&(self.read)(path)?).into_owned())
    }
}

fn base(path: &str) -> &str {
    split(path).1
}

fn dir(path: &str) -> &str {
    split(path).0
}

/// The rules over a manifest's rows (sorted by path). An `Err` is the recipe's refusal, `Off { NoRecipe }`: an iOS
/// project the manifest does not hold, or a config that cannot be read.
pub(super) fn select<'a>(rows: &'a [Row], read: Read) -> Result<Selection<'a>, String> {
    let paths: Vec<&str> = rows
        .iter()
        .map(|r| r.path.as_str())
        .filter(|p| !p.split('/').any(|c| c == NODE_MODULES))
        .collect();
    let tree = Tree {
        paths,
        read,
        doubt: RefCell::default(),
        env: RefCell::default(),
        resolves: RefCell::default(),
        podspecs: RefCell::default(),
    };
    let pkg_dirs: BTreeSet<&str> = tree
        .paths
        .iter()
        .filter(|p| base(p) == "package.json")
        .map(|p| dir(p))
        .collect();
    let mut homes = pkg_dirs.clone();
    homes.insert("");
    let tree_keyed = |because: String, env: BTreeSet<String>| Selection {
        rules: BTreeMap::new(),
        tree_because: Some(because),
        ios_dirs: BTreeSet::new(),
        native_packages: BTreeSet::new(),
        env,
    };

    let rules::Locks {
        chosen: rule2,
        react_native,
        rn_config,
        expo,
    } = rules::lockfiles(&tree)?;
    if !react_native {
        // No lockfile names react-native: recipe tree keys every row, so no rule is asked and none can refuse.
        return Ok(tree_keyed(
            "no lockfile names react-native".to_string(),
            BTreeSet::new(),
        ));
    }
    let expo = expo || rules::package_names_expo(&tree)?;
    let apps = rules::apps(&tree, &homes)?;
    rules::exports_maps(&tree)?;
    let app_dirs: BTreeSet<&str> = apps.iter().map(|(d, _)| *d).collect();
    let ios_dirs: BTreeSet<String> = apps.iter().map(|(_, ios)| ios.clone()).collect();
    let native_packages = rules::native_packages(&tree, &pkg_dirs, &app_dirs)?;
    let rule3 = rules::patches(&tree, &homes)?;
    // An Expo config at the root or any package root, whether or not its `ios/` is in the manifest: with continuous
    // native generation the folder is ignored, and the config and its plugins are what the project is made from.
    let mut expo_config = false;
    for d in &homes {
        expo_config |= tree.json(&under(d, "app.json"))?.get("expo").is_some()
            || EXPO_CONFIGS
                .iter()
                .any(|n| tree.held(&under(d, n)).is_some());
    }
    // A rock config is read where it is a package's or the repo's (`rules::source_dirs`); elsewhere, or beside
    // another, the scan cannot tell which app reads it.
    for p in tree
        .paths
        .iter()
        .filter(|p| ROCK_CONFIGS.contains(&base(p)))
    {
        let beside = ROCK_CONFIGS
            .iter()
            .filter(|n| tree.held(&under(dir(p), n)).is_some());
        if !homes.contains(dir(p)) || beside.count() > 1 {
            let why = format!("{p}: Rock sets the iOS project there, which the scan does not read");
            tree.doubt.borrow_mut().push(why);
        }
    }
    if expo && !expo_config {
        // Expo is installed, or about to be, and nothing here says how it is configured: a config under a name or
        // in a place the rules do not know would be read by the build all the same.
        let why = "a lockfile or a package.json names expo and no Expo config is in the manifest";
        tree.doubt.borrow_mut().push(why.to_string());
    }
    // Every doubt, each once and sorted, so one run shows all that must change (and the order is no rule's).
    let mut why: BTreeSet<String> = tree.doubt.borrow().iter().cloned().collect();
    if expo_config {
        why.insert("an Expo config".to_string());
    }
    // react-native-config's Ruby reads the file ENVFILE names into the native build (ReadDotEnv.rb).
    let mut env = tree.env.borrow().clone();
    if rn_config {
        env.insert("ENVFILE".to_string());
    }
    if !why.is_empty() {
        let because = why.into_iter().collect::<Vec<_>>().join("; ");
        return Ok(tree_keyed(because, env));
    }
    if ios_dirs.is_empty() {
        return Err(
            "a lockfile names react-native and no iOS project folder holds a file git lists"
                .to_string(),
        );
    }
    let whole = |dirs: &BTreeSet<String>| -> BTreeSet<&'a str> {
        dirs.iter()
            .flat_map(|d| {
                tree.within(d)
                    .iter()
                    .copied()
                    .filter(move |p| !per_user(p, d))
            })
            .collect()
    };
    let config_homes: BTreeSet<&str> = homes
        .iter()
        .copied()
        .chain(ios_dirs.iter().map(String::as_str))
        .collect();
    // react-native-firebase's build phase finds firebase.json within two folders above the iOS project's and embeds
    // it in Info.plist (packages/app/ios_config.sh 97-109 at 461659ea): every one is keyed.
    let config = |p: &&str| {
        let name = base(p);
        name == "firebase.json"
            || (config_homes.contains(dir(p))
                && (CONFIGS.contains(&name)
                    || EXPO_CONFIGS.contains(&name)
                    || RN_CONFIGS.contains(&name)
                    || (rn_config && name.starts_with(".env"))))
    };
    let rules = BTreeMap::from([
        ("1", whole(&ios_dirs)),
        ("2", rule2),
        ("3", rule3),
        ("4", whole(&native_packages)),
        (
            "5",
            tree.paths
                .iter()
                .copied()
                .filter(|p| is_spec(base(p)))
                .collect(),
        ),
        ("6", tree.paths.iter().copied().filter(config).collect()),
        (
            "9",
            rows.iter()
                .filter(|r| r.mode == Mode::Gitlink)
                .map(|r| r.path.as_str())
                .collect(),
        ),
        (
            "10",
            tree.paths
                .iter()
                .copied()
                .filter(|p| native_ext(p))
                .collect(),
        ),
        (
            "installed",
            rows.iter()
                .map(|r| r.path.as_str())
                .filter(|p| is_marker(p))
                .collect(),
        ),
    ]);
    Ok(Selection {
        rules,
        tree_because: None,
        ios_dirs,
        native_packages,
        env,
    })
}

/// The readers and the rules over one input, for the fuzz target (`apppack::fuzz_parsers`): a small React Native
/// checkout whose `react-native.config.js` holds `bytes`. True when the rules then chose recipe RN's rows.
pub(super) fn fuzz(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    // Each answers or refuses; the fuzzer looks for a panic or a read that never ends, not for their answers.
    let _ = strict::read(&text);
    let _ = rock::rock(&text);
    let _ = workspace_patches(&text);
    for file in [
        "pnpm-lock.yaml",
        "yarn.lock",
        "package-lock.json",
        "bun.lock",
        "bun.lockb",
    ] {
        let _ = lock::names(file, bytes, "react-native");
    }
    let files = [
        ("apps/m/package.json", "{\"name\": \"m\"}"),
        ("ios/Podfile", "pod"),
        ("package.json", "{\"name\": \"app\"}"),
        ("react-native.config.js", ""),
        ("yarn.lock", "react-native@1:\n"),
    ];
    let rows: Vec<Row> = files
        .iter()
        .map(|(p, _)| Row {
            path: p.to_string(),
            id: String::new(),
            mode: Mode::File,
        })
        .collect();
    let read = |path: &str| match files.iter().find(|(p, _)| *p == path) {
        Some(("react-native.config.js", _)) => Ok(bytes.to_vec()),
        Some((_, body)) => Ok(body.as_bytes().to_vec()),
        None => Err(format!("{path}: no such file")),
    };
    select(&rows, &read).is_ok_and(|chosen| chosen.tree_because.is_none())
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_config;
#[cfg(test)]
mod tests_helper;
#[cfg(test)]
mod tests_hidden;
#[cfg(test)]
mod tests_lock;
#[cfg(test)]
mod tests_lock_alias;
#[cfg(test)]
mod tests_lock_edges;
#[cfg(test)]
mod tests_places;
#[cfg(test)]
mod tests_reads;
#[cfg(test)]
mod tests_rock;
#[cfg(test)]
mod tests_scans;
#[cfg(test)]
mod tests_tokens;
