//! The kept tree's start mark (`changed/restore.rs`): each build moves it to its own start, a mark after now is no
//! boundary, and a question that cannot be answered leaves it as it was.

use super::restoring::{checkout, request_in, restored};
use super::*;
use crate::apppack::testrepo::{modified, set_modified, HOUR};
use std::time::SystemTime;

/// Each build keeps its own start as the next one's boundary: the kept tree's mark is moved to a time inside the run,
/// over an older mark a build before it left.
#[tokio::test]
async fn each_build_moves_the_start_mark_to_its_own_start() {
    let r = Rig::new("touch-mark").await;
    let env = r.env(false);
    let ws = checkout("touch-mark");
    let mark = env.derived_data.join(crate::build::changed::STARTED);
    fs::write(&mark, b"").unwrap();
    set_modified(&mark, SystemTime::now() - HOUR);
    r.plan(&env, &["0 now done"]);
    let before = SystemTime::now();
    let res = run(Path::new(FAKE), &request_in(&r, &ws), &env, &r.cache, false)
        .await
        .unwrap();
    let after = SystemTime::now();
    assert!(res.ok);
    let at = modified(&mark);
    assert!(
        before <= at && at <= after,
        "{at:?} not in {before:?}..{after:?}"
    );
}

/// A start mark after now (a clock set back since) is no boundary: the database's time is, and a file restored since
/// the last build is still named; a question that cannot be answered leaves the mark as it was, so the next build asks
/// the same window again.
#[tokio::test]
async fn a_mark_in_the_future_is_no_boundary_and_a_failed_question_keeps_the_mark() {
    let r = Rig::new("touch-mark-edges").await;
    let env = r.env(false);
    let ws = checkout("touch-mark-edges");
    let mark = env.derived_data.join(crate::build::changed::STARTED);
    let (header, ended) = restored(&env, &ws.join("Kit.h"));
    fs::write(&mark, b"").unwrap();
    set_modified(&mark, SystemTime::now() + 24 * HOUR);
    r.plan(&env, &["0 now done"]);
    let res = run(Path::new(FAKE), &request_in(&r, &ws), &env, &r.cache, false)
        .await
        .unwrap();
    assert!(res.ok);
    assert!(modified(&header) > ended, "named despite the future mark");
    let db = env
        .derived_data
        .join("Build/Intermediates.noindex/XCBuildData/build.db");
    fs::write(&db, b"not a database").unwrap();
    let kept = SystemTime::now() - HOUR;
    set_modified(&mark, kept);
    r.plan(&env, &["0 now done"]);
    let res = run(Path::new(FAKE), &request_in(&r, &ws), &env, &r.cache, false)
        .await
        .unwrap();
    assert!(res.ok);
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(
        log.contains("were not asked whether one was restored"),
        "{log}"
    );
    assert_eq!(modified(&mark), kept);
}
