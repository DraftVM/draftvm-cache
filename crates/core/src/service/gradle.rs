//! Gradle's HTTP build cache: the service's second front end, in its process over its store, so the store keeps its
//! one writer and an artifact travels as an Xcode entry does: `GET` and `HEAD` answer it from disk. Inside a build
//! nothing here touches the network, and a key the store lacks is a 404 at once. Its store is one of its own,
//! `GRADLE_STORE`: the store's name is a namespace's second segment, so on an Xcode build's store an Xcode update
//! would lose every Gradle entry.
//!
//! The listener is TCP on a loopback address, since Gradle speaks HTTP to a URL and to no Unix socket. A loopback
//! port is open to every local user where the RPCs' socket is its owner's alone (0600), so every request carries the secret of a file
//! only the service's user reads (`cli::token`, the one reader of a secret).
#![forbid(unsafe_code)]

mod body;
mod deadline;
mod gate;
mod listen;
mod wire;

pub(crate) use wire::PREFIX as GRADLE_PREFIX;

use super::{unix_ms, Service};
/// The largest blob the store takes: one compiler or task output, megabytes in practice.
const MAX_BLOB: u64 = 256 << 20;
use crate::store::{hex, Put};
use body::{read_body, Body};
use bytes::Bytes;
use gate::Permit;
pub(crate) use gate::{connections_for, Gate, FILES_NEEDED};
use http_body_util::Full;
use hyper::body::{Body as _, Incoming};
use hyper::header::{
    HeaderValue, ALLOW, AUTHORIZATION, CONNECTION, CONTENT_TYPE, WWW_AUTHENTICATE,
};
use hyper::{Method, Request, Response, StatusCode};
pub(crate) use listen::serve;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};

/// The store a Gradle front end serves, `store/gradle`, and the second segment of each of its namespaces.
pub(crate) const GRADLE_STORE: &str = "gradle";
/// The largest artifact a PUT lands: the largest blob the store takes. A
/// larger one is read and dropped (`too_large`).
pub(crate) const MAX_ENTRY: u64 = MAX_BLOB;
const _: () = assert!(
    MAX_ENTRY <= MAX_BLOB,
    "every entry held can travel in a pack"
);
/// The methods served, for a 405's `Allow`.
const ALLOWED: &str = "GET, HEAD, PUT";

#[derive(Default)]
pub(crate) struct Tally {
    pub hits: AtomicU64,
    pub misses: AtomicU64,
    pub puts: AtomicU64,
    pub bytes_in: AtomicU64,
    pub bytes_out: AtomicU64,
    pub refused: AtomicU64,
    pub failed: AtomicU64,
    pub unauthorized: AtomicU64,
    /// A gauge: the connections `serve` holds now, each joined as it ends.
    pub open: AtomicU64,
    /// The gate `serve` answers under, for the artifacts in flight (`Gate::in_flight`); unset without the listener.
    pub gate: OnceLock<Arc<Gate>>,
}

/// The answer to `req`, whose path the connection parsed already (`target`, which a cut answer's line names).
async fn answer(
    req: Request<Incoming>,
    target: Result<wire::Target, &'static str>,
    svc: &Arc<Service>,
    gate: &Gate,
) -> Response<Full<Bytes>> {
    let authorized = req
        .headers()
        .get(AUTHORIZATION)
        .is_some_and(|v| wire::constant_time_eq(v.as_bytes(), &gate.credential));
    if !authorized {
        // Counted apart from the refusals: a 401 is a client without the secret, which Gradle answers by turning its
        // remote cache off for the build.
        svc.gradle.unauthorized.fetch_add(1, Relaxed);
        let mut r = text(
            StatusCode::UNAUTHORIZED,
            "the cache's credential is missing or wrong",
        );
        r.headers_mut().insert(
            WWW_AUTHENTICATE,
            HeaderValue::from_static("Basic realm=\"draftvm build cache\""),
        );
        // A client without the secret loses its connection at its first request, so it holds a connection's place only
        // while it sends one, and never one under `MAX_IN_FLIGHT`.
        r.headers_mut()
            .insert(CONNECTION, HeaderValue::from_static("close"));
        return r;
    }
    // Only now: a request without the secret must not hold off the reaper, which waits for a quiet minute.
    svc.last_rpc_unix_ms.store(unix_ms(), Relaxed);
    let target = match target {
        Ok(t) => t,
        Err(why) => return svc.refuse(StatusCode::BAD_REQUEST, why),
    };
    let method = req.method().clone();
    if !matches!(method, Method::GET | Method::HEAD | Method::PUT) {
        let mut r = svc.refuse(StatusCode::METHOD_NOT_ALLOWED, ALLOWED);
        r.headers_mut()
            .insert(ALLOW, HeaderValue::from_static(ALLOWED));
        return r;
    }
    // Before a body is read or a lookup runs, so no artifact is in memory without its place under `MAX_IN_FLIGHT`.
    let Some(permit) = gate.artifact().await else {
        return svc.server_error();
    };
    if method == Method::PUT {
        svc.gradle_put(req, gate, target, permit).await
    } else {
        svc.gradle_get(target.key, method == Method::HEAD, permit)
            .await
    }
}

impl Service {
    /// A lookup: the artifact's bytes, 200, or a 404. A HEAD is answered the same, and hyper sends its length alone. The
    /// permit stays with a hit's bytes until hyper has written or dropped them (`gate::held`).
    async fn gradle_get(
        self: &Arc<Self>,
        key: Vec<u8>,
        head: bool,
        permit: Permit,
    ) -> Response<Full<Bytes>> {
        let svc = self.clone();
        let lookup = blocking(self.clone(), "a GET", permit.clone(), move || {
            svc.gradle_lookup(&key)
        });
        match lookup.await {
            Ok(Some(bytes)) => {
                self.gradle.hits.fetch_add(1, Relaxed);
                if !head {
                    self.gradle.bytes_out.fetch_add(bytes.len() as u64, Relaxed);
                }
                let mut r = Response::new(Full::new(gate::held(bytes, permit)));
                r.headers_mut().insert(
                    CONTENT_TYPE,
                    HeaderValue::from_static("application/octet-stream"),
                );
                r
            }
            Ok(None) => {
                self.gradle.misses.fetch_add(1, Relaxed);
                text(StatusCode::NOT_FOUND, "")
            }
            Err(_) => self.server_error(),
        }
    }

    fn gradle_lookup(&self, key: &[u8]) -> io::Result<Option<Vec<u8>>> {
        let Some(value) = self.served(self.store.get_value_checked(key)?) else {
            return Ok(None);
        };
        let Some(id) = wire::artifact(&value) else {
            self.log(&format!(
                "gradle: the value of key {} names no artifact; answered a miss",
                shown(key)
            ));
            return Ok(None);
        };
        let found = self.served(self.store.load_checked(&id)?);
        if found.is_none() {
            // A key whose blob went missing misses until its next PUT, which replaces the value (`store/put.rs`): named
            // at the miss that finds it gone.
            self.log(&format!(
                "gradle: key {} names artifact {} the store does not hold; answered a miss, and its next PUT replaces it",
                shown(key),
                hex(&id)
            ));
        }
        Ok(found)
    }

    /// A PUT: its body read into one buffer of its `Content-Length` (or grown, for chunks) under `BODY_WAIT`, each
    /// frame within `FRAME_WAIT` of the last, then the artifact saved and its value put under the path's namespace:
    /// 201 for a new value, 200 for a key held already (first writer wins).
    async fn gradle_put(
        self: &Arc<Self>,
        req: Request<Incoming>,
        gate: &Gate,
        t: wire::Target,
        permit: Permit,
    ) -> Response<Full<Bytes>> {
        let named = req.body().size_hint().exact();
        let read = read_body(req.into_body(), gate.max, named, gate.frame_wait);
        let body = match tokio::time::timeout(gate.body_wait, read).await {
            Ok(Some(Body::Kept(body))) if body.is_empty() => return self.empty_body(&t.key),
            Ok(Some(Body::Kept(body))) => body,
            Ok(Some(Body::Over(bytes))) => return self.too_large(&t.key, bytes),
            _ => {
                return self.refuse(
                    StatusCode::BAD_REQUEST,
                    "the body was cut short or too slow",
                )
            }
        };
        let (svc, key) = (self.clone(), t.key);
        // Counted and logged in the store work, not in the request's future, which hyper drops when the client leaves.
        let put = blocking(self.clone(), "a PUT", permit, move || {
            let landed = svc
                .store
                .save(&body)
                .and_then(|id| svc.store.put_value(&key, &wire::value(&id)));
            if let Ok(put) = &landed {
                svc.note_gradle_put(*put, &shown(&key));
                svc.gradle.puts.fetch_add(1, Relaxed);
                svc.gradle.bytes_in.fetch_add(body.len() as u64, Relaxed);
            }
            landed
        });
        match put.await {
            Ok(Put::New) => text(StatusCode::CREATED, ""),
            Ok(_) => text(StatusCode::OK, ""),
            Err(_) => self.server_error(),
        }
    }

    /// An artifact past the bound, read and dropped: a 200 keeps Gradle's remote cache on for the build's other tasks,
    /// a later GET of the key misses and the task runs. Counted among the refusals and logged, since the client meant
    /// it and nothing else says why that task never hits.
    fn too_large(&self, key: &[u8], bytes: u64) -> Response<Full<Bytes>> {
        self.log(&format!(
            "gradle: an artifact of {bytes} bytes for key {} is past {MAX_ENTRY}; read, not stored, answered 200",
            shown(key)
        ));
        self.refuse(StatusCode::OK, "")
    }

    /// An empty body, answered 200 and stored nowhere: a Gradle entry is a gzip, never empty, and an empty value landed
    /// first would win the key for good (first writer wins), so a later real artifact could never land.
    fn empty_body(&self, key: &[u8]) -> Response<Full<Bytes>> {
        self.log(&format!(
            "gradle: an empty artifact for key {}; not stored, answered 200",
            shown(key)
        ));
        self.refuse(StatusCode::OK, "")
    }

    /// What a put that kept nothing new says: the RPCs' line for a refused put, and none for a dropped second value,
    /// which is expected of Gradle: tasks of several modules share a key, run at once and each store, and an entry's
    /// `METADATA` holds its run's identity and times, so two are never the same bytes.
    fn note_gradle_put(&self, put: Put, key: &str) {
        if put != Put::Dropped {
            self.note_put(put, key);
        }
    }

    fn refuse(&self, status: StatusCode, why: &str) -> Response<Full<Bytes>> {
        self.gradle.refused.fetch_add(1, Relaxed);
        text(status, why)
    }

    /// A 500, counted: Gradle turns its remote cache off for the rest of the build on it, so `cas-stats` says how often.
    fn server_error(&self) -> Response<Full<Bytes>> {
        self.gradle.failed.fetch_add(1, Relaxed);
        text(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the store failed; the service's log says why",
        )
    }
}

fn text(status: StatusCode, body: &str) -> Response<Full<Bytes>> {
    let mut r = Response::new(Full::new(Bytes::from(body.to_string())));
    *r.status_mut() = status;
    if !body.is_empty() {
        r.headers_mut().insert(
            CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
    }
    r
}

/// The store's work on a blocking thread that holds the request's permit until it ends, so a client that closes frees
/// its place under `MAX_IN_FLIGHT` only then and no artifact outlives the bound; every store call goes through here.
/// Its error, a panic's too, is logged on that thread, so a request whose client left still has its line.
async fn blocking<T: Send + 'static>(
    svc: Arc<Service>,
    what: &'static str,
    permit: Permit,
    f: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    tokio::task::spawn_blocking(move || {
        let _held = permit;
        let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|p| {
            let why = p
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a panic with no message".into());
            Err(io::Error::other(format!("it panicked: {why}")))
        });
        if let Err(e) = &got {
            svc.log(&format!("gradle: {what} answered an error: {e}"));
        }
        got
    })
    .await
    .map_err(io::Error::other)?
}

/// A store key as Gradle's log names it, `gradle/<key>`: its digits are text already, so a line greps beside Gradle's.
fn shown(key: &[u8]) -> String {
    String::from_utf8_lossy(key).into_owned()
}

/// The fuzz target's entry: the first byte picks the path parser or the
/// value reader, the rest is its input. Each answers or refuses, never panics; a path taken names a store key within
/// the store's bound and under the Gradle prefix, and a value read is one `wire::value` writes again to the same id.
pub fn fuzz_gradle(data: &[u8]) -> bool {
    let Some((&which, bytes)) = data.split_first() else {
        return false;
    };
    if which % 2 == 0 {
        let Ok(t) = wire::target(&String::from_utf8_lossy(bytes)) else {
            return false;
        };
        let in_bounds =
            t.key.len() <= crate::store::MAX_KEY && t.key.starts_with(wire::KEY_PREFIX.as_bytes());
        assert!(in_bounds, "{t:?}");
        return true;
    }
    let Some(id) = wire::artifact(bytes) else {
        return false;
    };
    assert_eq!(wire::artifact(&wire::value(&id)), Some(id));
    true
}

#[cfg(test)]
mod tests;
