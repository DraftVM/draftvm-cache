//! The compilation-cache service: Apple's `KeyValueDB` and `CASDBService` over a Unix socket, answered from the store
//! on this Mac's disk, and our read-only `Counts` beside them. Inside a build nothing here touches the network; a key
//! the store lacks is answered `KEY_NOT_FOUND` at once.

mod file_path;
mod gradle;
mod latency;
mod listen;
mod log;
mod modules;
mod outcomes;
mod reap;
mod spool;
mod stats;
mod verify;

use crate::lock;
use crate::rpc::cas::casdb_service_server::CasdbService;
use crate::rpc::cas::{
    cas_bytes, cas_get_response, cas_load_response, cas_put_response, cas_save_response, CasBlob,
    CasBytes, CasDataId, CasGetRequest, CasGetResponse, CasLoadRequest, CasLoadResponse,
    CasPutRequest, CasPutResponse, CasSaveRequest, CasSaveResponse,
};
use crate::rpc::counts::counts_server::Counts;
use crate::rpc::counts::{
    CountsReply, CountsRequest, RecordReply, RecordRequest, StatsReply, StatsRequest,
};
use crate::rpc::kv::key_value_db_server::KeyValueDb;
use crate::rpc::kv::{
    get_value_response, GetValueRequest, GetValueResponse, PutValueRequest, PutValueResponse, Value,
};
use crate::rpc::{cas, kv};
use crate::store::{hex, Checked, Id, Put, Store};
pub use gradle::fuzz_gradle;
pub(crate) use gradle::{
    connections_for as gradle_connections, serve as serve_gradle, Gate as GradleGate,
    FILES_NEEDED as GRADLE_FILES_NEEDED, GRADLE_PREFIX, GRADLE_STORE,
};
use latency::Latency;
#[cfg(target_os = "macos")]
pub(crate) use listen::launchd;
pub(crate) use listen::{bind, serve, Listing, Stop, DRAIN, STATUS_EVERY};
pub(crate) use log::Log;
pub use outcomes::{Outcomes, CACHE_STATUSES};
use prost::Message;
pub(crate) use reap::{reaper, REAP_EVERY};
pub(crate) use stats::fields as stats_fields;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tonic::transport::server::UdsConnectInfo;
use tonic::{Request, Response, Status};

/// What `Get` and `Put` answer: the shipped plugin never calls them.
const NOT_SERVED: &str = "objects with references are not served";

pub struct Service {
    store: Arc<Store>,
    /// `<root>/plugin`: a `Save` by `file_path` reads only below it (`file_path::read`).
    plugin_root: PathBuf,
    log: Log,
    /// Per peer uid, since `started_unix_ms`, in memory only; `Counts.Get` reads it.
    counts: Mutex<HashMap<u32, CountsReply>>,
    started_unix_ms: u64,
    latency: Latency,
    /// `Get` and `Put` calls answered with an error (`NOT_SERVED`), for `Stats`.
    unsupported_calls: AtomicU64,
    /// Blobs as clones, not bytes: the spool `Load`s are answered in, and the counts (`spool`).
    clones: spool::Clones,
    /// `Save` requests whose `file_path` `file_path::open` refused, for `Stats`.
    save_path_refusals: AtomicU64,
    /// Blobs dropped since start because their bytes failed their hash (`verify::log_dropped`), for `Stats`.
    bad_blobs: AtomicU64,
    /// PutValue calls refused because their value named a blob not held (`store::Put::Refused`), for `Stats`.
    refused_puts: AtomicU64,
    /// The lanes' module caches of this Xcode build and their bytes, as the reaper's tick last measured them (`modules`).
    module_caches: AtomicU64,
    module_cache_bytes: AtomicU64,
    /// What reads found bad or torn, to the finisher's thread (`verify::finisher`).
    finish: std::sync::mpsc::Sender<verify::Finish>,
    /// When the last RPC of a build arrived, Counts included: the reaper waits for a quiet minute.
    last_rpc_unix_ms: AtomicU64,
    /// What builds reported (`Counts.Record`), for `Stats`.
    outcomes: Mutex<Outcomes>,
    gradle: gradle::Tally,
}

impl Service {
    /// The Xcode build whose store it serves; `Counts.Get` answers it so `prepare` can check it is the build's.
    fn xcode_build(&self) -> String {
        self.store
            .dir()
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    }

    /// The service over `store`, for the cache root `root`.
    pub(crate) fn new(store: Store, root: &Path, log: Log) -> Arc<Service> {
        let (finish, finished) = std::sync::mpsc::channel();
        let svc = Arc::new(Service {
            store: Arc::new(store),
            plugin_root: root.join("plugin"),
            clones: spool::Clones::new(root),
            log,
            counts: Mutex::new(HashMap::new()),
            started_unix_ms: unix_ms(),
            latency: Latency::new(),
            unsupported_calls: AtomicU64::new(0),
            save_path_refusals: AtomicU64::new(0),
            bad_blobs: AtomicU64::new(0),
            refused_puts: AtomicU64::new(0),
            module_caches: AtomicU64::new(0),
            module_cache_bytes: AtomicU64::new(0),
            last_rpc_unix_ms: AtomicU64::new(unix_ms()),
            outcomes: Mutex::new(Outcomes::default()),
            gradle: gradle::Tally::default(),
            finish,
        });
        verify::finisher(Arc::downgrade(&svc), finished);
        svc
    }

    pub fn log(&self, msg: &str) {
        self.log.line(msg);
    }

    /// The line a put that kept nothing new writes, `key` as its log shows it (hex for Xcode's, `gradle/<digits>`), and the refused ones' count; none for a value
    /// landed or held already.
    fn note_put(&self, put: Put, key: &str) {
        match put {
            Put::Dropped => self.log(&format!(
                "a second, different value for key {key} dropped (non-determinism); the first stays"
            )),
            Put::Refused => {
                self.refused_puts.fetch_add(1, Relaxed);
                self.log(&format!(
                    "a value for key {key} names a blob not held; refused, its next build compiles it"
                ));
            }
            Put::New | Put::Same => {}
        }
    }

    /// The store it serves, for the tests' planted faults.
    #[cfg(test)]
    pub(crate) fn store(&self) -> &Store {
        &self.store
    }

    fn count(&self, uid: Option<u32>, f: impl FnOnce(&mut CountsReply)) {
        if let Some(uid) = uid {
            f(lock(&self.counts).entry(uid).or_default());
        }
    }

    /// One served RPC: `answer` gets the connection's peer uid and the request, and its time lands in the latency
    /// histogram whatever it answers.
    async fn timed<T, R, F>(
        &self,
        req: Request<T>,
        answer: impl FnOnce(Option<u32>, T) -> F,
    ) -> Result<Response<R>, Status>
    where
        F: std::future::Future<Output = Result<R, Status>>,
    {
        let t0 = Instant::now();
        let uid = peer_uid(&req);
        let reply = answer(uid, req.into_inner()).await;
        self.latency.record(t0.elapsed());
        self.last_rpc_unix_ms.store(unix_ms(), Relaxed);
        reply.map(Response::new)
    }
}

#[tonic::async_trait]
impl KeyValueDb for Arc<Service> {
    async fn get_value(
        &self,
        req: Request<GetValueRequest>,
    ) -> Result<Response<GetValueResponse>, Status> {
        self.timed(req, |uid, req| async move {
            let store = self.store.clone();
            let found = blocking(move || store.get_value_checked(&req.key)).await?;
            let found = found.map(|c| self.served(c));
            let decoded = found.and_then(|b| {
                b.map(|b| Value::decode(b.as_slice()).map_err(io::Error::other))
                    .transpose()
            });
            Ok(match decoded {
                Ok(Some(v)) => {
                    self.count(uid, |c| {
                        c.hits += 1;
                        c.bytes_out += v.encoded_len() as u64;
                    });
                    kv_reply(
                        get_value_response::Outcome::Success,
                        Some(get_value_response::Contents::Value(v)),
                    )
                }
                Ok(None) => {
                    self.count(uid, |c| c.misses += 1);
                    kv_reply(get_value_response::Outcome::KeyNotFound, None)
                }
                Err(e) => {
                    self.log(&format!("GetValue answered an error: {e}"));
                    kv_reply(
                        get_value_response::Outcome::Error,
                        Some(get_value_response::Contents::Error(kv_error(e))),
                    )
                }
            })
        })
        .await
    }

    async fn put_value(
        &self,
        req: Request<PutValueRequest>,
    ) -> Result<Response<PutValueResponse>, Status> {
        self.timed(req, |uid, PutValueRequest { key, value }| async move {
            let bytes = value.unwrap_or_default().encode_to_vec();
            let (svc, n, name) = (self.clone(), bytes.len() as u64, hex(&key));
            let put = blocking(move || svc.store.put_value(&key, &bytes));
            let error = match put.await? {
                Ok(put) => {
                    self.note_put(put, &name);
                    self.count(uid, |c| {
                        c.puts += 1;
                        c.bytes_in += n;
                    });
                    None
                }
                Err(e) => {
                    self.log(&format!("PutValue answered an error: {e}"));
                    Some(kv_error(e))
                }
            };
            Ok(PutValueResponse { error })
        })
        .await
    }
}

#[tonic::async_trait]
impl CasdbService for Arc<Service> {
    async fn get(&self, _: Request<CasGetRequest>) -> Result<Response<CasGetResponse>, Status> {
        self.unsupported_calls.fetch_add(1, Relaxed);
        self.log("Get called: answered an error");
        Ok(Response::new(CasGetResponse {
            outcome: cas_get_response::Outcome::Error as i32,
            contents: Some(cas_get_response::Contents::Error(cas_error(NOT_SERVED))),
        }))
    }

    async fn put(&self, _: Request<CasPutRequest>) -> Result<Response<CasPutResponse>, Status> {
        self.unsupported_calls.fetch_add(1, Relaxed);
        self.log("Put called: answered an error");
        Ok(Response::new(CasPutResponse {
            contents: Some(cas_put_response::Contents::Error(cas_error(NOT_SERVED))),
        }))
    }

    /// A blob from 64 KiB that `write_to_disk` asks for is answered by a clone in the lane's spool when one can be
    /// made (`spool`); every other `Load`, and every clone that fails, by inline bytes.
    async fn load(
        &self,
        req: Request<CasLoadRequest>,
    ) -> Result<Response<CasLoadResponse>, Status> {
        self.timed(req, |uid, req| async move {
            let id = req.cas_id.unwrap_or_default().id;
            if req.write_to_disk {
                if let Some(reply) = self.load_by_clone(uid, &id).await {
                    return Ok(reply);
                }
            }
            let store = self.store.clone();
            // An id of another length was never answered by `Save`, so it is not held.
            let found = blocking(move || {
                Id::try_from(id.as_slice())
                    .map_or(Ok(Checked::default()), |id| store.load_checked(&id))
            })
            .await?;
            let found = found.map(|c| self.served(c));
            let (outcome, contents) = match found {
                Ok(Some(blob)) => {
                    self.count_out(uid, blob.len() as u64);
                    let blob = CasBytes {
                        contents: Some(cas_bytes::Contents::Data(blob)),
                    };
                    (
                        cas_load_response::Outcome::Success,
                        Some(cas_load_response::Contents::Data(CasBlob {
                            blob: Some(blob),
                        })),
                    )
                }
                Ok(None) => (cas_load_response::Outcome::ObjectNotFound, None),
                Err(e) => {
                    self.log(&format!("Load answered an error: {e}"));
                    (
                        cas_load_response::Outcome::Error,
                        Some(cas_load_response::Contents::Error(cas_error(
                            &e.to_string(),
                        ))),
                    )
                }
            };
            Ok(CasLoadResponse {
                outcome: outcome as i32,
                contents,
            })
        })
        .await
    }

    async fn save(
        &self,
        req: Request<CasSaveRequest>,
    ) -> Result<Response<CasSaveResponse>, Status> {
        self.timed(req, |uid, req| async move {
            let blob = req.data.and_then(|d| d.blob).and_then(|b| b.contents);
            let (store, plugin_root, svc) =
                (self.store.clone(), self.plugin_root.clone(), self.clone());
            let saved = blocking(move || {
                let bytes = match blob {
                    Some(cas_bytes::Contents::Data(b)) => b,
                    Some(cas_bytes::Contents::FilePath(p)) => {
                        let (f, len) =
                            file_path::open(&p, uid, &plugin_root).inspect_err(|_| {
                                svc.save_path_refusals.fetch_add(1, Relaxed);
                            })?;
                        match store.save_clone(&f) {
                            Ok(saved) => {
                                svc.clones.saves.fetch_add(1, Relaxed);
                                return Ok(saved);
                            }
                            Err(e) => {
                                svc.clone_failed("Save", &e);
                                file_path::read(&f, len)?
                            }
                        }
                    }
                    None => return Err("a Save without a blob".to_string()),
                };
                let id = store.save(&bytes).map_err(|e| format!("the store: {e}"))?;
                Ok((id, bytes.len() as u64))
            })
            .await?;
            let contents = match saved {
                Ok((id, n)) => {
                    self.count(uid, |c| {
                        c.saves += 1;
                        c.bytes_in += n;
                    });
                    cas_save_response::Contents::CasId(CasDataId { id: id.to_vec() })
                }
                Err(e) => {
                    self.log(&format!("Save answered an error: {e}"));
                    cas_save_response::Contents::Error(cas_error(&e))
                }
            };
            Ok(CasSaveResponse {
                contents: Some(contents),
            })
        })
        .await
    }
}

#[tonic::async_trait]
impl Counts for Arc<Service> {
    async fn get(&self, req: Request<CountsRequest>) -> Result<Response<CountsReply>, Status> {
        self.last_rpc_unix_ms.store(unix_ms(), Relaxed);
        let uid = req.into_inner().uid;
        let mut c = lock(&self.counts).get(&uid).cloned().unwrap_or_default();
        c.started_unix_ms = self.started_unix_ms;
        c.xcode_build = self.xcode_build();
        Ok(Response::new(c))
    }

    async fn stats(&self, _: Request<StatsRequest>) -> Result<Response<StatsReply>, Status> {
        let reply = self
            .snapshot()
            .await
            .map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(reply))
    }

    /// Counted for `Stats` only, and not a build's RPC for the reaper's quiet minute.
    async fn record(&self, req: Request<RecordRequest>) -> Result<Response<RecordReply>, Status> {
        lock(&self.outcomes).record(&req.into_inner());
        Ok(Response::new(RecordReply {}))
    }
}

/// The connection's peer uid, which tokio reads once at accept: `getpeereid(2)` on macOS, `SO_PEERCRED` on Linux.
fn peer_uid<T>(req: &Request<T>) -> Option<u32> {
    req.extensions()
        .get::<UdsConnectInfo>()?
        .peer_cred
        .map(|c| c.uid())
}

/// File work off the async threads, so a slow disk never stalls another connection's RPC.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Status> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Status::internal(e.to_string()))
}

fn kv_reply(
    o: get_value_response::Outcome,
    contents: Option<get_value_response::Contents>,
) -> GetValueResponse {
    GetValueResponse {
        outcome: o as i32,
        contents,
    }
}

fn kv_error(e: io::Error) -> kv::ResponseError {
    kv::ResponseError {
        description: e.to_string(),
    }
}

fn cas_error(msg: &str) -> cas::ResponseError {
    cas::ResponseError {
        description: msg.to_string(),
    }
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests;
