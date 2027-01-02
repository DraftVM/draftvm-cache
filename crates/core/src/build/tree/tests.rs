//! Kept-tree locking and leftover-process waiting.

use super::*;
use crate::tests::{holding, scratch};
use std::time::Instant;

mod names;

/// A kept tree's path under a fresh folder, its parent made.
fn tree(name: &str) -> PathBuf {
    let derived = scratch(name).join("derived/t/app/27B52");
    std::fs::create_dir_all(derived.parent().unwrap()).unwrap();
    derived
}

/// `held` is true only while another process holds the tree, and asking lets go of nothing.
#[test]
fn a_tree_is_held_only_while_another_process_holds_its_lock() {
    let derived = tree("tree-held");
    assert!(!held(&derived), "no lock file");
    let holder = holding(&[lock_path(&derived)]);
    assert!(held(&derived));
    assert!(held(&derived), "asked twice");
    drop(holder);
    assert!(freed(&derived), "its holder gone");
}

/// Whether the tree at `derived` is let go within 10 s of its holder's release. What else holds the lock a moment
/// after is waited for, bounded only to end a hang (rule 16), never asked once.
fn freed(derived: &Path) -> bool {
    let until = Instant::now() + Duration::from_secs(10);
    while held(derived) {
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

/// A FIFO or a link at the lock's path, which no build makes, is held, so no fill starts on it, and asking returns at
/// once: a plain open of a FIFO with no writer never returns, and a link's target is no lock of the tree.
#[test]
fn a_lock_path_that_is_no_file_is_held_and_asking_it_returns() {
    let fifo = tree("tree-fifo");
    let path = std::ffi::CString::new(lock_path(&fifo).as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: mkfifo(2) reads the NUL-terminated path the CString owns.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    // Asked on a thread, so an open that blocks fails the case at its bound instead of hanging the suite.
    let (tx, rx) = std::sync::mpsc::channel();
    let asked = fifo.clone();
    std::thread::spawn(move || tx.send(held(&asked)));
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(true), "a FIFO");

    let link = tree("tree-link");
    let target = link.parent().unwrap().join("elsewhere");
    std::fs::write(&target, b"").unwrap();
    std::os::unix::fs::symlink(&target, lock_path(&link)).unwrap();
    assert!(held(&link), "a link");
}

pub(in crate::build) struct Working(std::process::Child);

impl Working {
    pub(in crate::build) fn in_tree(derived_data: &Path) -> Working {
        Working::named(&derived_data.join("Build/Intermediates.noindex/s1.o"))
    }

    fn named(arg: &Path) -> Working {
        Working::started(arg, None)
    }

    pub(in crate::build) fn holding(program: &Path, file: &Path) -> Working {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"").unwrap();
        Working::started(program, Some(file))
    }

    fn started(arg: &Path, input: Option<&Path>) -> Working {
        use std::os::unix::process::CommandExt;
        let mut cmd = std::process::Command::new("sleep");
        cmd.arg0(arg).arg("600");
        let child = crate::one_spawn::spawn_with(cmd, |cmd| {
            if let Some(file) = input {
                cmd.stdin(std::fs::File::open(file)?);
            }
            Ok(())
        });
        let w = Working(child.unwrap());
        // Once its exec has named it: bounded only to end a hang (rule 16).
        let mark = arg.as_os_str().as_encoded_bytes();
        let until = Instant::now() + Duration::from_secs(60);
        while !sys::args(w.0.id())
            .ok()
            .flatten()
            .is_some_and(|a| a.windows(mark.len()).any(|x| x == mark))
        {
            assert!(
                Instant::now() < until,
                "pid {} never named {}",
                w.0.id(),
                arg.display()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        w
    }

    pub(in crate::build) fn pid(&self) -> u32 {
        self.0.id()
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A build that takes a free tree in which a stopped build's compiler still writes waits for it, past the lock, says
/// so, and takes the tree once it ends: before, the lock freed with xcodebuild and the compiler wrote over the new
/// build's object. Its bound is the tree's: none left, an error naming the process.
#[test]
fn a_build_that_takes_the_tree_waits_for_a_stopped_builds_process_working_in_it() {
    let derived = tree("tree-leftover");
    let compiler = Working::in_tree(&derived);
    let err = lock(&derived, Duration::ZERO, false).err().unwrap();
    assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    assert!(
        err.to_string().contains(&compiler.0.id().to_string()),
        "{err}"
    );
    assert!(freed(&derived), "a bound past lets the tree go");

    let (tx, rx) = std::sync::mpsc::channel();
    let asked = derived.clone();
    std::thread::spawn(move || tx.send(lock(&asked, Duration::from_secs(600), false).map(|_| ())));
    // The waiter takes the lock first, bounded only to end a hang (rule 16); while the process lives it never returns.
    let until = Instant::now() + Duration::from_secs(60);
    while !held(&derived) {
        assert!(Instant::now() < until, "the waiter never took the lock");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        rx.recv_timeout(Duration::from_millis(500)).is_err(),
        "the tree taken while a process wrote in it"
    );
    drop(compiler);
    let taken = rx
        .recv_timeout(Duration::from_secs(60))
        .expect("the tree never taken");
    assert!(taken.is_ok(), "{taken:?}");
}

#[test]
fn a_process_naming_the_trees_log_or_another_tree_holds_no_build_up() {
    let derived = tree("tree-other");
    let _log = Working::named(&derived.join(crate::build::LOG));
    let mut other = derived.as_os_str().to_owned();
    other.push("-2/Build/s1.o");
    let _other = Working::named(Path::new(&other));
    assert!(lock(&derived, Duration::ZERO, false).is_ok());
    assert!(try_lock(&derived).unwrap().is_ok());
}

/// What a killed build's unlocking step names: the tree itself, or one moved aside from it.
#[test]
fn a_process_naming_the_tree_itself_or_an_aside_of_it_holds_a_build_up() {
    let derived = tree("tree-itself");
    for arg in [
        derived.clone(),
        crate::build::cut::beside(&derived, ".cut-7/Index.noindex"),
    ] {
        let step = Working::named(&arg);
        let err = lock(&derived, Duration::ZERO, false)
            .err()
            .unwrap_or_else(|| panic!("{} held no build up", arg.display()));
        assert!(err.to_string().contains(&step.pid().to_string()), "{err}");
    }
    let _lock = Working::named(&lock_path(&derived));
    let _beside = Working::named(&crate::build::cut::beside(&derived, "x"));
    assert!(lock(&derived, Duration::ZERO, false).is_ok());
}

#[test]
fn a_build_service_holding_a_file_of_the_tree_open_holds_a_build_up() {
    let derived = tree("tree-service");
    let db = derived.join("Build/Intermediates.noindex/XCBuildData/build.db");
    let service = Working::holding(&derived.with_file_name("SWBBuildService"), &db);
    let err = lock(&derived, Duration::ZERO, false).err().unwrap();
    assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    assert!(
        err.to_string().contains(&service.0.id().to_string()),
        "{err}"
    );
    drop(service);

    let _sleep = Working::holding(&derived.with_file_name("sleep"), &db);
    let mut other = derived.as_os_str().to_owned();
    other.push("-2/Build/Intermediates.noindex/XCBuildData/build.db");
    let _other = Working::holding(
        &derived.with_file_name("SWBBuildService"),
        Path::new(&other),
    );
    assert!(try_lock(&derived).unwrap().is_ok());
    // Bounded only to end a hang: the lock this test let go may be held a moment longer (`freed`).
    assert!(lock(&derived, Duration::from_secs(10), false).is_ok());
}

/// A wait for the lock names what names the tree, by pid and command, and how to end it: a stop during an unlock
/// leaves its step holding the lock, and nothing ends it (`cut.rs`' `unlock`). It shows three of them, each cut to 160
/// characters (`HOLDERS_SHOWN`, `COMMAND_SHOWN`), and ends them all.
#[test]
fn a_wait_past_its_bound_names_what_names_the_tree_and_how_to_end_it() {
    let derived = tree("tree-holders");
    let _lock = holding(&[lock_path(&derived)]);
    // Four steps, one past the three a wait shows, each a command past the 160 characters it shows of one.
    let long = derived.join(format!("Build/{}", "x".repeat(160)));
    let steps: Vec<Working> = (0..4).map(|_| Working::named(&long)).collect();
    let err = lock(&derived, Duration::ZERO, false).err().unwrap();
    assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    let said = err.to_string();
    // Between backticks: each command shown, then the kill.
    let quoted: Vec<&str> = said.split('`').skip(1).step_by(2).collect();
    let (kill, shown) = quoted.split_last().unwrap();
    assert_eq!(shown.len(), 3, "{said}");
    assert!(shown.iter().all(|c| c.chars().count() == 160), "{said}");
    let mut killed: Vec<&str> = kill.strip_prefix("kill -9 ").unwrap().split(' ').collect();
    let mut all: Vec<String> = steps.iter().map(|s| s.pid().to_string()).collect();
    killed.sort_unstable();
    all.sort_unstable();
    assert_eq!(killed, all, "{said}");
}

#[test]
fn the_runner_never_waits_for_itself() {
    let derived = scratch("leftover-me").join("derived/t/app/27B52");
    let compiler = Working::in_tree(&derived);
    assert_eq!(
        others(&derived, std::process::id()).unwrap(),
        [compiler.pid()]
    );
    assert_eq!(others(&derived, compiler.pid()).unwrap(), Vec::<u32>::new());
}

/// A build service holding a revoked PTY on stdin (when an agent terminal closes) returns `EPERM` on that fd in
/// `proc_pidfdinfo`: skipping that fd keeps builds for unrelated trees working while still finding a file the same
/// service holds open on a higher fd under its own tree.
#[cfg(target_os = "macos")]
#[test]
fn a_build_service_with_a_revoked_pty_does_not_fail_other_builds() {
    use std::os::fd::FromRawFd;
    use std::os::unix::process::CommandExt;

    let derived = tree("tree-pty");
    let unrelated = tree("tree-pty-other");
    let db = derived.join("Build/Intermediates.noindex/XCBuildData/build.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    std::fs::write(&db, b"").unwrap();
    let program = derived.with_file_name("SWBBuildService");
    let mut cmd = std::process::Command::new("sleep");
    cmd.arg0(&program).arg("600");
    // SAFETY: setsid is async-signal-safe and makes the child a session leader so revoking its slave PTY leaves fd 0
    // as a dead vnode on which `proc_pidfdinfo` returns `wrote != want`.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut master_file: Option<std::fs::File> = None;
    let mut slave_name = [0 as libc::c_char; 256];
    let child = crate::one_spawn::spawn_with(cmd, |cmd| {
        let mut master: libc::c_int = -1;
        let mut slave: libc::c_int = -1;
        // SAFETY: openpty writes two valid fds into `master` and `slave` and a NUL-terminated device path into
        // `slave_name` when it returns 0; running inside `one_spawn::spawn_with` holds the spawn lock.
        if unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                slave_name.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `master` is an owned open descriptor returned by `openpty`; `File` closes it on drop.
        let master_owned = unsafe { std::fs::File::from_raw_fd(master) };
        // SAFETY: `slave` is an owned open descriptor returned by `openpty`; `File` closes it on drop.
        let slave_owned = unsafe { std::fs::File::from_raw_fd(slave) };
        // SAFETY: `master` is valid and owned by `master_owned`; CLOEXEC ensures the child never inherits it.
        if unsafe { libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error());
        }
        master_file = Some(master_owned);
        cmd.stdin(slave_owned);
        cmd.stderr(std::fs::File::open(&db)?);
        Ok(())
    })
    .unwrap();
    let service = Working(child);
    let mark = program.as_os_str().as_encoded_bytes();
    let until = Instant::now() + Duration::from_secs(60);
    while !sys::args(service.pid())
        .ok()
        .flatten()
        .is_some_and(|a| a.windows(mark.len()).any(|x| x == mark))
    {
        assert!(Instant::now() < until, "service never exec'd");
        std::thread::sleep(Duration::from_millis(10));
    }
    // Revoke the slave PTY when permitted (unsandboxed macOS, so fd 0 fails `proc_pidfdinfo`), and drop `master_file`
    // (which triggers `EPERM` on `proc_pidfdinfo` under Seatbelt where `revoke(2)` returns `EPERM`).
    unsafe extern "C" {
        fn revoke(path: *const libc::c_char) -> libc::c_int;
    }
    // SAFETY: `slave_name` is a NUL-terminated path written by `openpty`; `revoke(2)` is in libSystem on macOS.
    let _ = unsafe { revoke(slave_name.as_ptr()) };
    drop(master_file);
    let other_found = others(&unrelated, std::process::id()).unwrap();
    assert!(
        other_found.is_empty(),
        "unrelated service blocked: {other_found:?}"
    );
    let own_found = others(&derived, std::process::id()).unwrap();
    assert_eq!(
        own_found,
        [service.pid()],
        "revoked PTY on fd 0 hid build.db on stderr"
    );
    drop(service);
}

/// An unreaped zombie child of the same user never fails `others` under Seatbelt/MACF, where `kern.procargs2` returns
/// `EPERM` for zombies.
#[test]
fn a_zombie_child_does_not_fail_the_process_scan() {
    let derived = tree("tree-zombie");
    let mut child = crate::one_spawn::spawn(&mut std::process::Command::new("true")).unwrap();
    // Wait until `true` exits into a zombie without reaping it, bounded only to end a hang (rule 16).
    let until = Instant::now() + Duration::from_secs(60);
    while sys::args(child.id()).ok().flatten().is_some() {
        assert!(Instant::now() < until, "child never exited into zombie");
        std::thread::sleep(Duration::from_millis(10));
    }
    let found = others(&derived, std::process::id());
    let _ = child.wait();
    assert!(found.is_ok(), "zombie failed scan: {found:?}");
}
