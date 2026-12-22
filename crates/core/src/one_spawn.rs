//! Every process this crate starts, and every pipe it makes for one, one at a time. std on macOS makes a pipe and
//! only then marks it close-on-exec, so a child another thread starts in between keeps the pipe for its whole life,
//! and whoever waits for the pipe's end waits for that child: a lookup's `git` was refused for output another build's
//! `simctl launch` still held. One lock, held while a pipe is made and from before a child's own pipes are made until
//! `spawn` returns, which is after the child's `exec` or its failure, leaves no child of this module started while a
//! pipe of this module is half made. `clippy.toml` refuses the bare calls everywhere else in this package, its tests
//! included.

use std::io::{self, PipeReader, PipeWriter};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Mutex;

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// `cmd.spawn()` alone: no other spawn of this module is between its pipes and its `exec` meanwhile, and no pipe of
/// this module is half made.
#[allow(clippy::disallowed_methods)]
pub(crate) fn spawn(cmd: &mut Command) -> io::Result<Child> {
    let _alone = crate::lock(&ONE_AT_A_TIME);
    cmd.spawn()
}

/// `spawn` with `open` run first under the same lock, and both what it returns and `cmd` dropped before the lock
/// goes: a descriptor opened for `cmd` (including its `Stdio`) reaches `cmd`'s child alone, never another child of
/// this module, which forks only once it is closed here. A lock's holder for a test (`tests::holding`): a child
/// forked while the lock was open in this process held it until its `exec`, past the holder's end. `open` may set
/// `cmd` up for its child.
#[cfg(test)]
#[allow(clippy::disallowed_methods)]
pub(crate) fn spawn_with<T>(
    mut cmd: Command,
    open: impl FnOnce(&mut Command) -> io::Result<T>,
) -> io::Result<Child> {
    let _alone = crate::lock(&ONE_AT_A_TIME);
    let opened = open(&mut cmd)?;
    let child = cmd.spawn();
    drop(opened);
    drop(cmd);
    child
}

/// `cmd.output()` through `spawn`: nothing on its input, its output and its errors read whole. It sets all three
/// itself, over what the caller set, where std's keeps a caller's.
pub(crate) fn output(cmd: &mut Command) -> io::Result<Output> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    spawn(cmd)?.wait_with_output()
}

/// `cmd.status()` through `spawn`.
#[cfg(test)]
pub(crate) fn status(cmd: &mut Command) -> io::Result<std::process::ExitStatus> {
    spawn(cmd)?.wait()
}

/// `io::pipe()` with no spawn of this module inside its making: the caller hands an end to a child it then spawns.
#[allow(clippy::disallowed_methods)]
pub(crate) fn pipe() -> io::Result<(PipeReader, PipeWriter)> {
    let _alone = crate::lock(&ONE_AT_A_TIME);
    io::pipe()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// A spawn and a pipe wait for the spawn before them: with the lock held, neither happens, and once it is let go
    /// both do. The first verdict is that nothing came, which a slow host only makes surer.
    #[test]
    fn a_spawn_and_a_pipe_wait_for_the_spawn_before_them() {
        let first = crate::lock(&ONE_AT_A_TIME);
        let (tx, rx) = mpsc::channel();
        let piped = tx.clone();
        std::thread::spawn(move || {
            let ran = output(&mut Command::new("true")).map(|out| out.status.success());
            // The test may have failed and gone: nobody left to tell.
            let _ = tx.send(ran);
        });
        std::thread::spawn(move || {
            let _ = piped.send(pipe().map(|_| true));
        });
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        drop(first);
        for _ in 0..2 {
            assert!(rx.recv_timeout(Duration::from_secs(600)).unwrap().unwrap());
        }
    }
}
