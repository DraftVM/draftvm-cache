//! The result line, byte for byte, and the `--json` shape.

use super::*;
use crate::buildcache::{CacheReport, Reason, Status};

fn report(status: Status, hits: u32, misses: u32) -> CacheReport {
    CacheReport {
        status,
        hits,
        misses,
    }
}

/// A build's result with `cache`, whether it passed and its time.
fn built(cache: CacheReport, ok: bool, seconds: f64) -> BuildResult {
    BuildResult {
        ok,
        ran: true,
        seconds,
        cache,
        overridden: vec![],
        log: "/d/draftvm-build.log".into(),
        log_from: 0,
        remarks: None,
        retried: None,
        restored: None,
        boundary: std::time::SystemTime::UNIX_EPOCH,
    }
}

const BOTH: Times = Times {
    cached_clean: Some(17.24),
    uncached: Some(255.5),
};

#[test]
fn the_line_for_each_status_with_and_without_the_clean_clause() {
    let line = |status, hits, misses, seconds, t: &Times| {
        result_line(&built(report(status, hits, misses), true, seconds), t)
    };
    assert_eq!(
        line(Status::Hit, 953, 0, 17.19, &BOTH),
        "cache: hit, 953 of 953, 17.2 s; the next build is incremental in the kept tree; a clean costs about 17 s, not 256 s; keep DerivedData"
    );
    assert_eq!(
        line(Status::Partial, 121, 20, 2.66, &Times::default()),
        "cache: partial, 121 of 141, 2.7 s; the next build is incremental in the kept tree; keep DerivedData"
    );
    assert_eq!(
        line(Status::Miss, 0, 141, 5.64, &Times { cached_clean: Some(2.3), uncached: None }),
        "cache: miss, 0 of 141, 5.6 s; the next build is incremental in the kept tree; keep DerivedData"
    );
    assert_eq!(
        line(Status::Off { reason: Reason::ServiceDown }, 0, 0, 9.31, &Times { cached_clean: None, uncached: Some(9.3) }),
        "cache: off (service_down), 0 of 0, 9.3 s; the next build is incremental in the kept tree; keep DerivedData"
    );
}

#[test]
fn a_build_that_failed_before_the_cache_counted_a_task_says_so() {
    let off = |reason| Status::Off { reason };
    let failed = |status, hits, misses| {
        result_line(&built(report(status, hits, misses), false, 4.81), &BOTH)
    };
    assert_eq!(
        failed(off(Reason::BuildFailed), 0, 0),
        "cache: off (build_failed), 0 of 0, 4.8 s; the build failed before the cache counted any task; a clean costs about 17 s, not 256 s; keep DerivedData"
    );
    for (reason, label) in [
        (Reason::ServiceDown, "service_down"),
        (Reason::CacheOffRequested, "cache_off_requested"),
    ] {
        assert_eq!(
            failed(off(reason), 0, 0),
            format!("cache: off ({label}), 0 of 0, 4.8 s; the build failed before the cache counted any task; a clean costs about 17 s, not 256 s; keep DerivedData")
        );
    }
    // A refused build ran no xcodebuild; a failed one whose counts were not read claims nothing of them.
    for (reason, label) in [
        (Reason::ArgsRefused, "args_refused"),
        (Reason::XcconfigRefused, "xcconfig_refused"),
        (Reason::EnvfileRefused, "envfile_refused"),
    ] {
        let refused = BuildResult {
            ran: false,
            ..built(report(off(reason), 0, 0), false, 0.0)
        };
        assert_eq!(
            result_line(&refused, &BOTH),
            format!("cache: off ({label}), 0 of 0, 0.0 s; no xcodebuild ran; a clean costs about 17 s, not 256 s; keep DerivedData")
        );
    }
    for (hits, misses, counts) in [(0, 0, "0 of 0"), (3, 1, "3 of 4")] {
        assert_eq!(
            failed(off(Reason::EnvfileRefused), hits, misses),
            format!("cache: off (envfile_refused), {counts}, 4.8 s; xcodebuild ran, then the envfile check failed: no pass, and the next build is refused while it fails; a clean costs about 17 s, not 256 s; keep DerivedData")
        );
    }
    assert_eq!(
        failed(off(Reason::CountsUnavailable), 0, 0),
        "cache: off (counts_unavailable), 0 of 0, 4.8 s; the build failed and the cache's counts were not read; a clean costs about 17 s, not 256 s; keep DerivedData"
    );
    assert!(
        result_line(
            &built(report(off(Reason::CountsUnavailable), 0, 0), true, 4.81),
            &BOTH
        )
        .contains("; the next build is incremental in the kept tree; "),
        "a passing build whose counts were not read did not fail"
    );
    assert!(failed(Status::Partial, 3, 1)
        .contains("; the next build is incremental in the kept tree; "));
    assert_eq!(
        result_line(&built(report(Status::Hit, 0, 0), true, 1.24), &Times::default()),
        "cache: hit, 0 of 0, 1.2 s; the next build is incremental in the kept tree; keep DerivedData"
    );
}

#[test]
fn the_json_line_is_flat_as_the_mac_drivers_read_it() {
    let r = BuildResult {
        ok: true,
        ran: true,
        seconds: 2.5,
        cache: report(
            Status::Off {
                reason: Reason::CasError,
            },
            1,
            2,
        ),
        overridden: vec!["clean".into()],
        log: "/d/draftvm-build.log".into(),
        log_from: 0,
        remarks: Some(Remarks { hits: 3, misses: 4 }),
        retried: None,
        restored: None,
        boundary: std::time::SystemTime::UNIX_EPOCH,
    };
    assert_eq!(
        r.to_json(),
        serde_json::json!({
            "ok": true, "seconds": 2.5, "overridden": ["clean"], "log": "/d/draftvm-build.log",
            "status": "off (cas_error)", "hits": 1, "misses": 2,
            "remarks": {"hits": 3, "misses": 4}
        })
    );
    let hit = BuildResult {
        cache: report(Status::Hit, 5, 0),
        remarks: None,
        ..r
    };
    assert_eq!(hit.to_json()["status"], "hit");
    assert_eq!(hit.to_json()["hits"], 5);
    assert_eq!(hit.to_json().get("remarks"), None);
}

/// A build that ran once more for a file changed while it ran (`changed.rs`) names the file in its JSON line, the
/// only key it adds; the result line stays byte for byte.
#[test]
fn the_json_line_names_the_file_a_build_ran_once_more_for_and_the_result_line_does_not() {
    let once = built(report(Status::Hit, 5, 0), true, 2.5);
    let retried = BuildResult {
        retried: Some("/w/Pods/Gen.h".into()),
        ..once.clone()
    };
    let mut want = once.to_json();
    want["retried"] = serde_json::json!("/w/Pods/Gen.h");
    assert_eq!(retried.to_json(), want);
    assert_eq!(once.to_json().get("retried"), None);
    assert_eq!(
        result_line(&retried, &BOTH),
        result_line(&once, &BOTH),
        "the line"
    );
}

/// A build whose restore question found files (`changed::restored`) counts them in its JSON line, the only key it
/// adds: the files it took as restored, those its record left alone, and of the first those with no record; the
/// result line stays byte for byte.
#[test]
fn the_json_line_counts_what_the_restore_question_found_and_the_result_line_does_not() {
    let plain = built(report(Status::Hit, 5, 0), true, 2.5);
    let restored = BuildResult {
        restored: Some(RestoreCounts {
            files: 3,
            same: 120,
            unrecorded: 1,
            left: 1,
        }),
        ..plain.clone()
    };
    let mut want = plain.to_json();
    want["restored"] = serde_json::json!({"files": 3, "same": 120, "unrecorded": 1, "left": 1});
    assert_eq!(restored.to_json(), want);
    assert_eq!(plain.to_json().get("restored"), None);
    assert_eq!(result_line(&restored, &BOTH), result_line(&plain, &BOTH));
}

#[test]
fn unreadable_times_are_unknown() {
    let d = crate::tests::temp("times");
    let kept = d.join("kept");
    let _ = std::fs::remove_dir_all(&d); // a file left by an earlier run with this pid is not this test's
    std::fs::create_dir_all(&kept).unwrap();
    assert_eq!(times(&kept), Times::default());
    // The kept tree `kept`'s times, as its Xcode build would name them.
    std::fs::write(d.join("draftvm-times-kept.json"), b"{torn").unwrap();
    assert_eq!(times(&kept), Times::default());
    std::fs::write(
        d.join("draftvm-times-kept.json"),
        br#"{"uncachedSeconds": 4.5}"#,
    )
    .unwrap();
    assert_eq!(
        times(&kept),
        Times {
            cached_clean: None,
            uncached: Some(4.5)
        }
    );
}

/// A time of 17 digits comes back from the times file as it was kept. `Duration::as_secs_f64` gives a build of
/// 1.4337995 s this value, and `serde_json`'s default parse reads it back one step off, so this fails on every run
/// without its `float_roundtrip` feature (`Cargo.toml`).
#[test]
fn a_time_of_seventeen_digits_reads_back_as_kept() {
    let kept = crate::tests::scratch("times-exact").join("27B52");
    std::fs::create_dir_all(&kept).unwrap();
    let seconds = 1.0 + 433_799_500.0 / 1e9;
    assert_eq!(seconds.to_string(), "1.4337995000000001");
    keep_time(&kept, true, seconds).unwrap();
    assert_eq!(times(&kept).cached_clean, Some(seconds));
}

/// The kept tree is `derived/<lane>/<repo>/<xcode build>/`, so what a clean costs is that Xcode's: two Xcode builds
/// of one lane and repo keep their own times, beside their trees, so a tree emptied or deleted keeps them.
#[test]
fn each_xcode_build_of_a_lane_and_repo_keeps_its_own_times() {
    let d = crate::tests::scratch("times-xcode");
    let (a, b) = (d.join("27B52"), d.join("27C10"));
    for kept in [&a, &b] {
        std::fs::create_dir_all(kept).unwrap();
    }
    keep_time(&a, true, 17.0).unwrap();
    keep_time(&b, false, 255.0).unwrap();
    assert_eq!(
        times(&a),
        Times {
            cached_clean: Some(17.0),
            uncached: None
        }
    );
    assert_eq!(
        times(&b),
        Times {
            cached_clean: None,
            uncached: Some(255.0)
        }
    );
    std::fs::remove_dir_all(&a).unwrap();
    assert_eq!(
        times(&a).cached_clean,
        Some(17.0),
        "a deleted kept tree keeps its Xcode's times"
    );
}

/// A cached build whose compiler crashed ran again without the cache (`build::compiler_crashed`): the line names that
/// reason, passing or failing; the rerun's counts are none of the cache's.
#[test]
fn a_build_rerun_after_a_compiler_crash_says_so() {
    let crashed = Status::Off {
        reason: Reason::CompilerCrashed,
    };
    assert_eq!(
        result_line(&built(report(crashed, 0, 0), true, 412.5), &Times::default()),
        "cache: off (compiler_crashed), 0 of 0, 412.5 s; the next build is incremental in the kept tree; keep DerivedData"
    );
    assert!(result_line(
        &built(report(crashed, 0, 0), false, 31.0),
        &Times::default()
    )
    .starts_with("cache: off (compiler_crashed), 0 of 0, 31.0 s; "),);
}

/// A failed build whose log (a real file) holds `text`, as its `--json` line reads it.
fn failed_with(name: &str, text: &str) -> BuildResult {
    let d = crate::tests::temp(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join(LOG), text).unwrap();
    BuildResult {
        log: d.join(LOG),
        log_from: 0,
        ..built(report(Status::Miss, 0, 3), false, 4.0)
    }
}

#[test]
fn a_failed_builds_json_line_carries_its_located_errors_and_their_count() {
    let r = failed_with(
        "errors-line",
        "CompileSwift normal arm64 /w/Cart.swift\n/w/Cart.swift:12:9: error: cannot find 'total' in scope\n\
         /w/Cart.swift:12:9: error: cannot find 'total' in scope\n/w/View.m:3: error: expected ';'\n\
         /w/Cart.swift:40:1: warning: unused\n** BUILD FAILED **\n",
    );
    assert_eq!(
        r.to_json()["errors"],
        serde_json::json!({"count": 2, "first": [
            "/w/Cart.swift:12:9: error: cannot find 'total' in scope",
            "/w/View.m:3: error: expected ';'"
        ]})
    );
    // The human line is the same text with or without them.
    let mut quiet = r.clone();
    quiet.log = "/d/none".into();
    assert_eq!(result_line(&r, &BOTH), result_line(&quiet, &BOTH));
}

#[test]
fn the_errors_of_a_failed_builds_json_line_are_capped_and_the_count_is_all_of_them() {
    let text: String = (1..=25)
        .map(|n| format!("/w/A.swift:{n}:1: error: e\n"))
        .collect();
    let errors = failed_with("errors-cap", &text).to_json()["errors"].clone();
    assert_eq!(errors["count"], 25);
    assert_eq!(errors["first"].as_array().unwrap().len(), 20);
    assert_eq!(errors["first"][0], "/w/A.swift:1:1: error: e");
    assert_eq!(errors["first"][19], "/w/A.swift:20:1: error: e");
}

/// A failure with no located `error:` line (a script phase, a package resolution), a log that cannot be read, and a
/// passing build have no `errors` key: the key says "the compiler named these", so an empty one would say "none" of a
/// failure whose cause is only in the log, which the agent opens by its path.
#[test]
fn a_json_line_has_no_errors_without_a_located_error_or_on_a_pass() {
    let plain = failed_with(
        "errors-none",
        "Command PhaseScriptExecution failed\n** BUILD FAILED **\n",
    );
    assert_eq!(plain.to_json().get("errors"), None);
    assert_eq!(
        built(report(Status::Miss, 0, 3), false, 4.0)
            .to_json()
            .get("errors"),
        None
    );
    let passed = BuildResult {
        ok: true,
        ..failed_with(
            "errors-pass",
            "/w/A.swift:1:1: error: kept for a retry that passed\n",
        )
    };
    assert_eq!(passed.to_json().get("errors"), None);
}

/// A retry or an uncached rebuild appends to the first run's log: `errors` are the last run's, so a first run's error
/// the rebuild fixed is never named, and a first run's caching failure never hides the rebuild's compile errors.
#[test]
fn the_errors_are_the_last_runs_alone() {
    let first = "/w/A.swift:1:1: error: fixed by the rebuild\nerror: the CAS failed\n";
    let r = BuildResult {
        log_from: first.len() as u64,
        ..failed_with(
            "errors-last-run",
            &format!("{first}/w/B.swift:2:2: error: real\n"),
        )
    };
    assert_eq!(
        r.to_json()["errors"],
        serde_json::json!({"count": 1, "first": ["/w/B.swift:2:2: error: real"]})
    );
}

/// An entry past `ERROR_CHARS` is cut there with an ellipsis, so twenty of them keep the line inside a reader's 64 KiB.
#[test]
fn a_long_error_is_cut_at_its_bound() {
    let long = format!("/w/A.swift:1:1: error: {}", "é".repeat(2000));
    let first =
        failed_with("errors-long", &format!("{long}\n")).to_json()["errors"]["first"][0].clone();
    let first = first.as_str().unwrap();
    assert_eq!(first.chars().count(), 401);
    assert!(first.ends_with('…') && long.starts_with(first.trim_end_matches('…')));
}
