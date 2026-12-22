//! A PUT's body read into one buffer up to the artifact bound, the bytes past it counted and dropped.

use http_body_util::BodyExt;
use hyper::body::Incoming;
use std::time::Duration;

/// A PUT's body as read: the artifact, or the byte count of one past the bound, whose bytes were dropped as they came.
pub(super) enum Body {
    Kept(Vec<u8>),
    Over(u64),
}

/// Reads `body` to its end into one buffer, its capacity the `Content-Length` when that is within `max`; past `max` the
/// bytes are counted and dropped, so a body never holds more than `max`. None is a body cut short (hyper ends a
/// `Content-Length` body at its length and fails one short of it), or one whose next frame took longer than
/// `frame_wait` (`FRAME_WAIT`): a client that reset mid-body, which macOS's loopback often never tells, or that
/// stalled, so its artifact's place comes back then, not at `BODY_WAIT`. Only this read waits on frames: hyper's poll
/// of the connection while the service works on the request is not a frame.
pub(super) async fn read_body(
    mut body: Incoming,
    max: u64,
    named: Option<u64>,
    frame_wait: Duration,
) -> Option<Body> {
    let first = named.filter(|&n| n <= max).unwrap_or(0);
    let mut kept = (named.unwrap_or(0) <= max).then(|| Vec::with_capacity(first as usize));
    let mut seen = 0u64;
    while let Some(frame) = tokio::time::timeout(frame_wait, body.frame()).await.ok()? {
        let Ok(data) = frame.ok()?.into_data() else {
            continue; // trailers, which a chunked body may end with
        };
        seen += data.len() as u64;
        if seen > max {
            kept = None;
        }
        if let Some(buf) = kept.as_mut() {
            buf.extend_from_slice(&data);
        }
    }
    Some(kept.map_or(Body::Over(seen), Body::Kept))
}
