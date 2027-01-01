//! After a build that passed: its product found, checked, started on the device and recorded under the key, and what
//! a crash at launch does to the pack. One crash on one device deletes and replaces no pack another build stored: the
//! build's product judges a pack whose app crashed on this run's hit (the same app, byte for byte, that runs: the
//! crash was the app's or the device's, and the pack stays; another app that runs: it replaces the pack; a product
//! that crashes too: the pack goes). A product that crashes at launch is never kept as a new pack, so an app that
//! always crashes is built every run and never served.
//!
//! The product is copied out of the kept tree once (`AppPacks::snapshot`) while the build still holds the tree: the
//! checks read the copy, `record` stores it and the device gets it, so a build that writes the shared tree once it
//! is let go reaches neither the store nor the device.
//!
//! The order puts the app on the device first and our own work after it: the copy's files land in the store before
//! the install (`AppPacks::land`: their hashes are the install's stamp, their id the device's record); the record's
//! reads (the key made again, what changed during the build, the learned inputs from the tree's `build.db`, the
//! installed ones hashed) begin once the device holds the app and run beside the launch and its watch, which waits
//! anyway, since they read nothing the device does; never beside the install, which an endpoint agent that answers
//! every open in turn would hold up. The reaper (sparing this build's copy, landed blobs and key) and the sweep
//! follow the reads on that same thread beside the launch; only the record's write and judge run after the launch.
//! The tree is let go after the record, and the key's flight once `run_packed` returns, so a build of the key that
//! starts meanwhile waits for the flight and then finds the pack; a build killed between the launch and the record
//! leaves the app on the device and no pack, and the next build of the key builds and records it, relaunching what
//! the device already holds, or installing it once more when the kill came inside the launch, before its watch wrote
//! the device's record (`device.rs`). What landed for a record that is then refused names no record, and the reaper
//! takes it after its grace.

use super::request::BESIDE_ENVFILE;
use super::{leftovers, product, Lane, NotStarted, Notes, Packed, APPS_BYTES, CRASHED};
use crate::apppack::checks;
use crate::apppack::device::Started;
use crate::apppack::flight::Flight;
use crate::apppack::{Built, PackKey, Recorded, Request};
use crate::build::changed::real;
use crate::build::{BuildRequest, BuildResult};
use crate::buildcache::Env;
use crate::qos::Qos;
use std::path::Path;
use std::time::Instant;

/// Why a held pack goes with no pack in its place: this build's app was to replace it, and its restore left a file.
const GIVE_WAY_LEFT: &str = "this build's app was to replace the held pack, but it may have compiled a restored \
                             file's old bytes (named in the build's log), so it is not stored, nor any build of this \
                             tree until that file changes";

/// The same where this build may have read its user's `/tmp/envfile`.
const GIVE_WAY_ENVFILE: &str =
    "this build's app was to replace the held pack, but a file at /tmp/envfile may have \
                                chosen its env file, so it is not stored";

/// Why a build whose restore left a file's time as it was is not packed (`Lane::keep`).
pub(super) const LEFT: &str = "a file restored with an older time kept it (named in the build's log), so this build \
                                may have compiled its old bytes, and none of this tree is packed until that file \
                                changes, as a `touch` of it does";

/// Why a build that ran beside its user's `/tmp/envfile` is not packed: the pack's key holds nothing of what that file
/// chose, so the pack would be served to a build of another env file.
pub(super) const ENVFILE_READ: &str =
    "a file at /tmp/envfile may have chosen this build's env file, which no pack's key \
                                holds; a build that names its env file with ENVFILE is packed";

/// Why a build whose Swift packages' versions Xcode chose is not packed (`build::packages`).
pub(super) const UNPINNED: &str =
    "the project came without the Package.resolved of its container, so Xcode chose its Swift packages' versions, \
     which no pack's key holds; commit the file for a pack";

impl Lane<'_> {
    /// After `build` passed: its product copied out, checked, landed, put on the device, then recorded under `key`,
    /// changes judged from its boundary; never recorded when its restore left a file's time as it was (`LEFT`), though
    /// its app is put on the device as any passing build's.
    /// `crashed` is the product id of the held pack whose app crashed at launch on this run's hit; `tree` the kept
    /// tree's lock, let go once the record has read the tree.
    pub(super) fn keep(
        &self,
        key: &PackKey,
        build: &BuildResult,
        (req, env): (&BuildRequest, &Env),
        crashed: Option<&str>,
        tree: Flight,
        notes: &mut Notes,
    ) -> (Packed, Option<Result<Started, NotStarted>>) {
        let t0 = Instant::now();
        let unjudged = |why: String| (Packed::Not(why), None);
        // The file may have gone since, while the build waited for its tree: what is kept under this key would be served
        // to a build of any other file.
        let beside = self.toolchain.ends_with(BESIDE_ENVFILE);
        // Not recorded, and not read for a record: the app still goes on the device.
        let left = build.restored.is_some_and(|r| r.left > 0).then_some(LEFT);
        let refused = left
            .or((build.envfile_read || beside).then_some(ENVFILE_READ))
            .or(build.unpinned.then_some(UNPINNED))
            .map(str::to_string);
        let found = match product::find(&env.derived_data, &req.configuration, build.boundary) {
            Ok(app) => app,
            Err(why) => return unjudged(why),
        };
        let snapshot = match self.packs.snapshot(&found) {
            Ok(snapshot) => snapshot,
            Err(e) => {
                return unjudged(format!(
                    "the product could not be copied out of the kept tree: {e}"
                ))
            }
        };
        let app = snapshot.app().to_path_buf();
        let facts = match checks::read(self.plutil, &app) {
            Ok(facts) => facts,
            Err(e) => return unjudged(format!("the product cannot be judged: {e}")),
        };
        if let Err(no) = checks::check(&facts, &self.cache.xcode_build, self.runtime) {
            return unjudged(format!(
                "the product is not for this device ({})",
                no.as_str()
            ));
        }
        let built = Built {
            lane: &self.cache.lane,
            boundary: build.boundary,
            derived_data: &env.derived_data,
            cache_root: &real(&self.cache.root),
            developer_dir: &real(&self.cache.developer_dir),
            facts: &serde_json::to_string(&facts).unwrap_or_default(),
        };
        // The product's files landed now: their hashes are the install's stamp and their id the device's record;
        // whether a key names them is the record's, which reads once the device holds the app and writes after the
        // launch.
        let landed = self
            .packs
            .land(&app)
            .map_err(|e| format!("the pack could not be written: {e}"));
        let landed_for = t0.elapsed();
        let (product, hashes) = match &landed {
            Ok(Ok(landed)) => (Some(landed.product.clone()), Some(landed.hashes.clone())),
            _ => (None, None),
        };
        let bundle = |_: &Path| Ok(app.clone());
        let request = self.request();
        // At `Utility`: the command's end waits on the reads, reaper and sweep started once the device holds the app.
        let (held, reads) = std::sync::mpsc::channel::<()>();
        let (request, built_ref, snap_ref, hashes_ref, landed_ref, refused_ref) = (
            &request,
            &built,
            &snapshot,
            hashes.as_ref(),
            &landed,
            &refused,
        );
        let (device, launched, during) = std::thread::scope(|s| {
            let worker = crate::qos::spawn(s, Qos::Utility, move || {
                // No signal is a start that ended before the launch: the reads and clean-up run all the same.
                let _ = reads.recv();
                let ready = match (landed_ref, refused_ref) {
                    (Err(why), _) | (_, Some(why)) => Err(why),
                    (Ok(landed), None) => {
                        let began = Instant::now();
                        Ok((
                            self.packs.ready_record(request, key, landed, built_ref),
                            began.elapsed(),
                        ))
                    }
                };
                let cleanup = Instant::now();
                let reaped = self
                    .packs
                    .reap_for_build(APPS_BYTES, key, snap_ref, hashes_ref);
                let swept = leftovers::sweep(self.packs.shared());
                (ready, reaped, swept, cleanup.elapsed())
            });
            let signal = || {
                let _ = held.send(());
            };
            let device = self.start(
                (product.as_deref(), hashes.as_ref()),
                &facts.bundle_id,
                (&bundle, &signal),
            );
            let launched = t0.elapsed();
            drop(held);
            // A panic of the reads or clean-up goes on in the build, as it did when they ran on this thread.
            let during = worker
                .join()
                .unwrap_or_else(|p| std::panic::resume_unwind(p));
            (device, launched, during)
        });
        let (ready, reaped, swept, cleaned_for) = during;
        let read_for = ready.as_ref().ok().map(|(_, took)| *took);
        let ready = ready.map(|(ready, _)| ready);
        super::pause::at(super::pause::LAUNCHED, &env.derived_data);
        let ran = !matches!(device, Err((CRASHED, _)));
        // The record's write after the launch, with the kept tree still held (its reads took the tree's `build.db`
        // and wrote its rewritten list) and the key's flight too (`run_packed`), so another build of the key waits
        // for it and then finds the pack. First writer wins here, `--build always` too: a held pack is replaced only
        // once this product runs (`judge`), so a crash of it never costs the pack another build stored.
        let record = |req: &Request| match &ready {
            Err(why) => Packed::Not((*why).clone()),
            Ok(ready) => match self.packs.write_record(req, key, ready, &built) {
                Ok(Recorded::Stored) => Packed::Stored,
                Ok(Recorded::Held) => Packed::Held,
                Ok(Recorded::Skipped { why }) => Packed::Not(why),
                Err(e) => Packed::Not(format!("the pack could not be written: {e}")),
            },
        };
        // A product that crashed at launch is never recorded, not even for a moment: another process's first lookup
        // takes no flight and could be served it. What the store holds under the key is judged alone.
        let packed = match (ran, &landed) {
            // A pack held under the key is judged as for any build: `judge` decides whether this app takes its place.
            (true, _) if refused.is_some() && self.packs.holds(key) => Packed::Held,
            (true, _) => record(&Request {
                always: false,
                ..self.request()
            }),
            (false, _) if self.packs.holds(key) => Packed::Held,
            (false, Err(why)) => Packed::Not(why.clone()),
            (false, Ok(_)) => {
                Packed::Not("its app crashed at launch, so the next run builds again".into())
            }
        };
        if let Packed::Not(why) = &packed {
            notes.push(not_stored(key, why));
        }
        // Where this build's app is to take the held pack's place and may not be recorded, the held pack still goes:
        // `--build always` distrusts it, or its app crashed.
        let replace = |notes: &mut Notes| match &refused {
            Some(_) if left.is_some() => self.forgotten(key, GIVE_WAY_LEFT, notes),
            Some(_) => self.forgotten(key, GIVE_WAY_ENVFILE, notes),
            None => {
                let packed = record(&Request {
                    always: true,
                    ..self.request()
                });
                // A replace the record refuses has deleted the held pack already (`write_record`): its reason says
                // so, and the log gets it as any product not stored does.
                if let Packed::Not(why) = &packed {
                    notes.push(not_stored(key, why));
                }
                packed
            }
        };
        let packed = self.judge(
            key,
            (packed, ran),
            (crashed, product.as_deref()),
            replace,
            notes,
        );
        // This build's product is never recorded: where `judge` left the held pack as it was, the result says why.
        let packed = match (packed, &refused) {
            (Packed::Held, Some(why)) => {
                notes.push(not_stored(key, why));
                Packed::Not(why.clone())
            }
            (packed, _) => packed,
        };
        if let Err(e) = reaped {
            notes.push(format!("the app store was not reaped: {e}"));
        }
        if swept > 0 {
            let apps = self.packs.shared().display();
            notes.push(format!(
                "removed {swept} things killed builds left in {apps}"
            ));
        }
        // Where the time went, in the build's log alone: no line the agent need read on stdout. A line that cannot be
        // written is lost; the result stands.
        let start = match &device {
            Ok(_) => "the app started".to_string(),
            Err((reason, _)) => format!("its start failed ({reason})"),
        };
        let timed = format!(
            "after xcodebuild: {:.2} s to {start} (the product's copy, checks and blobs, the install, the launch and \
             its watch; {:.2} s of it before the install), then {:.2} s for the pack's record after the launch; \
             beside the launch from when the device held the app (or from the start's end, when it ended before a \
             launch): {}{:.2} s for the reaper and the sweep",
            launched.as_secs_f64(),
            landed_for.as_secs_f64(),
            (t0.elapsed() - launched).as_secs_f64(),
            read_for.map_or(String::new(), |d| format!(
                "{:.2} s for the record's reads and ",
                d.as_secs_f64()
            )),
            cleaned_for.as_secs_f64(),
        );
        let _ = super::super::log::note(&notes.log, &timed);
        // The lines land in this build's log, not in the next build's, before the tree is let go.
        notes.flush();
        drop(tree);
        (packed, Some(device.map_err(|(_, not)| not)))
    }

    /// What becomes of the pack once the product's launch is known (`ran`: it did not crash): `crashed` is the
    /// product id of the held pack whose app crashed on this run's hit, `product` this build's, and `replace` puts this
    /// build's product in the held pack's place, or deletes the held pack where this build may not be recorded.
    fn judge(
        &self,
        key: &PackKey,
        (packed, ran): (Packed, bool),
        (crashed, product): (Option<&str>, Option<&str>),
        replace: impl FnOnce(&mut Notes) -> Packed,
        notes: &mut Notes,
    ) -> Packed {
        match (packed, ran) {
            (Packed::Held, true) => {
                // `--build always`, or a pack whose app crashed and is not this one: this product, which runs, takes
                // its place.
                let other = crashed.is_some_and(|held| Some(held) != product);
                match (self.always || other, crashed) {
                    (true, _) => {
                        let packed = replace(notes);
                        // Only a product stored in its place replaced it: a held pack deleted with none put there is
                        // said by `forgotten`, and one `write_record` deleted before refusing the new one by that
                        // refusal's reason (`replace`).
                        if other && matches!(packed, Packed::Stored) {
                            notes.push(format!(
                                "the app pack {key} was replaced: its app crashed at launch, and this build's is \
                                 another that runs"
                            ));
                        }
                        packed
                    }
                    (false, Some(_)) => Packed::Kept(
                        "its app is this build's, byte for byte, and runs, so the crash was the app's or the device's"
                            .into(),
                    ),
                    (false, None) => Packed::Held,
                }
            }
            (Packed::Held, false) if crashed.is_some() => self.forgotten(
                key,
                "the pack's app and this build's both crashed at launch, so the pack is deleted and the next run \
                 builds again",
                notes,
            ),
            (Packed::Held, false) => Packed::Kept(
                "this build's app crashed at launch, and one crash replaces or deletes no pack".into(),
            ),
            (packed, _) => packed,
        }
    }

    /// The pack of `key` deleted for `why`, said in the log and the result.
    fn forgotten(&self, key: &PackKey, why: &str, notes: &mut Notes) -> Packed {
        notes.push(self.packs.forget(key).map_or_else(
            |e| format!("the app pack {key} was not deleted: {e}"),
            |()| format!("the app pack {key} was deleted: {why}"),
        ));
        Packed::Not(why.into())
    }
}

/// The log's line for a product that passed and was not stored under `key`.
fn not_stored(key: &PackKey, why: &str) -> String {
    format!("the app pack {key} was not stored: {why}")
}
