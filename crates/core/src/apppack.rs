//! The app pack: the built `.app` stored under a key made from the build's native inputs, so a `build` whose inputs
//! built before installs that product and runs no `xcodebuild`. This module is the pack's core: the
//! key, the store under `apps/`, and the decision "hit, miss with the changed inputs, or off with a reason". It
//! installs and launches nothing, holds no lock and never touches the network; the hit path and the runner's wiring
//! call it. Correctness before speed: a pack is a hit only when every native input in the key is equal by hash, every
//! learned input is unchanged and every blob is whole; any doubt is a miss or off.

pub mod checks;
mod decide;
pub mod device;
pub(crate) mod flight;
mod inputs;
mod key;
mod learned;
mod manifest;
pub mod memo;
mod recipe_rn;
mod recording;
mod snapshot;
mod store;
#[cfg(test)]
pub(crate) mod testrepo;
#[cfg(test)]
mod tests;

use crate::buildcache::Namespace;
use device::Hashes;
pub(crate) use key::PackKey;
/// A kept tree's list of files for its next build, which the runner keeps too (`build/changed/list.rs`).
pub(crate) use learned::kept_list;
/// What a build read that changed, by the pack's own rule: the runner's questions after a passing cached build and before
/// any build (`build/changed.rs`, `changed/restore.rs`), and what the build wrote itself, which neither asks of.
pub(crate) use learned::{changed_during, restored_since_last, written_by_the_build, Roots};
/// The build's checkout as git names it, which the cached settings map.
pub(crate) use manifest::checkout_root;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
/// For the runner: the store's one read protocol (`store/read.rs`).
pub(crate) use store::read::read as read_checked;
use store::{Entry, Record, Store};

/// The store's layout version, a folder of `apps/`: a binary reads, writes
/// and reaps only its own, so an older binary neither serves nor deletes a newer one's records or blobs, and two
/// versions on one cache root never take each other's packs for torn. Moves when a record's or a blob's format
/// changes in a way an older binary would misread.
const LAYOUT: &str = "v1";

/// What the layout before versions put directly in `apps/`, removed by the reaper.
const OLD_LAYOUT: [&str; 3] = ["keys", "blobs", "tmp"];

/// The most lookups' identities one process keeps: a build makes one or two lookups.
const LOOKUPS_MAX: usize = 64;

/// The most changed inputs a miss names; the rest are counted.
const CHANGED_MAX: usize = 20;

/// What one `build` asks. `checkout` is any folder inside the git checkout; the manifest is of its top level.
pub(crate) struct Request<'a> {
    pub ns: &'a Namespace,
    /// An opaque digest of the tools on the build's `PATH`.
    pub toolchain: &'a str,
    pub target: &'a Target,
    pub checkout: &'a Path,
    /// `--build always`: no lookup; the key is still made, so the build that runs is recorded.
    pub always: bool,
    /// The environment `xcodebuild` will run with, by name, as the runner gives it (its own with the changes it applies
    /// before the spawn): a config's build-time reads of it are in the key. `Sync`: a build's record reads beside its
    /// launch (`keep.rs`).
    pub env: &'a (dyn Fn(&str) -> Option<OsString> + Sync),
}

/// This process's environment, for the tests and the probe that ask a lookup with no runner's changes.
#[cfg(test)]
pub(crate) fn process_env(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

/// What is built: the SDK is `iphonesimulator` (a device destination is `off (device)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub scheme: String,
    pub configuration: String,
    pub archs: String,
    pub destination: Destination,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Destination {
    Simulator {
        device_type: String,
        runtime: String,
    },
    Device,
}

/// The build a pack came from (its lane and time).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Provenance {
    pub lane: String,
    pub at_unix_ms: u64,
}

/// A pack that passed every check `decide` makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pack {
    pub key: PackKey,
    pub from: Provenance,
    /// The bundle's folder name, `DraftShopper.app`.
    pub app: String,
    /// The product's id: equal for equal bytes under any key (what a device's install record holds).
    pub product: String,
    pub bytes: u64,
    /// What `Built::facts` held when the pack was recorded.
    pub facts: String,
    entries: Vec<Entry>,
}

impl Pack {
    /// What the pack's files hash to: its bundle's install stamps from them (`device::stamp`).
    pub(crate) fn hashes(&self) -> Hashes {
        Hashes::of(&self.entries)
    }
}

/// What a lookup answers. `dropped` on a miss is one line for each record the lookup deleted, for the build's log:
/// a record that did not read back, or one naming a blob that failed its hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Decision {
    Hit {
        pack: Pack,
    },
    Miss {
        key: PackKey,
        miss: Miss,
        dropped: Vec<String>,
    },
    /// `--build always`: nothing was looked up; the build that runs is recorded under `key`.
    Always {
        key: PackKey,
    },
    /// No key and no lookup; `detail` is one plain sentence.
    Off {
        reason: PackOff,
        detail: String,
    },
}

/// The inputs a miss names: at most `CHANGED_MAX`, and how many more there are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Changed {
    pub names: Vec<String>,
    pub more: usize,
}

impl Changed {
    fn of(mut names: Vec<String>) -> Changed {
        let more = names.len().saturating_sub(CHANGED_MAX);
        names.truncate(CHANGED_MAX);
        Changed { names, more }
    }
}

/// Why a lookup found no pack to serve. `since` is the pack the miss is measured against: this target's newest for
/// `InputsChanged`, the key's own for the other two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Miss {
    /// No pack of this target is held: its first build on this Mac, or its first under this Xcode, toolchain or
    /// device.
    NoPack,
    InputsChanged {
        changed: Changed,
        since: Provenance,
    },
    /// The key is held, and a file the build read outside the key changed or went: hashed, or for a file under
    /// `node_modules/` or `Pods/` by its size and times, and when those moved by its data stream or its bytes
    /// (`learned/content.rs`).
    LearnedChanged {
        changed: Changed,
        since: Provenance,
    },
    /// The key was held and `blob` failed its hash or was gone: deleted with every pack naming it.
    PackCorrupt {
        blob: String,
        since: Provenance,
    },
}

impl Miss {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Miss::NoPack => "no_pack",
            Miss::InputsChanged { .. } => "inputs_changed",
            Miss::LearnedChanged { .. } => "learned_changed",
            Miss::PackCorrupt { .. } => "pack_corrupt",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PackOff {
    Device,
    /// The recipe refused the checkout: an iOS project the manifest does not hold, a config that cannot be read, a
    /// lockfile with nothing beside it that says what is installed.
    NoRecipe,
    /// No manifest: not a git checkout, or one git cannot describe file by file.
    NoManifest,
}

impl PackOff {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            PackOff::Device => "device",
            PackOff::NoRecipe => "no_recipe",
            PackOff::NoManifest => "no_manifest",
        }
    }
}

/// Where and when a recorded build ran. `derived_data` is that build's own kept tree, never one two apps share;
/// everything under `cache_root` is generated. Every path canonical.
pub(crate) struct Built<'a> {
    pub lane: &'a str,
    /// The build's boundary, taken before its restore question (`BuildResult::boundary`): a file the build read that
    /// changed at or after it (by its modification time or its inode's change time) is not for sure what the product
    /// was made from, so that build is not recorded.
    pub boundary: SystemTime,
    pub derived_data: &'a Path,
    pub cache_root: &'a Path,
    pub developer_dir: &'a Path,
    /// The hit path's own note about the product, at most 4 KiB, given back as `Pack::facts`.
    pub facts: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Recorded {
    /// This call wrote the key.
    Stored,
    /// The key was held: the first writer's pack stays and this product is dropped.
    Held,
    /// Nothing stored, and why.
    Skipped { why: String },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Reaped {
    pub keys: usize,
    pub blobs: usize,
    pub bytes: u64,
    /// Entries that could not be read or deleted, passed over.
    pub skipped: usize,
}

/// The app packs of one cache root.
pub(crate) struct AppPacks {
    store: Store,
    /// `apps/`, which holds the store of each layout version and what every version shares: `devices/` and `locks/`.
    shared: PathBuf,
    /// What this process's last lookup of each key took before its build, for its `record`: in memory only, under
    /// the key the lookup made.
    lookups: std::sync::Mutex<std::collections::HashMap<String, Lookup>>,
}

/// What a lookup of a key, and the step before its build, took for its record.
#[derive(Clone)]
struct Lookup {
    /// The checkout's folder the key was made in.
    root: PathBuf,
    /// The identities of the folders on the way to the keyed inputs.
    folders: learned::Folders,
    /// The kept tree's listed installed files, hashed just before the build.
    rewritten: learned::Rewritten,
}

impl AppPacks {
    /// Makes `apps/` and its folders under the cache root (`apps/<LAYOUT>/{keys,blobs,tmp}/`, `devices/`, `locks/`),
    /// and refuses a store this user cannot trust: one of them a link, another user's, or writable by others (kind
    /// `PermissionDenied`, `store::trusted`). Idempotent; one `lstat` a folder.
    pub(crate) fn open(cache_root: &Path) -> io::Result<AppPacks> {
        let shared = cache_root.join("apps");
        store::trusted(&shared)?;
        let store = Store::open(shared.join(LAYOUT))?;
        for folder in ["devices", "locks"] {
            store::trusted(&shared.join(folder))?;
        }
        Ok(AppPacks {
            store,
            shared,
            lookups: Default::default(),
        })
    }

    /// The store of this binary's layout, `apps/<LAYOUT>/`.
    #[cfg(test)]
    pub(crate) fn dir(&self) -> &Path {
        &self.store.dir
    }

    /// `apps/`: the devices' records and locks and the keys' flights, which every layout shares.
    pub(crate) fn shared(&self) -> &Path {
        &self.shared
    }

    /// The pack's bundle at `<into>/<pack.app>`, which must not exist: each file a clone of its blob (a copy off
    /// APFS). An error leaves no partial bundle and is a miss to the caller, which builds: a reaper under a bound
    /// far too small can take a blob between the hit and this call.
    pub(crate) fn materialize(&self, pack: &Pack, into: &Path) -> io::Result<PathBuf> {
        let dest = into.join(&pack.app);
        self.store.materialize(&pack.entries, &dest)?;
        Ok(dest)
    }

    /// Evicts packs by last hit, oldest first, until the store is within `max_bytes`, then the blobs no pack names;
    /// never anything a record or a hit in flight could hold (`store/reap.rs`).
    pub(crate) fn reap(&self, max_bytes: u64) -> io::Result<Reaped> {
        // The layout before versions, which no binary of a layout reads: a one-time miss for whoever used it.
        for old in OLD_LAYOUT {
            let _ = std::fs::remove_dir_all(self.shared.join(old));
        }
        self.store
            .reap(max_bytes, SystemTime::now(), store::REAP_GRACE)
    }

    /// What a lookup of `key` in this process took, if one did.
    fn lookup_of(&self, key: &PackKey) -> Option<Lookup> {
        crate::lock(&self.lookups).get(key.as_str()).cloned()
    }

    /// Keeps the identities a lookup of `key` in the checkout `root` took for its record; a process makes a lookup or
    /// two, so the few kept are cleared once there are more than `LOOKUPS_MAX`.
    fn remember(&self, key: &PackKey, root: &Path, folders: learned::Folders) {
        let mut lookups = crate::lock(&self.lookups);
        if lookups.len() >= LOOKUPS_MAX {
            lookups.clear();
        }
        let lookup = Lookup {
            root: root.to_path_buf(),
            folders,
            rewritten: learned::Rewritten::default(),
        };
        lookups.insert(key.to_string(), lookup);
    }

    /// Just before the build of `key` in the kept tree `derived_data`, under the tree's lock: hashes the installed
    /// files the tree's last build listed as rewritten during it, for this build's record. With no lookup of `key` in
    /// this process, nothing: a change of such a file is then refused as before. At most `FILES_MAX` files of at most
    /// `FILE_MAX` bytes. Returns the checkout's root the lookup made the key in (git's top level), from which the
    /// runner's list names a file under the checkout too (`build/changed/list.rs`).
    pub(crate) fn before_build(&self, key: &PackKey, derived_data: &Path) -> Option<PathBuf> {
        let root = self.lookup_of(key)?.root;
        let rewritten = learned::Rewritten::before(derived_data, &root);
        if let Some(lookup) = crate::lock(&self.lookups).get_mut(key.as_str()) {
            lookup.rewritten = rewritten;
        }
        Some(root)
    }

    /// Deletes the pack of `key`, for a hit whose app crashed at launch: the build that follows records a fresh
    /// pack instead of finding the key held. Its blobs are the reaper's. Gone already is `Ok`.
    pub(crate) fn forget(&self, key: &PackKey) -> io::Result<()> {
        crate::store::remove_if_present(&self.store.key(key.as_str())).map(|_| ())
    }
}

impl Pack {
    fn of(key: PackKey, record: Record) -> Pack {
        let bytes = record.blobs().iter().filter_map(|(_, len)| *len).sum();
        Pack {
            key,
            from: record.head.provenance(),
            app: record.head.app,
            product: store::product_id(&record.entries),
            bytes,
            facts: record.facts,
            entries: record.entries,
        }
    }
}

/// The module's parsers of bytes it did not write itself, for a fuzz target: the first byte picks
/// one, the rest is its input. Each refuses or answers, which is what this says; none panics.
#[doc(hidden)]
pub fn fuzz_parsers(data: &[u8]) -> bool {
    let Some((&which, bytes)) = data.split_first() else {
        return false;
    };
    match which % 7 {
        0 => manifest::parse_index(bytes).is_ok(),
        1 => manifest::parse_listing(bytes).is_ok(),
        2 => Record::parse(bytes, &"0".repeat(64)).is_some(),
        3 => store::parse_inputs(bytes).is_some(),
        4 => learned::fuzz_database(bytes),
        5 => learned::parse_pack_list(bytes).is_some(),
        _ => recipe_rn::fuzz(bytes),
    }
}
