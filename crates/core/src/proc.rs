//! One bounded run of a tool: the app pack's (`git`, `/usr/bin/sqlite3`, simctl's `PlistBuddy`) and the build cache's
//! `unlock` (`chflags`, `find`, `chmod`):
//! its input written, its output read up to a bound, and a deadline, so a tool that hangs or floods is a refusal with
//! a reason and never a hung build. The tool leads a process group of its own, killed whole however
//! the run ends: git runs a checkout's clean filters as children of its own, which outlive it and hold its pipes. And
//! no pipe is read to its end on the caller's thread: the readers are threads of their own that the caller waits on
//! by a channel, so a process that left the group and kept a pipe open costs a refusal, not a hang.

use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

/// How much of a failed tool's stderr a refusal quotes, and `android`'s resident helper its own failures.
pub const STDERR_MAX: u64 = 512;
/// How long the readers get to end once the tool and its group are gone: the pipes are closed by then, so this only
/// bounds a process that left the group and kept one, and a child another thread of this process is starting, which
/// holds a copy of the pipe until its `exec` (one of 120 concurrent records was refused at 2 s on a Mac where a
/// process start took seconds).
const READERS_WAIT: Duration = Duration::from_secs(10);

/// How long the readers are given between two kills of the group.
const KILL_AGAIN: Duration = Duration::from_millis(1);

/// Runs `cmd` with `stdin`, answering its stdout when it exits 0 within `wait` and wrote at most `max_out` bytes;
/// else one sentence naming the tool (`what`) and why.
pub fn run(
    what: &str,
    cmd: &mut Command,
    stdin: &[u8],
    wait: Duration,
    max_out: u64,
) -> Result<Vec<u8>, String> {
    let mut child = piped(cmd).map_err(|e| format!("{what}: cannot start: {e}"))?;
    let (Some(mut to), Some(from), Some(mut err)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        kill_group(child.id());
        return Err(format!("{what}: no pipes"));
    };
    let deadline = Instant::now() + wait;
    // The input goes in beside the reads: a tool that answers as it reads would fill its output pipe and stop
    // reading, and a writer that finished first would never get there.
    let input = stdin.to_vec();
    thread::spawn(move || {
        // A tool that exits early closes the pipe, and its status says why: the write's error adds nothing.
        let _ = to.write_all(&input);
    });
    let out = reader(move || {
        let mut buf = Vec::new();
        // One byte past the bound says "more"; the pipe closes when this returns, which ends a tool still writing.
        from.take(max_out + 1).read_to_end(&mut buf).map(|_| buf)
    });
    let err = reader(move || {
        let mut buf = Vec::new();
        let read = (&mut err).take(STDERR_MAX).read_to_end(&mut buf);
        // The rest is read and dropped, so a tool with more to say than the quote holds is not ended by it.
        let _ = io::copy(&mut err, &mut io::sink());
        read.map(|_| buf)
    });
    let in_time = wait_for(child.id(), deadline);
    // However it ended, nothing the tool started outlives the run; and before the tool is reaped, while its pid still
    // names it: once reaped, the pid is free for another process to lead a group under. Killed again for as long as
    // the output stays open, since one kill of a group does not reach a process inside `fork`: its new child kept the
    // pipe for its whole life (4 of 6 runs of the suite), and a shell passed over while its child was killed went on
    // to its next command (1 of 1,800 runs, and 9 needed a second kill).
    let until = Instant::now() + READERS_WAIT;
    let out = loop {
        kill_group(child.id());
        match out.recv_timeout(KILL_AGAIN) {
            Ok(out) => break Some(out),
            Err(RecvTimeoutError::Timeout) if !late(Instant::now(), until) => {}
            Err(_) => break None,
        }
    };
    let status = child.wait().map_err(|e| format!("{what}: {e}"))?;
    if !in_time {
        return Err(format!("{what}: no answer in {} ms", wait.as_millis()));
    }
    let Some(out) = out else {
        return Err(format!("{what}: a process it started kept its output open"));
    };
    // Said before the status, which for a tool still writing is only the closed pipe's signal.
    let out = match out {
        Ok(buf) if buf.len() as u64 <= max_out => buf,
        Ok(_) => return Err(format!("{what}: more than {max_out} bytes of output")),
        Err(e) => return Err(format!("{what}: {e}")),
    };
    if !status.success() {
        let quote = err
            .recv_timeout(READERS_WAIT)
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        return Err(refusal(what, status, &quote));
    }
    Ok(out)
}

/// `cmd` started as `run` starts a tool, a process group of its own with its input, output and stderr piped, one spawn
/// at a time (`one_spawn`); for a caller that keeps the tool past one run (`android`'s guest channel), whose bound and
/// end are that caller's.
pub fn piped(cmd: &mut Command) -> io::Result<Child> {
    cmd.process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::one_spawn::spawn(cmd)
}

/// What `pipe` holds now, at most `max` bytes, never waiting for more: for a `piped` tool already reaped, all it wrote
/// is in the pipe, while a process it left may hold the pipe open (`android`'s helper start that failed quotes its
/// stderr so). A read that fails answers what came before it.
pub fn held(pipe: impl Into<OwnedFd>, max: u64) -> Vec<u8> {
    let fd: OwnedFd = pipe.into();
    let raw = fd.as_raw_fd();
    // SAFETY: fcntl(2) on a descriptor `fd` owns and keeps open for both calls; it touches no memory of ours.
    let flags = unsafe { libc::fcntl(raw, libc::F_GETFL) };
    // SAFETY: as above.
    if flags < 0 || unsafe { libc::fcntl(raw, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Vec::new();
    }
    let mut said = Vec::new();
    // Ends at the pipe's end, at `max`, or at `WouldBlock` with nothing more in it; the bytes before an error stay.
    let _ = std::fs::File::from(fd).take(max).read_to_end(&mut said);
    said
}

/// A tool that ended unsuccessfully, in the words `run` answers and its callers read (`android`'s `unstarted` parses
/// their head): `<what>: <status>: <its stderr's head>`, the stderr cut at `STDERR_MAX`.
pub fn refusal(what: &str, status: ExitStatus, stderr: &[u8]) -> String {
    let quote = &stderr[..stderr.len().min(STDERR_MAX as usize)];
    format!(
        "{what}: {status}: {}",
        String::from_utf8_lossy(quote).trim()
    )
}

/// A read on a thread of its own, its result on a channel: the caller waits on the channel, never on the pipe.
fn reader(
    read: impl FnOnce() -> io::Result<Vec<u8>> + Send + 'static,
) -> Receiver<io::Result<Vec<u8>>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        // The caller may have given up on this run: nobody left to tell.
        let _ = tx.send(read());
    });
    rx
}

/// True at the deadline and after it.
fn late(now: Instant, deadline: Instant) -> bool {
    now >= deadline
}

/// Waits for the tool to exit, leaving it unreaped; false when the deadline came first. A wait that fails (the
/// pid is no child) reads as exited: the reaping wait that follows says why.
fn wait_for(pid: u32, deadline: Instant) -> bool {
    while !exited(pid) {
        if late(Instant::now(), deadline) {
            return false;
        }
        thread::sleep(Duration::from_millis(1));
    }
    true
}

/// True when the child `pid` has exited and waits to be reaped, or cannot be asked.
fn exited(pid: u32) -> bool {
    // SAFETY: an all-zero siginfo_t is a valid value of that plain C struct.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // Three flags of one bit each, so their sum is their union.
    let flags: libc::c_int = [libc::WEXITED, libc::WNOHANG, libc::WNOWAIT].iter().sum();
    // SAFETY: waitid(2) writes only to `info`, which is ours and live for the call; WNOWAIT leaves the child to be
    // reaped by `Child::wait`.
    let asked = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, flags) };
    // With WNOHANG and nothing to report the call answers 0 and leaves `info` as it was: zero.
    asked != 0 || info.si_signo == libc::SIGCHLD
}

/// SIGKILL to the process group the tool leads (`process_group(0)`: its pid is the group's id), so every process
/// it started dies with it and the readers above see the pipes close. Simctl's bounded calls use it too
/// (`device/simctl.rs`'s `wait_within`: `BUILD.spawn` puts each call in its own group), before the call is reaped.
// The guard stays inline and is never tested with a pid of 0 or 1: `kill(0)` signals the caller's own group and
// `kill(-1)` every process the user owns, so a function that answered "which group" would let a mutant, or a test
// of the refusal run against one, do exactly that. A
// child's pid is 2 or more.
pub(crate) fn kill_group(pid: u32) {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return;
    };
    if pid > 1 {
        // SAFETY: kill(2) takes plain integers and touches no memory of ours. The group is our own child's; its one
        // failure, ESRCH for a group already gone, is the state wanted.
        let _gone = unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
}

#[cfg(test)]
mod tests;
