//! A kept tree whose last xcodebuild was cut off, by a signal it did not end on or by the Mac going down, is emptied
//! before the next build of it: what was being written then may be half there. One that ended
//! by itself leaves its tree, after a `SIGTERM` too, also when a script it left had to be killed after it: a task cut
//! off either way is not in the build's records, so the next build runs it again. Deleted by the next build and not at
//! the kill, so the last product that passed stays until then; under the kept tree's lock, once nothing of the cut build
//! writes there (`tree::lock`).

use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::Duration;

use crate::apppack::flight::Flight;

/// Beside the tree, as its lock is: a tree with anything in it is no first build.
pub(super) fn beside(derived_data: &Path, what: &str) -> PathBuf {
    let mut name = OsString::from(derived_data.as_os_str());
    name.push(what);
    PathBuf::from(name)
}

const MARK: &str = ".building";
pub(super) const ASIDE: &str = ".cut-";

/// An xcodebuild's mark beside its tree; none when one cut off earlier left its own, which is not this one's to remove:
/// a second xcodebuild of a build that passes does not make good what the first left.
pub(super) struct Begun(Option<PathBuf>);

/// An xcodebuild starts in the tree.
pub(super) fn begin(derived_data: &Path) -> io::Result<Begun> {
    let mark = beside(derived_data, MARK);
    match OpenOptions::new().write(true).create_new(true).open(&mark) {
        Ok(_) => Ok(Begun(Some(mark))),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(Begun(None)),
        Err(e) => Err(e),
    }
}

impl Begun {
    /// It ended with `status`: by itself or on a stop's signal, or cut off.
    pub(super) fn end(self, status: &io::Result<ExitStatus>) {
        let own = |s: &ExitStatus| {
            matches!(
                s.signal(),
                None | Some(libc::SIGTERM | libc::SIGINT | libc::SIGHUP)
            )
        };
        if matches!(status, Ok(s) if own(s)) {
            self.never_ran();
        }
    }

    /// It never started, so it wrote nothing. A mark that stays costs the next build its tree, and no wrong product.
    pub(super) fn never_ran(self) {
        let _kept = self.0.map(fs::remove_file);
    }
}

/// Empties the tree when its last xcodebuild was cut off: the line for the build's log when it did. Moved aside by one
/// rename and then deleted, so nothing in it, closed or locked, fails this build or a later one. The mark goes last, so
/// a delete cut off too is done again. `tree`, the tree's lock the caller holds, is handed to each unlocking step
/// (`Flight::pass_to`): one that outlives a killed runner keeps the tree held, so its `find -exec`, which names paths
/// from the tree's name, never reaches the next build's fresh tree.
pub(super) fn clear(derived_data: &Path, tree: &Flight) -> io::Result<Option<String>> {
    let mark = beside(derived_data, MARK);
    if fs::symlink_metadata(&mark).is_err() {
        return Ok(None);
    }
    let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    let aside = beside(derived_data, &format!("{ASIDE}{}", now.as_nanos()));
    let mut unlocks = Unlocks::default();
    if let Err(e) = fs::rename(derived_data, &aside) {
        if e.kind() != io::ErrorKind::NotFound {
            unlock(derived_data, tree, &mut unlocks);
            // NotFound: the tree was a FIFO or a link, which `unlock` deleted.
            match fs::rename(derived_data, &aside) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    return Err(io::Error::new(e.kind(), unlocks.named(e.to_string())));
                }
                _ => {}
            }
        }
    }
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(derived_data)?;
    let left = delete_aside(derived_data, tree, &mut unlocks);
    fs::remove_file(&mark)?;
    Ok(Some(line(left, &unlocks)))
}

/// `clear`'s line: what `unlock` refused, only when the delete after it failed too or the unlocking, over every tree,
/// took as long as one step may: its later steps undo most of what its earlier ones refused.
pub(super) fn line(left: Option<(PathBuf, io::Error)>, unlocks: &Unlocks) -> String {
    let mut said = String::from(
        "the last build here was killed, so its folder was deleted and this build starts without it",
    );
    let slow = unlocks.took >= UNLOCK_WAIT;
    if let Some((at, e)) = left {
        said = unlocks.named(format!(
            "{said}; {} could not be deleted: {e}",
            at.display()
        ));
    } else if slow {
        said = unlocks.named(said);
    }
    if slow {
        said += &format!("; unlocking it took {} s", unlocks.took.as_secs());
    }
    said
}

/// What `unlock` refused, and how long it took, over every tree it unlocked.
#[derive(Default)]
pub(super) struct Unlocks {
    pub(super) refused: Vec<String>,
    pub(super) took: Duration,
}

impl Unlocks {
    /// `said` and each refusal.
    fn named(&self, said: String) -> String {
        self.refused
            .iter()
            .fold(said, |said, why| format!("{said}; unlocking it, {why}"))
    }
}

/// `clear` for a build that `runs`: a refused one keeps the tree and its last product.
pub(super) fn clear_for(
    runs: bool,
    derived_data: &Path,
    tree: &Flight,
) -> io::Result<Option<String>> {
    if runs {
        clear(derived_data, tree)
    } else {
        Ok(None)
    }
}

/// Every tree moved aside here, this one and any an earlier delete left: the last that stays, and why; what `unlock`
/// refused on the way goes into `unlocks`.
fn delete_aside(
    derived_data: &Path,
    tree: &Flight,
    unlocks: &mut Unlocks,
) -> Option<(PathBuf, io::Error)> {
    let (dir, name) = (derived_data.parent()?, beside(derived_data, ASIDE));
    let name = name.file_name()?.as_encoded_bytes();
    let all = fs::read_dir(dir).ok()?.flatten();
    let ours = all.filter(|e| e.file_name().as_encoded_bytes().starts_with(name));
    let left = ours.filter_map(|e| {
        let at = e.path();
        if remove_aside(&at).is_err() {
            unlock(&at, tree, unlocks);
        }
        match remove_aside(&at) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Some((at, e)),
            _ => None,
        }
    });
    left.last()
}

/// An aside, also one a script left as a file or a FIFO in place of the tree; a link goes as a link.
pub(super) fn remove_aside(at: &Path) -> io::Result<()> {
    // An unlink first: it follows no link and refuses a folder, so it needs no `lstat`, which a link's own ACL can
    // refuse. When it is no folder either, the unlink's refusal says
    // why.
    fs::remove_file(at).or_else(|e| {
        fs::remove_dir_all(at).map_err(|d| {
            if d.kind() == io::ErrorKind::NotADirectory {
                e
            } else {
                d
            }
        })
    })
}

/// Whether `at` is a link, by `readlink`, which opens nothing and follows nothing: it says `EINVAL` of anything else,
/// even when the entry's own ACL refuses its `lstat` and its folder its listing. Any other refusal counts as a link: skipping what would follow
/// one costs at most a refusal.
fn is_link(at: &Path) -> bool {
    fs::read_link(at).map_or_else(|e| e.kind() != io::ErrorKind::InvalidInput, |_| true)
}

/// How long each step of `unlock` may take, so its eight cost 16 minutes at most, and a `clear` up to twice that on its
/// tree and as much again for each tree an earlier delete left: none waits on a FIFO (whose open waits
/// for a writer forever) but one behind what find could not look at,
/// so one past this is a backstop, and `clear`'s line names it.
pub(super) const UNLOCK_WAIT: Duration = Duration::from_secs(120);

/// Each entry's ACL lifted by a chmod that opens nothing and follows no link: a folder's with one before find enters
/// it, a link's own (`-h`; `chmod -N` on a link acts on its target), the rest in batches. `-acl` only on folders: a
/// file whose ACL denies `readsecurity` hides it from `-acl`, and find visits no folder that does. A folder with no ACL
/// costs no spawn, so 20,201 folders take 2.7 s, not 34.
const LIFT_ACLS: &[&str] = &[
    "(",
    "-type",
    "d",
    "-acl",
    "-exec",
    "/bin/chmod",
    "-N",
    "{}",
    ";",
    ")",
    "-o",
    "(",
    "-type",
    "l",
    "-exec",
    "/bin/chmod",
    "-h",
    "-N",
    "{}",
    "+",
    ")",
    "-o",
    "-exec",
    "/bin/chmod",
    "-N",
    "{}",
    "+",
];

/// One step of `unlock`: the tool, its arguments before the tree and after it.
struct Step {
    tool: &'static str,
    before: &'static [&'static str],
    after: &'static [&'static str],
    /// What it does when the tree is a link, whose target is not ours.
    on_a_link: OnALink,
}

enum OnALink {
    /// It acts on the link itself, or on nothing through it.
    Same,
    /// It would act on the link's target.
    Skip,
    /// It acts on the link itself with these arguments in place of `before`.
    Instead(&'static [&'static str]),
}

/// `unlock`'s steps in order. None acts through a link: each is `-P`, works on modes, or on a link acts on the link
/// alone or is skipped, and the links inside the tree go before `chmod -R -P -N`, which on macOS 26 follows them.
const UNLOCK_STEPS: [Step; 8] = [
    // The modes first, so the walks after it enter a folder a script shut.
    Step {
        tool: "/bin/chmod",
        before: &["-R", "u+rwx"],
        after: &[],
        on_a_link: OnALink::Same,
    },
    Step {
        tool: "/usr/bin/chflags",
        before: &["-R", "-P", "nouchg,nouappnd"],
        after: &[],
        on_a_link: OnALink::Same,
    },
    // The tree's own folder, which find cannot act on as its starting point when it denies its search or listing, nor
    // `chmod -h`, which opens it. On a link a script left there, the link's own ACL by `-h`, so a deny of its delete
    // with one of its attributes' or ACL's reading, which find cannot see past, goes.
    Step {
        tool: "/bin/chmod",
        before: &["-N"],
        after: &[],
        on_a_link: OnALink::Instead(&["-h", "-N"]),
    },
    Step {
        tool: "/usr/bin/find",
        before: &["-P"],
        after: LIFT_ACLS,
        on_a_link: OnALink::Same,
    },
    // The flags again: the first pass could not enter a folder denying its listing or search, which the lift opened.
    Step {
        tool: "/usr/bin/chflags",
        before: &["-R", "-P", "nouchg,nouappnd"],
        after: &[],
        on_a_link: OnALink::Same,
    },
    // The FIFOs go before the one step that opens each entry it walks, and the links with them: on macOS 26 that step
    // followed a link inside the tree onto its target. The tree is being deleted, so its links are not needed.
    Step {
        tool: "/usr/bin/find",
        before: &["-P"],
        after: &["(", "-type", "p", "-o", "-type", "l", ")", "-delete"],
        on_a_link: OnALink::Same,
    },
    // What find could not look at (a folder denying its attributes or its ACL's reading) only this clears. Skipped on a
    // link: on macOS 26.7.2 `chmod -N` followed links even under `-R -P`.
    Step {
        tool: "/bin/chmod",
        before: &["-R", "-P", "-N"],
        after: &[],
        on_a_link: OnALink::Skip,
    },
    Step {
        tool: "/bin/chmod",
        before: &["-R", "u+rwx"],
        after: &[],
        on_a_link: OnALink::Same,
    },
];

/// The ACLs and flags are macOS's: elsewhere only the modes, the first step.
#[cfg(target_os = "macos")]
const STEPS: &[Step] = &UNLOCK_STEPS;
#[cfg(not(target_os = "macos"))]
const STEPS: &[Step] = UNLOCK_STEPS.split_at(1).0;

/// What a build's script closed or locked in the tree `at` is opened again: its user is ours, and the tree is being
/// deleted. Each step that refused, and why, goes into `unlocks`; what it could not open, the delete after it names.
// A step outlives any stop of its runner during it, and holds the tree's lock: a runner killed, and a Ctrl-C, SIGTERM
// or SIGHUP too, since with no xcodebuild running the runner exits at once (`cli/signals.rs`' `stop_build`) and the
// step's mask blocks those signals. Nothing ends such a step, so one that never ends (`chmod -R -P -N` at a FIFO that
// find could not see, which its runner would have ended at `UNLOCK_WAIT`) fails each later build of the tree at
// `TREE_WAIT`, 30 minutes, until its user ends it with the `kill -9` the wait's timed-out error gives
// (`tree::holders`).
fn unlock(at: &Path, tree: &Flight, unlocks: &mut Unlocks) {
    let start = std::time::Instant::now();
    // The build that left the tree is gone, so nothing swaps it for a link between this look and the steps.
    let link = is_link(at);
    for step in STEPS {
        let before = match (link, &step.on_a_link) {
            (true, OnALink::Skip) => continue,
            (true, OnALink::Instead(args)) => args,
            _ => step.before,
        };
        let mut cmd = Command::new(step.tool);
        cmd.args(before).arg(at).args(step.after);
        tree.pass_to(&mut cmd);
        unlocks
            .refused
            .extend(crate::proc::run(step.tool, &mut cmd, b"", UNLOCK_WAIT, 0).err());
    }
    unlocks.took += start.elapsed();
}
