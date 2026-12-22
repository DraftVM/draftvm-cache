//! The golden fixture: the RPCs Xcode 27.2's plugin sent the logging server for one cold build of the sample against
//! an empty store and one warm build against a fresh local store, replayed through a real `cas` service on a Unix
//! socket. The logs hold sizes and outcomes, not bytes, so the bytes are made from the line: a key is `sha256("key" +
//! n)` repeated to 65 bytes, the n-th put reusing the n-th query's key when that query came first; a blob is a seeded
//! pattern of the logged size, capped at `BLOB_CAP`; a value names the ids `Save` answered. The warm log's `Load`s
//! name the 260 distinct blobs by size, which says how many of the cold log's 305 `Save`s of each size are distinct:
//! the k-th save of a size is blob `k mod distinct(size)`.

use super::{scratch, snapshot, start, uid, XCODE_BUILD};
use crate::client::{connect, counts};
use crate::rpc::cas::casdb_service_client::CasdbServiceClient;
use crate::rpc::cas::{
    cas_bytes, cas_load_response, cas_save_response, CasBlob, CasBytes, CasDataId, CasLoadRequest,
    CasSaveRequest,
};
use crate::rpc::kv::get_value_response::{Contents, Outcome};
use crate::rpc::kv::key_value_db_client::KeyValueDbClient;
use crate::rpc::kv::{GetValueRequest, PutValueRequest, Value};
use prost::Message;
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use tonic::transport::Channel;

/// Above the plugin's 64 KiB inline threshold, so every `file_path` case stays one, while the fixture runs in seconds.
const BLOB_CAP: usize = 70_000;
const LANE: &str = "dv-p01";
/// Where the keys no `GetValue` queried start: past the cold log's 141 queries.
const FRESH: usize = 1000;

fn lines(name: &str) -> Vec<Json> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/golden")
        .join(name);
    fs::read_to_string(p)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn method(l: &Json) -> &str {
    l["m"].as_str().unwrap()
}

fn size(l: &Json) -> u64 {
    l["vsize"].as_u64().unwrap()
}

fn sha(b: &[u8]) -> Vec<u8> {
    Sha256::digest(b).to_vec()
}

fn key(n: usize) -> Vec<u8> {
    sha(format!("key{n}").as_bytes()).repeat(3)[..65].to_vec()
}

/// Blob `k` of a logged size: `min(size, BLOB_CAP)` bytes from a seed of both.
fn blob(size: u64, k: u64) -> Vec<u8> {
    let seed = sha(format!("blob{size}-{k}").as_bytes());
    (0..(size as usize).min(BLOB_CAP))
        .map(|j| seed[j % 32] ^ (j / 32) as u8)
        .collect()
}

/// The n-th put's value: `n`, then the ids saved so far, newest first, cycled to the logged entry size.
fn value(n: usize, entry: u64, ids: &[Vec<u8>]) -> Value {
    let names: Vec<u8> = ids.iter().rev().flatten().copied().collect();
    let bytes = (n as u32)
        .to_le_bytes()
        .iter()
        .chain(names.iter().cycle())
        .take(entry as usize)
        .copied()
        .collect();
    Value {
        entries: BTreeMap::from([("value".to_string(), bytes)]),
    }
}

struct Fixture {
    cold: Vec<Json>,
    warm: Vec<Json>,
    distinct: HashMap<u64, u64>,
}

impl Fixture {
    fn load() -> Fixture {
        let (cold, warm) = (lines("sample-cold.jsonl"), lines("sample-warm.jsonl"));
        let mut distinct = HashMap::new();
        for l in warm.iter().filter(|l| method(l) == "Load") {
            *distinct.entry(size(l)).or_insert(0) += 1;
        }
        Fixture {
            cold,
            warm,
            distinct,
        }
    }

    /// Each cold `Save`'s blob and, for one sent by path, the plugin-store file it is sent from.
    fn saves(&self, root: &Path) -> Vec<(Vec<u8>, Option<PathBuf>)> {
        let mut seen: HashMap<u64, u64> = HashMap::new();
        let saves = self.cold.iter().filter(|l| method(l) == "Save").enumerate();
        saves
            .map(|(i, l)| {
                let k = seen.entry(size(l)).or_insert(0);
                let b = blob(size(l), *k % self.distinct[&size(l)]);
                *k += 1;
                let by_path = l["via"].as_str().unwrap().starts_with("file:");
                let dir = root
                    .join("plugin")
                    .join(LANE)
                    .join(XCODE_BUILD)
                    .join("plugin");
                (
                    b,
                    by_path.then(|| dir.join(format!("temp-{i}-leaf.v1.lnk"))),
                )
            })
            .collect()
    }
}

struct Clients {
    kv: KeyValueDbClient<Channel>,
    cas: CasdbServiceClient<Channel>,
}

async fn clients(socket: &Path) -> Clients {
    let ch = connect(socket).await.unwrap();
    Clients {
        kv: KeyValueDbClient::new(ch.clone()),
        cas: CasdbServiceClient::new(ch),
    }
}

/// The cold log in order. Returns each put's key and value. `first` asserts every `GetValue` misses.
async fn replay_cold(
    c: &mut Clients,
    f: &Fixture,
    saves: &[(Vec<u8>, Option<PathBuf>)],
    first: bool,
) -> Vec<(Vec<u8>, Value)> {
    let (mut gets, mut ids, mut puts) = (0, Vec::new(), Vec::new());
    for l in &f.cold {
        match method(l) {
            "GetValue" => {
                let r =
                    c.kv.get_value(GetValueRequest { key: key(gets) })
                        .await
                        .unwrap()
                        .into_inner();
                if first {
                    assert_eq!(r.outcome(), Outcome::KeyNotFound, "cold GetValue {gets}");
                }
                gets += 1;
            }
            "Save" => {
                let (b, path) = &saves[ids.len()];
                let contents = match path {
                    Some(p) => cas_bytes::Contents::FilePath(p.display().to_string()),
                    None => cas_bytes::Contents::Data(b.clone()),
                };
                let req = CasSaveRequest {
                    data: Some(CasBlob {
                        blob: Some(CasBytes {
                            contents: Some(contents),
                        }),
                    }),
                };
                let r = c.cas.save(req).await.unwrap().into_inner();
                let Some(cas_save_response::Contents::CasId(id)) = r.contents else {
                    panic!("save {}: {r:?}", ids.len())
                };
                assert_eq!(id.id, sha(b), "Save answers the SHA-256 of the bytes sent");
                ids.push(id.id);
            }
            "PutValue" => {
                let n = puts.len();
                let v = value(n, l["entry_sizes"][0].as_u64().unwrap(), &ids);
                assert_eq!(
                    v.encoded_len() as u64,
                    size(l),
                    "the synthesised value has the logged size"
                );
                // The n-th put names the n-th key queried, once that query was sent; a put ahead of its query, or
                // past the 141 queried, takes a key no query names.
                let k = if n < gets { key(n) } else { key(FRESH + n) };
                let r =
                    c.kv.put_value(PutValueRequest {
                        key: k.clone(),
                        value: Some(v.clone()),
                    })
                    .await
                    .unwrap();
                assert_eq!(r.into_inner().error, None);
                puts.push((k, v));
            }
            _ => {}
        }
    }
    puts
}

/// The warm log: each `GetValue` of a value size gets the next cold put of that size, each `Load` the next blob.
async fn replay_warm(c: &mut Clients, f: &Fixture, puts: &[(Vec<u8>, Value)]) {
    let mut by_size: HashMap<u64, Vec<&(Vec<u8>, Value)>> = HashMap::new();
    for p in puts.iter().rev() {
        by_size.entry(p.1.encoded_len() as u64).or_default().push(p);
    }
    let mut loads: HashMap<u64, u64> = HashMap::new();
    for l in &f.warm {
        match method(l) {
            "GetValue" => {
                let (k, v) = by_size.get_mut(&size(l)).and_then(|q| q.pop()).unwrap();
                let r =
                    c.kv.get_value(GetValueRequest { key: k.clone() })
                        .await
                        .unwrap()
                        .into_inner();
                assert_eq!(r.outcome(), Outcome::Success);
                assert_eq!(
                    r.contents,
                    Some(Contents::Value(v.clone())),
                    "the exact value put"
                );
            }
            "Load" => {
                let j = loads.entry(size(l)).or_insert(0);
                let b = blob(size(l), *j);
                *j += 1;
                let req = CasLoadRequest {
                    cas_id: Some(CasDataId { id: sha(&b) }),
                    write_to_disk: l["w2d"].as_bool().unwrap(),
                };
                let r = c.cas.load(req).await.unwrap().into_inner();
                assert_eq!(r.outcome(), cas_load_response::Outcome::Success);
                let Some(cas_load_response::Contents::Data(data)) = r.contents else {
                    panic!("load: {:?}", r.contents)
                };
                let data = data.blob.and_then(|b| b.contents);
                assert_eq!(
                    data,
                    Some(cas_bytes::Contents::Data(b)),
                    "inline bytes: the golden root has no spool, so a Load asked to disk falls back to bytes (the clone path is tests/clone.rs)"
                );
            }
            _ => {}
        }
    }
}

fn without_log(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    snapshot(root)
        .into_iter()
        .filter(|(p, _)| p != Path::new("cas.log"))
        .collect()
}

#[tokio::test]
async fn the_sample_cold_then_warm_through_a_real_service() {
    let f = Fixture::load();
    let root = scratch("golden");
    let saves = f.saves(&root);
    for (b, path) in &saves {
        if let Some(p) = path {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b).unwrap();
        }
    }
    let kept = root
        .join("derived")
        .join(LANE)
        .join("repo")
        .join(XCODE_BUILD);
    fs::create_dir_all(&kept).unwrap();
    fs::write(kept.join("Build.db"), b"the pool user's").unwrap();
    let pool_users = |root: &Path| {
        [
            snapshot(&root.join("derived")),
            snapshot(&root.join("plugin")),
        ]
    };
    let before = pool_users(&root);
    assert_eq!(saves.iter().filter(|s| s.1.is_some()).count(), 118);

    let s = start(&root).await;
    let mut c = clients(&s.socket).await;
    let puts = replay_cold(&mut c, &f, &saves, true).await;
    let cold = counts(&s.socket, uid()).await.unwrap();
    assert_eq!(
        (cold.misses, cold.puts, cold.saves, cold.hits),
        (141, 165, 305, 0)
    );
    let blobs = fs::read_dir(root.join("store").join(XCODE_BUILD).join("blobs"))
        .unwrap()
        .count();
    assert_eq!(blobs, 260, "305 saves, 260 distinct blobs");
    let after_cold = without_log(&root);

    replay_warm(&mut c, &f, &puts).await;
    assert_eq!(counts(&s.socket, uid()).await.unwrap().hits, 165);

    // A second, different value for a held key is dropped; the first stays.
    let (k, v) = &puts[0];
    let other = Value {
        entries: BTreeMap::from([("value".to_string(), b"different".to_vec())]),
    };
    c.kv.put_value(PutValueRequest {
        key: k.clone(),
        value: Some(other),
    })
    .await
    .unwrap();
    let r =
        c.kv.get_value(GetValueRequest { key: k.clone() })
            .await
            .unwrap()
            .into_inner();
    assert_eq!(r.contents, Some(Contents::Value(v.clone())));
    assert_eq!(
        fs::read_to_string(&s.log)
            .unwrap()
            .matches("dropped (non-determinism)")
            .count(),
        1
    );

    // The cold replay again ends in the same directory.
    replay_cold(&mut c, &f, &saves, false).await;
    assert!(
        without_log(&root) == after_cold,
        "a second cold replay changed the cache root"
    );
    assert!(pool_users(&root) == before);
    s.stop().await;
}
