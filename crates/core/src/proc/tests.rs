//! The bounded run against real processes. A tool that must be killed sleeps `HUNG` seconds and then writes a marker
//! file: the marker says whether it was killed, with no clock in the assertion, and a run that waited the tool out
//! (the kill or the deadline gone) ends in `HUNG` seconds with a failed test, not in a hung one.

use super::*;
use std::path::PathBuf;

/// Long past any deadline here, short enough that a test which waits it out still ends.
const HUNG: u32 = 20;

fn sh(script: &str) -> Command {
    let mut c = Command::new("/bin/sh");
    c.args(["-c", script]);
    c
}

/// A marker file's path in a folder of this test's own, made empty.
fn marker(name: &str) -> PathBuf {
    let dir = crate::tests::temp(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the folder");
    dir.join("outlived")
}

#[test]
fn the_output_of_a_tool_that_exits_zero_is_answered_with_its_input_passed() {
    let out = run("cat", &mut sh("cat"), b"abc", Duration::from_secs(30), 16);
    assert_eq!(out.as_deref(), Ok(&b"abc"[..]));
}

#[test]
fn an_input_larger_than_a_pipe_goes_through_a_tool_that_answers_as_it_reads() {
    let big = vec![b'x'; 1 << 20];
    let out = run(
        "cat",
        &mut sh("cat"),
        &big,
        Duration::from_secs(30),
        1 << 21,
    );
    assert_eq!(out.map(|o| o.len()), Ok(1 << 20));
}

#[test]
fn a_failing_tool_is_a_refusal_naming_it_its_status_and_its_stderr() {
    let e = run(
        "probe",
        &mut sh("echo why >&2; exit 3"),
        b"",
        Duration::from_secs(30),
        16,
    );
    let e = e.expect_err("exit 3");
    assert!(
        e.starts_with("probe: ") && e.contains('3') && e.ends_with("why"),
        "{e}"
    );
}

#[test]
fn a_tool_that_writes_past_the_bound_is_refused_and_one_at_it_is_not() {
    let at = run("p", &mut sh("printf 1234"), b"", Duration::from_secs(30), 4);
    assert_eq!(at.as_deref(), Ok(&b"1234"[..]));
    let past = "p: more than 4 bytes of output".to_string();
    let over = run(
        "p",
        &mut sh("printf 12345"),
        b"",
        Duration::from_secs(30),
        4,
    );
    assert_eq!(over, Err(past.clone()));
    // Past the bound and then a failure: the bound is what is said.
    let failed = run(
        "p",
        &mut sh("printf 12345; exit 3"),
        b"",
        Duration::from_secs(30),
        4,
    );
    assert_eq!(failed, Err(past));
}

#[test]
fn a_tool_that_hangs_is_killed_at_the_deadline_with_every_process_it_started() {
    // The shell's own child and a pipeline hold the pipes open after the shell is killed: a kill of the shell
    // alone waited out the sleeper.
    // The sleeper's pid is written where the test reads it: gone soon after the run answers, it was killed.
    for n in 0..2 {
        let outlived = marker(&format!("proc-hung-{n}"));
        let pid = outlived.with_extension("pid");
        let (m, p) = (outlived.display(), pid.display());
        let sleeper = format!("sleep {HUNG} & echo $! > '{p}'; wait $! && touch '{m}'");
        let script = [sleeper.clone(), format!("({sleeper}; echo x) | cat")][n].clone();
        let e = run(
            "hung",
            &mut sh(&script),
            b"",
            Duration::from_millis(200),
            16,
        );
        assert_eq!(e, Err("hung: no answer in 200 ms".to_string()), "{script}");
        assert!(!outlived.exists(), "{script}: waited out, not killed");
        assert!(gone(&pid), "{script}: the sleeper lives on");
    }
}

/// True when the process whose pid the file holds is gone within half of `HUNG`, or was never started (a host so
/// slow that the deadline came before the shell ran). Signal 0 asks and sends nothing.
fn gone(pid_file: &std::path::Path) -> bool {
    let Ok(pid) = std::fs::read_to_string(pid_file) else {
        return true;
    };
    let pid: u32 = pid.trim().parse().expect("a pid");
    assert!(pid > 1, "a pid of a process of this test's own");
    let alive = || {
        let mut asked = Command::new("/bin/kill");
        asked.args(["-0", &pid.to_string()]).stderr(Stdio::null());
        crate::one_spawn::status(&mut asked).is_ok_and(|s| s.success())
    };
    let until = Instant::now() + Duration::from_secs(u64::from(HUNG) / 2);
    while alive() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    !alive()
}

#[test]
fn a_tool_s_own_children_never_hold_the_run_or_outlive_it() {
    // `&&`, not `;`: a shell the kill passed over as its sleeper died would go on to the next command, which no
    // signal prevents. The marker says the sleeper was waited out. Two cases: a background child that holds
    // the pipes past the tool's exit (600.2 s before), and one beside a tool that hangs.
    let outlived = marker("proc-children");
    let touch = format!("touch '{}'", outlived.display());
    let background = format!("(sleep {HUNG} && {touch}) & echo done");
    let out = run("bg", &mut sh(&background), b"", Duration::from_secs(30), 16);
    assert_eq!(out.as_deref(), Ok(&b"done\n"[..]));
    let beside = format!("sleep 9 & sleep {HUNG} && {touch}");
    let e = run(
        "hung",
        &mut sh(&beside),
        b"",
        Duration::from_millis(500),
        16,
    );
    assert_eq!(e, Err("hung: no answer in 500 ms".to_string()));
    // The background child of the first run is dead, not sleeping: no marker comes, however long this waits.
    assert!(!outlived.exists());
}

// Slow by design: it runs `READERS_WAIT` (10 s) out, the bound it checks.
#[test]
fn a_process_that_left_the_group_and_kept_the_output_open_costs_a_refusal_not_a_hang() {
    // The group kill cannot reach it, and a read of the pipe to its end would wait for it: `HUNG` seconds here,
    // for ever for a daemon. The answer comes after `READERS_WAIT`, whatever the process does.
    // The child says over a pipe that it has left, and only then does the tool answer and exit: a tool that
    // exited first had its group killed with the child still in it, and the run answered "done" (the third
    // review's finding 3, red under load).
    let e = run(
        "left",
        &mut left_for(HUNG),
        b"",
        Duration::from_secs(30),
        16,
    );
    assert_eq!(
        e,
        Err("left: a process it started kept its output open".to_string())
    );
}

/// A tool whose child leaves the group, keeps the output open for `secs` seconds and ends.
fn left_for(secs: u32) -> Command {
    let left = format!(
        "pipe(R, W); \
         if (fork() == 0) {{ close R; setpgrp(0, 0); syswrite(W, 'x'); close W; exec('sleep', '{secs}'); }} \
         close W; sysread(R, $left, 1); print \"done\\n\";"
    );
    let mut perl = Command::new("/usr/bin/perl");
    perl.args(["-e", &left]);
    perl
}

#[test]
fn an_output_that_stays_open_for_less_than_the_readers_wait_is_still_answered() {
    // A second against `KILL_AGAIN`'s 1 ms and `READERS_WAIT`'s 10 s: the group is killed again and again, and
    // the readers are still waited for between the kills.
    let out = run("left", &mut left_for(1), b"", Duration::from_secs(30), 16);
    assert_eq!(out.as_deref(), Ok(&b"done\n"[..]));
}

#[test]
fn a_tool_that_floods_is_told_so_by_the_bound_and_not_by_the_closed_pipe_s_signal() {
    let e = run("flood", &mut sh("yes"), b"", Duration::from_secs(30), 4);
    assert_eq!(e, Err("flood: more than 4 bytes of output".to_string()));
}

#[test]
fn a_tool_that_says_more_on_stderr_than_the_quote_holds_still_answers() {
    let noisy = "i=0; while [ $i -lt 2000 ]; do echo warning: a long line of stderr >&2; i=$((i+1)); done; printf ok";
    let out = run("noisy", &mut sh(noisy), b"", Duration::from_secs(30), 16);
    assert_eq!(out.as_deref(), Ok(&b"ok"[..]));
}

#[test]
fn a_tool_that_cannot_start_is_a_refusal() {
    let e = run(
        "gone",
        &mut Command::new("/nonexistent/tool"),
        b"",
        Duration::from_secs(1),
        1,
    );
    assert!(e
        .expect_err("no such tool")
        .starts_with("gone: cannot start: "));
}

#[test]
fn the_deadline_itself_is_late() {
    let now = Instant::now();
    assert!(late(now, now));
    assert!(late(now + Duration::from_nanos(1), now));
    assert!(!late(now, now + Duration::from_nanos(1)));
}

#[test]
fn held_answers_what_a_pipe_holds_to_its_bound_and_never_waits_for_its_end() {
    let read = |max| {
        let (r, mut w) = crate::one_spawn::pipe().unwrap();
        w.write_all(b"its words").unwrap();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || tx.send(held(r, max)));
        let said = rx.recv_timeout(Duration::from_secs(5));
        drop(w);
        said.expect("answered with the writer still open")
    };
    assert_eq!(read(512), b"its words");
    assert_eq!(read(4), b"its ");
}
