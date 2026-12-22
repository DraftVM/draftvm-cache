//! The failure memo: what is kept, for how long, and what never is. Time is the caller's, so no test waits.
use super::*;

const LOG: &str = "\
CompileSwift normal arm64 /w/App/Cart.swift (in target 'Shopper' from project 'Shopper')
/w/App/Cart.swift:12:9: error: cannot find 'total' in scope
        total += 1
        ^~~~~
/w/App/Cart.swift:12:9: error: cannot find 'total' in scope
/w/App/View.m:3: error: expected ';' after expression
/w/App/Cart.swift:40:1: warning: variable was never mutated
error: emit-module command failed with exit code 1 (use -v to see invocation)
** BUILD FAILED **
";

#[test]
fn a_failures_diagnostics_are_its_located_errors_each_once() {
    let failure = diagnostics(LOG).expect("compiler diagnostics");
    assert_eq!(
        failure,
        Failure {
            errors: vec![
                "/w/App/Cart.swift:12:9: error: cannot find 'total' in scope".into(),
                "/w/App/View.m:3: error: expected ';' after expression".into(),
            ],
            count: 2,
        }
    );
}

#[test]
fn a_failure_keeps_its_first_twenty_diagnostics_and_counts_all() {
    let log: String = (1..=25)
        .map(|n| format!("/w/A.swift:{n}:1: error: e\n"))
        .collect();
    let failure = diagnostics(&log).unwrap();
    assert_eq!(failure.count, 25);
    assert_eq!(failure.errors.len(), 20);
    assert_eq!(failure.errors[0], "/w/A.swift:1:1: error: e");
    assert_eq!(failure.errors[19], "/w/A.swift:20:1: error: e");
    // A repeat is the same diagnostic, among the twenty kept or past them; a new one counts.
    let again = format!(
        "{log}/w/A.swift:3:1: error: e\n/w/A.swift:22:1: error: e\n/w/A.swift:26:1: error: e\n"
    );
    assert_eq!(diagnostics(&again).unwrap().count, 26);
}

#[test]
fn only_a_line_naming_a_place_in_a_file_is_a_diagnostic() {
    for yes in [
        "a.swift:1: error: e",
        "a.swift:1:2: error: e",
        "/p q/a.m:10:20: error: x: y: error: z",
    ] {
        assert!(located_error(yes), "{yes}");
    }
    for no in [
        "error: emit-module command failed",
        "xcodebuild: error: Unable to find a destination",
        "a.swift:1:2: warning: w",
        "a.swift: error: e",
        ":1: error: e",
        ":1:2: error: e",
        "a.swift:x: error: e",
        "a.swift:1:: error: e",
        "a.swift:1:2:error: e",
        "",
    ] {
        assert!(!located_error(no), "{no}");
    }
}

#[test]
fn an_infrastructure_failure_is_never_replayed() {
    let mut memo = FailureMemo::default();
    let t0 = Instant::now();
    // The same log without the host's failure is kept: what follows is the infrastructure line's doing.
    memo.keep(
        "compiler",
        diagnostics(LOG).expect("compiler errors alone"),
        t0,
    );
    assert!(memo.replay("compiler", t0).is_some());
    for infra in [
        "error: CAS error: connection refused",
        "/w/A.swift:1:1: error: missing object for key 0~abc",
        "error: cache poisoned",
        "The Xcode build system has crashed. Build again to continue.",
        "bad_optional_access was thrown in -fno-exceptions modePlease submit a bug report (https://swift.org/contributing/#reporting-bugs) and include the crash backtrace.\nStack dump:\n0.\tProgram arguments: /Dev/usr/bin/swift-frontend -frontend -c /w/A.swift",
        "ld: write() failed: No space left on device",
    ] {
        let log = format!("{LOG}{infra}\n");
        assert_eq!(diagnostics(&log), None, "{infra}");
        if let Some(failure) = diagnostics(&log) {
            memo.keep("k", failure, t0);
        }
    }
    for plain in [
        "",
        "** BUILD FAILED **\n",
        "error: Could not resolve package dependencies:\n  failed to clone https://example.com/x.git\n",
        "Command PhaseScriptExecution failed with a nonzero exit code\n",
        "xcodebuild: error: Unable to find a destination matching the provided destination specifier\n",
    ] {
        assert_eq!(diagnostics(plain), None, "{plain}");
    }
    assert_eq!(memo.replay("k", t0), None);
}

#[test]
fn an_identical_failing_build_is_replayed_for_ten_minutes() {
    let mut memo = FailureMemo::default();
    let t0 = Instant::now();
    let failure = diagnostics(LOG).unwrap();
    assert_eq!(memo.replay("k", t0), None);
    memo.keep("k", failure.clone(), t0);
    assert_eq!(memo.replay("k", t0), Some((&failure, Duration::ZERO)));
    let late = Duration::from_secs(599);
    assert_eq!(memo.replay("k", t0 + late), Some((&failure, late)));
    assert_eq!(memo.replay("k", t0 + Duration::from_secs(600)), None);
    assert_eq!(memo.replay("k", t0 + Duration::from_secs(601)), None);
    assert_eq!(memo.replay("other", t0), None, "another key failed nothing");
    assert_eq!(FAIL_TTL, Duration::from_secs(600));
}

#[test]
fn a_keys_newer_failure_replaces_its_older_one() {
    let mut memo = FailureMemo::default();
    let t0 = Instant::now();
    let older = Failure {
        errors: vec!["a.swift:1: error: old".into()],
        count: 1,
    };
    let newer = Failure {
        errors: vec!["a.swift:1: error: new".into()],
        count: 1,
    };
    memo.keep("k", older, t0);
    memo.keep("k", newer.clone(), t0 + Duration::from_secs(500));
    assert_eq!(memo.kept.len(), 1);
    // Its ten minutes run from the newer failure.
    assert_eq!(
        memo.replay("k", t0 + Duration::from_secs(900)),
        Some((&newer, Duration::from_secs(400)))
    );
}

/// The memo is bounded: what aged out goes when the next failure is kept, and past 64 keys the oldest goes.
#[test]
fn the_memo_holds_ten_minutes_and_sixty_four_keys() {
    let failure = || Failure {
        errors: vec!["a.swift:1: error: e".into()],
        count: 1,
    };
    let mut memo = FailureMemo::default();
    let t0 = Instant::now();
    memo.keep("old", failure(), t0);
    memo.keep("young", failure(), t0 + Duration::from_secs(300));
    memo.keep("new", failure(), t0 + Duration::from_secs(600));
    let keys: Vec<&str> = memo.kept.iter().map(|(k, _, _)| k.as_str()).collect();
    assert_eq!(
        keys,
        ["young", "new"],
        "old is exactly ten minutes old: gone"
    );

    let mut memo = FailureMemo::default();
    for n in 0..65 {
        memo.keep(&format!("k{n}"), failure(), t0 + Duration::from_secs(n));
    }
    assert_eq!(memo.kept.len(), 64);
    let now = t0 + Duration::from_secs(64);
    assert_eq!(memo.replay("k0", now), None, "the oldest went");
    assert!(memo.replay("k1", now).is_some());
    assert!(memo.replay("k64", now).is_some());
}
