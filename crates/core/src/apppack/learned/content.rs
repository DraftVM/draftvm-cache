//! The lookup's check of a pack's learned inputs (`changed`), and the bytes of installed files. A record hashes each
//! installed file the build read and notes the data stream it holds (`clone.rs`); a lookup that finds one of the same
//! size with other times takes it as the record's when it holds the recorded stream, anchored on the recording
//! checkout's unchanged file (`anchored`), and else reads it and compares (`seen.rs` keeps what a checkout read). So
//! a copy of the checkout's tree, a clone (`cp -c -Rp`) or any copy that keeps the bytes, is served the pack its twin
//! recorded with no read for a clone, and one whose file holds other bytes is a miss naming it. A second checkout
//! that ran its own `pod install` elsewhere has another key: its generated `autolinking.json` names its own folder.

use super::caps::CAPS;
use super::clone::{clone_id, CloneId};
use super::installed::{Installed, Stamp};
use super::seen::Seen;
use super::Learned;
use std::collections::BTreeMap;
use std::path::Path;

/// The installed files of `stamped` (each a path under `root`, the stamp its stat took and the data stream it held)
/// with their hashes, for a record; one that cannot be read at that stamp is the reason not to record.
pub(in crate::apppack) fn hash_installed(
    root: &Path,
    stamped: Vec<(String, Stamp, Option<CloneId>)>,
    seen: &mut Seen,
) -> Result<Vec<Installed>, String> {
    let asked: Vec<(&str, Stamp)> = stamped.iter().map(|(p, s, _)| (p.as_str(), *s)).collect();
    let hashes = seen.hashes(root, &asked);
    stamped
        .into_iter()
        .zip(hashes)
        .map(|((path, stamp, clone), sha256)| match sha256 {
            Some(sha256) => Ok(Installed {
                path,
                stamp,
                clone,
                sha256,
            }),
            None => Err(format!(
                "{path}: its bytes could not be read at the size and times the record took"
            )),
        })
        .collect()
}

/// The names of the learned inputs that changed or went since the pack was recorded in the checkout at `recorder`,
/// checked in the checkout at `root`, whose hashes of its installed files are `seen`; none is a pass.
pub(in crate::apppack) fn changed(
    hashed: &[Learned],
    installed: &[Installed],
    (root, recorder): (&Path, &Path),
    seen: &mut Seen,
) -> Vec<String> {
    let mut left = CAPS.bytes;
    let hashed = hashed
        .iter()
        .filter(|l| !l.unchanged_within(root, &mut left))
        .map(|l| l.name().to_string());
    hashed
        .chain(installed_changed(installed, (root, recorder), seen))
        .collect()
}

/// The names of the installed files that changed or went since the pack was recorded, in the list's order: one stat
/// each; for each whose stamp moved and whose size did not, its clone identity anchored on the recording checkout
/// (`anchored`), else its bytes (`Seen::hashes`). The kept hashes are taken for this checkout's paths and stamps, never
/// another's: a file several checkouts share by a hard link (pnpm's) is read once in each.
fn installed_changed(
    installed: &[Installed],
    (root, recorder): (&Path, &Path),
    seen: &mut Seen,
) -> Vec<String> {
    let now: Vec<Option<Stamp>> = installed
        .iter()
        .map(|i| Stamp::read(&root.join(&i.path)).ok())
        .collect();
    let moved = |i: &Installed, now: Option<Stamp>| {
        now.is_some_and(|now| now != i.stamp && now.bytes == i.stamp.bytes)
    };
    let held: Vec<bool> = installed
        .iter()
        .zip(&now)
        .map(|(i, now)| moved(i, *now) && anchored(i, root, recorder))
        .collect();
    let doubted: Vec<(usize, (&str, Stamp))> = installed
        .iter()
        .zip(&now)
        .enumerate()
        .filter_map(|(at, (i, now))| match now {
            Some(now) if moved(i, Some(*now)) && !held[at] => Some((at, (i.path.as_str(), *now))),
            _ => None,
        })
        .collect();
    let asked: Vec<(&str, Stamp)> = doubted.iter().map(|(_, asked)| *asked).collect();
    let hashes: BTreeMap<usize, Option<String>> = doubted
        .iter()
        .map(|(at, _)| *at)
        .zip(seen.hashes(root, &asked))
        .collect();
    installed
        .iter()
        .zip(&now)
        .enumerate()
        .filter(|(at, (i, now))| match now {
            None => true,
            Some(now) if *now == i.stamp => false,
            Some(_) => !held[*at] && hashes.get(at).and_then(Option::as_ref) != Some(&i.sha256),
        })
        .map(|(_, (i, _))| i.path.clone())
        .collect()
}

/// Whether the file `row` names under `root` holds the data stream the record took, on the same volume, while the
/// recording checkout's file at `recorder` still holds it with the size and times the record took. Then no write in
/// place has reached that stream since the record: another holder's write moves the writer to a stream of its own,
/// and the recording file's own write moves its times, so the file holds the record's bytes. A store through a shared
/// mapping with no `msync` is the one gap, as for the stamp check: it moves neither the writer's stream nor its times
/// until its pages are written back, seconds to tens of seconds later, so a clone's file so written then is served as
/// it was. The recording file is asked for its stream too: written back after such a store, it has left the stream
/// while its times have not yet moved. In the recording checkout itself the file whose stamp moved is the anchor, so
/// it never holds.
fn anchored(row: &Installed, root: &Path, recorder: &Path) -> bool {
    let Some(id) = row.clone else {
        return false;
    };
    let there = recorder.join(&row.path);
    clone_id(&root.join(&row.path)) == Some(id)
        && Stamp::read(&there).is_ok_and(|s| s == row.stamp)
        && clone_id(&there) == Some(id)
}
