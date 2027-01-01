//! An unlocking step that outlives its killed runner (`cut::clear`): it holds the tree's lock, handed to it as
//! xcodebuild's is (`Flight::pass_to`), so the next build waits for it rather than meet its `find -exec` in the fresh
//! tree.
#![cfg(target_os = "macos")]

use super::*;
use crate::build::{cut, tree};
use std::process::{Command, Stdio};

const CHILD: &str = "DRAFTVM_UNLOCK_ORPHAN_CHILD";

const NAME: &str =
    "build::tests::orphaned_unlock::a_killed_runners_unlock_step_holds_the_tree_until_it_ends";

/// Folders with an ACL in the killed build's tree: each costs its unlock's find a spawn (`cut.rs`' `LIFT_ACLS`), 2.1 ms
/// on a quiet Mac to 14 ms on a loaded one, so the find runs for 4 to 30 s.
const FOLDERS: usize = 2_000;

/// A runner SIGKILLed while its unlock runs on the tree in place (flagged, so it cannot be moved aside first) leaves its
/// `find` holding the tree, until the find ends. The runner is this test binary run again, as
/// `build::pack::tests::orphans`' are; its find is stopped just after the kill, so it cannot end first, and not before
/// it: a group orphaned with a stopped member is sent SIGHUP and SIGCONT, which end the find or let it run on.
#[test]
fn a_killed_runners_unlock_step_holds_the_tree_until_it_ends() {
    if let Some(tree) = std::env::var_os(CHILD) {
        let tree = std::path::PathBuf::from(tree);
        // Its result is never read: the parent kills this child inside the clear, and judges by the find and the lock.
        let _ = cut::clear(&tree, &locked(&tree));
        return;
    }
    // A try whose find ended before it was stopped gives no verdict, and runs again: the bounds below only end a hang.
    for round in 0..3 {
        if killed_in_its_unlock(round) {
            return;
        }
    }
    panic!("no unlocking find was caught running in 3 tries");
}

/// One try, judged: false when the child's unlock ended before its find was stopped.
fn killed_in_its_unlock(round: u32) -> bool {
    use super::lift::{flag, Lift};
    use std::time::{Duration, Instant};
    let r = scratch(&format!("unlock-orphan-{round}"));
    let _lift = Lift(r.clone());
    let tree = r.join("27B52");
    let folders: Vec<_> = (0..FOLDERS)
        .map(|n| tree.join(format!("Build/{n}")))
        .collect();
    folders.iter().for_each(|f| fs::create_dir_all(f).unwrap());
    let mut plant = Command::new("/bin/chmod");
    plant.args(["+a", "everyone deny delete"]).args(&folders);
    assert!(crate::one_spawn::status(&mut plant).unwrap().success());
    let _killed = cut::begin(&tree).unwrap();
    flag(&tree, "uchg");
    let mut child = crate::one_spawn::spawn(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME, "--nocapture"])
            .env(CHILD, &tree)
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .unwrap();
    let t0 = Instant::now();
    let find = loop {
        if let Some(find) = find_of(child.id()) {
            break Some(find);
        }
        if child.try_wait().unwrap().is_some() {
            break None;
        }
        assert!(t0.elapsed() < Duration::from_secs(60), "no unlock began");
        std::thread::sleep(Duration::from_millis(5));
    };
    // SIGKILL to the child's own pid, nothing else; its one error is a child already gone, which the wait reaps alike.
    let _ = child.kill();
    child.wait().unwrap();
    let Some(find) = find else {
        return false;
    };
    if !stopped(find) {
        // Seen running but not seen stopped within the bound: ended, so no find stopped later holds this round's lock.
        if is_find(find) {
            // SAFETY: kill(2) takes plain integers; `find` still runs /usr/bin/find, the orphan this round started.
            unsafe { libc::kill(find, libc::SIGKILL) };
        }
        return false;
    }
    let held_by_it = tree::held(&tree);
    // Nothing of the test is left running, whatever the verdict, and nothing else ends the find.
    if is_stopped(find) {
        // SAFETY: kill(2) takes plain integers; a pid still stopped is the find this test stopped.
        unsafe { libc::kill(find, libc::SIGKILL) };
    }
    let t0 = Instant::now();
    while tree::held(&tree) && t0.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let freed = !tree::held(&tree);
    assert!(
        held_by_it,
        "the killed runner's find held no lock: the next build would run beside it"
    );
    assert!(
        freed,
        "the tree stayed held after the killed runner's find ended"
    );
    true
}

/// The child's `/usr/bin/find`, once one runs.
fn find_of(child: u32) -> Option<libc::pid_t> {
    let mut pids: [libc::pid_t; 64] = [0; 64];
    let size = libc::c_int::try_from(std::mem::size_of_val(&pids)).ok()?;
    let child = libc::pid_t::try_from(child).ok()?;
    // SAFETY: the kernel writes at most `size` bytes into `pids`, which holds that many; what it does not write stays 0.
    unsafe { libc::proc_listchildpids(child, pids.as_mut_ptr().cast(), size) };
    pids.into_iter().filter(|&p| p > 0).find(|&p| is_find(p))
}

/// Whether `pid` runs `/usr/bin/find`.
fn is_find(pid: libc::pid_t) -> bool {
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: proc_pidpath writes at most the length it is given into `path`, which holds that many.
    let n = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    usize::try_from(n).is_ok_and(|n| path.get(..n) == Some(b"/usr/bin/find".as_slice()))
}

/// Stops the orphaned find and says whether it is seen stopped (the bound ends only a hang); false if it ended first.
fn stopped(find: libc::pid_t) -> bool {
    use std::time::{Duration, Instant};
    // Its parent is gone, so its pid is freed the moment it ends: it is signalled only while it still runs a find, which
    // leaves the microseconds between the look and the kill, against a find that runs for seconds.
    // SAFETY: kill(2) takes plain integers.
    if !is_find(find) || unsafe { libc::kill(find, libc::SIGSTOP) } != 0 {
        return false;
    }
    let t0 = Instant::now();
    while !is_stopped(find) && t0.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(5));
    }
    is_stopped(find)
}

/// Whether `pid` is a stopped process: the find this test stopped, until something ends it.
fn is_stopped(pid: libc::pid_t) -> bool {
    // SAFETY: proc_bsdinfo is plain integers and bytes, valid at zero.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let Ok(size) = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()) else {
        return false;
    };
    // SAFETY: proc_pidinfo writes at most `size` bytes into `info`, which is that size.
    let wrote =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    wrote == size && info.pbi_status == libc::SSTOP
}
