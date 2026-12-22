use super::reap::BUILD_QUIET;
use super::*;
use crate::store::Fault;
use sha2::{Digest, Sha256};
use std::fs;
use std::time::Duration;

/// A wait for the finisher's thread (`verify::finisher`) is judged by its condition, and this bound only ends a hang:
/// that thread runs at background QoS, base priority 4 and disk throttle tier 2, and on a loaded Mac its work once
/// came later than the 5 s these waits allowed. 120 s, as `tests/dev_build.rs`' wait on a starved host, 24 times that
/// 5 s.
const FINISHER_HANG: Duration = Duration::from_secs(120);

fn service(name: &str) -> (Arc<Service>, PathBuf) {
    let root = crate::tests::temp(&format!("svc-{name}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let store = Store::open(&root.join("store/27B52")).unwrap().0;
    let log = Log::file(&root.join("cas.log")).unwrap();
    (Service::new(store, &root, log), root)
}

fn save_req(contents: Option<cas_bytes::Contents>) -> Request<CasSaveRequest> {
    Request::new(CasSaveRequest {
        data: Some(CasBlob {
            blob: Some(CasBytes { contents }),
        }),
    })
}

fn inline(b: &[u8]) -> Request<CasSaveRequest> {
    save_req(Some(cas_bytes::Contents::Data(b.to_vec())))
}

fn saved_id(r: CasSaveResponse) -> Option<Vec<u8>> {
    match r.contents {
        Some(cas_save_response::Contents::CasId(id)) => Some(id.id),
        _ => None,
    }
}

fn save_error(r: CasSaveResponse) -> String {
    match r.contents {
        Some(cas_save_response::Contents::Error(e)) => e.description,
        other => panic!("not an error: {other:?}"),
    }
}

#[tokio::test]
async fn get_and_put_answer_an_error_and_each_call_is_logged() {
    let (s, root) = service("getput");
    let g = CasdbService::get(&s, Request::new(CasGetRequest::default()))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(g.outcome, cas_get_response::Outcome::Error as i32);
    assert_eq!(
        g.contents,
        Some(cas_get_response::Contents::Error(cas::ResponseError {
            description: "objects with references are not served".into()
        }))
    );
    let p = s
        .put(Request::new(CasPutRequest::default()))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        p.contents,
        Some(cas_put_response::Contents::Error(cas::ResponseError {
            description: "objects with references are not served".into()
        }))
    );
    let log = fs::read_to_string(root.join("cas.log")).unwrap();
    assert_eq!(log.matches("Get called").count(), 1, "{log}");
    assert_eq!(log.matches("Put called").count(), 1, "{log}");
}

#[tokio::test]
async fn a_full_disk_answers_an_error_deletes_the_temp_file_and_the_next_save_succeeds() {
    let (s, root) = service("enospc");
    s.store.fail_next_write(Fault::NoSpace { after: 4 });
    let r = s.save(inline(b"a blob")).await.unwrap().into_inner();
    assert!(save_error(r).contains("No space left on device"));
    assert_eq!(
        fs::read_dir(root.join("store/27B52/tmp")).unwrap().count(),
        0
    );
    assert_eq!(
        fs::read_dir(root.join("store/27B52/blobs"))
            .unwrap()
            .count(),
        0
    );
    let r = s.save(inline(b"a blob")).await.unwrap().into_inner();
    assert_eq!(saved_id(r), Some(Sha256::digest(b"a blob").to_vec()));
    assert!(fs::read_to_string(root.join("cas.log"))
        .unwrap()
        .contains("Save answered an error"));
}

#[tokio::test]
async fn a_save_without_a_blob_or_a_peer_for_its_file_path_is_an_error() {
    let (s, _) = service("noblob");
    assert_eq!(
        save_error(s.save(save_req(None)).await.unwrap().into_inner()),
        "a Save without a blob"
    );
    let r = s
        .save(save_req(Some(cas_bytes::Contents::FilePath(
            "/etc/hosts".into(),
        ))))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        save_error(r),
        "a file_path from a connection without a peer credential"
    );
}

#[tokio::test]
async fn load_answers_inline_bytes_even_when_asked_to_write_to_disk() {
    let (s, _) = service("load");
    let id = saved_id(s.save(inline(b"blob bytes")).await.unwrap().into_inner()).unwrap();
    let load = |id: Vec<u8>| CasLoadRequest {
        cas_id: Some(CasDataId { id }),
        write_to_disk: true,
    };
    let r = s.load(Request::new(load(id))).await.unwrap().into_inner();
    assert_eq!(r.outcome, cas_load_response::Outcome::Success as i32);
    let blob = CasBytes {
        contents: Some(cas_bytes::Contents::Data(b"blob bytes".to_vec())),
    };
    assert_eq!(
        r.contents,
        Some(cas_load_response::Contents::Data(CasBlob {
            blob: Some(blob)
        }))
    );
    for id in [vec![9; 32], vec![9; 3], vec![]] {
        let r = s.load(Request::new(load(id))).await.unwrap().into_inner();
        assert_eq!(r.outcome, cas_load_response::Outcome::ObjectNotFound as i32);
        assert_eq!(r.contents, None);
    }
}

/// The reaper waits a quiet minute after a build's last RPC: a millisecond short of it nothing is reaped, at it the reap
/// runs.
#[tokio::test]
async fn the_reaper_runs_once_the_last_rpc_is_a_quiet_minute_old() {
    let (s, _) = service("reap-quiet");
    saved_id(s.save(inline(b"blob bytes")).await.unwrap().into_inner()).unwrap();
    let last = s.last_rpc_unix_ms.load(Relaxed);
    let quiet = BUILD_QUIET.as_millis() as u64;
    assert_eq!(s.reap(0, last + quiet - 1).await.unwrap(), None);
    assert!(s.reap(0, last + quiet).await.unwrap().is_some());
}

/// The sweep's line and `Stats`' `unverified` show the rest hashed.
#[tokio::test]
async fn a_corrupt_blob_makes_its_key_miss_and_its_load_not_found() {
    let (s, root) = service("corrupt-load");
    let id = saved_id(s.save(inline(b"blob bytes")).await.unwrap().into_inner()).unwrap();
    let other = saved_id(s.save(inline(b"other")).await.unwrap().into_inner()).unwrap();
    let named = Id::try_from(id.as_slice()).unwrap();
    for key in [[3; 65], [4; 65]] {
        s.store
            .put_value(&key, &crate::tests::naming(&[named]))
            .unwrap();
    }
    fs::write(root.join("store/27B52/blobs").join(hex(&id)), b"torn").unwrap();
    let store = Store::open(&root.join("store/27B52")).unwrap().0;
    let s = Service::new(store, &root, Log::file(&root.join("cas.log")).unwrap());
    assert_eq!(
        s.snapshot().await.unwrap().unverified,
        2,
        "served before it hashed"
    );
    let get = || GetValueRequest { key: vec![3; 65] };
    let r = s.get_value(Request::new(get())).await.unwrap().into_inner();
    assert_eq!(r.outcome, get_value_response::Outcome::KeyNotFound as i32);
    let load = CasLoadRequest {
        cas_id: Some(CasDataId { id: id.clone() }),
        write_to_disk: false,
    };
    let r = s.load(Request::new(load)).await.unwrap().into_inner();
    assert_eq!(r.outcome, cas_load_response::Outcome::ObjectNotFound as i32);
    s.start_sweep().join().unwrap();
    // The delete runs off the RPC's path, on the finisher's thread: wait for its count.
    let t0 = std::time::Instant::now();
    while s.snapshot().await.unwrap().bad_blobs == 0 {
        assert!(
            t0.elapsed() < FINISHER_HANG,
            "the bad blob was never deleted"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let stats = s.snapshot().await.unwrap();
    assert_eq!(
        (stats.unverified, stats.bad_blobs),
        (0, 1),
        "one blob, two keys"
    );
    // `log_dropped` writes the lines before it counts, so the count seen above has its lines in the log.
    let log = fs::read_to_string(root.join("cas.log")).unwrap();
    for line in [
        format!(
            "dropped {}: {}",
            root.join("store/27B52/blobs").join(hex(&id)).display(),
            crate::store::BAD_HASH
        ),
        format!(
            "dropped {}: {}",
            root.join("store/27B52/keys").join(hex(&[3; 65])).display(),
            crate::store::NAMES_BAD_BLOB
        ),
        "sweep: hashed 1 blobs of 5 bytes in ".to_string(),
    ] {
        assert!(log.contains(&line), "{line} in {log}");
    }
    assert!(s.store.has_blob(&Id::try_from(other.as_slice()).unwrap()));
}

/// A put whose value names a blob the store does not hold is refused (`Store::put`), so no value is held without its
/// blobs: the plugin hears no error, and an agent on the Mac sees it in one log line naming the key and in `Stats`'
/// `refused_puts`. A put of held blobs counts nothing.
#[tokio::test]
async fn a_refused_put_is_logged_and_counted() {
    let (s, root) = service("refused");
    let put = |key: Vec<u8>, ids: &[[u8; 32]]| {
        let value = Value::decode(crate::tests::naming(ids).as_slice()).unwrap();
        Request::new(PutValueRequest {
            key,
            value: Some(value),
        })
    };
    let r = s.put_value(put(vec![4; 65], &[[9; 32]])).await.unwrap();
    assert_eq!(r.into_inner().error, None);
    let id = saved_id(s.save(inline(b"held")).await.unwrap().into_inner()).unwrap();
    let held = Id::try_from(id.as_slice()).unwrap();
    s.put_value(put(vec![5; 65], &[held])).await.unwrap();
    assert_eq!(s.snapshot().await.unwrap().refused_puts, 1);
    let log = fs::read_to_string(root.join("cas.log")).unwrap();
    let line = format!(
        "a value for key {} names a blob not held; refused, its next build compiles it",
        hex(&[4; 65])
    );
    assert_eq!(log.matches(&line).count(), 1, "{log}");
    assert!(!log.contains(&hex(&[5; 65])), "{log}");
}

#[tokio::test]
async fn a_held_value_that_does_not_decode_is_dropped_and_misses() {
    let (s, root) = service("undecodable");
    // 0xff is a field header with wire type 7, which no protobuf message has.
    s.store.put_value(&[3; 65], &[0xff, 0xff]).unwrap();
    let r = s
        .get_value(Request::new(GetValueRequest { key: vec![3; 65] }))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(r.outcome, get_value_response::Outcome::KeyNotFound as i32);
    // The delete runs on the finisher's thread, off the RPC: wait for its line.
    let line = format!(
        "dropped {}: {}",
        root.join("store/27B52/keys").join(hex(&[3; 65])).display(),
        crate::store::TORN
    );
    let t0 = std::time::Instant::now();
    while !fs::read_to_string(root.join("cas.log"))
        .unwrap()
        .contains(&line)
    {
        assert!(t0.elapsed() < FINISHER_HANG, "never logged: {line}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A value without an entry is the bytes a file torn empty holds, so it is never served: the put answers no error and
/// the key misses.
#[tokio::test]
async fn a_put_without_a_value_misses_and_a_bad_key_is_an_error() {
    let (s, _) = service("putodd");
    let put = |key: Vec<u8>| Request::new(PutValueRequest { key, value: None });
    assert_eq!(
        s.put_value(put(vec![4; 65]))
            .await
            .unwrap()
            .into_inner()
            .error,
        None
    );
    let r = s
        .get_value(Request::new(GetValueRequest { key: vec![4; 65] }))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(r.outcome, get_value_response::Outcome::KeyNotFound as i32);
    let e = s
        .put_value(put(vec![]))
        .await
        .unwrap()
        .into_inner()
        .error
        .unwrap();
    assert_eq!(e.description, "a key is 1 to 127 bytes, not 0");
}

/// Stats against a service whose numbers the test wrote: 3 blobs of 1, 2 and 3 bytes, 2 keys,
/// 2 `Get`/`Put` calls answered with an error, 1 `Save` by a path from a peer-less call (refused), and 99
/// latencies recorded as 97 x 250 us and 2 x 30 ms, so the 50th rank is the 0.2-0.3 ms bucket and the 99th the
/// 30.0-30.1 ms one whatever the refused `Save`, the 100th RPC, took: it is timed too, and beside a loaded Mac it
/// once took 55 ms, which beside one planted 30 ms made it the 99th.
#[tokio::test]
async fn stats_report_what_the_store_holds_the_counters_and_the_histogram() {
    let (s, _root) = service("stats");
    for blob in [&b"a"[..], b"bb", b"ccc"] {
        s.store.save(blob).unwrap();
    }
    let v = Value::default().encode_to_vec();
    for k in [1u8, 2] {
        s.store.put_value(&[k; 65], &v).unwrap();
    }
    let _ = CasdbService::get(&s, Request::new(CasGetRequest::default())).await;
    let _ = s.put(Request::new(CasPutRequest::default())).await;
    let path = save_req(Some(cas_bytes::Contents::FilePath("/etc/hosts".into())));
    s.save(path).await.unwrap();
    for _ in 0..97 {
        s.latency.record(Duration::from_micros(250));
    }
    for _ in 0..2 {
        s.latency.record(Duration::from_millis(30));
    }

    let r = Counts::stats(&s, Request::new(StatsRequest {}))
        .await
        .unwrap()
        .into_inner();
    assert_eq!((r.blobs, r.blob_bytes, r.keys, r.rpcs), (3, 6, 2, 100));
    assert_eq!((r.unsupported_calls, r.save_path_refusals), (2, 1));
    assert_eq!((r.rpc_p50_ms, r.rpc_p99_ms), (0.3, 30.1));
    assert_eq!(r.started_unix_ms, s.started_unix_ms);
    assert!(r.started_unix_ms > 1_700_000_000_000);
}

/// The metrics read the service's start and its RPC latency in the exported histogram's buckets: each RPC in the bucket
/// under its bound, the slowest past the last bound in the overflow.
#[test]
fn the_metrics_read_the_start_and_the_rpc_buckets() {
    let (s, _root) = service("metrics");
    for _ in 0..3 {
        s.latency.record(Duration::from_micros(250));
    }
    s.latency.record(Duration::from_millis(5));
    s.latency.record(Duration::from_millis(30));

    assert_eq!(s.rpc_counts(&[1_000, 10_000]), vec![3, 1, 1]);
    assert_eq!(s.started_unix_ms(), s.started_unix_ms);
    assert!(s.started_unix_ms() > 1_700_000_000_000);
}

/// The lanes' module caches of the service's Xcode build reach `Stats` once the reaper's tick measures them: two
/// lanes and their files' bytes, another Xcode build's folder nothing.
#[tokio::test]
async fn stats_report_the_module_caches_once_measured() {
    let (s, root) = service("modules");
    for (path, len) in [
        ("modules/a/27B52/ctx/F.pcm", 100),
        ("modules/b/27B52/U.pcm", 30),
        ("modules/b/27C10/O.pcm", 7),
    ] {
        let p = root.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, vec![0u8; len]).unwrap();
    }
    let st = s.snapshot().await.unwrap();
    assert_eq!(
        (st.module_caches, st.module_cache_bytes),
        (0, 0),
        "not measured yet"
    );
    s.measure_modules().await;
    let st = s.snapshot().await.unwrap();
    assert_eq!((st.module_caches, st.module_cache_bytes), (2, 130));
}
