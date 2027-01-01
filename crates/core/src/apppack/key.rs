//! The app pack key: `sha256(VERSION ‖ target digest ‖ recipe ‖ native-input digest)`, the target digest being the
//! app key, Xcode build, build_env digest, toolchain digest, target and the environment the configs name; and which
//! recipe gives the native inputs. The target's digest says which packs are "this target's" when a miss names what
//! changed.

use super::inputs::{inputs, Chosen};
use super::manifest::{join, marker_beside, Manifest, Row, BUILD};
use super::recipe_rn;
use super::{Destination, PackOff, Request};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// The key's version: a changed recipe or key layout is a new string, so a new key space, one build per app. v3: a
/// pack's installed list holds each file's data stream and hash and the recording checkout's path, which an older
/// binary misreads; the store's records and other blobs are as before, and a binary parses a key's list only under
/// that key, so the new key space keeps the binaries' packs apart.
const VERSION: &str = "draftvm-app-pack-v3";
/// The most of a config file or a lockfile a recipe reads; one past it refuses the recipe.
const CONFIG_MAX: u64 = 64 << 20;

/// An app pack key, 64 hex digits: the same key means the same product.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PackKey {
    hex: String,
    /// The digest of the native inputs in it: one for every device, scheme and argument the same inputs are built with.
    native: String,
}

impl PackKey {
    pub(crate) fn as_str(&self) -> &str {
        &self.hex
    }

    pub(crate) fn native(&self) -> &str {
        &self.native
    }
}

impl fmt::Display for PackKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.hex)
    }
}

/// Which recipe chose the native inputs. Told apart in the key itself: the same rows under another recipe are another
/// key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Recipe {
    ReactNative,
    Tree,
}

impl Recipe {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Recipe::ReactNative => "rn",
            Recipe::Tree => "tree",
        }
    }
}

/// A request's key and what it was made from.
pub(super) struct Keyed {
    pub key: PackKey,
    /// The digest of everything in the key but the native inputs.
    pub target: String,
    pub recipe: Recipe,
    /// The native inputs, sorted by path.
    pub inputs: Vec<Row>,
}

/// The key of a request over its checkout's manifest, or why there is none: the recipe's refusal
/// (`Off { NoRecipe }`), or ignored files and links the key cannot hold (`Off { NoManifest }`).
pub(super) fn keyed(req: &Request, manifest: &Manifest) -> Result<Keyed, (PackOff, String)> {
    let (recipe, chosen, env) = native_inputs(manifest).map_err(|why| (PackOff::NoRecipe, why))?;
    if let Some(file) = env.contains(ENVFILE).then(|| (req.env)(ENVFILE)).flatten() {
        // react-native-config reads the file ENVFILE names, beside the app: rule 6 keys a `.env*` file there, and
        // a path anywhere else is a file no rule keys.
        let name = file.to_string_lossy();
        if !name.starts_with(".env") || name.contains('/') {
            let why =
                format!("ENVFILE names {name}, which is no .env file beside the app the key holds");
            return Err((PackOff::NoRecipe, why));
        }
    }
    // The build reads the agent's own checkout, ignored files and all, and through its links.
    let inputs = inputs(manifest, chosen).map_err(|why| (PackOff::NoManifest, why))?;
    Ok(key_of(req, recipe, inputs, &env))
}

/// What react-native-config reads its file's name from.
const ENVFILE: &str = "ENVFILE";

fn key_of(req: &Request, recipe: Recipe, inputs: Vec<Row>, env: &BTreeSet<String>) -> Keyed {
    let target = target_digest(req, env);
    let native = digest(&inputs);
    let hex = fields(&[VERSION, &target, recipe.as_str(), &native]);
    Keyed {
        key: PackKey { hex, native },
        target,
        recipe,
        inputs,
    }
}

/// The recipe and what it chose. Recipe RN's rows when a lockfile names react-native and its rules can be trusted
/// here; else every row (recipe tree: the tree's content is keyed, never the commit, so a revert hits).
fn native_inputs(manifest: &Manifest) -> Result<(Recipe, Chosen, BTreeSet<String>), String> {
    let read = |path: &str| read_bounded(&manifest.root.join(path), path);
    let chosen = recipe_rn::select(&manifest.rows, &read)?;
    let env = chosen.env.clone();
    // A build's own output folder: `build` at the top of an iOS folder.
    let outputs = |ios: &BTreeSet<String>| ios.iter().map(|ios| join(ios, BUILD)).collect();
    if chosen.tree_because.is_some() {
        // No rule said where the iOS project is: `ios/` of the checkout and of each package.
        let homes = manifest
            .rows
            .iter()
            .filter_map(|r| r.path.strip_suffix("package.json"))
            .filter(|d| d.is_empty() || d.ends_with('/'))
            .chain([""]);
        let ios: BTreeSet<String> = homes.map(|d| format!("{d}ios")).collect();
        let chosen = Chosen {
            rows: manifest.rows.clone(),
            whole: BTreeSet::from([String::new()]),
            outputs: outputs(&ios),
            native: ios,
        };
        return Ok((Recipe::Tree, chosen, env));
    }
    // What a lockfile asks for is not what is installed, and the agent runs the installs: a lockfile
    // with nothing beside it that says what its package manager installed leaves the installed state unknown.
    let rule_2 = chosen
        .rules
        .get("2")
        .ok_or("recipe RN named no lockfile rule")?;
    let lockfiles = rule_2.iter().filter(|p| !p.ends_with("package.json"));
    if let Some(lockfile) = lockfiles
        .copied()
        .find(|p| marker_beside(p, &manifest.rows).is_none())
    {
        return Err(format!(
            "{lockfile}: nothing beside it says what is installed (no node_modules/ marker of its package manager)"
        ));
    }
    let paths: BTreeSet<&str> = chosen.rules.values().flatten().copied().collect();
    let rows = manifest
        .rows
        .iter()
        .filter(|r| paths.contains(r.path.as_str()))
        .cloned()
        .collect();
    let whole: BTreeSet<String> = chosen
        .ios_dirs
        .union(&chosen.native_packages)
        .cloned()
        .collect();
    let chosen = Chosen {
        rows,
        native: whole.clone(),
        whole,
        outputs: outputs(&chosen.ios_dirs),
    };
    Ok((Recipe::ReactNative, chosen, env))
}

pub(super) fn read_bounded(file: &Path, name: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let read = File::open(file).and_then(|f| f.take(CONFIG_MAX + 1).read_to_end(&mut bytes));
    match read {
        Ok(_) if bytes.len() as u64 <= CONFIG_MAX => Ok(bytes),
        Ok(_) => Err(format!("{name} is larger than {CONFIG_MAX} bytes")),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

/// Everything in the key but the native inputs: the namespace, the toolchain, the target, and the value of each
/// environment variable a config names (unset its own value), which `xcodebuild` passes to the config's code.
fn target_digest(req: &Request, env: &BTreeSet<String>) -> String {
    let (ns, t) = (req.ns, req.target);
    // The destination's device type and runtime are in the key until `ENABLE_ONLY_ACTIVE_RESOURCES=NO` is a build_env
    // row: Xcode thins the asset catalog for the device it builds for. Dropping the device then is this one field.
    let device = match &t.destination {
        Destination::Simulator {
            device_type,
            runtime,
        } => fields(&[device_type, runtime]),
        Destination::Device => String::new(),
    };
    fields(&[
        &ns.app,
        &ns.xcode_build,
        &ns.env_digest,
        req.toolchain,
        &t.scheme,
        &t.configuration,
        "iphonesimulator",
        &t.archs,
        &device,
        &env_digest(req, env),
    ])
}

/// Each name and its value, a byte for set or unset before it, so unset and set to nothing differ.
fn env_digest(req: &Request, env: &BTreeSet<String>) -> String {
    let mut h = Sha256::new();
    for name in env {
        h.update((name.len() as u64).to_le_bytes());
        h.update(name.as_bytes());
        match (req.env)(name) {
            Some(value) => {
                let value = value.as_bytes();
                h.update([1]);
                h.update((value.len() as u64).to_le_bytes());
                h.update(value);
            }
            None => h.update([0]),
        }
    }
    format!("{:x}", h.finalize())
}

/// The SHA-256 of the fields, each behind its length, so no two lists of fields share a hash input.
fn fields(fields: &[&str]) -> String {
    let mut h = Sha256::new();
    for f in fields {
        h.update((f.len() as u64).to_le_bytes());
        h.update(f.as_bytes());
    }
    format!("{:x}", h.finalize())
}

/// The digest of rows sorted by path: `path NUL id NUL kind LF` each, `recipe.py`'s `digest` with `Mode::kind`.
pub(super) fn digest(rows: &[Row]) -> String {
    let mut h = Sha256::new();
    for row in rows {
        let kind = row.mode.kind();
        h.update(format!("{}\0{}\0{kind}\n", row.path, row.id));
    }
    format!("{:x}", h.finalize())
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_inputs;
