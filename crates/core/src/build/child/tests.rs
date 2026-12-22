//! A build's stop against fake builds: `/bin/sh` with a `sleep` of its own in its process group, as xcodebuild has clang.
use super::*;
use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::sync::Arc;
use std::thread;

/// Starts `script` as the build; it prints the pid of the `sleep` it started and waits. A thread waits for the child and
/// reports the reap, as `spawn` in `build.rs` does. Returns the `sleep`'s pid.
fn fake_build(r: &Arc<BuildSlot>, script: &str) -> libc::pid_t {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", script]).stdout(Stdio::piped());
    let mut child = r.spawn(&mut cmd).unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let reaper = Arc::clone(r);
    thread::spawn(move || {
        let _status = child.wait();
        reaper.reaped();
    });
    line.trim().parse().unwrap()
}

/// True once `pid` is gone; an orphan is reaped by launchd soon after its parent dies.
fn gone(pid: libc::pid_t) -> bool {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        // SAFETY: kill(2) with signal 0 sends nothing; it only asks whether the process exists.
        if unsafe { libc::kill(pid, 0) } != 0 {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    false
}

/// The signal reaches the build and its own children, and the stop waits for the build's reap. Run from a thread with
/// SIGTERM blocked, as `draftvm-cache build` blocks it: the build must not inherit the mask, or no SIGTERM would ever
/// reach it and every stop would end in SIGKILL.
#[test]
fn a_stop_reaches_the_whole_group_and_waits_for_the_build() {
    thread::spawn(|| {
        // SAFETY: sigset_t is plain data; sigemptyset and sigaddset write into it, pthread_sigmask reads it.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGTERM);
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()),
                0
            );
        }
        let r = Arc::new(BuildSlot::new());
        let sleeper = fake_build(&r, "sleep 30 & echo $!; wait");
        let stopped = r.stop(libc::SIGTERM, Duration::from_secs(3));
        assert!(
            matches!(stopped, Stopped::Exited(t) if t < Duration::from_secs(3)),
            "{stopped:?}"
        );
        assert!(gone(sleeper), "the build's own child got the signal too");
    })
    .join()
    .unwrap();
}

/// A build that ignores SIGTERM is killed, its group with it, once the grace runs out.
#[test]
fn a_build_that_ignores_the_signal_is_killed_after_the_grace() {
    let r = Arc::new(BuildSlot::new());
    let sleeper = fake_build(&r, "trap '' TERM; sleep 30 & echo $!; wait");
    let t0 = Instant::now();
    assert_eq!(
        r.stop(libc::SIGTERM, Duration::from_millis(300)),
        Stopped::Killed
    );
    assert!(t0.elapsed() >= Duration::from_millis(300));
    assert!(gone(sleeper));
}

/// A stop with no build answers at once and refuses the next build: a rebuild queued behind a stop never starts.
#[test]
fn a_stop_with_no_build_refuses_the_next() {
    let r = BuildSlot::new();
    assert_eq!(r.stopping(), None, "no stop has begun");
    assert_eq!(
        r.stop(libc::SIGTERM, Duration::from_secs(1)),
        Stopped::NoBuild
    );
    assert_eq!(
        r.stopping(),
        Some(libc::SIGTERM),
        "the stop's signal, which `build.rs`'s spawn reads after a reap"
    );
    let e = r.spawn(&mut Command::new("/usr/bin/true")).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::Interrupted);
}
