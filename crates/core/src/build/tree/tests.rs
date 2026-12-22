//! Kept-tree locking and leftover-process waiting.

use super::*;
use crate::tests::{holding, scratch};
use std::time::Instant;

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

#[test]
fn an_argument_names_the_tree_only_when_it_holds_the_mark_itself() {
    let marks = [b"/t/Build/".to_vec()];
    assert!(names(b"clang\0-o\0/t/Build/x.o\0", &marks));
    assert!(!names(b"tail\0/t/draftvm-build.log\0", &marks));
    assert!(!names(b"x\0/t\0/Build/\0", &marks));
    assert!(holds(&[b"/t/Build".to_vec()], &marks), "Build dir fd");
    assert!(holds(&[b"/t/Build/build.db".to_vec()], &marks));
    assert!(!holds(&[b"/t/Build2/build.db".to_vec()], &marks));
}

#[test]
fn a_tree_under_private_is_also_named_as_xcode_spells_it() {
    let m = marks(Path::new("/private/var/folders/x/T/r/derived/l/a/27B52"));
    assert!(m.contains(&b"/private/var/folders/x/T/r/derived/l/a/27B52/Build/".to_vec()));
    assert!(m.contains(&b"/var/folders/x/T/r/derived/l/a/27B52/Build/".to_vec()));
    assert!(names(
        b"clang\0-o\0/var/folders/x/T/r/derived/l/a/27B52/Build/s1.o\0",
        &m
    ));
    let uncanon = marks(Path::new("/tmp/nonexistent-dv-tree/27B52/"));
    assert!(uncanon.contains(&b"/tmp/nonexistent-dv-tree/27B52/Build/".to_vec()));
    assert!(uncanon.contains(&b"/private/tmp/nonexistent-dv-tree/27B52/Build/".to_vec()));
    let data = marks(Path::new("/System/Volumes/Data/Users/u/derived/l/a/27B52"));
    assert!(data.contains(&b"/Users/u/derived/l/a/27B52/Build/".to_vec()));
    let data_tmp = marks(Path::new(
        "/System/Volumes/Data/private/tmp/r/derived/l/a/27B52",
    ));
    assert!(data_tmp.contains(&b"/private/tmp/r/derived/l/a/27B52/Build/".to_vec()));
    assert!(data_tmp.contains(&b"/tmp/r/derived/l/a/27B52/Build/".to_vec()));
    assert!(names(
        b"clang\0-o\0/tmp/r/derived/l/a/27B52/Build/s1.o\0",
        &data_tmp
    ));
    let data_var = marks(Path::new(
        "/System/Volumes/Data/private/var/folders/x/T/r/27B52",
    ));
    assert!(data_var.contains(&b"/var/folders/x/T/r/27B52/Build/".to_vec()));
    assert_eq!(
        marks(Path::new("/Users/u/.draftvm/cache/derived/l/a/27B52")).len(),
        1
    );
    assert_eq!(marks(Path::new("/private/varx/d")).len(), 1);
}

#[test]
fn a_build_service_is_known_by_its_programs_name() {
    let xcode = b"/Applications/Xcode-27.2.0.app/Contents/SharedFrameworks/SwiftBuild.framework/Versions/A/PlugIns/SWBBuildService.bundle/Contents/MacOS/SWBBuildService\0";
    assert!(serves(xcode));
    assert!(serves(b"SWBBuildService\0"));
    assert!(!serves(b"/x/SWBBuildService.bundle/run\0SWBBuildService\0"));
    assert!(!serves(b"/x/NotSWBBuildService\0"));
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
