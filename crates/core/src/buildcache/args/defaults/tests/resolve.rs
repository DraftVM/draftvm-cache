//! Cross-platform tests of `resolve_routes` and `run_within` (precedence, empty/whitespace strings, fallback on
//! `NonString`/`None`, `/Library/...` validation errors, and `READ_WAIT` hang refusal).

use super::*;
use crate::cf::Pref;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn sample_routes() -> Vec<Route> {
    vec![
        ("", XCODEBUILD_DOMAIN.into()),
        ("-currentHost", XCODEBUILD_DOMAIN.into()),
        ("", XCODE_DOMAIN.into()),
        ("", "/Library/Preferences/com.apple.dt.Xcode".into()),
    ]
}

#[test]
fn resolve_routes_handles_empty_whitespace_precedence_and_fallback() {
    let routes = sample_routes();
    let fb_calls = Arc::new(AtomicUsize::new(0));
    let fb_ref = fb_calls.clone();
    let hit = resolve_routes(
        &routes,
        ANSWERS,
        |r| {
            Ok(match r.1.as_str() {
                d if d == XCODEBUILD_DOMAIN && r.0.is_empty() => Some(Pref::String(String::new())),
                d if d == XCODEBUILD_DOMAIN => Some(Pref::String(" ".into())),
                d if d == XCODE_DOMAIN => Some(Pref::String("/later.xcconfig".into())),
                _ => Some(Pref::NonString),
            })
        },
        move |_, _| {
            fb_ref.fetch_add(1, Ordering::Relaxed);
            Ok(vec![])
        },
    )
    .unwrap();
    assert_eq!(
        hit,
        Some(StoredDefault {
            path: " ".into(),
            delete: format!(
                "defaults -currentHost delete {XCODEBUILD_DOMAIN} {OVERRIDING_DEFAULT}"
            ),
        })
    );
    assert_eq!(
        fb_calls.load(Ordering::Relaxed),
        0,
        "fallback after an earlier CF hit must not spawn read_all"
    );

    // NonString before a later CF string hit falls back and lets the earlier route win.
    let hit = resolve_routes(
        &routes,
        ANSWERS,
        |r| {
            Ok(match (r.0, r.1.as_str()) {
                ("", d) if d == XCODEBUILD_DOMAIN => Some(Pref::NonString),
                ("-currentHost", d) if d == XCODEBUILD_DOMAIN => {
                    Some(Pref::String("/later.xcconfig".into()))
                }
                _ => Some(Pref::Missing),
            })
        },
        |fb, _| {
            assert_eq!(fb.len(), 1);
            assert_eq!(fb[0].1, XCODEBUILD_DOMAIN);
            Ok(vec![Some("42".into())])
        },
    )
    .unwrap();
    assert_eq!(
        hit,
        Some(StoredDefault {
            path: "42".into(),
            delete: format!("defaults delete {XCODEBUILD_DOMAIN} {OVERRIDING_DEFAULT}"),
        })
    );

    // When fallback returns None (key disappeared or empty), the later CF string hit still wins.
    let hit = resolve_routes(
        &routes,
        ANSWERS,
        |r| {
            Ok(match (r.0, r.1.as_str()) {
                ("", d) if d == XCODEBUILD_DOMAIN => None,
                ("", d) if d == XCODE_DOMAIN => Some(Pref::String("/xcode.xcconfig".into())),
                _ => Some(Pref::Missing),
            })
        },
        |fb, _| {
            assert_eq!(fb.len(), 1);
            Ok(vec![None])
        },
    )
    .unwrap();
    assert_eq!(
        hit,
        Some(StoredDefault {
            path: "/xcode.xcconfig".into(),
            delete: format!("defaults delete {XCODE_DOMAIN} {OVERRIDING_DEFAULT}"),
        })
    );

    // Sync failure (`None`) after an earlier string hit still falls back to surface errors, and if fallback
    // returns a value on that lower-precedence route the higher-precedence CF hit still wins.
    let err = resolve_routes(
        &routes,
        ANSWERS,
        |r| {
            Ok(match (r.0, r.1.as_str()) {
                ("", d) if d == XCODEBUILD_DOMAIN => Some(Pref::String("/user.xcconfig".into())),
                ("-currentHost", d) if d == XCODEBUILD_DOMAIN => None,
                _ => Some(Pref::Missing),
            })
        },
        |fb, _| {
            assert_eq!(fb.len(), 1);
            assert_eq!(fb[0].0, "-currentHost");
            Err("cfprefsd: connection invalid".into())
        },
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("cfprefsd: connection invalid"), "{err}");

    let hit = resolve_routes(
        &routes,
        ANSWERS,
        |r| {
            Ok(match (r.0, r.1.as_str()) {
                ("", d) if d == XCODEBUILD_DOMAIN => Some(Pref::String("/first.xcconfig".into())),
                ("-currentHost", d) if d == XCODEBUILD_DOMAIN => None,
                _ => Some(Pref::Missing),
            })
        },
        |fb, _| {
            assert_eq!(fb.len(), 1);
            assert_eq!(fb[0].0, "-currentHost");
            Ok(vec![Some("/later.xcconfig".into())])
        },
    )
    .unwrap();
    assert_eq!(
        hit,
        Some(StoredDefault {
            path: "/first.xcconfig".into(),
            delete: format!("defaults delete {XCODEBUILD_DOMAIN} {OVERRIDING_DEFAULT}"),
        })
    );

    // When no CF string hit exists, a fallback `Some(...)` still wins.
    let hit = resolve_routes(
        &routes,
        ANSWERS,
        |r| {
            Ok(match (r.0, r.1.as_str()) {
                ("", d) if d == XCODE_DOMAIN => None,
                _ => Some(Pref::Missing),
            })
        },
        |fb, _| {
            assert_eq!(fb.len(), 1);
            assert_eq!(fb[0].1, XCODE_DOMAIN);
            Ok(vec![Some("/fallback-only.xcconfig".into())])
        },
    )
    .unwrap();
    assert_eq!(
        hit,
        Some(StoredDefault {
            path: "/fallback-only.xcconfig".into(),
            delete: format!("defaults delete {XCODE_DOMAIN} {OVERRIDING_DEFAULT}"),
        })
    );

    // A `/Library/...` plist error refuses the build even after an earlier user-domain string hit.
    let err = resolve_routes(
        &routes,
        ANSWERS,
        |r| {
            if r.1.starts_with('/') {
                Err("corrupt /Library plist".into())
            } else {
                Ok(Some(Pref::String("/user.xcconfig".into())))
            }
        },
        |_, _| Ok(vec![]),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("corrupt /Library plist"), "{err}");
}

#[test]
fn resolve_routes_refuses_when_reader_hangs_past_wait() {
    let routes = sample_routes();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let t0 = Instant::now();
    let err = resolve_routes(
        &routes,
        Duration::from_millis(200),
        move |_| {
            let _ = done_rx.recv_timeout(Duration::from_secs(30));
            Ok(Some(Pref::Missing))
        },
        |_, _| Ok(vec![]),
    )
    .unwrap_err()
    .to_string();
    let _ = done_tx.send(()); // wake helper thread cleanly after timeout refusal
    assert!(err.contains("no answer within 200 ms"), "{err}");
    assert!(t0.elapsed() < Duration::from_secs(20));

    let err = resolve_routes(
        &routes,
        ANSWERS,
        |_| panic!("simulated reader panic"),
        |_, _| Ok(vec![]),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("exited without an answer"), "{err}");
}
