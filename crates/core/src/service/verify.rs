//! The service's half of verifying the store after start: the sweep on a background-QoS thread while the service
//! answers, a bad blob found by an RPC finished off that RPC's path, one log line per deleted file, and `Stats`'
//! `bad_blobs`.

use super::Service;
use crate::qos::{self, Qos};
use crate::store::{lines, Checked, Dropped, Id, BAD_HASH};
use std::collections::BTreeSet;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Weak};
use std::time::Instant;

impl Service {
    /// Hashes the blobs `Store::open` only listed, on a thread of its own at background QoS, and logs one line when
    /// it ends, one per deleted file and one per file it could not read: the service answers meanwhile.
    pub(crate) fn start_sweep(self: &Arc<Self>) -> std::thread::JoinHandle<()> {
        let svc = self.clone();
        std::thread::spawn(move || {
            qos::set(Qos::Background);
            let t0 = Instant::now();
            let s = svc.store.sweep();
            svc.log(&format!(
                "sweep: hashed {} blobs of {} bytes in {} ms; dropped {} blobs and values that failed; {} unreadable, hashed at their first Load",
                s.blobs,
                s.bytes,
                t0.elapsed().as_millis(),
                s.dropped.len(),
                s.failed.len()
            ));
            svc.log_dropped(s.dropped);
            for f in s.failed.iter().take(crate::store::DROP_LINES) {
                svc.log(&format!("unreadable {f}"));
            }
        })
    }

    /// A checked read's bytes; what it found bad or torn goes to the finisher, since deleting it reads every value file
    /// and the RPC must not wait for that.
    pub(super) fn served(&self, c: Checked) -> Option<Vec<u8>> {
        for f in c
            .bad
            .into_iter()
            .map(Finish::Blob)
            .chain(c.torn.into_iter().map(Finish::Value))
        {
            // Fails only once the finisher has ended, with the service: then the next start finds the file again.
            let _ = self.finish.send(f);
        }
        c.found
    }

    pub(super) fn log_dropped(&self, dropped: Vec<Dropped>) {
        // The lines first: a reader that sees `bad_blobs` move finds their `dropped` lines already in the log.
        for line in lines(&dropped) {
            self.log(&line);
        }
        let bad = dropped.iter().filter(|d| d.reason == BAD_HASH).count() as u64;
        self.bad_blobs.fetch_add(bad, Relaxed);
    }
}

/// What a read found for the finisher to delete: a bad blob, or the key of a torn value.
pub(super) enum Finish {
    Blob(Id),
    Value(Vec<u8>),
}

/// The service's finisher: one thread, at background QoS, deleting what reads found bad in batches, each one
/// `Store::finish` (one scan of the value files a batch, however many bad blobs a power loss left). It holds the service
/// weakly and ends when the service and its sender go.
pub(super) fn finisher(svc: Weak<Service>, rx: Receiver<Finish>) {
    std::thread::spawn(move || {
        qos::set(Qos::Background);
        while let Ok(first) = rx.recv() {
            let (mut ids, mut torn) = (BTreeSet::new(), BTreeSet::new());
            for f in std::iter::once(first).chain(rx.try_iter()) {
                match f {
                    Finish::Blob(id) => ids.insert(id),
                    Finish::Value(key) => torn.insert(key),
                };
            }
            let Some(svc) = svc.upgrade() else {
                return;
            };
            match svc.store.finish(&ids, &torn) {
                Ok(d) => svc.log_dropped(d),
                Err(e) => svc.log(&format!(
                    "deleting {} bad blobs and {} torn values failed: {e}; the next start finds them again",
                    ids.len(),
                    torn.len()
                )),
            }
        }
    });
}
