//! The rules that read files: rule 2's lockfiles, rule 1's iOS project folders, rule 3's patches and rule 4's native
//! packages, each a part of `recipe.py`'s `select`.

use super::patches::{normpath, patched_paths, under, workspace_patches};
use super::podfile::{self, podfile};
use super::rock::rock;
use super::strict::{self, Place};
use super::{base, dir, is_lockfile, lock, Tree, RN_CONFIGS, ROCK_CONFIGS};
use crate::apppack::manifest::inside;
use serde_json::Value;
use std::collections::BTreeSet;

/// Where a `package.json` names what it installs: a dependency added and not yet installed is in no lockfile.
const INSTALLS: [&str; 3] = ["dependencies", "devDependencies", "optionalDependencies"];

/// What the lockfiles say: rule 2's paths, and which packages one of them names.
pub(super) struct Locks<'a> {
    pub chosen: BTreeSet<&'a str>,
    pub react_native: bool,
    pub rn_config: bool,
    pub expo: bool,
}

/// Rule 2: every lockfile and `package.json`, whole; and whether a lockfile names react-native, which picks this
/// recipe, react-native-config, whose Ruby reads `.env` into the native build (rule 6), and expo.
pub(super) fn lockfiles<'a>(tree: &Tree<'a, '_>) -> Result<Locks<'a>, String> {
    let mut locks = Locks {
        chosen: BTreeSet::new(),
        react_native: false,
        rn_config: false,
        expo: false,
    };
    for &path in &tree.paths {
        if is_lockfile(base(path)) {
            let (blob, file) = ((tree.read)(path)?, base(path));
            locks.react_native |= lock::names(file, &blob, "react-native");
            locks.rn_config |= lock::names(file, &blob, "react-native-config");
            locks.expo |= lock::names(file, &blob, "expo");
            locks.chosen.insert(path);
        } else if base(path) == "package.json" {
            locks.chosen.insert(path);
        }
    }
    Ok(locks)
}

/// True when a `package.json` names expo among what it installs.
pub(super) fn package_names_expo(tree: &Tree) -> Result<bool, String> {
    let mut named = false;
    for path in tree.paths.iter().filter(|p| base(p) == "package.json") {
        let pkg = tree.json(path)?;
        let installs = |key: &&str| pkg.get(*key).and_then(Value::as_object);
        named |= INSTALLS
            .iter()
            .filter_map(installs)
            .any(|deps| deps.contains_key("expo"));
    }
    Ok(named)
}

/// Rule 1's iOS project folders, each with the package it belongs to, the union of three: the folder of the Podfile
/// the CLI finds below the package, or below its `project.ios.sourceDir`, the `sourceDir` as written, and
/// `<package>/ios` whenever it holds a row. The CLI's answer alone would drop an `ios/` it does not name (a Podfile
/// in `macos/`): a missed input is a stale app, a wider one a rebuild. With no `react-native.config.js` each
/// sourceDir a CLI may take is in the union (`source_dirs`). The repo root's count whenever it finds a Podfile or its
/// `ios/` holds a row; a package's when the package is an app, one that depends on react-native with a Podfile found
/// or an `.xcodeproj` in its `ios/` (a library declares react-native as a peer and stays rule 4's, whole). A
/// `sourceDir` outside the checkout, or holding no file, refuses the recipe; several Podfiles and none in `ios/` is a
/// doubt, since the CLI then picks by the disk's order.
pub(super) fn apps<'a>(
    tree: &Tree<'a, '_>,
    homes: &BTreeSet<&'a str>,
) -> Result<Vec<(&'a str, String)>, String> {
    let projects: BTreeSet<&str> = tree
        .paths
        .iter()
        .filter(|p| p.ends_with(".xcodeproj/project.pbxproj"))
        .map(|p| dir(dir(p)))
        .collect();
    let mut out = Vec::new();
    // Each place the CLI may start its Podfile search, with the Podfile it finds there.
    let search = |src: &Option<String>, d: &'a str| {
        let root = src.clone().unwrap_or_else(|| d.to_string());
        // Podfiles of another package are that package's, unless the search starts inside it.
        let own = |n: &&&str| !n.is_empty() && !inside(&root, n);
        let nested: BTreeSet<&str> = homes.iter().filter(own).copied().collect();
        let pod = podfile(tree.within(&root), &root, &nested);
        (root, pod)
    };
    for &d in homes {
        let mut srcs = source_dirs(tree, d)?;
        held(tree, &srcs)?;
        let ios = under(d, "ios");
        let has_ios = !tree.within(&ios).is_empty();
        let mut pods: Vec<(String, Option<podfile::Podfile>)> =
            srcs.iter().map(|s| search(s, d)).collect();
        let found = pods.iter().any(|(_, pod)| pod.is_some());
        let app = match d {
            _ if srcs.iter().any(Option::is_some) => true,
            "" => found || has_ios,
            _ => {
                let pkg = tree.json(&under(d, "package.json"))?;
                pkg.get("dependencies")
                    .and_then(Value::as_object)
                    .is_some_and(|deps| deps.contains_key("react-native"))
                    && (found || projects.contains(ios.as_str()))
            }
        };
        if !app {
            continue;
        }
        // An app reads the rock config at or above it when its Podfile runs Rock: its folder joins the union.
        let rock = rock_source_dir(tree, d, homes)?;
        held(tree, &rock)?;
        pods.extend(rock.iter().map(|s| search(s, d)));
        srcs.extend(rock);
        let mut dirs: BTreeSet<String> = srcs.iter().flatten().cloned().collect();
        for (root, pod) in pods {
            if pod.as_ref().is_some_and(|pod| pod.by_disk) {
                let why = format!("several Podfiles under {} and none in ios/", show(&root));
                tree.doubt.borrow_mut().push(why);
            }
            dirs.extend(pod.map(|pod| pod.dir));
        }
        dirs.extend(has_ios.then_some(ios));
        out.extend(dirs.into_iter().map(|dir| (d, dir)));
    }
    Ok(out)
}

/// The `project.ios.sourceDir`s a CLI may take for package `d`, None for "no sourceDir". Every CLI reads
/// `react-native.config.js` first (cli-config `readConfigFromDisk.ts`: v13.6.4 `.js` alone, v14 and v15.0 `.js`
/// then `.ts`, v15.1 `.js`, `.cjs`, `.mjs`, `.ts`, v20.2.0 `.js`, `.cjs`, `.ts`, `.mjs`), so its sourceDir is the
/// one when it is there; with none, a CLI reads one of the others by its version or none at all, so each one's and
/// none. Each config's doubts are noted whether or not a CLI reads it; a refusal is an `Err`.
/// A refusal for a sourceDir outside the checkout or holding no file: no input the manifest holds.
fn held(tree: &Tree, srcs: &[Option<String>]) -> Result<(), String> {
    for src in srcs.iter().flatten() {
        if outside(src) {
            return Err(format!(
                "project.ios.sourceDir {src} is outside the workspace"
            ));
        }
        if tree.within(src).is_empty() {
            return Err(format!("project.ios.sourceDir {src} holds no file"));
        }
    }
    Ok(())
}

fn source_dirs(tree: &Tree, d: &str) -> Result<Vec<Option<String>>, String> {
    let mut found = Vec::new();
    for name in RN_CONFIGS {
        let config = under(d, name);
        if tree.held(&config).is_some() {
            let text = tree.text(&config)?;
            found.push((name, read_config(tree, &config, &text, d)?));
        }
    }
    let js = found.iter().find(|(name, _)| *name == RN_CONFIGS[0]);
    Ok(match js {
        Some((_, src)) => vec![src.clone()],
        None => std::iter::once(None)
            .chain(found.into_iter().filter_map(|(_, src)| src.map(Some)))
            .collect(),
    })
}

/// The iOS folder Rock's `config` command gives the app at `d`, as rule 1 candidates, from the nearest rock config at
/// `d` or above it among the packages (Rock searches up from where it runs, `config.ts`' `importUp`): its
/// `platformIOS` sourceDir joined to its root (`getProjectConfig` joins it, cli-config-apple `config/index.ts` 35),
/// or with none the search from that root. None when no rock config is there or one is beside another (a doubt,
/// `select`); a config the scan cannot read, or a search from a folder above the app, is a doubt; a root outside the
/// checkout is a candidate `held` refuses, as a sourceDir there is.
fn rock_source_dir(
    tree: &Tree,
    d: &str,
    homes: &BTreeSet<&str>,
) -> Result<Vec<Option<String>>, String> {
    let at = |h: &str| -> Vec<String> {
        let held = ROCK_CONFIGS.iter().map(|n| under(h, n));
        held.filter(|p| tree.held(p).is_some()).collect()
    };
    let nearest = homes
        .iter()
        .filter(|h| inside(d, h) && !at(h).is_empty())
        .max_by_key(|h| h.len());
    let configs = nearest.map(|h| at(h)).unwrap_or_default();
    let (Some(&h), [config]) = (nearest, configs.as_slice()) else {
        return Ok(Vec::new());
    };
    let found = rock(&tree.text(config)?)
        .map_err(|why| format!("{config} {why}"))
        .and_then(|found| {
            let root = found.root.map_or(h.to_string(), |r| joined(h, &r));
            match found.source_dir {
                // No iOS platform: Rock does not set project.ios.
                _ if !found.ios => Ok(None),
                Some(sd) => Ok(Some(joined(&root, &sd))),
                None if root == d => Ok(None),
                // Below the app, or outside the checkout, which `held` refuses: no key holds a project there.
                None if inside(&root, d) || outside(&root) => Ok(Some(root)),
                None => Err(format!(
                    "{config}: names no sourceDir, so Rock searches {}, above the app",
                    show(&root)
                )),
            }
        });
    match found {
        Ok(src) => Ok(vec![src]),
        Err(why) => {
            tree.doubt.borrow_mut().push(why);
            Ok(Vec::new())
        }
    }
}

/// A folder as a reason names it.
fn show(dir: &str) -> &str {
    if dir.is_empty() {
        "the repo root"
    } else {
        dir
    }
}

/// `p` joined to folder `d` as posixpath.join does (an absolute `p` stands alone); the repo root is `""`.
fn joined(d: &str, p: &str) -> String {
    let joined = if p.starts_with('/') || d.is_empty() {
        normpath(p)
    } else {
        under(d, p)
    };
    if joined == "." {
        String::new()
    } else {
        joined
    }
}

/// True for a path outside the checkout: absolute, or climbing out of it.
fn outside(path: &str) -> bool {
    path.starts_with('/') || path == ".." || path.starts_with("../")
}

/// One config read by the strict reader (`strict.rs`): its `project.ios.sourceDir` joined to its package (the repo
/// root is `""`), its doubts noted and its environment variables and resolved packages named in the tree; an `Err`
/// when no key can hold what it reads, or when a path it names (a dependency's root, `reactNativePath`,
/// `require.resolve`'s `paths`) is outside the checkout: codegen and the pod read a dependency from its root, which
/// no recipe keys outside it.
fn read_config(tree: &Tree, config: &str, text: &str, d: &str) -> Result<Option<String>, String> {
    let found = strict::read(text);
    if !found.offs.is_empty() {
        return Err(format!(
            "{config} {}: no key can hold what it reads",
            found.offs.join("; ")
        ));
    }
    let doubts = found.doubts.iter().map(|why| format!("{config} {why}"));
    tree.doubt.borrow_mut().extend(doubts);
    tree.env.borrow_mut().extend(found.env);
    tree.resolves.borrow_mut().extend(found.resolves);
    let podspecs = found.podspecs.iter().map(|p| joined(d, p));
    tree.podspecs.borrow_mut().extend(podspecs);
    for (what, place) in &found.places {
        let at = match place {
            Place::Rel(p) => joined(d, p),
            Place::Abs(a) => a.clone(),
        };
        if outside(&at) {
            return Err(format!("{what} {at} is outside the workspace"));
        }
    }
    Ok(found.source_dir.map(|sd| joined(d, &sd)))
}

/// Rule 3: `patches/` at every package root, `.yarn/patches/`, and each path a `patchedDependencies` entry or a
/// `patch:` dependency names in a `package.json` or a `pnpm-workspace.yaml`.
pub(super) fn patches<'a>(
    tree: &Tree<'a, '_>,
    homes: &BTreeSet<&'a str>,
) -> Result<BTreeSet<&'a str>, String> {
    let mut named = BTreeSet::new();
    let mut chosen = BTreeSet::new();
    for &d in homes {
        named.extend(patched_paths(d, &tree.json(&under(d, "package.json"))?));
        chosen.extend(tree.within(&under(d, "patches")));
    }
    for &path in &tree.paths {
        if base(path) == "pnpm-workspace.yaml" {
            match workspace_patches(&tree.text(path)?) {
                Some(found) => named.extend(found.iter().map(|p| under(dir(path), p))),
                None => tree
                    .doubt
                    .borrow_mut()
                    .push(format!("{path} lists patchedDependencies on one line")),
            }
        }
        if format!("/{path}").contains("/.yarn/patches/") {
            chosen.insert(path);
        }
    }
    for name in &named {
        chosen.extend(tree.within(name));
        chosen.extend(tree.held(name));
    }
    Ok(chosen)
}

/// Rule 4's folders: each workspace package with native code (an `ios/` or `apple/` folder, a `*.podspec`, an
/// `expo-module.config.json`, or `codegenConfig` in its `package.json`) that is no app, and every folder outside
/// `Pods/` that holds a `*.podspec`, with or without a `package.json`.
pub(super) fn native_packages(
    tree: &Tree,
    pkg_dirs: &BTreeSet<&str>,
    app_dirs: &BTreeSet<&str>,
) -> Result<BTreeSet<String>, String> {
    let mut roots = BTreeSet::new();
    for &d in pkg_dirs
        .iter()
        .filter(|d| !d.is_empty() && !app_dirs.contains(*d))
    {
        let native = !tree.within(&format!("{d}/ios")).is_empty()
            || !tree.within(&format!("{d}/apple")).is_empty()
            || tree.held(&format!("{d}/expo-module.config.json")).is_some()
            || tree.within(d).iter().any(|p| p.ends_with(".podspec"))
            || tree
                .json(&format!("{d}/package.json"))?
                .get("codegenConfig")
                .is_some();
        if native {
            roots.insert(d.to_string());
        }
    }
    let specs = tree
        .paths
        .iter()
        .filter(|p| p.ends_with(".podspec") && !format!("/{p}").contains("/Pods/"));
    roots.extend(specs.map(|p| dir(p).to_string()));
    // The folder of each podspec a config names inside the checkout.
    roots.extend(tree.podspecs.borrow().iter().cloned());
    Ok(roots)
}

/// A package of the checkout a config resolves by its name whose `package.json` has an `exports` map that does not
/// send `./package.json` to itself: Node then finds another file of the package, which no rule keys, as
/// `require.resolve('<name>/<file>')` would. A doubt. Every other `package.json` it can find is a row of rule 2 (a
/// package of the checkout, its workspace link included) or the install's.
pub(super) fn exports_maps(tree: &Tree) -> Result<(), String> {
    let resolves = tree.resolves.borrow().clone();
    if resolves.is_empty() {
        return Ok(());
    }
    for &path in tree.paths.iter().filter(|p| base(p) == "package.json") {
        let pkg = tree.json(path)?;
        let named = pkg.get("name").and_then(Value::as_str);
        let Some(name) = named.filter(|n| resolves.contains(*n)) else {
            continue;
        };
        let own = pkg.get("exports").is_none_or(|e| {
            e.get("./package.json").and_then(Value::as_str) == Some("./package.json")
        });
        if !own {
            let why = format!(
                "{path}: an exports map, which may send {name}/package.json to another file"
            );
            tree.doubt.borrow_mut().push(why);
        }
    }
    Ok(())
}
