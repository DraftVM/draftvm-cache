//! The service through its socket: per-uid counts, `Save` by `file_path`, the socket's binding, the health check, a
//! stop, and two sessions at once.

use super::{scratch, start, start_every, uid};
use crate::client::{connect, counts, stats};
use crate::rpc::cas::casdb_service_client::CasdbServiceClient;
use crate::rpc::cas::{cas_bytes, cas_save_response, CasBlob, CasBytes, CasSaveRequest};
use crate::rpc::kv::get_value_response::Outcome;
use crate::rpc::kv::key_value_db_client::KeyValueDbClient;
use crate::rpc::kv::{GetValueRequest, PutValueRequest, Value};
use crate::service::bind;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant};
use tonic::transport::Channel;

fn value(bytes: &[u8]) -> Value {
    Value {
        entries: BTreeMap::from([("value".to_string(), bytes.to_vec())]),
    }
}

fn save_req(contents: cas_bytes::Contents) -> CasSaveRequest {
    CasSaveRequest {
        data: Some(CasBlob {
            blob: Some(CasBytes {
                contents: Some(contents),
            }),
        }),
    }
}

/// `Save` through `c`: the id, or the error's description.
async fn save(
    c: &mut CasdbServiceClient<Channel>,
    contents: cas_bytes::Contents,
) -> Result<Vec<u8>, String> {
    match c
        .save(save_req(contents))
        .await
        .unwrap()
        .into_inner()
        .contents
    {
        Some(cas_save_response::Contents::CasId(id)) => Ok(id.id),
        Some(cas_save_response::Contents::Error(e)) => Err(e.description),
        None => Err("no contents".into()),
    }
}

#[tokio::test]
async fn counts_are_kept_per_peer_uid() {
    let s = start(&scratch("counts")).await;
    let ch = connect(&s.socket).await.unwrap();
    let (mut kv, mut cas) = (
        KeyValueDbClient::new(ch.clone()),
        CasdbServiceClient::new(ch),
    );
    let miss = kv
        .get_value(GetValueRequest { key: vec![1; 65] })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(miss.outcome(), Outcome::KeyNotFound);
    let v = value(&[5; 160]);
    kv.put_value(PutValueRequest {
        key: vec![1; 65],
        value: Some(v.clone()),
    })
    .await
    .unwrap();
    let hit = kv
        .get_value(GetValueRequest { key: vec![1; 65] })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(hit.outcome(), Outcome::Success);
    save(&mut cas, cas_bytes::Contents::Data(vec![7; 1000]))
        .await
        .unwrap();
    let mine = counts(&s.socket, uid()).await.unwrap();
    // A 160-byte entry named "value" encodes as 173 bytes, as the Python server logged (vsize 173, entry_sizes 160).
    assert_eq!(
        (
            mine.hits,
            mine.misses,
            mine.saves,
            mine.puts,
            mine.bytes_in,
            mine.bytes_out
        ),
        (1, 1, 1, 1, 173 + 1000, 173)
    );
    let other = counts(&s.socket, uid() + 1).await.unwrap();
    assert_eq!(
        (
            other.hits,
            other.misses,
            other.saves,
            other.puts,
            other.bytes_in
        ),
        (0, 0, 0, 0, 0)
    );
    assert_eq!(other.started_unix_ms, mine.started_unix_ms);
    assert!(mine.started_unix_ms > 1_700_000_000_000);
    s.stop().await;
}

#[tokio::test]
async fn a_file_path_is_read_only_below_the_plugin_root_and_only_when_the_caller_owns_it() {
    let root = scratch("filepath");
    let store = root.join("plugin/dv-p01/27B52/plugin");
    fs::create_dir_all(&store).unwrap();
    let s = start(&root).await;
    let mut cas = CasdbServiceClient::new(connect(&s.socket).await.unwrap());
    let blob = vec![0x5a; 70_000];
    let inside = store.join("temp-1-leaf.1.v1.lnk");
    fs::write(&inside, &blob).unwrap();
    let id = save(
        &mut cas,
        cas_bytes::Contents::FilePath(inside.display().to_string()),
    )
    .await;
    assert_eq!(id, Ok(Sha256::digest(&blob).to_vec()));
    assert!(
        fs::exists(&inside).unwrap(),
        "the service never moves the plugin's file"
    );

    let outside = root.join("secret");
    fs::write(&outside, b"not a blob").unwrap();
    let e = save(
        &mut cas,
        cas_bytes::Contents::FilePath(outside.display().to_string()),
    )
    .await
    .unwrap_err();
    assert!(e.contains("is outside"), "{e}");
    let link = store.join("temp-2-leaf.lnk");
    symlink(&outside, &link).unwrap();
    let e = save(
        &mut cas,
        cas_bytes::Contents::FilePath(link.display().to_string()),
    )
    .await
    .unwrap_err();
    assert!(
        e.contains("is outside"),
        "a symlink out of the store is resolved first: {e}"
    );

    let fifo = store.join("temp-3-fifo");
    let c = std::ffi::CString::new(fifo.display().to_string()).unwrap();
    // SAFETY: a valid C path string.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let t0 = Instant::now();
    let e = save(
        &mut cas,
        cas_bytes::Contents::FilePath(fifo.display().to_string()),
    )
    .await
    .unwrap_err();
    assert!(e.contains("not a regular file"), "{e}");
    assert!(
        t0.elapsed() < Duration::from_secs(2),
        "a FIFO never holds the read"
    );

    // A sparse file one byte over the bound: refused from its size, before a byte is read.
    let huge = store.join("temp-4-huge.lnk");
    fs::File::create(&huge)
        .unwrap()
        .set_len((1 << 30) + 1)
        .unwrap();
    let e = save(
        &mut cas,
        cas_bytes::Contents::FilePath(huge.display().to_string()),
    )
    .await
    .unwrap_err();
    assert!(e.ends_with("is over 1073741824 bytes"), "{e}");

    let e = save(
        &mut cas,
        cas_bytes::Contents::FilePath(store.join("absent").display().to_string()),
    )
    .await
    .unwrap_err();
    assert!(e.contains("resolve"), "{e}");
    let log = fs::read_to_string(&s.log).unwrap();
    assert_eq!(log.matches("Save answered an error").count(), 5, "{log}");
    s.stop().await;
}

#[tokio::test]
async fn bind_unlinks_a_stale_socket_and_refuses_a_live_one_or_a_file() {
    let d = scratch("bind");
    let path = d.join("s.sock");
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap()); // a crash's leftover: the file, no listener
    super::until_refused(&path).await;
    assert!(fs::exists(&path).unwrap());
    let live = bind(&path).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let e = bind(&path).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AddrInUse);
    drop(live);
    let file = d.join("plain");
    fs::write(&file, b"keep me").unwrap();
    assert_eq!(
        bind(&file).unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(&file).unwrap(), b"keep me");
}

#[tokio::test]
async fn stop_ends_the_service_and_logs_the_latency_line() {
    let s = start(&scratch("stop")).await;
    let mut kv = KeyValueDbClient::new(connect(&s.socket).await.unwrap());
    kv.get_value(GetValueRequest { key: vec![1; 65] })
        .await
        .unwrap();
    let log = s.log.clone();
    tokio::time::timeout(Duration::from_secs(3), s.stop())
        .await
        .unwrap();
    let log = fs::read_to_string(log).unwrap();
    let last = log.lines().last().unwrap();
    let fields = last
        .split_once(" cas: drain ")
        .unwrap_or_else(|| panic!("{log}"))
        .1;
    assert!(
        fields.starts_with("blobs=0 ")
            && fields.contains(" rpcs=1 rpc_p50_ms=")
            && fields.ends_with(
                " save_path_refusals=0 unverified=0 bad_blobs=0 loads_cloned=0 saves_cloned=0 clone_fallbacks=0 module_caches=0 module_cache_bytes=0 gradle_hits=0 gradle_misses=0 gradle_puts=0 gradle_bytes_in=0 gradle_bytes_out=0 gradle_refused=0 gradle_failed=0 gradle_unauthorized=0 gradle_connections_open=0 gradle_artifacts_in_flight=0"
            ),
        "the drain line is the status line's fields: {log}"
    );
}

/// The client the `cas-stats` verb uses: the reply of a live service, and nothing from a socket no one serves.
#[tokio::test]
async fn the_stats_client_reads_a_live_service_and_gets_none_from_a_dead_socket() {
    let root = scratch("statsclient");
    let s = start(&root).await;
    let mut cas = CasdbServiceClient::new(connect(&s.socket).await.unwrap());
    save(&mut cas, cas_bytes::Contents::Data(b"four".to_vec()))
        .await
        .unwrap();
    let r = stats(&s.socket).await.unwrap();
    assert_eq!((r.blobs, r.blob_bytes, r.keys, r.rpcs), (1, 4, 0, 1));
    assert!(r.started_unix_ms > 1_700_000_000_000);
    s.stop().await;
    assert_eq!(stats(&root.join("nobody.sock")).await, None);
}

/// The status line is written only in an interval that saw an RPC, with the Stats numbers; the drain line ends the log.
#[tokio::test]
async fn a_status_line_follows_an_interval_with_an_rpc_and_only_then() {
    let s = start_every(&scratch("status"), Duration::from_millis(100)).await;
    let status = |log: &Path| {
        let log = fs::read_to_string(log).unwrap_or_default();
        log.lines()
            .filter(|l| l.contains(" cas: status "))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    tokio::time::sleep(Duration::from_millis(450)).await;
    assert_eq!(status(&s.log), Vec::<String>::new(), "a line with no RPC");
    let mut kv = KeyValueDbClient::new(connect(&s.socket).await.unwrap());
    kv.get_value(GetValueRequest { key: vec![1; 65] })
        .await
        .unwrap();
    let t0 = Instant::now();
    while status(&s.log).is_empty() {
        assert!(t0.elapsed() < Duration::from_secs(5), "no status line");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(450)).await;
    let lines = status(&s.log);
    assert_eq!(lines.len(), 1, "a second line with no new RPC: {lines:?}");
    // The percentiles are bucket edges of a real call's time, so they are not pinned here (the stats test pins them).
    let fields = lines[0].split(" cas: status ").nth(1).unwrap();
    assert!(
        fields.starts_with("blobs=0 blob_bytes=0 keys=0 rpcs=1 rpc_p50_ms=")
            && fields.ends_with(
                " unsupported_calls=0 save_path_refusals=0 unverified=0 bad_blobs=0 loads_cloned=0 saves_cloned=0 clone_fallbacks=0 module_caches=0 module_cache_bytes=0 gradle_hits=0 gradle_misses=0 gradle_puts=0 gradle_bytes_in=0 gradle_bytes_out=0 gradle_refused=0 gradle_failed=0 gradle_unauthorized=0 gradle_connections_open=0 gradle_artifacts_in_flight=0"
            ),
        "{lines:?}"
    );
    s.stop().await;
}

/// One uid here (`SO_PEERCRED` cannot fake another), so the counts must sum; every write lands once.
#[tokio::test]
async fn two_sessions_at_once_land_every_write_once_and_their_counts_sum() {
    let s = start(&scratch("twosessions")).await;
    let session = |n: u8, socket: &Path| {
        let socket = socket.to_path_buf();
        tokio::spawn(async move {
            let ch = connect(&socket).await.unwrap();
            let (mut kv, mut cas) = (
                KeyValueDbClient::new(ch.clone()),
                CasdbServiceClient::new(ch),
            );
            for i in 0..50u8 {
                // Half the blobs and keys are shared by both sessions, half are each session's own.
                let shared = i % 2 == 0;
                let tag = if shared { 0 } else { n };
                kv.get_value(GetValueRequest {
                    key: vec![tag, i, 0, 0, 0, 0, 0, 0],
                })
                .await
                .unwrap();
                save(&mut cas, cas_bytes::Contents::Data(vec![tag, i, 1, 2, 3]))
                    .await
                    .unwrap();
                let v = Some(value(&[tag, i]));
                kv.put_value(PutValueRequest {
                    key: vec![tag, i, 0, 0, 0, 0, 0, 0],
                    value: v,
                })
                .await
                .unwrap();
            }
        })
    };
    let (a, b) = (session(1, &s.socket), session(2, &s.socket));
    a.await.unwrap();
    b.await.unwrap();
    let c = counts(&s.socket, uid()).await.unwrap();
    assert_eq!((c.saves, c.puts, c.hits + c.misses), (100, 100, 100));
    // 25 shared and 25 own each: 75 distinct blobs and keys, each one file.
    let store = s.root.join("store/27B52");
    assert_eq!(fs::read_dir(store.join("blobs")).unwrap().count(), 75);
    assert_eq!(fs::read_dir(store.join("keys")).unwrap().count(), 75);
    assert_eq!(fs::read_dir(store.join("tmp")).unwrap().count(), 0);
    s.stop().await;
}
