use super::rig::{at, Rig, KEY};
use super::*;
use crate::store::{pause, Fault};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::mpsc::channel;

fn log(r: &Rig) -> String {
    fs::read_to_string(r.root.join("cas.log")).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_body_of_exactly_the_bound_by_its_length_lands_and_one_byte_more_does_not() {
    let r = Rig::with_max("exact", 8).await;
    assert_eq!(r.ask("PUT", &at(KEY), b"12345678").await.status, 201);
    assert_eq!(r.ask("GET", &at(KEY), b"").await.body, b"12345678");
    assert_eq!(r.ask("PUT", &at("abc"), b"123456789").await.status, 200);
    assert_eq!(r.ask("GET", &at("abc"), b"").await.status, 404);
}

/// Every shape of an empty body: by length, with none, by chunks and by chunks with a trailer.
#[tokio::test(flavor = "multi_thread")]
async fn an_empty_body_is_stored_nowhere_so_the_real_artifact_still_lands() {
    let r = Rig::new("empty").await;
    let shapes = [
        ("a1", "Content-Length: 0\r\n", ""),
        ("a2", "", ""),
        ("a3", "Transfer-Encoding: chunked\r\n", "0\r\n\r\n"),
        (
            "a4",
            "Transfer-Encoding: chunked\r\n",
            "0\r\nX-T: 1\r\n\r\n",
        ),
    ];
    for (key, framing, body) in shapes {
        let mut c = r.conn().await;
        let head = format!(
            "PUT {} HTTP/1.1\r\nHost: h\r\n{}\r\n{framing}\r\n{body}",
            at(key),
            super::rig::auth()
        );
        c.send(head.as_bytes()).await;
        assert_eq!(c.reply(false).await.status, 200, "{key}");
        assert_eq!(r.ask("GET", &at(key), b"").await.status, 404, "{key}");
        assert_eq!(r.ask("PUT", &at(key), b"real").await.status, 201, "{key}");
    }
    assert!(
        log(&r).contains("an empty artifact for key gradle/"),
        "{}",
        log(&r)
    );
    assert_eq!(
        r.tally().await,
        [0, 4, 4, 16, 0, 4, 0, 0],
        "4 misses, 4 real puts of 4 bytes, 4 refusals"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_the_store_fails_is_a_500_that_lands_nothing_and_the_next_put_lands() {
    let r = Rig::new("put-fails").await;
    r.svc.store().fail_next_write(Fault::NoSpace { after: 3 });
    assert_eq!(r.ask("PUT", &at(KEY), b"abcdefgh").await.status, 500);
    assert_eq!(r.ask("GET", &at(KEY), b"").await.status, 404);
    assert!(
        log(&r).contains("gradle: a PUT answered an error"),
        "{}",
        log(&r)
    );
    assert_eq!(r.ask("PUT", &at(KEY), b"abcdefgh").await.status, 201);
    assert_eq!(
        r.tally().await,
        [0, 1, 1, 8, 0, 0, 1, 0],
        "a miss, the put after, and the 500 counted failed"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_value_the_store_cannot_read_is_a_500_logged_never_a_miss() {
    let r = Rig::new("get-fails").await;
    assert_eq!(r.ask("PUT", &at(KEY), b"abcdefgh").await.status, 201);
    let keys = r.svc.store().dir().join(crate::store::KEYS);
    let value = walk(&keys).pop().expect("a value file");
    fs::set_permissions(&value, fs::Permissions::from_mode(0o000)).unwrap();
    let status = r.ask("GET", &at(KEY), b"").await.status;
    fs::set_permissions(&value, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(status, 500);
    assert!(
        log(&r).contains("gradle: a GET answered an error"),
        "{}",
        log(&r)
    );
    assert_eq!(r.tally().await, [0, 0, 1, 8, 0, 0, 1, 0], "never a miss");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_whose_blob_is_gone_misses_and_says_so() {
    let r = Rig::new("blob-gone").await;
    assert_eq!(r.ask("PUT", &at(KEY), b"abcdefgh").await.status, 201);
    for blob in walk(&r.svc.store().dir().join(crate::store::BLOBS)) {
        fs::remove_file(blob).unwrap();
    }
    assert_eq!(r.ask("GET", &at(KEY), b"").await.status, 404);
    assert!(
        log(&r).contains("the store does not hold; answered a miss"),
        "{}",
        log(&r)
    );
}

/// A client that closes while its save runs frees its artifact permit only when the save ends, so `MAX_IN_FLIGHT` times
/// `MAX_ENTRY` bounds the bytes held, and the save still counts; with the value's write failing, it still logs.
/// Absence for 300 ms can only pass early on a slow host, never fail.
#[tokio::test(flavor = "multi_thread")]
async fn a_save_its_client_left_keeps_its_artifact_permit_until_it_ends() {
    for fails in [false, true] {
        save_its_client_left(fails).await;
    }
}

async fn save_its_client_left(fails: bool) {
    let r = Rig::new(if fails { "permit-fails" } else { "permit" }).await;
    let free = || r.gate.artifacts.available_permits();
    let (reached, heard) = channel();
    let (go, wait) = channel::<()>();
    r.svc.store().plant_pause(
        pause::SAVE_LANDED,
        Box::new(move || {
            let _ = reached.send(());
            let _ = wait.recv();
        }),
    );
    let mut c = r.conn().await;
    c.send(&super::rig::request(
        "PUT",
        &at(KEY),
        b"abcdefgh",
        &[super::rig::auth()],
    ))
    .await;
    tokio::task::spawn_blocking(move || heard.recv_timeout(Duration::from_secs(10)).unwrap())
        .await
        .unwrap();
    if fails {
        r.svc.store().fail_next_write(Fault::NoSpace { after: 0 });
    }
    drop(c);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(free(), MAX_IN_FLIGHT - 1, "the save's");
    go.send(()).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while free() != MAX_IN_FLIGHT {
        assert!(
            std::time::Instant::now() < deadline,
            "the permit was never given back"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    if fails {
        assert!(
            log(&r).contains("gradle: a PUT answered an error"),
            "{}",
            log(&r)
        );
        assert_eq!(r.ask("GET", &at(KEY), b"").await.status, 404);
        assert_eq!(r.tally().await[2..4], [0, 0], "a failed save is no put");
    } else {
        assert_eq!(
            r.tally().await[2..4],
            [1, 8],
            "counted, though no one heard its answer"
        );
        assert_eq!(r.ask("GET", &at(KEY), b"").await.body, b"abcdefgh");
    }
}

/// Store work that panics answers 500 and leaves its line, as one that errs does.
#[tokio::test(flavor = "multi_thread")]
async fn a_save_that_panics_is_a_500_with_its_line() {
    let r = Rig::new("panic").await;
    let n = 7;
    // A formatted panic, as an `expect` or an index past the end carries: its payload is a `String`.
    r.svc
        .store()
        .plant_pause(pause::SAVE_LANDED, Box::new(move || panic!("planted {n}")));
    assert_eq!(r.ask("PUT", &at(KEY), b"abcdefgh").await.status, 500);
    assert_eq!(r.tally().await, [0, 0, 0, 0, 0, 0, 1, 0]);
    assert!(
        log(&r).contains("gradle: a PUT answered an error: it panicked: planted 7"),
        "{}",
        log(&r)
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while r.gate.artifacts.available_permits() != MAX_IN_FLIGHT {
        assert!(
            std::time::Instant::now() < deadline,
            "the panicked save's permit came back"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

/// A GET whose client closes while the store reads keeps its artifact permit until the read ends, as a save does.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_its_client_left_keeps_its_artifact_permit_until_it_ends() {
    let r = Rig::new("get-permit").await;
    assert_eq!(r.ask("PUT", &at(KEY), b"abcdefgh").await.status, 201);
    let free = || r.gate.artifacts.available_permits();
    let (reached, heard) = channel();
    let (go, wait) = channel::<()>();
    r.svc.store().plant_pause(
        pause::LOAD_CHECKED,
        Box::new(move || {
            let _ = reached.send(());
            let _ = wait.recv();
        }),
    );
    let mut c = r.conn().await;
    c.send(&super::rig::request(
        "GET",
        &at(KEY),
        b"",
        &[super::rig::auth()],
    ))
    .await;
    tokio::task::spawn_blocking(move || heard.recv_timeout(Duration::from_secs(10)).unwrap())
        .await
        .unwrap();
    drop(c);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(free(), MAX_IN_FLIGHT - 1, "the read's");
    go.send(()).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while free() != MAX_IN_FLIGHT {
        assert!(
            std::time::Instant::now() < deadline,
            "the permit was never given back"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The two waits, held past on short values (the real ones are pinned below): a head that stops is closed, and a body
/// that stops is a 400 that lands nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_past_either_wait_is_let_go() {
    let short_head = Gate::with_waits(
        super::rig::SECRET,
        Duration::from_millis(200),
        BODY_WAIT,
        WRITE_WAIT,
    );
    let r = Rig::gated_fresh("head-wait", short_head).await;
    let mut silent = r.conn().await;
    silent
        .send(format!("GET {} HTTP/1.1\r\n", at(KEY)).as_bytes())
        .await;
    let closed = tokio::time::timeout(Duration::from_secs(10), silent.reply_or_close()).await;
    assert_eq!(closed.ok(), Some(None), "closed with no answer");
    let short_body = Gate::with_waits(
        super::rig::SECRET,
        HEAD_WAIT,
        Duration::from_millis(200),
        WRITE_WAIT,
    );
    let r = Rig::gated_fresh("body-wait", short_body).await;
    let mut stalled = r.conn().await;
    let head = format!(
        "PUT {} HTTP/1.1\r\nHost: h\r\n{}\r\nContent-Length: 10\r\n\r\nabcde",
        at(KEY),
        super::rig::auth()
    );
    stalled.send(head.as_bytes()).await;
    let status = tokio::time::timeout(Duration::from_secs(10), stalled.reply_or_close()).await;
    assert_eq!(status.ok(), Some(Some(400)));
    assert_eq!(
        r.ask("GET", &at(KEY), b"").await.status,
        404,
        "nothing landed"
    );
}

#[test]
fn the_bounds_are_the_ones_the_docs_and_the_pack_import_name() {
    assert_eq!(HEAD_WAIT, Duration::from_secs(30));
    assert_eq!(FIRST_HEAD_WAIT, Duration::from_secs(5));
    assert_eq!(BODY_WAIT, Duration::from_secs(120));
    assert_eq!(FRAME_WAIT, Duration::from_secs(10));
    assert_eq!(WRITE_WAIT, Duration::from_secs(30));
    assert_eq!(MAX_IN_FLIGHT, 64);
    assert_eq!(MAX_ENTRY, 256 << 20);
}

/// The connection bound is what the soft open-file limit leaves beside the store's 128 and the process's 20, from 96 to
/// 1024: launchd's 256 where `cas`'s raise failed, systemd's 1024, the raise's 4096, and each edge.
#[test]
fn the_connection_bound_is_what_the_open_file_limit_leaves() {
    for (soft, open) in [
        (256, 108),
        (1024, 876),
        (4096, 1024),
        (0, 96),
        (244, 96),
        (245, 97),
        (1171, 1023),
        (1172, 1024),
        (u64::MAX, 1024),
    ] {
        assert_eq!(connections_for(soft), open, "soft limit {soft}");
    }
}

/// A value under a Gradle key that `wire::value` did not write misses and says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_value_it_did_not_write_is_a_miss_and_a_line() {
    let r = Rig::new("foreign").await;
    let key = format!("{}{KEY}", wire::KEY_PREFIX);
    let foreign = crate::rpc::kv::Value {
        entries: [("x".into(), vec![1; 5])].into(),
    };
    let put = r
        .svc
        .store()
        .put_value(key.as_bytes(), &prost::Message::encode_to_vec(&foreign));
    assert_eq!(put.unwrap(), crate::store::Put::New);
    assert_eq!(r.ask("GET", &at(KEY), b"").await.status, 404);
    assert!(log(&r).contains("names no artifact"), "{}", log(&r));
}

/// A key whose blob went missing heals at its next PUT, which a Gradle build always sends with other bytes (an entry
/// is never the same bytes twice): the PUT replaces the value naming the gone blob, and the miss's line says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_whose_blob_is_gone_heals_at_its_next_put() {
    let r = Rig::new("blob-gone-heals").await;
    assert_eq!(r.ask("PUT", &at(KEY), b"abcdefgh").await.status, 201);
    for blob in walk(&r.svc.store().dir().join(crate::store::BLOBS)) {
        fs::remove_file(blob).unwrap();
    }
    assert_eq!(r.ask("GET", &at(KEY), b"").await.status, 404);
    assert!(
        log(&r).contains("and its next PUT replaces it"),
        "{}",
        log(&r)
    );
    assert_eq!(r.ask("PUT", &at(KEY), b"ijklmnop").await.status, 201);
    assert_eq!(r.ask("GET", &at(KEY), b"").await.body, b"ijklmnop");
}

/// A test's smaller artifact bound never passes the real one.
#[test]
fn a_gates_bound_never_passes_the_real_one() {
    assert_eq!(Gate::with_max(super::rig::SECRET, u64::MAX).max, MAX_ENTRY);
    assert_eq!(Gate::with_max(super::rig::SECRET, 8).max, 8);
    let real = Gate::new(super::rig::SECRET, 108);
    assert_eq!(
        (
            real.connections.available_permits(),
            real.artifacts.available_permits()
        ),
        (108, MAX_IN_FLIGHT),
        "the bound it is given, and the artifacts' own"
    );
    assert_eq!(
        (
            real.max,
            real.first_head_wait,
            real.head_wait,
            real.body_wait,
            real.frame_wait,
            real.write_wait
        ),
        (
            MAX_ENTRY,
            FIRST_HEAD_WAIT,
            HEAD_WAIT,
            BODY_WAIT,
            FRAME_WAIT,
            WRITE_WAIT
        )
    );
}
