//! The front end's two bounds: connections open, which idle kept-alive ones fill, and artifacts in flight, which
//! bound the bytes in memory; a peer without the secret reaches neither for long.

use super::cut::{cut_line, written};
use super::rig::{at, auth, request, until, Rig, KEY, SECRET};
use super::*;
use tokio::time::timeout;

/// Each wait for an answer: 10 s, against the 30 s `HEAD_WAIT` after which a connection past a bound would first get
/// a place (an idle one closed), so only an answer at once passes.
const ANSWER_WAIT: Duration = Duration::from_secs(10);

/// Four of Gradle 9.7.1's builds, each at its client's 20 kept-alive connections a route: 80, past the 64 artifacts in
/// flight. Every connection is answered at once, and all 80 stay open and are answered again.
#[tokio::test(flavor = "multi_thread")]
async fn four_builds_at_gradles_twenty_connections_each_are_answered_and_stay_open() {
    let r = Rig::gated_fresh("four-builds", Gate::new(SECRET, MIN_CONNECTIONS)).await;
    let mut builds = Vec::new();
    for _ in 0..4 {
        let mut build = Vec::new();
        for _ in 0..20 {
            build.push(r.conn().await);
        }
        builds.push(build);
    }
    for round in 0..2 {
        for (b, build) in builds.iter_mut().enumerate() {
            for (i, c) in build.iter_mut().enumerate() {
                c.send(&request("GET", &at(KEY), b"", &[auth()])).await;
                let status = timeout(ANSWER_WAIT, c.reply(false)).await.map(|r| r.status);
                assert_eq!(
                    status.ok(),
                    Some(404),
                    "build {b}, connection {i}, round {round}"
                );
            }
        }
    }
    assert_eq!(
        r.gate.connections.available_permits(),
        96 - 80 - 1,
        "80 open, and the accept loop's own"
    );
}

/// A local process without the secret: a connection that sends a request gets its 401 and is closed, and ones that
/// send nothing, more than the artifacts in flight, hold none of their places; an authorized PUT lands meanwhile.
/// `HEAD_WAIT` and `FIRST_HEAD_WAIT` are 10 minutes here, so only the 401's close ends a connection within
/// `ANSWER_WAIT`.
#[tokio::test(flavor = "multi_thread")]
async fn a_flood_without_the_secret_holds_no_artifact_and_a_put_lands() {
    let gate = Gate {
        first_head_wait: Duration::from_secs(600),
        ..Gate::with_waits(SECRET, Duration::from_secs(600), BODY_WAIT, WRITE_WAIT)
    };
    let r = Rig::gated_fresh("flood", gate).await;
    let mut silent = Vec::new();
    for _ in 0..MAX_IN_FLIGHT + 8 {
        silent.push(r.conn().await);
    }
    until("every silent connection was accepted", || {
        r.gate.connections.available_permits() == MIN_CONNECTIONS - (MAX_IN_FLIGHT + 8) - 1
    })
    .await;
    for _ in 0..16 {
        let mut c = r.conn().await;
        c.send(&request("PUT", &at(KEY), b"guess", &[])).await;
        let status = timeout(ANSWER_WAIT, c.reply(false)).await.map(|r| r.status);
        assert_eq!(status.ok(), Some(401));
        let closed = timeout(ANSWER_WAIT, c.reply_or_close()).await;
        assert_eq!(closed.ok(), Some(None), "closed after its 401");
    }
    assert_eq!(
        r.gate.artifacts.available_permits(),
        MAX_IN_FLIGHT,
        "no artifact's place is held by a peer without the secret"
    );
    let put = timeout(ANSWER_WAIT, r.ask("PUT", &at(KEY), b"artifact")).await;
    assert_eq!(put.map(|r| r.status).ok(), Some(201));
    assert_eq!(r.ask("GET", &at(KEY), b"").await.body, b"artifact");
    drop(silent);
}

/// A hit's permit stays with its bytes until they are written: held once the client has its answer's head and has read
/// none of the body (64 MiB, past what both sockets' buffers hold, so the bytes cannot all be written yet), and given
/// back once it has read them all.
#[tokio::test(flavor = "multi_thread")]
async fn a_hits_permit_is_held_until_its_answer_is_written() {
    let r = Rig::new("held-get").await;
    let artifact: Vec<u8> = (0..64u32 << 20).map(|i| (i % 251) as u8).collect();
    assert_eq!(r.ask("PUT", &at(KEY), &artifact).await.status, 201);
    let free = || r.gate.artifacts.available_permits();
    assert_eq!(free(), MAX_IN_FLIGHT, "the PUT's came back with its answer");
    let mut c = r.conn().await;
    c.send(&request("GET", &at(KEY), b"", &[auth()])).await;
    let head = c.reply(true).await;
    assert_eq!(
        (head.status, free()),
        (200, MAX_IN_FLIGHT - 1),
        "the lookup has ended, and the answer's bytes hold its permit"
    );
    assert!(c.take(artifact.len()).await == artifact);
    until("the permit came back once its bytes were written", || {
        free() == MAX_IN_FLIGHT
    })
    .await;
}

/// The wait for an artifact's place fails only on a closed semaphore, which the gate never closes: its one path is a
/// 500, as a store failure's.
#[tokio::test(flavor = "multi_thread")]
async fn a_closed_artifact_bound_is_a_500() {
    let r = Rig::new("closed-bound").await;
    r.gate.artifacts.close();
    assert_eq!(r.ask("GET", &at(KEY), b"").await.status, 500);
    assert_eq!(r.tally().await, [0, 0, 0, 0, 0, 0, 1, 0], "counted failed");
}

/// A client that GETs an artifact and reads no more than its head is let go after the write wait (200 ms here, the real
/// one pinned in `faults`): its artifact's place and its connection's come back, the connection closes before the
/// body's end, and the cut answer is one line with its key and at least the bytes the client got.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_stops_reading_is_let_go_and_its_permit_comes_back() {
    let gate = Gate::with_waits(SECRET, HEAD_WAIT, BODY_WAIT, Duration::from_millis(200));
    let r = Rig::gated_fresh("stops-reading", gate).await;
    let artifact = vec![0x1f; 64 << 20];
    assert_eq!(r.ask("PUT", &at(KEY), &artifact).await.status, 201);
    let mut c = r.conn().await;
    c.send(&request("GET", &at(KEY), b"", &[auth()])).await;
    assert_eq!(
        c.reply(true).await.status,
        200,
        "its head, then nothing read"
    );
    until("the stalled answer's places came back", || {
        r.gate.artifacts.available_permits() == MAX_IN_FLIGHT
            && r.gate.connections.available_permits() == MIN_CONNECTIONS - 1
    })
    .await;
    let read = timeout(ANSWER_WAIT, c.read_to_end()).await;
    let n = read.expect("the server closed the connection");
    assert!(
        n < artifact.len(),
        "closed before the body's end: {n} bytes"
    );
    let line = cut_line(&r).await;
    assert!(
        line.ends_with(": the client read nothing for the write wait"),
        "{line}"
    );
    let sent = written(&line);
    assert!(
        (n..artifact.len()).contains(&sent),
        "{sent} bytes written, {n} read: {line}"
    );
}

/// A PUT takes its artifact permit before its body is read: with all `MAX_IN_FLIGHT` taken, its `Expect: 100-continue`
/// gets no `100 Continue`, which hyper sends when the body is first read, until one is free; then it lands. Absence for 300 ms can only pass early on a slow host.
#[tokio::test(flavor = "multi_thread")]
async fn a_put_waits_for_an_artifact_permit_before_its_body_is_read() {
    let r = Rig::new("permit-before-body").await;
    let all = r
        .gate
        .artifacts
        .clone()
        .acquire_many_owned(MAX_IN_FLIGHT as u32)
        .await
        .unwrap();
    let body = b"an artifact";
    let put = request(
        "PUT",
        &at(KEY),
        body,
        &[auth(), "Expect: 100-continue".into()],
    );
    let mut c = r.conn().await;
    c.send(&put[..put.len() - body.len()]).await;
    let early = timeout(Duration::from_millis(300), c.reply(false)).await;
    assert!(early.is_err(), "answered with no permit free: {early:?}");
    // A refusal takes no artifact's place, so it is answered at once with all of them taken.
    for (path, headers, want) in [
        (at(KEY), vec![], 401),
        ("/cache/ABC".to_string(), vec![auth()], 400),
    ] {
        let mut refused = r.conn().await;
        refused.send(&request("GET", &path, b"", &headers)).await;
        let status = timeout(ANSWER_WAIT, refused.reply(false)).await;
        assert_eq!(status.map(|r| r.status).ok(), Some(want), "{path}");
    }
    drop(all);
    let go_on = timeout(ANSWER_WAIT, c.reply(false)).await.unwrap();
    assert_eq!(go_on.status, 100);
    c.send(body).await;
    assert_eq!(
        timeout(ANSWER_WAIT, c.reply(false)).await.unwrap().status,
        201
    );
}

/// `cas-stats`' two gauges: the connections open, each from its accept until it is joined at its end, so a
/// serve that never joins an ended connection fails it, and the artifacts in flight, a PUT's from
/// before its body is read until its answer; both 0 once a stop has drained.
#[tokio::test(flavor = "multi_thread")]
async fn the_gauges_follow_the_connections_open_and_the_artifacts_in_flight() {
    async fn reach(r: &Rig, want: (u64, u64)) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let s = r.svc.snapshot().await.unwrap();
            let got = (s.gradle_connections_open, s.gradle_artifacts_in_flight);
            if got == want {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "gauges {got:?}, not {want:?}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    let mut r = Rig::new("gauges").await;
    reach(&r, (0, 0)).await;
    // Kept alive after an answer, under `HEAD_WAIT`, not silent from its start, which `FIRST_HEAD_WAIT` would close.
    let mut idle = r.conn().await;
    idle.send(&request("GET", &at("abc"), b"", &[auth()])).await;
    assert_eq!(idle.reply(false).await.status, 404);
    let mut putting = r.conn().await;
    reach(&r, (2, 0)).await;
    // Past a HEAD's head, so a HEAD read as sending its body would read as cut.
    let body = vec![7u8; 4096];
    let put = request("PUT", &at(KEY), &body, &[auth()]);
    putting.send(&put[..put.len() - 4]).await;
    reach(&r, (2, 1)).await;
    putting.send(&put[put.len() - 4..]).await;
    assert_eq!(
        timeout(ANSWER_WAIT, putting.reply(false))
            .await
            .unwrap()
            .status,
        201
    );
    putting
        .send(&request("HEAD", &at(KEY), b"", &[auth()]))
        .await;
    assert_eq!(
        putting.reply(true).await.status,
        200,
        "a HEAD, its last answer"
    );
    reach(&r, (2, 0)).await;
    drop(idle);
    reach(&r, (1, 0)).await;
    r.stop();
    assert!(
        timeout(ANSWER_WAIT, &mut r.task).await.is_ok(),
        "the serve never drained"
    );
    reach(&r, (0, 0)).await;
    let log = fs::read_to_string(r.root.join("cas.log")).unwrap();
    assert!(
        !log.contains("was cut"),
        "a whole answer, a HEAD's too, read as cut: {log}"
    );
}

/// A connection that sends nothing gives its place under the bound back at `FIRST_HEAD_WAIT` (200 ms here), not at
/// `HEAD_WAIT` (10 minutes here), so a process that only connects holds the bound for no longer than that.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_connection_gives_its_place_back_at_the_first_head_wait() {
    let gate = Gate {
        first_head_wait: Duration::from_millis(200),
        ..Gate::with_waits(SECRET, Duration::from_secs(600), BODY_WAIT, WRITE_WAIT)
    };
    let r = Rig::gated_fresh("first-head", gate).await;
    let mut silent = r.conn().await;
    let closed = timeout(ANSWER_WAIT, silent.reply_or_close()).await;
    assert_eq!(closed.ok(), Some(None), "closed with no answer");
    until("the silent connection's place came back", || {
        r.gate.connections.available_permits() == MIN_CONNECTIONS - 1
    })
    .await;
}

/// A kept-alive connection's next head has `HEAD_WAIT`, not the first head's wait: idle past `FIRST_HEAD_WAIT`
/// (200 ms here) after an answer, it is answered again.
#[tokio::test(flavor = "multi_thread")]
async fn a_kept_alive_connections_next_head_has_the_head_wait() {
    let gate = Gate {
        first_head_wait: Duration::from_millis(200),
        ..Gate::new(SECRET, MIN_CONNECTIONS)
    };
    let r = Rig::gated_fresh("next-head", gate).await;
    let mut c = r.conn().await;
    for round in 0..2 {
        c.send(&request("GET", &at(KEY), b"", &[auth()])).await;
        let status = timeout(ANSWER_WAIT, c.reply(false)).await.map(|r| r.status);
        assert_eq!(status.ok(), Some(404), "round {round}");
        tokio::time::sleep(Duration::from_millis(600)).await;
    }
}

/// A PUT whose body stops arriving after 1 MiB, its connection left open as a reset macOS's loopback never told leaves
/// it, gives its artifact's place back at `FRAME_WAIT` (200 ms here), not at `BODY_WAIT` (10 minutes here): answered
/// 400, nothing landed.
#[tokio::test(flavor = "multi_thread")]
async fn a_body_that_stops_gives_its_place_back_at_the_frame_wait() {
    let gate = Gate {
        frame_wait: Duration::from_millis(200),
        ..Gate::with_waits(SECRET, HEAD_WAIT, Duration::from_secs(600), WRITE_WAIT)
    };
    let r = Rig::gated_fresh("frame-wait", gate).await;
    let mut c = r.conn().await;
    let head = format!(
        "PUT {} HTTP/1.1\r\nHost: h\r\n{}\r\nContent-Length: {}\r\n\r\n",
        at(KEY),
        auth(),
        2 << 20
    );
    c.send(head.as_bytes()).await;
    c.send(&vec![7u8; 1 << 20]).await;
    let status = timeout(ANSWER_WAIT, c.reply_or_close()).await;
    assert_eq!(status.ok(), Some(Some(400)), "answered as cut short");
    until("the stalled body's place came back", || {
        r.gate.artifacts.available_permits() == MAX_IN_FLIGHT
    })
    .await;
    assert_eq!(
        r.ask("GET", &at(KEY), b"").await.status,
        404,
        "nothing landed"
    );
}
