//! Who and how much the Gradle front end serves: the credential, the artifact bound, the four waits, and its two
//! bounds, the connections open and the artifacts in flight.

use super::{wire, MAX_ENTRY};
use bytes::Bytes;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// How long a PUT's body may take: a loopback upload of `MAX_ENTRY` takes well under a second, so this ends only a
/// client that stalled.
pub(super) const BODY_WAIT: Duration = Duration::from_secs(120);
/// How long a PUT's body may go between two frames (`body::read_body`), within `BODY_WAIT`: Gradle uploads an entry
/// it has already written whole, so its frames come back to back over loopback, and a gap this long is a client that
/// reset mid-body, which macOS's loopback often never tells the reader, or that stalled. 10 s leaves a loaded host's
/// scheduling gaps far behind and frees the artifact's place twelve times sooner than `BODY_WAIT`.
pub(super) const FRAME_WAIT: Duration = Duration::from_secs(10);
/// How long a connection may take to send a request's head, so an idle or slow client gives its task back.
pub(super) const HEAD_WAIT: Duration = Duration::from_secs(30);
/// How long a new connection may stay silent before its first byte: Gradle's client opens a connection to send a
/// request and writes it at once, so one silent this long is no build's, and gives its place under the connection
/// bound back here rather than at `HEAD_WAIT`. A few seconds leave a loaded host's scheduling room; a kept-alive
/// connection's next head has `HEAD_WAIT`.
pub(super) const FIRST_HEAD_WAIT: Duration = Duration::from_secs(5);
/// How long a write to a client may make no progress, counted again from each byte written (`WriteDeadline`): a
/// loopback write of `MAX_ENTRY` takes well under a second, so this ends only a client that stopped reading, freeing
/// its artifact and its permit; `HEAD_WAIT`'s 30 s, so a peer that stalls either way is let go after the same wait.
pub(super) const WRITE_WAIT: Duration = Duration::from_secs(30);
/// The open files the process holds beside the front end's connections: the store's, a file at a time for each of
/// `MAX_IN_FLIGHT` calls, 128 counted at two each for room, and about 20 of its own (stdio, the log, two listeners,
/// kqueue, the RPCs' clients, the reaper's walk): 128 + 20.
const FILES_BESIDE: u64 = 2 * MAX_IN_FLIGHT as u64 + 20;
/// The connection bound's floor: four of Gradle 9.7.1's builds at its client's 20 connections a route, idle ones
/// included, with room, whatever the open-file limit.
pub(super) const MIN_CONNECTIONS: usize = 96;
/// The open files the floor of connections and the files beside them take: under it, the floor overbooks the limit,
/// which `cas` says in a start line (`cli/cas/open_files.rs`: `lines`).
pub(crate) const FILES_NEEDED: u64 = MIN_CONNECTIONS as u64 + FILES_BESIDE;
/// The connection bound's ceiling, 51 builds' 20: an idle kept-alive connection costs a task, a socket and hyper's
/// buffers, 20.3 KiB, so 1024 idle hold about 20 MiB, and no artifact.
pub(super) const MAX_CONNECTIONS: usize = 1024;
/// The requests whose artifact is in memory at once: a permit is taken after the credential, before a PUT's body is
/// read or a GET's lookup runs, and held by the store work (`blocking`) and by a GET's answer until hyper has written
/// or dropped its bytes (`held`), so this times `MAX_ENTRY` bounds the artifact bytes in memory (twice that while a
/// chunked body's buffer grows).
pub(super) const MAX_IN_FLIGHT: usize = 64;

/// A request's place under `MAX_IN_FLIGHT`, shared with the store work it starts and a GET's answer, so a client that
/// closes mid-save frees it only when the save ends.
pub(super) type Permit = Arc<OwnedSemaphorePermit>;

/// The connections open at once for a process whose soft open-file limit is `soft` (`cas` raises it at start, to 4096
/// within the hard limit), a client that opens more waiting in the listen backlog with no task of its own: what the
/// limit leaves beside `FILES_BESIDE`, from `MIN_CONNECTIONS` to `MAX_CONNECTIONS`. At launchd's 256, where a raise
/// failed, 256 - 148 = 108; at 4096, 3948 past the ceiling, so 1024.
pub(crate) fn connections_for(soft: u64) -> usize {
    let left = usize::try_from(soft.saturating_sub(FILES_BESIDE)).unwrap_or(usize::MAX);
    left.clamp(MIN_CONNECTIONS, MAX_CONNECTIONS)
}

pub(crate) struct Gate {
    pub(super) credential: Vec<u8>,
    pub(super) max: u64,
    pub(super) first_head_wait: Duration,
    pub(super) head_wait: Duration,
    pub(super) body_wait: Duration,
    pub(super) frame_wait: Duration,
    pub(super) write_wait: Duration,
    pub(super) connections: Arc<Semaphore>,
    pub(super) artifacts: Arc<Semaphore>,
}

impl Gate {
    /// The gate of `secret`, at most `connections` open at once (`connections_for`).
    pub(crate) fn new(secret: &[u8], connections: usize) -> Gate {
        Gate {
            credential: wire::credential(secret),
            max: MAX_ENTRY,
            first_head_wait: FIRST_HEAD_WAIT,
            head_wait: HEAD_WAIT,
            body_wait: BODY_WAIT,
            frame_wait: FRAME_WAIT,
            write_wait: WRITE_WAIT,
            connections: Arc::new(Semaphore::new(connections)),
            artifacts: Arc::new(Semaphore::new(MAX_IN_FLIGHT)),
        }
    }

    /// The artifacts in flight now, the places under `MAX_IN_FLIGHT` taken: `cas-stats`' `gradle_artifacts_in_flight`.
    /// The connections' semaphore is no such gauge: the accept holds a place for the next connection while it waits.
    pub(crate) fn in_flight(&self) -> u64 {
        MAX_IN_FLIGHT.saturating_sub(self.artifacts.available_permits()) as u64
    }

    /// A place under `MAX_IN_FLIGHT`, waited for while the others are taken; None only once the semaphore is closed,
    /// which the gate never does.
    pub(super) async fn artifact(&self) -> Option<Permit> {
        self.artifacts
            .clone()
            .acquire_owned()
            .await
            .ok()
            .map(Arc::new)
    }

    /// The gate at the floor's connections with a smaller artifact bound, for a test of a chunked body past it; never
    /// above `MAX_ENTRY`.
    #[cfg(test)]
    pub(super) fn with_max(secret: &[u8], max: u64) -> Gate {
        Gate {
            max: max.min(MAX_ENTRY),
            ..Gate::new(secret, MIN_CONNECTIONS)
        }
    }

    /// The gate at the floor's connections with short waits, so a test holds a peer past each.
    #[cfg(test)]
    pub(super) fn with_waits(
        secret: &[u8],
        head: Duration,
        body: Duration,
        write: Duration,
    ) -> Gate {
        Gate {
            head_wait: head,
            body_wait: body,
            write_wait: write,
            ..Gate::new(secret, MIN_CONNECTIONS)
        }
    }
}

/// A GET's artifact as its answer's bytes, holding its permit: hyper drops a body once it has taken its last frame,
/// with those bytes still in its write queue, so the permit lives in the bytes and drops with the last of them,
/// written or dropped. It holds only while the connection's stream takes vectored writes, as a `TcpStream` and its
/// `WriteDeadline` do: without them hyper copies a body into a buffer of its own, and the bytes and the permit drop at
/// once.
pub(super) fn held(bytes: Vec<u8>, permit: Permit) -> Bytes {
    Bytes::from_owner(Held {
        bytes,
        _permit: permit,
    })
}

struct Held {
    bytes: Vec<u8>,
    _permit: Permit,
}

impl AsRef<[u8]> for Held {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}
