mod bounds;
mod cut;
mod drain;
mod faults;
mod init_script;
mod rig;

use super::gate::{
    BODY_WAIT, FIRST_HEAD_WAIT, FRAME_WAIT, HEAD_WAIT, MAX_IN_FLIGHT, MIN_CONNECTIONS, WRITE_WAIT,
};
use super::*;
use rig::{at, auth, request, Rig, KEY};
use std::fs;
use std::time::Duration;

#[tokio::test(flavor = "multi_thread")]
async fn a_put_is_a_hit_for_head_and_get_and_a_key_never_put_is_a_404() {
    let r = Rig::new("roundtrip").await;
    let path = at(KEY);
    assert_eq!(r.ask("GET", &path, b"").await.status, 404);
    let n = crate::store::CLONE_MIN + 1; // a blob a clone may serve, so the bytes path is the one checked off macOS too
    let artifact = vec![0x1f; n as usize];
    assert_eq!(r.ask("PUT", &path, &artifact).await.status, 201);
    let head = r.ask("HEAD", &path, b"").await;
    assert_eq!(
        (head.status, head.header("content-length")),
        (200, Some(n.to_string().as_str()))
    );
    let get = r.ask("GET", &path, b"").await;
    assert_eq!((get.status, get.body == artifact), (200, true));
    assert_eq!(get.header("content-type"), Some("application/octet-stream"));
    assert_eq!(
        r.ask("PUT", &path, &artifact).await.status,
        200,
        "the key held: first writer wins"
    );
    assert_eq!(
        r.tally().await,
        [2, 1, 2, 2 * n, n, 0, 0, 0],
        "a HEAD sends no bytes"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn gradles_recorded_requests_are_answered_on_one_connection() {
    let r = Rig::new("recorded").await;
    let fixture = include_str!("../../../testdata/gradle/requests.txt");
    let blocks: Vec<&str> = fixture.split("\n\n").skip(1).map(str::trim).collect();
    let (put, get) = (blocks[0], blocks[1]);
    let credential = String::from_utf8(wire::credential(rig::SECRET)).unwrap();
    let artifact: Vec<u8> = (0..181_486u32).map(|i| (i % 253) as u8).collect();
    let head = |block: &str, key: &str| {
        let h = block
            .replace("<key>", key)
            .replace("<length>", &artifact.len().to_string())
            .replace("<credential>", &credential);
        format!("{}\r\n\r\n", h.replace('\n', "\r\n")).into_bytes()
    };
    let mut c = r.conn().await;
    c.send(&[head(put, KEY), artifact.clone()].concat()).await;
    assert_eq!(c.reply(false).await.status, 201);
    c.send(&head(get, KEY)).await;
    let hit = c.reply(false).await;
    assert_eq!((hit.status, hit.body == artifact), (200, true));
    c.send(&head(get, "fedcba9876543210fedcba9876543210")).await;
    assert_eq!(c.reply(false).await.status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_different_artifact_is_dropped_and_the_first_stays() {
    let r = Rig::new("first-wins").await;
    let path = at(KEY);
    assert_eq!(r.ask("PUT", &path, b"first").await.status, 201);
    assert_eq!(r.ask("PUT", &path, b"second").await.status, 200);
    assert_eq!(r.ask("GET", &path, b"").await.body, b"first");
    assert_eq!(r.ask("PUT", &path, b"third").await.status, 200);
    let log = fs::read_to_string(r.root.join("cas.log")).unwrap();
    assert!(
        !log.contains("dropped"),
        "a Gradle drop is expected, so not logged: {log}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn each_refusal_reaches_no_store() {
    let r = Rig::new("refusals").await;
    let path = at(KEY);
    let wrong = format!(
        "Authorization: {}",
        String::from_utf8(wire::credential(b"guess")).unwrap()
    );
    for (headers, want) in [(vec![], 401), (vec![wrong], 401)] {
        let mut c = r.conn().await;
        c.send(&request("PUT", &path, b"x", &headers)).await;
        let reply = c.reply(false).await;
        assert_eq!(reply.status, want);
        assert_eq!(
            reply.header("www-authenticate"),
            Some("Basic realm=\"draftvm build cache\"")
        );
    }
    for bad in [
        "/cache/ABC",
        "/cache/abc",
        "/cache/../x",
        "/other/abc",
        "/cache/a/b/c/d",
        "/cache/_x/d/abc",
    ] {
        assert_eq!(r.ask("PUT", bad, b"x").await.status, 400, "{bad}");
    }
    let delete = r.ask("DELETE", &path, b"").await;
    assert_eq!(
        (delete.status, delete.header("allow")),
        (405, Some("GET, HEAD, PUT"))
    );
    assert_eq!(r.svc.store().index().keys.len(), 0, "nothing was stored");
    assert_eq!(r.tally().await, [0, 0, 0, 0, 0, 7, 0, 2], "two 401s apart");
}

/// A store that only Gradle uses still gets its status line, which follows the requests answered, not the RPCs alone.
#[tokio::test(flavor = "multi_thread")]
async fn gradle_traffic_alone_gets_a_status_line() {
    let r = Rig::new("status").await;
    assert_eq!(r.svc.log_status(0).await, 0, "nothing answered, no line");
    assert_eq!(r.ask("GET", &at(KEY), b"").await.status, 404);
    assert_eq!(r.svc.log_status(0).await, 1);
    let log = fs::read_to_string(r.root.join("cas.log")).unwrap();
    assert!(
        log.contains("cas: status ") && log.contains(" gradle_misses=1 "),
        "{log}"
    );
}

/// A request without the secret leaves the service's last request time alone, so it cannot hold off the reaper, which
/// waits for a quiet minute; one with it stamps the time.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_without_the_secret_leaves_the_reapers_quiet_time() {
    let r = Rig::new("quiet").await;
    r.svc.last_rpc_unix_ms.store(0, Relaxed);
    let mut c = r.conn().await;
    c.send(&request("GET", &at(KEY), b"", &[])).await;
    assert_eq!(c.reply(false).await.status, 401);
    assert_eq!(r.svc.last_rpc_unix_ms.load(Relaxed), 0);
    assert_eq!(r.ask("GET", &at(KEY), b"").await.status, 404);
    assert!(r.svc.last_rpc_unix_ms.load(Relaxed) > 0);
}

/// Gradle's docs name neither a `Content-Length` nor chunks: a chunked body is taken up to the bound, and one past it is
/// read to its end, answered 200 and stored nowhere.
#[tokio::test(flavor = "multi_thread")]
async fn a_chunked_body_is_taken_up_to_the_bound() {
    let r = Rig::with_max("chunked", 8).await;
    let chunked = |key: &str, chunks: &str| {
        format!("PUT {} HTTP/1.1\r\nHost: h\r\n{}\r\nTransfer-Encoding: chunked\r\n\r\n{chunks}0\r\n\r\n", at(key), auth())
    };
    let mut c = r.conn().await;
    c.send(chunked(KEY, "4\r\nabcd\r\n4\r\nefgh\r\n").as_bytes())
        .await;
    assert_eq!(c.reply(false).await.status, 201, "eight bytes, the bound");
    assert_eq!(r.ask("GET", &at(KEY), b"").await.body, b"abcdefgh");
    let mut c = r.conn().await;
    c.send(chunked("abc", "5\r\nabcde\r\n4\r\nfghi\r\n").as_bytes())
        .await;
    assert_eq!(
        c.reply(false).await.status,
        200,
        "nine bytes, read and dropped"
    );
    assert_eq!(r.ask("GET", &at("abc"), b"").await.status, 404);
    assert_eq!(r.tally().await, [1, 1, 1, 8, 8, 1, 0, 0]);
}

/// The connection bound held open, the next waits in the backlog, unanswered, until one closes: at 4, since the real 96
/// is pinned below and in the gate, and 96 connections are 192 files of this test's process, near the 256 of a
/// terminal's or ssh's caller (the four builds' test holds 80 at the real bound). Absence for 300 ms can only pass early
/// on a slow host, never fail.
#[tokio::test(flavor = "multi_thread")]
async fn a_connection_past_the_bound_waits_for_one_to_close() {
    let r = Rig::gated_fresh("connections", Gate::new(rig::SECRET, 4)).await;
    let mut held = Vec::new();
    for _ in 0..4 {
        let mut c = r.conn().await;
        c.send(&request("GET", &at(KEY), b"", &[auth()])).await;
        assert_eq!(
            c.reply(false).await.status,
            404,
            "served while under the bound"
        );
        held.push(c);
    }
    let mut next = r.conn().await;
    next.send(&request("GET", &at(KEY), b"", &[auth()])).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(300), next.reply(false))
            .await
            .is_err()
    );
    drop(held.pop());
    assert_eq!(next.reply(false).await.status, 404);
}

/// A body cut short (the client gone before its `Content-Length`) lands nothing, and is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_body_cut_short_lands_nothing() {
    let r = Rig::new("cut").await;
    let mut c = r.conn().await;
    let head = format!(
        "PUT {} HTTP/1.1\r\nHost: h\r\n{}\r\nContent-Length: 10\r\n\r\nabcde",
        at(KEY),
        auth()
    );
    c.send(head.as_bytes()).await;
    c.shut_write().await;
    let status = c.reply_or_close().await;
    assert!(status.is_none_or(|s| s == 400), "{status:?}");
    assert_eq!(r.svc.store().index().keys.len(), 0, "nothing landed");
    assert_eq!(r.ask("GET", &at(KEY), b"").await.status, 404);
}

/// Past `MAX_ENTRY`, at the real bound, an artifact is read to its end and kept nowhere, answered 200, logged with
/// its key and size: a 413 would turn Gradle's remote cache off for the rest of the build. The same with `Expect:
/// 100-continue`, which gets its 100 first.
#[tokio::test(flavor = "multi_thread")]
async fn an_artifact_past_the_bound_is_read_answered_200_and_not_stored() {
    let r = Rig::new("too-large").await;
    let head = |expect: &str| {
        format!(
            "PUT {} HTTP/1.1\r\nHost: h\r\n{}\r\nContent-Length: {}\r\n{expect}\r\n",
            at(KEY),
            auth(),
            MAX_ENTRY + 1
        )
    };
    let mut c = r.conn().await;
    c.send(head("").as_bytes()).await;
    let chunk = vec![0u8; 1 << 20];
    for _ in 0..(MAX_ENTRY >> 20) {
        c.send(&chunk).await;
    }
    c.send(&[0]).await;
    assert_eq!(c.reply(false).await.status, 200);
    let small = Rig::with_max("too-large-expect", 8).await;
    let mut c = small.conn().await;
    c.send(
        head("Expect: 100-continue\r\n")
            .replace(&(MAX_ENTRY + 1).to_string(), "9")
            .as_bytes(),
    )
    .await;
    assert_eq!(c.reply(false).await.status, 100);
    c.send(b"123456789").await;
    assert_eq!(c.reply(false).await.status, 200);
    for rig in [&r, &small] {
        assert_eq!(
            rig.ask("GET", &at(KEY), b"").await.status,
            404,
            "stored nowhere"
        );
        assert_eq!(
            (rig.tally().await[2], rig.tally().await[5]),
            (0, 1),
            "no put, one refusal"
        );
        let log = fs::read_to_string(rig.root.join("cas.log")).unwrap();
        assert!(
            log.contains(&format!("for key gradle/{KEY} is past")),
            "{log}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rotten_artifact_is_a_miss_and_is_deleted_with_its_key() {
    let r = Rig::new("rot").await;
    let path = at(KEY);
    assert_eq!(r.ask("PUT", &path, b"good bytes").await.status, 201);
    let blobs = r.svc.store().dir().join("blobs");
    let blob = fs::read_dir(&blobs)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let root = r.root.clone();
    drop(r);
    fs::write(&blob, b"rotten byt").unwrap();
    let r = Rig::over(root).await;
    assert_eq!(r.ask("GET", &path, b"").await.status, 404);
    // The finisher deletes the blob and keys, writes `dropped` lines, then increments `bad_blobs`.
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    while blob.exists()
        || !r.svc.store().index().keys.is_empty()
        || r.svc.snapshot().await.unwrap().bad_blobs == 0
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the bad blob was not deleted and counted"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(r.svc.snapshot().await.unwrap().bad_blobs, 1);
    assert_eq!(
        r.ask("PUT", &path, b"good bytes").await.status,
        201,
        "the key is free to put again"
    );
}

#[test]
fn the_fuzz_entry_takes_what_the_front_end_takes() {
    assert!(fuzz_gradle(
        &[[0].as_slice(), format!("/cache/a/b/{KEY}").as_bytes()].concat()
    ));
    assert!(!fuzz_gradle(b"\x00/cache/../x"));
    assert!(fuzz_gradle(
        &[[1].as_slice(), &wire::value(&[9; 32])].concat()
    ));
    assert!(!fuzz_gradle(b"\x01not a value") && !fuzz_gradle(b""));
}
