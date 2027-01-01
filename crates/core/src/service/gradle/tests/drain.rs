//! A `cas` stop mid-build drains Gradle's requests: the listener closes, an idle kept-alive connection closes at
//! once, as does one that has sent nothing, and a request held in the store across the stop is answered 2xx; one
//! still held past the drain is cut, its save landing whole, and the serve returns. Each wait is on a condition,
//! bounded only so a hang fails, but for one look that the serve still drains.

use super::rig::{at, auth, request, Rig, KEY, SECRET};
use super::*;
use crate::store::{pause, tests_races::hold};
use std::time::Instant;
use tokio::net::TcpStream;

/// Waits up to 10 s for `done`, failing with `what`.
async fn until(what: &str, done: impl AsyncFn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done().await {
        assert!(Instant::now() < deadline, "not within 10 s: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_held_across_a_stop_is_answered_and_the_listener_closes() {
    let mut r = Rig::draining("drain", Duration::from_secs(60)).await;
    let mut idle = r.conn().await;
    idle.send(&request("GET", &at("abc"), b"", &[auth()])).await;
    assert_eq!(idle.reply(false).await.status, 404, "kept alive, now idle");
    let (reached, go) = hold(r.svc.store(), pause::PUT_NEW);
    let mut putting = r.conn().await;
    putting
        .send(&request("PUT", &at(KEY), b"an artifact", &[auth()]))
        .await;
    tokio::task::spawn_blocking(move || reached.wait())
        .await
        .unwrap();
    r.stop();
    // Closed by the stop, not by the drain's end: the PUT is still held, and its answer comes after this.
    let closed = tokio::time::timeout(Duration::from_secs(10), idle.reply_or_close()).await;
    assert_eq!(closed.ok(), Some(None), "the idle connection stayed open");
    // The listener is closed, so a connect is refused, within 100 tries 100 ms apart, which a listen backlog of 1024
    // never fills: a listener left open would take each into its backlog until the 60 s drain ends. Tried for up to 10 s, since a child another test forks holds a copy of the
    // listening socket until its exec, and the socket closes only with the last copy (in the whole suite at load 9,
    // 20 tries 10 ms apart failed once in four runs).
    // A connect the closing listener had queued is reset instead, and says nothing of the next.
    let mut last = None;
    for _ in 0..100 {
        last = TcpStream::connect(r.addr).await.err().map(|e| e.kind());
        if last == Some(std::io::ErrorKind::ConnectionRefused) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(last, Some(std::io::ErrorKind::ConnectionRefused));
    // Absence for 300 ms can only pass early on a slow host, never fail: the drain is 60 s.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !r.task.is_finished(),
        "the serve returned with a request held"
    );
    go.send(()).unwrap();
    assert_eq!(putting.reply(false).await.status, 201);
    let served = tokio::time::timeout(Duration::from_secs(10), &mut r.task).await;
    assert!(
        served.is_ok(),
        "the serve waited out the drain, past its last request"
    );
    let found = r
        .svc
        .store()
        .get_value_checked(format!("{}{KEY}", wire::KEY_PREFIX).as_bytes());
    assert!(found.unwrap().found.is_some(), "the PUT landed");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_held_past_the_drain_is_cut_and_its_save_lands_whole() {
    let mut r = Rig::draining("drain-past", Duration::from_millis(200)).await;
    let (reached, go) = hold(r.svc.store(), pause::PUT_NEW);
    let mut putting = r.conn().await;
    putting
        .send(&request("PUT", &at(KEY), b"an artifact", &[auth()]))
        .await;
    tokio::task::spawn_blocking(move || reached.wait())
        .await
        .unwrap();
    r.stop();
    let served = tokio::time::timeout(Duration::from_secs(10), &mut r.task).await;
    assert!(served.is_ok(), "the serve waited past its drain");
    let cut = tokio::time::timeout(Duration::from_secs(10), putting.reply_or_close()).await;
    assert_eq!(cut.ok(), Some(None), "cut, with no answer");
    let log = std::fs::read_to_string(r.root.join("cas.log")).unwrap();
    assert!(
        log.contains("Gradle's requests still open after the drain"),
        "{log}"
    );
    go.send(()).unwrap();
    let key = format!("{}{KEY}", wire::KEY_PREFIX);
    let svc = r.svc.clone();
    until("the cut request's save never landed", async || {
        svc.store()
            .get_value_checked(key.as_bytes())
            .unwrap()
            .found
            .is_some()
    })
    .await;
}

/// A connection that has sent nothing when the stop comes closes at once, not at its first head's wait, so a client
/// that connected and never wrote never holds the drain open. The gate's first-head wait is 10 minutes here and the
/// drain 60 s, so only the stop's close ends it within 10 s.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_connection_closes_at_the_stop() {
    let gate = Gate {
        first_head_wait: Duration::from_secs(600),
        ..Gate::new(SECRET, MIN_CONNECTIONS)
    };
    let mut r = Rig::gated_draining("drain-silent", gate, Duration::from_secs(60)).await;
    let mut silent = r.conn().await;
    // Accepted before the stop, by the service's count of open connections (the one `cas-stats` prints): one still in
    // the listener's queue is reset by the close instead, which would pass without the stop's branch.
    until("the silent connection was accepted", async || {
        r.svc.gradle.open.load(std::sync::atomic::Ordering::Relaxed) == 1
    })
    .await;
    r.stop();
    let closed = tokio::time::timeout(Duration::from_secs(10), silent.reply_or_close()).await;
    assert_eq!(closed.ok(), Some(None), "the silent connection stayed open");
    let served = tokio::time::timeout(Duration::from_secs(10), &mut r.task).await;
    assert!(served.is_ok(), "the serve waited on a silent connection");
}
