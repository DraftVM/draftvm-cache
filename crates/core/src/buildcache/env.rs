//! `BuildCache::env`, the one tested table: the settings, options and environment of a build on the kept tree.

use super::{socket_for, BuildCache, Env, Namespace};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// `-driver-batch-count`, pinned for every Mac: batch partitions follow the core count and two counts
/// share no Swift key. 8 is near the smallest Mac's cores, the M1's 8.
pub(super) const DRIVER_BATCH_COUNT: u32 = 8;

/// True when `xcode_build`'s Swift is older than 6.4: its leading digits, Xcode's major version, below 27's (`17F113`
/// is Xcode 26.6's, Swift 6.3; `27B52` 27.2's, Swift 6.4), and a build number with none counts as older, the side
/// that costs a cache hit across paths, never a crash. Swift 6.3's frontend aborts under caching when a job with two
/// or more primary files and prefix-mapped sources emits a located diagnostic (swiftlang/swift issue 93917, fixed for
/// 6.4 by PR 90700, never on `release/6.3`).
fn swift_before_6_4(xcode_build: &str) -> bool {
    let major = xcode_build.split(|c: char| !c.is_ascii_digit()).next();
    major
        .and_then(|d| d.parse::<u32>().ok())
        .is_none_or(|n| n < 27)
}

/// Xcode's intermediates and products folders, mapped as swift-build's `main` maps them (PR 1854).
const MAP_OBJROOT: &str = "$(OBJROOT)=/^intermediates";
const MAP_BUILD_DIR: &str = "$(BUILD_DIR)=/^products";

/// The checkout's map as the namespace's digest names it, whichever checkout builds and whether it is mapped, so
/// every checkout and lane of an app shares one namespace, and the commands that build nothing name the namespace a
/// build fills.
const CHECKOUT_TEMPLATE: &str = "<checkout>";
/// The checkout map's right side: `<checkout>=/^checkout`.
const TO_CHECKOUT: &str = "=/^checkout";
/// The build folder's package checkouts as the namespace's digest names them, whichever lane and app builds.
const SOURCE_PACKAGES_TEMPLATE: &str = "<derived>/SourcePackages";
/// The two settings the maps are in.
const MAP_SETTINGS: [&str; 2] = ["SWIFT_OTHER_PREFIX_MAPPINGS", "CLANG_OTHER_PREFIX_MAPPINGS"];

/// The left sides of the maps that differ by build: a build's own paths, or their template forms for the namespace.
enum MapPaths<'a> {
    Build {
        source_packages: &'a Path,
        checkout: Option<&'a str>,
    },
    Template,
}

mod home;
pub(crate) use home::{home_templated, HOME_TEMPLATE};

/// `settings` with the checkout's map in its template form: the crash memory's digest (`build/crashed.rs`), which a
/// lane's kept tree holds once whichever of the app's checkouts builds there, as before the map. Only the two map
/// settings change; a map's left side holds no whitespace and no `=` (`checkout_map`), so a word of theirs ending in
/// `TO_CHECKOUT` is that map whole.
pub(crate) fn checkout_templated(settings: &[(String, String)]) -> Vec<(String, String)> {
    let word = |w: &str| match w.strip_suffix(TO_CHECKOUT) {
        Some(_) => format!("{CHECKOUT_TEMPLATE}{TO_CHECKOUT}"),
        None => w.to_string(),
    };
    settings
        .iter()
        .map(|(k, v)| match MAP_SETTINGS.contains(&k.as_str()) {
            true => (
                k.clone(),
                v.split(' ').map(word).collect::<Vec<_>>().join(" "),
            ),
            false => (k.clone(), v.clone()),
        })
        .collect()
}

/// The settings a build carries with caching on or off, the build's own: the agent's is removed and named in
/// `overridden`. In the digest: `ARCHS` and `ONLY_ACTIVE_ARCH` pick the architecture, which is in every key.
/// `CODE_SIGN_IDENTITY=-` signs ad hoc, which asks for no certificate, profile or account. Whether a target is signed is
/// the project's own `CODE_SIGNING_ALLOWED`, as in plain Xcode: with it off, an app is built without its entitlements,
/// so its app groups and its keychain groups are not there (measured on Xcode 27.3: six projects, each signed in its
/// own way, come out as plain Xcode's app with this row; with `CODE_SIGNING_ALLOWED=YES` two do not).
pub(crate) const ALWAYS: [(&str, &str); 4] = [
    ("ONLY_ACTIVE_ARCH", "YES"),
    ("ARCHS", "arm64"),
    ("COMPILER_INDEX_STORE_ENABLE", "NO"),
    ("CODE_SIGN_IDENTITY", "-"),
];

/// The settings a build carries with caching on or off unless the agent's own arguments set them, the agent's value
/// then the only one (`yield_defaults`), each with its value for the lane. None changes a key, so none enters the digest
/// and a new one re-keys no pack.
/// - `DEBUG_INFORMATION_FORMAT=dwarf`, no dSYM: no `GenerateDSYMFile` step in a Debug build. Both values give clang
///   and Swift the same `-g`.
/// - `MODULE_CACHE_DIR` at the lane's `module_cache`, beside its plugin store, out of the kept tree: a new
///   DerivedData of a known lane keeps the scanner's modules, which clang reuses only beside the plugin store that
///   built them, so it is never shared across lanes. Explicit compiles clear the path and Swift's is cache-invariant,
///   so it moves no key. `module_cache.rs` makes it, prunes it and drops the row for a build whose folder cannot be
///   made.
pub(super) const DEFAULTS: [(&str, DefaultValue); 2] = [
    (DSYM, |_| "dwarf".into()),
    (MODULE_CACHE, |c| c.module_cache().display().to_string()),
];

/// A default's value for a lane: a constant, or one of the lane's paths.
type DefaultValue = fn(&BuildCache) -> String;

/// The setting that decides whether a build writes a dSYM.
pub(crate) const DSYM: &str = "DEBUG_INFORMATION_FORMAT";

/// Clang's module cache and Swift's (`-fmodules-cache-path`, `-module-cache-path`), the setting of that name; Xcode's
/// default is the kept tree's `ModuleCache.noindex` (`UNREAD_TREE_CACHE`).
pub(super) const MODULE_CACHE: &str = "MODULE_CACHE_DIR";

/// The path clang and Swift are given, `MODULE_CACHE_DIR` unless set itself: an agent that sets it keeps its own
/// cache wherever it names.
pub(super) const CLANG_MODULE_CACHE: &str = "CLANG_MODULE_CACHE_PATH";

/// True for a row a build carries with caching on or off: `ALWAYS`'s and `DEFAULTS`'.
fn either_way(key: &str) -> bool {
    ALWAYS.iter().any(|(k, _)| *k == key) || is_default(key)
}

pub(super) fn is_default(key: &str) -> bool {
    DEFAULTS.iter().any(|(d, _)| *d == key)
}

impl BuildCache {
    /// The build's settings, paths and environment for this lane and `app`. The cache settings come only with a
    /// `socket`: without one the build runs on Xcode's local store alone.
    pub(crate) fn env(&self, app: &str, socket: Option<&Path>) -> Env {
        let root = canonical(&self.root);
        // A key no namespace takes (`check_app`), whose build runs uncached, gets its sha256 instead, so a `/` or a
        // `..` never climbs out of the cache root.
        let folder = if crate::store::namespace::app_ok(app) {
            app.to_string()
        } else {
            format!("{:x}", Sha256::digest(app))
        };
        let derived_data = root
            .join("derived")
            .join(&self.lane)
            .join(&folder)
            .join(&self.xcode_build);
        let repo_dir = root.join("repo").join(&folder);
        let args = [
            "-derivedDataPath".to_string(),
            derived_data.display().to_string(),
            "-packageCachePath".to_string(),
            root.join("spm").display().to_string(),
        ]
        .into_iter()
        .chain(
            [
                "-onlyUsePackageVersionsFromResolvedFile",
                "-disableAutomaticPackageResolution",
                "-showBuildTimingSummary",
            ]
            .map(String::from),
        )
        .collect();
        let checkout = self.checkout_map();
        let notes = match (&self.checkout, &checkout, socket) {
            (Some(c), Err(why), Some(_)) => vec![format!(
                "the checkout {} is not mapped ({why}), so a checkout of the app at another path misses the compiles \
                 of its sources that no Xcode project map covers, on Xcode 26 all of them; a plain absolute path is \
                 mapped",
                c.display()
            )],
            _ => Vec::new(),
        };
        let source_packages = derived_data.join("SourcePackages");
        Env {
            off: None,
            notes,
            settings: self.settings(
                &root,
                socket,
                MapPaths::Build {
                    source_packages: &source_packages,
                    checkout: checkout.ok().flatten().as_deref(),
                },
            ),
            derived_data,
            socket: socket.map(Path::to_path_buf),
            args,
            vars: vec![
                (
                    "DEVELOPER_DIR".into(),
                    self.developer_dir.display().to_string(),
                ),
                ("DRAFTVM_CACHE_DIR".into(), repo_dir.display().to_string()),
                (
                    "CP_HOME_DIR".into(),
                    repo_dir.join("cocoapods").display().to_string(),
                ),
            ],
        }
    }

    /// `app`'s namespace on this Mac's Xcode: its digest is `digest` of the cached build's settings.
    pub(crate) fn namespace(&self, app: &str) -> Namespace {
        Namespace {
            app: app.to_string(),
            xcode_build: self.xcode_build.clone(),
            env_digest: self.digest(self.settings(
                &canonical(&self.root),
                Some(&self.socket),
                MapPaths::Template,
            )),
        }
    }

    /// The SHA-256, hex, of `rows` as `KEY=VALUE` lines joined by newlines, with the lane's own values in template
    /// form (the plugin store as `plugin/<lane>/<xcode build>`, the home as `/Users/<lane>`), so two lanes of a Mac
    /// and two Macs share it, and the Xcode build out of the socket's name (`socket_for`), since it is the
    /// namespace's own part. A default is left out: it changes no key, so adding one re-keys no app's packs.
    fn digest(&self, rows: Vec<(String, String)>) -> String {
        let home = format!("{}=/^home", canonical(&self.home).display());
        let name = |xcode_build: &str| socket_for(Path::new(""), xcode_build).display().to_string();
        let (socket, template) = (name(&self.xcode_build), name("<xcode build>"));
        let lines: Vec<String> = rows
            .into_iter()
            .filter(|(k, _)| !is_default(k))
            .map(|(k, v)| match k.as_str() {
                "COMPILATION_CACHE_CAS_PATH" => format!("{k}=plugin/<lane>/<xcode build>"),
                "COMPILATION_CACHE_REMOTE_SERVICE_PATH" => {
                    format!("{k}={}", v.replacen(&socket, &template, 1))
                }
                _ => format!(
                    "{k}={}",
                    v.replacen(&home, &format!("{HOME_TEMPLATE}=/^home"), 1)
                ),
            })
            .collect();
        format!("{:x}", Sha256::digest(lines.join("\n")))
    }

    /// Xcode's own plugin store for this lane and Xcode, `plugin/<lane>/<xcode build>` on the cache root: the same
    /// string for a lane on every Mac, since the path enters a bridging header's PCH key.
    pub(crate) fn plugin_store(&self) -> PathBuf {
        canonical(&self.root)
            .join("plugin")
            .join(&self.lane)
            .join(&self.xcode_build)
    }

    /// The lane's module cache for this Xcode, `modules/<lane>/<xcode build>` on the cache root, beside its plugin store
    /// (`DEFAULTS`).
    pub(crate) fn module_cache(&self) -> PathBuf {
        canonical(&self.root)
            .join("modules")
            .join(&self.lane)
            .join(&self.xcode_build)
    }

    /// The checkout's map's left side, the checkout as git names it (`canonical`); `None` with no checkout, and the
    /// reason a given one is not mapped, which builds as before the map: a relative one; one that holds the home: the
    /// home itself, whose two maps would share a left side, of which Swift takes the later, or a folder above it
    /// (`/Users`, `/`), no app's checkout; and one a list setting cannot carry, with whitespace, a quote, a
    /// backslash, a `$` or an `=`, since Xcode splits the maps at whitespace and expands `$(...)` in them
    /// (`MAP_OBJROOT`), and a map is `<old>=<new>`, which Swift splits at the first `=` (`-scanner-prefix-map`; a
    /// checkout `a=b` failed every Swift compile on Xcode 27.2). `env` says so in a note. A submodule's checkout is
    /// its own top level, so the superproject's folders stay unmapped.
    fn checkout_map(&self) -> Result<Option<String>, String> {
        let Some(given) = self.checkout.as_deref() else {
            return Ok(None);
        };
        let checkout = canonical(given);
        if !checkout.is_absolute() {
            return Err("it is relative".into());
        }
        if canonical(&self.home).starts_with(&checkout) {
            return Err("it holds the home".into());
        }
        let path = checkout.to_str().ok_or("it is not UTF-8")?;
        match unmappable(path) {
            Some(c) => Err(format!("it holds {c:?}, which a map cannot carry")),
            None => Ok(Some(path.to_string())),
        }
    }

    /// The cached table's rows; `paths` holds the left sides of the two maps that differ by build, the build's own
    /// (`checkout_map`'s for the checkout) or the templates for the namespace.
    fn settings(
        &self,
        root: &Path,
        socket: Option<&Path>,
        paths: MapPaths<'_>,
    ) -> Vec<(String, String)> {
        let mut rows: Vec<(String, String)> = Vec::new();
        if let Some(socket) = socket {
            let (source_packages, checkout) = match paths {
                MapPaths::Build {
                    source_packages,
                    checkout,
                } => (source_packages.display().to_string(), checkout),
                MapPaths::Template => (
                    SOURCE_PACKAGES_TEMPLATE.to_string(),
                    Some(CHECKOUT_TEMPLATE),
                ),
            };
            // OBJROOT and BUILD_DIR whole, by upstream's names (swift-build PR 1854, after Xcode 27.2): the project
            // map covers only a target's own products and temp folders, and CocoaPods builds each pod into a products
            // folder of its own, so another pod's headers kept the lane's path in 42% of a React Native app's clang
            // compiles. Xcode expands the macros per target; the scanners sort the maps deepest first, so a checkout
            // under the home takes its own map. Xcode clones Swift packages into the build folder's `SourcePackages`,
            // and a target that reads a sibling package's headers or modules there kept the lane's path in its key:
            // a second lane of one Swift app missed 139 of 1,108 cacheable tasks on every build (Xcode 27.2).
            let mut maps = format!(
                "{MAP_OBJROOT} {MAP_BUILD_DIR} {}=/^home {}=/^spm {source_packages}=/^packages",
                canonical(&self.home).display(),
                root.join("spm").display()
            );
            if let Some(checkout) = checkout {
                maps.push_str(&format!(" {checkout}{TO_CHECKOUT}"));
            }
            // On a Swift before 6.4 its sources stay unmapped: one primary file per job avoided that Swift's abort
            // (`swift_before_6_4`), but the incremental build after a failed one then failed a Swift job with
            // "primary file... was not found in file list" (the list mapped, the primary not). Swift's keys then hold
            // the checkout's and DerivedData's paths: in a new lane every Swift compile missed and every C-family
            // compile hit. The cell is in the digest, so an Xcode 26 namespace re-keys once.
            let swift_maps = if swift_before_6_4(&self.xcode_build) {
                "NO"
            } else {
                "YES"
            };
            for (k, v) in [
                ("COMPILATION_CACHE_ENABLE_CACHING", "YES".to_string()),
                ("COMPILATION_CACHE_ENABLE_PLUGIN", "YES".to_string()),
                (
                    "COMPILATION_CACHE_REMOTE_SERVICE_PATH",
                    socket.display().to_string(),
                ),
                (
                    "COMPILATION_CACHE_CAS_PATH",
                    self.plugin_store().display().to_string(),
                ),
                ("SWIFT_ENABLE_PREFIX_MAPPING", swift_maps.to_string()),
                ("CLANG_ENABLE_PREFIX_MAPPING", "YES".to_string()),
                ("SWIFT_ENABLE_PROJECT_PREFIX_MAPPING", "YES".to_string()),
                ("CLANG_ENABLE_PROJECT_PREFIX_MAPPING", "YES".to_string()),
                ("SWIFT_OTHER_PREFIX_MAPPINGS", maps.clone()),
                ("CLANG_OTHER_PREFIX_MAPPINGS", maps),
                ("OTHER_SWIFT_FLAGS", swift_flags("$(inherited)")),
            ] {
                rows.push((k.to_string(), v));
            }
        }
        rows.extend(ALWAYS.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        rows.extend(DEFAULTS.iter().map(|(k, v)| (k.to_string(), v(self))));
        rows
    }
}

/// `OTHER_SWIFT_FLAGS`'s value: `base`, then the pinned batch count.
pub(super) fn swift_flags(base: &str) -> String {
    format!("{base} -driver-batch-count {DRIVER_BATCH_COUNT}")
}

/// The same build without the cache: the uncached rebuild's and `--cache off`'s `Env`. Caching is turned off on the
/// command line, which wins over a project that turns it on in its own settings. `ALWAYS` and `DEFAULTS` stay, so a
/// build that falls back or opts out differs from the cached one only in the cache (no dSYM step more).
pub(crate) fn uncached(env: &Env) -> Env {
    let off = ("COMPILATION_CACHE_ENABLE_CACHING".to_string(), "NO".into());
    let settings = std::iter::once(off)
        .chain(env.settings.iter().filter(|(k, _)| either_way(k)).cloned())
        .collect();
    Env {
        settings,
        socket: None,
        ..env.clone()
    }
}

/// The first character of `path` that the left side of a prefix map cannot carry: whitespace, a quote, a backslash, a
/// `$` or an `=` (why each: `checkout_map`). One list for the checkout's map and the home's.
fn unmappable(path: &str) -> Option<char> {
    path.chars()
        .find(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\' | '$' | '='))
}

/// What in `path` a prefix map cannot carry, read as the maps write it, its real path (a link's own name is in no
/// map): the character and the real path that holds it. The home's map and the root's are written for every cached
/// build (`cached`), so the verbs refuse such a home or root before any build (`cli/args.rs`), where a checkout's map
/// is only left out. A root not made yet (`prepare` makes it) is read as its deepest folder that exists, resolved,
/// with the rest after it, which is the path `canonical` gives once it is made; a relative one is read from the
/// working folder.
pub(crate) fn unmappable_path(path: &Path) -> Option<(char, PathBuf)> {
    // `absolute` fails for an empty path or with no working folder to read it from: such a path is read as given.
    let path = &std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let (mut rest, mut at) = (Vec::new(), path.as_path());
    let real = loop {
        if let Ok(real) = std::fs::canonicalize(at) {
            break rest.iter().rev().fold(real, |p, name| p.join(name));
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name);
                at = parent;
            }
            _ => break path.to_path_buf(),
        }
    };
    let c = unmappable(&real.to_string_lossy())?;
    Some((c, real))
}

/// `p` as the compiler sees it, every symlink resolved, so the prefix maps and the plugin store's path in a PCH key
/// match; a path that does not exist yet as given (`prepare` makes the root first).
fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

#[cfg(test)]
mod tests;
