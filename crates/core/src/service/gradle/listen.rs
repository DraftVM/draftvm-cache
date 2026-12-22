//! Gradle's listener: a loopback TCP accept under the gate's connection bound, hyper's HTTP/1.1 on each connection
//! with a write deadline, and the drain at `cas`'s stop, which the RPCs' server hears too.

use super::deadline::{Answering, WriteDeadline};
use super::{answer, shown, wire, Gate};
use crate::service::{Service, Stop};
use hyper::body::Body as _;
use hyper_util::rt::{TokioIo, TokioTimer};
use std::convert::Infallible;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::OwnedSemaphorePermit;
use tokio::task::JoinSet;

/// The pause after a failed accept (out of descriptors), so the loop does not spin: one line a pause while it fails.
const ACCEPT_BACKOFF: Duration = Duration::from_secs(1);

/// Serves Gradle on `listener` until `stop`; then it stops accepting, each connection closes once its request in flight
/// is answered, at once when it is idle, and the requests in flight get up to `drain` (the RPCs' `DRAIN`, beside them)
/// before it returns and the rest are cut. A store call a cut request began runs to its end on its blocking thread,
/// which the runtime waits for, so its blob and value land whole or not at all.
pub(crate) async fn serve(
    listener: TcpListener,
    svc: Arc<Service>,
    gate: Arc<Gate>,
    stop: Stop,
    drain: Duration,
) {
    // Set already only when this service served Gradle before, which `cas` never does: the first gate stays the gauge's.
    let _ = svc.gradle.gate.set(gate.clone());
    let mut open = JoinSet::new();
    loop {
        tokio::select! {
            () = stop.wait() => break,
            Some(_) = open.join_next(), if !open.is_empty() => {}
            (stream, held) = accepted(&listener, &svc, &gate) => {
                let (svc, gate) = (svc.clone(), gate.clone());
                open.spawn(connection(stream, svc, gate, held, stop.clone()));
            }
        }
        // Each connection is joined as it ends, so the set holds the open ones: `cas-stats`' gauge.
        svc.gradle.open.store(open.len() as u64, Relaxed);
    }
    drop(listener);
    let drained = tokio::time::timeout(drain, async {
        while open.join_next().await.is_some() {
            svc.gradle.open.store(open.len() as u64, Relaxed);
        }
    });
    if drained.await.is_err() {
        svc.log("stop: Gradle's requests still open after the drain; exiting");
    }
}

/// The next connection with its place under the gate's connection bound, a client past it waiting in the listen backlog.
async fn accepted(
    listener: &TcpListener,
    svc: &Service,
    gate: &Gate,
) -> (TcpStream, OwnedSemaphorePermit) {
    loop {
        // The gate owns the semaphore and never closes it; were it closed, no permit means no accept, so the bound holds.
        let Ok(held) = gate.connections.clone().acquire_owned().await else {
            return std::future::pending().await;
        };
        match listener.accept().await {
            Ok((stream, _)) => return (stream, held),
            Err(e) => {
                svc.log(&format!(
                    "gradle: an accept failed: {e}; trying again in {} s",
                    ACCEPT_BACKOFF.as_secs()
                ));
                tokio::time::sleep(ACCEPT_BACKOFF).await;
            }
        }
    }
}

/// One connection, its place under the gate's connection bound held (`_open`) until it ends.
async fn connection(
    stream: TcpStream,
    svc: Arc<Service>,
    gate: Arc<Gate>,
    _open: OwnedSemaphorePermit,
    stop: Stop,
) {
    let (first_head_wait, head_wait, write_wait) =
        (gate.first_head_wait, gate.head_wait, gate.write_wait);
    // Gradle writes its request as soon as it connects: a connection silent for `FIRST_HEAD_WAIT` gives its place back
    // then, and one a stop finds still silent closes at once.
    let mut first_byte = [0u8; 1];
    tokio::select! {
        // A peek, not `readable`, which can answer a fresh socket at once: it waits for a byte, or the client's close.
        first = tokio::time::timeout(first_head_wait, stream.peek(&mut first_byte)) => {
            if !matches!(first, Ok(Ok(1))) {
                return;
            }
        }
        () = stop.wait() => return,
    }
    let answering = Arc::new(Answering::default());
    let (on, log) = (answering.clone(), svc.clone());
    let answer = hyper::service::service_fn(move |req| {
        let (svc, gate, on) = (svc.clone(), gate.clone(), on.clone());
        async move {
            let target = wire::target(req.uri().path());
            let key = target.as_ref().ok().map(|t| shown(&t.key));
            let head = req.method() == hyper::Method::HEAD;
            let answered = answer(req, target, &svc, &gate).await;
            // Only an answer past the credential is recorded for the cut line: a client without the secret makes the
            // service write nothing.
            if answered.status() != hyper::StatusCode::UNAUTHORIZED {
                let body = answered.body().size_hint().exact().unwrap_or(0);
                on.made(key, if head { 0 } else { body });
            }
            Ok::<_, Infallible>(answered)
        }
    });
    // A connection's error (a client gone mid-request, a write past `WRITE_WAIT`) ends that connection alone, and a client
    // can cause any number.
    let stream = WriteDeadline::new(stream, write_wait, answering.clone());
    let served = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(head_wait)
        .serve_connection(TokioIo::new(stream), answer);
    tokio::pin!(served);
    tokio::select! {
        _ = served.as_mut() => {}
        () = stop.wait() => {
            // The request in flight is answered, with `Connection: close`, then the connection closes; an idle one
            // closes at once, so no new request starts on it.
            served.as_mut().graceful_shutdown();
            let _ = served.await;
        }
    }
    if let Some(line) = answering.cut() {
        log.log(&line);
    }
}
