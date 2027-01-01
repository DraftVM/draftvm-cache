//! `decide`: the lookup before `xcodebuild`. A hit is the last thing left when nothing is in doubt: the key holds
//! every native input by hash, every blob of the product hashes to its name on this lookup, and every file the build
//! read outside the key is as it was. Anything else is a miss that says why, or off.

use super::key::{keyed, Keyed};
use super::manifest::{generated, Manifest, Mode, Row};
use super::store::{self, Entry, Head, Held, Record};
use super::{learned, AppPacks, Changed, Decision, Destination, Miss, Pack, PackOff, Request};
use std::collections::BTreeSet;
use std::path::Path;

/// The most of a pack's input list read back for a miss's diff, and of its installed list: 10^6 rows.
pub(super) const LIST_MAX: u64 = 256 << 20;

impl AppPacks {
    /// The manifest, the key, the lookup and every check short of the device. Never an error: any doubt is `Miss`
    /// or `Off`. A hit marks the pack used.
    pub(crate) fn decide(&self, req: &Request) -> Decision {
        if req.target.destination == Destination::Device {
            let detail = "a device destination is signed and thinned for that device".to_string();
            return Decision::Off {
                reason: PackOff::Device,
                detail,
            };
        }
        let (manifest, keyed) = match self.keyed(req) {
            Ok(made) => made,
            Err((reason, detail)) => return Decision::Off { reason, detail },
        };
        // Before the build: what its record asks the folders on the way to the keyed inputs for.
        let files = keyed.inputs.iter().filter(|r| r.mode != Mode::Gitlink);
        let mut folders =
            learned::Folders::of(&manifest.root, files.map(|r| manifest.root.join(&r.path)));
        // And what the folders codegen writes in during the build hold.
        for made in keyed.inputs.iter().filter_map(|r| generated(&r.path)) {
            folders.codegen(&manifest.root.join(made));
        }
        self.remember(&keyed.key, &manifest.root, folders);
        if req.always {
            return Decision::Always { key: keyed.key };
        }
        let key = keyed.key.clone();
        let record = match self.store.get(key.as_str()) {
            Held::Whole(record) => *record,
            Held::Torn => {
                let dropped = vec![format!("pack {key} dropped: its record does not read back")];
                return self.miss_without_a_pack(keyed, dropped);
            }
            Held::Absent => return self.miss_without_a_pack(keyed, Vec::new()),
        };
        let since = record.head.provenance();
        // Marked used before it is verified: a reaper that runs while the blobs are hashed and the bundle is cloned
        // out then sees a pack in use, not the oldest.
        self.store.touch(key.as_str());
        let mut seen = self.store.seen(&manifest.root);
        let moved = self.learned_changed(&record, &manifest.root, &mut seen);
        seen.save();
        let moved = match moved {
            Ok(moved) => moved,
            Err(blob) => {
                let dropped = self.drop_blob(&blob);
                return Decision::Miss {
                    key,
                    miss: Miss::PackCorrupt { blob, since },
                    dropped,
                };
            }
        };
        if !moved.is_empty() {
            let miss = Miss::LearnedChanged {
                changed: Changed::of(moved),
                since,
            };
            return Decision::Miss {
                key,
                miss,
                dropped: Vec::new(),
            };
        }
        Decision::Hit {
            pack: Pack::of(key, record),
        }
    }

    pub(super) fn keyed(&self, req: &Request) -> Result<(Manifest, Keyed), (PackOff, String)> {
        let manifest =
            Manifest::of_checkout(req.checkout).map_err(|why| (PackOff::NoManifest, why))?;
        let keyed = keyed(req, &manifest)?;
        Ok((manifest, keyed))
    }

    /// What of a held pack no longer holds in the checkout at `root`, whose hashes of its installed files are `seen`:
    /// the names of the learned inputs that changed (none: the pack can be served), or the blob of the pack that
    /// failed its hash or is gone.
    pub(super) fn learned_changed(
        &self,
        record: &Record,
        root: &Path,
        seen: &mut learned::Seen,
    ) -> Result<Vec<String>, String> {
        let torn = record.entries.iter().find_map(|e| match e {
            Entry::File { sha256, bytes, .. } if !self.store.blob_whole(sha256, *bytes) => {
                Some(sha256.clone())
            }
            _ => None,
        });
        if let Some(blob) = torn {
            return Err(blob);
        }
        let list = &record.head.installed;
        let installed = self
            .store
            .read_blob(list, LIST_MAX)
            .and_then(|b| learned::parse_pack_list(&b));
        let (recorder, installed) = installed.ok_or_else(|| list.clone())?;
        Ok(learned::changed(
            &record.learned,
            &installed,
            (root, &recorder),
            seen,
        ))
    }

    /// Deletes a bad blob with every record naming it; one line for each record, for the build's log.
    fn drop_blob(&self, blob: &str) -> Vec<String> {
        let line = |key: String| {
            format!("pack {key} dropped: it names blob {blob}, which failed its hash or is gone")
        };
        self.store.drop_blob(blob).into_iter().map(line).collect()
    }

    /// A miss with no pack under the key: what changed since this target's newest pack, when it has one.
    fn miss_without_a_pack(&self, keyed: Keyed, mut dropped: Vec<String>) -> Decision {
        let newest = self.store.newest_of(&keyed.target);
        let before = newest.as_ref().and_then(|head| match self.inputs_of(head) {
            Ok(rows) => Some(rows),
            Err(lines) => {
                dropped.extend(lines);
                None
            }
        });
        let miss = match (newest, before) {
            (Some(head), Some(before)) => {
                let (old, new): (BTreeSet<_>, BTreeSet<_>) =
                    (before.iter().collect(), keyed.inputs.iter().collect());
                let names: BTreeSet<&str> = old
                    .symmetric_difference(&new)
                    .map(|r| r.path.as_str())
                    .collect();
                let changed = Changed::of(names.into_iter().map(str::to_string).collect());
                Miss::InputsChanged {
                    changed,
                    since: head.provenance(),
                }
            }
            _ => Miss::NoPack,
        };
        Decision::Miss {
            key: keyed.key,
            miss,
            dropped,
        }
    }

    /// The native inputs a pack was keyed from; a list that is gone or fails its hash is dropped with its packs,
    /// and the lines say so.
    fn inputs_of(&self, head: &Head) -> Result<Vec<Row>, Vec<String>> {
        let rows = self
            .store
            .read_blob(&head.inputs, LIST_MAX)
            .and_then(|b| store::parse_inputs(&b));
        rows.ok_or_else(|| self.drop_blob(&head.inputs))
    }
}
