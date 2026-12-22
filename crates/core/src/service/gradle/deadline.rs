//! A connection's stream whose writes end once they make no progress for a wait (`WRITE_WAIT`): a client that stops
//! reading a response is let go, and its artifact and its permit with it. Reads pass through; the head's wait is
//! hyper's, the body's `BODY_WAIT`. It counts the bytes written and the wait's end into the connection's `Answering`,
//! so an answer cut by the wait or by the client's close is one line.

use std::future::Future;
use std::io::{self, IoSlice};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::task::{ready, Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::Sleep;

pub(super) struct WriteDeadline<S> {
    inner: S,
    wait: Duration,
    /// Started by a write that cannot go on and cleared by one that does, so the wait starts again on every byte.
    stalled: Option<Pin<Box<Sleep>>>,
    answering: Arc<Answering>,
}

/// A connection's last answer, for the one line an answer cut by the write wait or the client's close writes, counts
/// unchanged: its key, the bytes written before it and its body's length, set once the answer
/// is made, and the bytes written and the wait's end, which the stream reports. An answer is cut when its connection
/// ends with fewer bytes of it written than its body, so a cut in its last bytes, within its head's length, is missed;
/// the end is a read's as often as a write's (a client's reset), so it is the bytes that tell, not the error. A
/// connection answers one request at a time and Gradle sends the next only once it has read the last answer, so the
/// bytes before an answer are the earlier answers'.
#[derive(Default)]
pub(super) struct Answering {
    written: AtomicU64,
    waited_out: AtomicBool,
    answer: Mutex<Option<Made>>,
}

/// The connection's last answer as it was made.
#[derive(Clone)]
struct Made {
    /// The key as the log shows it.
    key: String,
    /// The bytes the connection had written before this answer.
    before: u64,
    /// Its body's length, 0 for a HEAD's, which hyper never sends.
    len: u64,
}

impl Answering {
    /// The answer to the request for `key` (None for a path that names none) is made, its body `len` bytes.
    pub(super) fn made(&self, key: Option<String>, len: u64) {
        let before = self.written.load(Relaxed);
        if let Ok(mut answer) = self.answer.lock() {
            *answer = key.map(|key| Made { key, before, len });
        }
    }

    /// The line for the last answer, once the connection has ended, when it was cut; None when it was whole.
    pub(super) fn cut(&self) -> Option<String> {
        let Made { key, before, len } = self.answer.lock().ok()?.clone()?;
        let sent = self.written.load(Relaxed).saturating_sub(before);
        if sent >= len {
            return None;
        }
        let why = if self.waited_out.load(Relaxed) {
            "the client read nothing for the write wait"
        } else {
            "the client closed the connection"
        };
        Some(format!(
            "gradle: the answer for key {key} was cut after {sent} bytes written, of a {len}-byte body and its head: {why}"
        ))
    }
}

impl<S> WriteDeadline<S> {
    pub(super) fn new(inner: S, wait: Duration, answering: Arc<Answering>) -> WriteDeadline<S> {
        WriteDeadline {
            inner,
            wait,
            stalled: None,
            answering,
        }
    }

    /// A write's outcome: one that went through, or failed, clears the wait; one that cannot go on starts it, and
    /// fails with `TimedOut` once the wait has run out with no byte written. Each byte written, and the wait's end,
    /// go to `answering`.
    fn bounded(
        &mut self,
        cx: &mut Context<'_>,
        polled: Poll<io::Result<usize>>,
    ) -> Poll<io::Result<usize>> {
        let polled = match polled {
            Poll::Ready(done) => {
                self.stalled = None;
                done
            }
            Poll::Pending => {
                let wait = self.wait;
                let stalled = self
                    .stalled
                    .get_or_insert_with(|| Box::pin(tokio::time::sleep(wait)));
                ready!(stalled.as_mut().poll(cx));
                self.answering.waited_out.store(true, Relaxed);
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the client read nothing for the write wait",
                ))
            }
        };
        if let Ok(n) = &polled {
            self.answering.written.fetch_add(*n as u64, Relaxed);
        }
        Poll::Ready(polled)
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for WriteDeadline<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for WriteDeadline<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let polled = Pin::new(&mut this.inner).poll_write(cx, buf);
        this.bounded(cx, polled)
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let polled = Pin::new(&mut this.inner).poll_write_vectored(cx, bufs);
        this.bounded(cx, polled)
    }

    /// The stream's own answer, so hyper queues a body's bytes rather than copying them (`gate::held`).
    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::time::Instant;

    const WAIT: Duration = Duration::from_secs(30);

    /// On the paused clock: a reader that takes 4 bytes every 20 s keeps a write of 20 bytes going for 80 s, past one
    /// wait, since each byte starts it again; once it stops reading, the next write fails at the wait, not before.
    #[tokio::test(start_paused = true)]
    async fn a_write_ends_after_the_wait_with_no_progress_and_never_while_bytes_move() {
        let (near, mut far) = tokio::io::duplex(4);
        let mut w = WriteDeadline::new(near, WAIT, Arc::default());
        let reader = tokio::spawn(async move {
            let mut got = [0u8; 4];
            for _ in 0..4 {
                tokio::time::sleep(Duration::from_secs(20)).await;
                far.read_exact(&mut got).await.unwrap();
            }
            far // kept open and never read again
        });
        let t0 = Instant::now();
        w.write_all(&[7; 20]).await.unwrap();
        let took = t0.elapsed().as_secs();
        assert_eq!(took, 80, "four reads 20 s apart");
        let _far = reader.await.unwrap();
        let t1 = Instant::now();
        let bound = Duration::from_secs(600);
        let stalled = tokio::time::timeout(bound, w.write_all(&[7; 8])).await;
        let err = stalled.expect("the write waited past 600 s").unwrap_err();
        assert_eq!(
            (err.kind(), t1.elapsed().as_secs()),
            (io::ErrorKind::TimedOut, 30)
        );
    }

    /// A socket takes vectored writes, and so does its wrapper: hyper then queues an artifact's bytes, whose permit
    /// drops with them (`gate::held`), rather than copying them into a buffer of its own.
    #[tokio::test]
    async fn it_takes_vectored_writes_as_its_socket_does() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socket = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        assert!(socket.is_write_vectored());
        assert!(WriteDeadline::new(socket, WAIT, Arc::default()).is_write_vectored());
    }
}
