//! The running xcodebuild, so a stop signal to `draftvm-cache build` reaches it. xcodebuild runs in its own process
//! group, so its tools (clang, swift-frontend) get the signal with it, and the shell or driver that started the build
//! does not.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long a stopped build has to exit before its group is killed.
pub(crate) const STOP_GRACE: Duration = Duration::from_secs(5);
/// After the `SIGKILL`, how long to wait for the reap before answering anyway: a process outside the group that holds the
/// log's pipe delays the reap, and the caller is exiting.
const REAP_WAIT: Duration = Duration::from_secs(1);

/// What `stop` found and did.
#[derive(Debug, PartialEq)]
pub enum Stopped {
    /// No build was running; none will start.
    NoBuild,
    /// The build's process was reaped within the grace.
    Exited(Duration),
    /// The grace ran out and the group got `SIGKILL`.
    Killed,
}

struct State {
    /// The running xcodebuild or `simctl` call: set by `spawn`, cleared by `reaped`, both on the build's thread.
    pid: Option<u32>,
    /// The stop signal, set once by `stop` on the signal thread; from then on `spawn` refuses.
    stopping: Option<i32>,
}

/// One process's build: `run` spawns its xcodebuilds one after another, never two at once, and the app pack's
/// `simctl` calls (`apppack::device::simctl`) go through it too, never beside an xcodebuild (`run_packed`'s order).
pub struct BuildSlot {
    state: Mutex<State>,
    reaped: Condvar,
}

/// The process's build, which `spawn` records and `draftvm-cache build`'s signal thread stops: an xcodebuild, or a
/// `simctl` call of the app pack's.
pub static BUILD: BuildSlot = BuildSlot::new();

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The error a build refused or ended by a stop answers.
pub(crate) fn stopped(sig: i32) -> io::Error {
    io::Error::new(
        io::ErrorKind::Interrupted,
        format!("the build was stopped by signal {sig}"),
    )
}

impl BuildSlot {
    const fn new() -> BuildSlot {
        BuildSlot {
            state: Mutex::new(State {
                pid: None,
                stopping: None,
            }),
            reaped: Condvar::new(),
        }
    }

    /// Spawns `cmd` as the leader of its own process group and records it. Refused once a stop has begun, so a build
    /// queued behind it (the uncached rebuild after a stopped first build) never starts.
    pub(crate) fn spawn(&self, cmd: &mut Command) -> io::Result<Child> {
        let mut s = lock(&self.state);
        if let Some(sig) = s.stopping {
            return Err(stopped(sig));
        }
        cmd.process_group(0);
        // `draftvm-cache build` blocks SIGTERM, SIGINT and SIGHUP for its signal thread, and std's spawn passes the
        // mask on to the child on macOS: xcodebuild would never see the SIGTERM sent to it. The child starts with
        // none blocked.
        // SAFETY: the closure runs in the child between fork and exec, where only async-signal-safe calls are allowed:
        // sigemptyset and pthread_sigmask are, and it allocates nothing.
        unsafe {
            cmd.pre_exec(|| {
                let mut none: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut none);
                match libc::pthread_sigmask(libc::SIG_SETMASK, &none, std::ptr::null_mut()) {
                    0 => Ok(()),
                    e => Err(io::Error::from_raw_os_error(e)),
                }
            });
        }
        let child = crate::one_spawn::spawn(cmd)?;
        s.pid = Some(child.id());
        Ok(child)
    }

    /// The stop signal, once a stop has begun.
    pub(crate) fn stopping(&self) -> Option<i32> {
        lock(&self.state).stopping
    }

    /// The recorded child has been waited for.
    pub(crate) fn reaped(&self) {
        lock(&self.state).pid = None;
        self.reaped.notify_all();
    }

    /// Sends `sig` to the build's process group, waits up to `grace` for its reap, then sends the group `SIGKILL`.
    pub fn stop(&self, sig: i32, grace: Duration) -> Stopped {
        let t0 = Instant::now();
        let mut s = lock(&self.state);
        s.stopping = Some(sig);
        let Some(pid) = s.pid else {
            return Stopped::NoBuild;
        };
        signal_group(pid, sig);
        let (s, _) = self
            .reaped
            .wait_timeout_while(s, grace, |s| s.pid.is_some())
            .unwrap_or_else(|e| e.into_inner());
        if s.pid.is_none() {
            return Stopped::Exited(t0.elapsed());
        }
        signal_group(pid, libc::SIGKILL);
        // Waited for only so the log's last lines land before the caller exits; the kill is sent either way.
        let _reaped = self
            .reaped
            .wait_timeout_while(s, REAP_WAIT, |s| s.pid.is_some());
        Stopped::Killed
    }
}

/// kill(2) to the process group `pid` leads. A pid of 0 or 1, or past `pid_t`, would name this process's group or every
/// process, so it is never sent.
fn signal_group(pid: u32, sig: i32) {
    let Some(pid) = libc::pid_t::try_from(pid).ok().filter(|p| *p > 1) else {
        return;
    };
    // SAFETY: kill(2) takes plain integers and touches no memory of ours. Its one failure for our own child's group is
    // ESRCH, the group already gone, which is the stop done; `stop` reads the reap, not this.
    let _gone = unsafe { libc::kill(-pid, sig) };
}

#[cfg(test)]
mod tests;
