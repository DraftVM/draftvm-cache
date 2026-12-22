//! The stop signals.

use crate::build::child::{Stopped, BUILD, STOP_GRACE};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// SIGTERM, SIGINT and SIGHUP, blocked in the calling thread and so in every thread it starts: they wait for `sigwait`
/// in the signal thread instead of killing the process with the child it started left behind. SIGHUP too because that
/// child has its own process group: a closed terminal reaches this process alone. A signal the parent set to ignored stays
/// ignored (a job started with `&` from a script has SIGINT ignored, POSIX): it never reaches `sigwait`.
pub fn block_stop_signals() -> std::io::Result<libc::sigset_t> {
    // SAFETY: sigset_t is plain data; sigemptyset and sigaddset only write into it, pthread_sigmask only reads it.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaddset(&mut set, sig);
        }
        match libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) {
            0 => Ok(set),
            e => Err(std::io::Error::from_raw_os_error(e)),
        }
    }
}

/// Starts `cmd`'s child as the leader of a session and process group of its own, with no signal blocked: so a hangup
/// of this process's terminal or a kill of its group never reaches it, and a SIGTERM to it acts, since a child
/// inherits the blocked set across fork and exec and std's spawn does not reset it.
pub(super) fn detach_in_child(cmd: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the closure runs in the child between fork and exec, where only async-signal-safe calls are allowed:
    // setsid, sigemptyset and pthread_sigmask are, and it allocates nothing.
    unsafe {
        cmd.pre_exec(|| {
            // fails only for a process group's leader, which a child just forked never is
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            let mut none: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut none);
            match libc::pthread_sigmask(libc::SIG_SETMASK, &none, std::ptr::null_mut()) {
                0 => Ok(()),
                e => Err(std::io::Error::from_raw_os_error(e)),
            }
        });
    }
}

/// `bin` with `args`, behind a build and never waited for: stdin empty, stdout and stderr appended to `log` (its folder
/// made), so a caller that reads the build's output to its end is not held by it; a session and process group of its
/// own with no signal blocked (`detach_in_child`), so a hangup of the build's terminal or a kill of its group spares it
/// and a SIGTERM to it acts. The fill's start. Not handled: a descriptor above 2 that the caller left
/// without close-on-exec passes to it, as to every child std spawns (xcodebuild too), so a reader of that descriptor
/// waits for it; `posix_spawn`'s `POSIX_SPAWN_CLOEXEC_DEFAULT` would close it, and `Command` does not expose it.
pub(super) fn spawn_behind(bin: &Path, args: &[OsString], log: &Path) -> io::Result<Child> {
    if let Some(dir) = log.parent() {
        fs::create_dir_all(dir)?;
    }
    let out = fs::OpenOptions::new().create(true).append(true).open(log)?;
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out);
    detach_in_child(&mut cmd);
    crate::one_spawn::spawn(&mut cmd)
}

/// A debug build, the one `cargo test` runs, takes a fake from the variable `fake` names for the binaries' process
/// tests, as `build`'s `simctl_bin` does; a release build never reads it.
pub(super) fn this_or_fake(fake: &str) -> io::Result<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(fake) = std::env::var_os(fake) {
        return Ok(fake.into());
    }
    // Read only by a debug build's test hook above.
    let _ = fake;
    std::env::current_exe()
}

/// The next of the blocked signals in `set`, or None if sigwait fails.
pub fn wait_stop_signal(set: &libc::sigset_t) -> Option<libc::c_int> {
    let mut sig = 0;
    // SAFETY: `set` is initialised and `sig` is a valid out pointer.
    (unsafe { libc::sigwait(set, &mut sig) } == 0).then_some(sig)
}

/// Waits for SIGTERM, SIGINT or SIGHUP, stops the running xcodebuild and exits 128 plus the signal, as a shell
/// reports a death by it. A stop before or between builds exits at once, and no later build starts.
pub(super) fn stop_build(set: libc::sigset_t, finish: std::sync::mpsc::Receiver<()>) {
    let Some(sig) = wait_stop_signal(&set) else {
        eprintln!("build: sigwait failed; SIGTERM, SIGINT and SIGHUP stay blocked");
        return;
    };
    let stopped = BUILD.stop(sig, STOP_GRACE);
    let running = match stopped {
        Stopped::NoBuild => "none running".to_string(),
        Stopped::Exited(t) => format!("stopped in {} ms", t.as_millis()),
        Stopped::Killed => format!("killed after {} s", STOP_GRACE.as_secs()),
    };
    eprintln!("build: signal {sig}, exiting; the running xcodebuild or simctl call: {running}");
    // A build that ran: the build's thread finishes its answer (a stopped build is refused at once) before the exit,
    // so the log is whole; at most 1 s.
    if stopped != Stopped::NoBuild {
        let _finished = finish.recv_timeout(Duration::from_secs(1));
    }
    std::process::exit(128 + sig);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Once blocked, SIGINT, SIGTERM and SIGHUP wait for `wait_stop_signal` instead of ending the process. Each is sent to
    /// this thread alone (pthread_kill), so the test harness's own threads never see it. Each is set to its default
    /// first: a test run under `nohup` or with `&` from a script inherits SIGHUP or SIGINT ignored, and an ignored signal
    /// is dropped even while blocked, so `sigwait` would wait for ever.
    #[test]
    fn a_blocked_stop_signal_is_waited_for() {
        std::thread::spawn(|| {
            let set = block_stop_signals().expect("blocked");
            for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                // SAFETY: signal(3) and pthread_kill take plain integers; the signal is blocked in this thread, so the
                // default action never runs: it stays pending until sigwait takes it.
                unsafe {
                    libc::signal(sig, libc::SIG_DFL);
                    assert_eq!(libc::pthread_kill(libc::pthread_self(), sig), 0);
                }
                assert_eq!(wait_stop_signal(&set), Some(sig));
            }
        })
        .join()
        .expect("no panic");
    }
}
