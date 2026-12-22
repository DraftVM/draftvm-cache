//! `record`: the product of a build that passed put into the store under its key, and every reason not to: a product
//! is stored only when it is for sure the product of the inputs its key names.

use super::device::Hashes;
use super::key::{Keyed, Recipe};
use super::learned::{self, Since, Written};
use super::manifest::{Mode, Row};
use super::store::{self, Entry, Head, Held, Landed, Record};
use super::{AppPacks, Built, Lookup, PackKey, Recorded, Request};
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// How a product file that holds an app's JavaScript is named, any case: React Native's own `main.jsbundle`, and
/// what a custom bundle step writes (`index.ios.bundle`, `main.bundle.js`, Hermes bytecode).
const JS_BUNDLES: [&str; 4] = [".jsbundle", ".bundle", ".bundle.js", ".hbc"];
/// The one configuration whose React Native product is sure to embed no JavaScript: React Native's script bundles
/// for every other, and a bundle's assets are files of any name.
const DEBUG: &str = "Debug";

/// Why recipe RN's key does not speak for this product, if it does not: the key holds no JavaScript, so the product
/// must hold none either, as a file or behind a link (`names` is both).
fn javascript_in<'a>(
    configuration: &str,
    mut names: impl Iterator<Item = &'a String>,
) -> Option<String> {
    if configuration != DEBUG {
        return Some(format!(
            "configuration {configuration}: only a Debug product is sure to hold no JavaScript, which is not in the key"
        ));
    }
    let bundle = names.find(|file| {
        let name = file.to_ascii_lowercase();
        JS_BUNDLES.iter().any(|ext| name.ends_with(ext))
    })?;
    Some(format!(
        "the product holds {bundle}, and its JavaScript is not in the key"
    ))
}

/// Why a product with these entries is stored under no key, if it is not: it holds no file, or under recipe RN its
/// JavaScript, which the key leaves out, may be in it (`javascript_in`). The one check a build's record and a pulled
/// pack's import both make.
pub(super) fn product_storable(
    recipe: Recipe,
    configuration: &str,
    entries: &[Entry],
) -> Result<(), String> {
    if !entries.iter().any(|e| matches!(e, Entry::File { .. })) {
        return Err("the product holds no file".into());
    }
    if recipe == Recipe::ReactNative {
        // Its files and links: a bundle behind a link is a bundle.
        let names = entries.iter().filter_map(|e| match e {
            Entry::File { path, .. } | Entry::Link { path, .. } => Some(path),
            Entry::Dir { .. } => None,
        });
        if let Some(why) = javascript_in(configuration, names) {
            return Err(why);
        }
    }
    Ok(())
}

/// The most keyed inputs a reason names; the rest are counted.
const NAMED_MAX: usize = 5;

/// What a record's reason not to store ends in when the pack held under its key was deleted first (`--build always`,
/// or a held pack that could no longer be served here): the key then holds none, and the result and the log say so.
const GONE: &str =
    "the app pack held under the key was deleted before this, so the next run builds again";

/// What of the keyed inputs changed at or after the build's start, as a reason's words, if anything did: the inputs
/// that changed themselves, else the first folder or link above one that did. An edit made and undone while the
/// build ran (A, B, A) leaves the key where it was and the product of nobody knows which. A submodule's row is its
/// commit, and what is in it is rows of its own. A link is asked about itself alone: what a followed one leads to
/// is rows of its own, and a link's folder is asked only for a file in it (a stamp file made beside a link no
/// build reads would else leave every build unrecorded).
fn keyed_inputs_written(since: &mut Since, root: &Path, inputs: &[Row]) -> Option<String> {
    let (mut themselves, mut above) = (Vec::new(), None);
    for row in inputs.iter().filter(|r| r.mode != Mode::Gitlink) {
        let path = root.join(&row.path);
        let written = match row.mode {
            Mode::Link => since.itself(&path).then_some(Written::Itself),
            _ => since.written(&path),
        };
        match written {
            Some(Written::Itself) => themselves.push(row.path.as_str()),
            Some(written) if above.is_none() => above = Some(written.why(&row.path)),
            _ => {}
        }
    }
    if themselves.is_empty() {
        return above;
    }
    let more = themselves.len().saturating_sub(NAMED_MAX);
    let names = themselves[..themselves.len() - more].join(", ");
    Some(match more {
        0 => Written::Itself.why(&names),
        _ => Written::Itself.why(&format!("{names} and {more} more")),
    })
}

/// A product with its files landed in the store as blobs before its record (`AppPacks::land`): what a build's
/// install stamps and its device's record names, and what its record stores without reading a file again.
#[derive(Debug)]
pub(crate) struct LandedApp {
    /// Where the product's copy is, from which a blob reaped before the record lands again.
    dir: PathBuf,
    /// The bundle's name, `<name>.app`.
    app: String,
    entries: Vec<Entry>,
    /// The product's id (`Pack::product`).
    pub(crate) product: String,
    /// What each of its files hashes to.
    pub(crate) hashes: Hashes,
}

/// The bundle's name, `<name>.app`, when `product` is a folder so named, else why the store does not keep it.
fn bundle_name(product: &Path) -> Result<String, String> {
    match product.file_name().and_then(|n| n.to_str()) {
        Some(app) if app.ends_with(".app") && product.is_dir() => Ok(app.to_string()),
        _ => Err(format!("{} is no .app bundle", product.display())),
    }
}

impl AppPacks {
    /// The product at `product` landed in the store, each file a blob, before the record decides whether a key names
    /// it (`keep.rs`: the install needs its id and its files' hashes, and a build's record reads once the device holds
    /// the app and writes after its launch).
    /// `Ok(Err(why))` is a bundle the store does not keep, and nothing landed. What lands for a record that is then
    /// refused or finds its key held names no record, and the reaper takes it after its grace.
    pub(crate) fn land(&self, product: &Path) -> io::Result<Result<LandedApp, String>> {
        let app = match bundle_name(product) {
            Ok(app) => app,
            Err(why) => return Ok(Err(why)),
        };
        let walked = match store::Walked::of(product)? {
            Ok(walked) => walked,
            Err(why) => return Ok(Err(why)),
        };
        let entries = self.store.read_product(product, walked)?;
        Ok(Ok(LandedApp {
            dir: product.to_path_buf(),
            app,
            product: store::product_id(&entries),
            hashes: Hashes::of(&entries),
            entries,
        }))
    }

    /// Whether the store holds a whole pack under `key`: what a build whose product crashed at launch, and so records
    /// nothing, judges the pack by (`keep.rs`).
    pub(crate) fn holds(&self, key: &PackKey) -> bool {
        matches!(self.store.get(key.as_str()), Held::Whole(_))
    }

    /// Stores the product of a build whose result is `ok: true`, never one whose xcodebuild only exited 0: a build
    /// the envfile appeared during exits 0 and is no pass. On the caller's thread (background QoS is the caller's).
    /// Nothing is stored when the key made again from the checkout is no longer `key` (an edit landed during the
    /// build), when a keyed input or a file the build read outside the key, or a folder or link on the way to one
    /// from the checkout, changed at or after `built.boundary` (`learned/since.rs`, which names the price), when the
    /// product holds no file, or under recipe RN when the configuration is not Debug or the product holds a
    /// JavaScript bundle. A key already held keeps its pack (first writer wins) unless that pack can no longer be
    /// served here, or the build was asked for with `--build always`: then this product takes its place. Its files
    /// land first (`land`), so one that stores nothing or finds its key held leaves blobs no record names, which the
    /// reaper takes after its grace. An `Err` stores nothing a lookup can see. The three steps together, which the
    /// apppack tests drive: a build lands before its install, reads once the device holds the app and writes after
    /// its launch (`keep.rs`).
    #[cfg(test)]
    pub(crate) fn record(
        &self,
        req: &Request,
        key: &PackKey,
        product: &Path,
        built: &Built,
    ) -> io::Result<Recorded> {
        let landed = self.land(product)?;
        let ready = self.ready_record(req, key, &landed, built);
        self.write_record(req, key, &ready, built)
    }

    /// What a record reads, before anything is written under the key, or the first check's reason not to store: the
    /// key made again, what was written since the build started, the product's own checks, and the files the build
    /// read outside the key with the installed ones hashed (the checkout's list of hashes and the kept tree's
    /// rewritten list are written, as their own caches). A build runs it beside its launch, once the device holds the
    /// app: it reads nothing the device does.
    pub(crate) fn ready_record<'a>(
        &self,
        req: &Request,
        key: &PackKey,
        landed: &'a Result<LandedApp, String>,
        built: &Built,
    ) -> Result<Ready<'a>, String> {
        let checked = self.checked(req, key, landed, built)?;
        let learnt = self.learnt(&checked, built);
        Ok(Ready { checked, learnt })
    }

    /// The checks a record makes before it asks the store: the key made again from the checkout and what was written
    /// since the build started, the product's facts, files and JavaScript.
    fn checked<'a>(
        &self,
        req: &Request,
        key: &PackKey,
        landed: &'a Result<LandedApp, String>,
        built: &Built,
    ) -> Result<Checked<'a>, String> {
        if built.facts.len() > store::FACTS_MAX {
            return Err(format!(
                "the product's facts are over {} bytes",
                store::FACTS_MAX
            ));
        }
        let (manifest, keyed) = self.keyed(req).map_err(|(_, why)| why)?;
        // What the lookup of this key and the step before its build took, if this process made them.
        let before = self.lookup_of(key);
        let folders = before.as_ref().map(|l| &l.folders);
        let mut since = Since::with(&manifest.root, built.boundary, folders);
        let written = keyed_inputs_written(&mut since, &manifest.root, &keyed.inputs);
        if keyed.key != *key {
            // Which inputs moved it is in no pack to compare with: what was written since the start says.
            let moved = "the native inputs changed during the build";
            return Err(written.map_or(moved.into(), |what| format!("{moved}: {what}")));
        }
        if let Some(what) = written {
            return Err(what);
        }
        let files = landed.as_ref().map_err(String::clone)?;
        product_storable(keyed.recipe, &req.target.configuration, &files.entries)?;
        Ok(Checked {
            root: manifest.root,
            keyed,
            files,
            before,
        })
    }

    /// The files the build read outside the key, the installed ones hashed, and the two lists a pack stores.
    fn learnt(&self, checked: &Checked, built: &Built) -> Result<Lists, String> {
        let (root, before) = (&checked.root, &checked.before);
        let roots = learned::Roots {
            workspace: root,
            cache_root: built.cache_root,
            derived_data: built.derived_data,
            developer_dir: built.developer_dir,
        };
        let named: BTreeSet<&str> = checked
            .keyed
            .inputs
            .iter()
            .map(|r| r.path.as_str())
            .collect();
        let none = learned::Rewritten::default();
        let before = learned::Before {
            folders: before.as_ref().map(|l| &l.folders),
            rewritten: before.as_ref().map_or(&none, |l| &l.rewritten),
        };
        // The checkout's hashes of its installed files, for this build's learned inputs.
        let mut seen = self.store.seen(root);
        let (learnt, moved) = learned::learn(&roots, &named, (built.boundary, &before), &mut seen);
        seen.save();
        // The next build of this kept tree compares the bytes of what moved here.
        if let Some(moved) = moved {
            learned::write_rewritten(built.derived_data, &moved);
        }
        let learnt = learnt?;
        learned::admit(&learnt.hashed, learnt.installed.len(), root)?;
        // What a lookup reads back is what is stored, or nothing is: a list that did not parse would be read as a
        // lost blob, the pack deleted and stored again by every build.
        let installed = learned::pack_list_bytes(root, &learnt.installed);
        let lists_read_back = learnt.hashed.iter().all(learned::Learned::well_formed)
            && installed.as_ref().and_then(|b| learned::parse_pack_list(b))
                == Some((root.clone(), learnt.installed.clone()));
        let installed = installed.filter(|_| lists_read_back).ok_or_else(|| {
            "a file the build read, or the checkout, has a name its pack's lists cannot hold"
                .to_string()
        })?;
        Ok(Lists {
            hashed: learnt.hashed,
            installed,
        })
    }

    /// The record's write, of what `ready` read: a held pack that can still be served here stays (first writer wins)
    /// unless `--build always`; else this product is stored under the key. Its reasons not to store are given in the
    /// order a record has always given them: `ready`'s checks, then a held pack, then `ready`'s files the build read,
    /// then a landed blob that cannot be kept (`keep_landed`); the last two come after a held pack went, and say so
    /// (`GONE`).
    pub(crate) fn write_record(
        &self,
        req: &Request,
        key: &PackKey,
        ready: &Result<Ready, String>,
        built: &Built,
    ) -> io::Result<Recorded> {
        let (checked, learnt) = match ready {
            Ok(Ready { checked, learnt }) => (checked, learnt),
            Err(why) => return Ok(Recorded::Skipped { why: why.clone() }),
        };
        // Whether the pack held under the key went to make room for this one: a refusal after that says so, since it
        // leaves the key with no pack (`GONE`). The build asks for `always` only over a pack it found held (`keep.rs`).
        let forgot = if req.always {
            // `--build always` is the agent's exit from a pack it does not trust: the pack goes, whatever it is.
            self.forget(key)?;
            true
        } else if let Held::Whole(held) = self.store.get(key.as_str()) {
            let mut seen = self.store.seen(&checked.root);
            // A blob whose read may pass is no verdict on the held pack: it stays (`Store::bad`).
            let servable = match self.learned_changed(&held, &checked.root, &mut seen) {
                Ok(moved) => moved.is_empty(),
                Err(blob) => !self.store.bad(&blob),
            };
            if servable {
                // The first writer's pack stays as it is; this product's blobs name no record.
                seen.save();
                return Ok(Recorded::Held);
            }
            // The held pack cannot be served here any more: a file its build read outside the key has changed, or
            // a blob of it is bad, and the key will not move with either. Kept, it would make every later build of
            // these inputs a miss (an asset the project copies, edited once; a pod reinstalled). So this build's
            // pack takes its place.
            self.forget(key)?;
            true
        } else {
            false
        };
        let skipped = |why: &str| {
            let why = match forgot {
                true => format!("{why}; {GONE}"),
                false => why.to_string(),
            };
            Ok(Recorded::Skipped { why })
        };
        let lists = match learnt {
            Ok(lists) => lists,
            Err(why) => return skipped(why),
        };
        let files = checked.files;
        // Another build's reaper may have taken a blob landed before the install: its grace is wall clock, and an
        // install on a Mac that sleeps can outlast it. Each named blob is touched, one that is gone landed again from
        // the copy.
        if let Some(why) = self.store.keep_landed(&files.dir, &files.entries)? {
            return skipped(&why);
        }
        let head = Head {
            key: key.as_str().to_string(),
            target: checked.keyed.target.clone(),
            lane: built.lane.to_string(),
            at_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64),
            app: files.app.clone(),
            inputs: self
                .store
                .land_bytes(&store::inputs_bytes(&checked.keyed.inputs))?,
            installed: self.store.land_bytes(&lists.installed)?,
        };
        let record = Record {
            head,
            entries: files.entries.clone(),
            learned: lists.hashed.clone(),
            facts: built.facts.to_string(),
        };
        Ok(match self.store.put(&record)? {
            Landed::New => Recorded::Stored,
            Landed::Held => Recorded::Held,
        })
    }
}

/// What a record read beside the launch (`AppPacks::ready_record`), for its write after it: the checks passed, and
/// the files the build read or why they cannot be stored.
pub(crate) struct Ready<'a> {
    checked: Checked<'a>,
    learnt: Result<Lists, String>,
}

/// A product the checks before the store passed: the checkout's folder, its key made again, the landed files, and
/// what this process's lookup of the key took before its build.
struct Checked<'a> {
    root: PathBuf,
    keyed: Keyed,
    files: &'a LandedApp,
    before: Option<Lookup>,
}

/// The two lists a pack stores of what its build read outside the key: hashed, and the installed list's bytes.
struct Lists {
    hashed: Vec<learned::Learned>,
    installed: Vec<u8>,
}
