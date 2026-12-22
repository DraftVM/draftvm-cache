//! The reaper: past `STORE_BYTES` the oldest imports go first, while no build runs. The store does the eviction (`Store::evict`); this decides when.

use super::{blocking, unix_ms, Service};
use crate::store::{oldest_first, Evicted};
use std::convert::Infallible;
use std::io;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::Duration;

/// How often the reaper looks: a store grows at most 12 GB an hour at the worst case, 200 MB a minute.
pub(crate) const REAP_EVERY: Duration = Duration::from_secs(60);
/// No RPC for this long is "no build runs" here: a build asks the service through every compile wave.
pub(crate) const BUILD_QUIET: Duration = Duration::from_secs(60);
/// A reap goes down to this share of the budget, so a store at its budget is not reaped again every minute.
const REAP_TO_PERCENT: u64 = 90;

impl Service {
    /// One reaper pass at `now_ms` against `budget` bytes of blobs. None when under the budget or a build may run.
    pub(crate) async fn reap(&self, budget: u64, now_ms: u64) -> io::Result<Option<Evicted>> {
        let held = self.store.blob_bytes();
        if held <= budget {
            return Ok(None);
        }
        let quiet_ms = now_ms.saturating_sub(self.last_rpc_unix_ms.load(Relaxed));
        if quiet_ms < BUILD_QUIET.as_millis() as u64 {
            return Ok(None);
        }
        let store = self.store.clone();
        let evicted = blocking(move || {
            let ids = oldest_first(&store.blobs_by_age()?, held, budget / 100 * REAP_TO_PERCENT);
            store.evict(&ids)
        })
        .await
        .map_err(|e| io::Error::other(e.message().to_string()))??;
        self.log(&format!(
            "reap: {} blobs of {} bytes and {} keys evicted; blobs at {} of {budget} bytes",
            evicted.blobs,
            evicted.bytes,
            evicted.keys,
            held - evicted.bytes
        ));
        Ok(Some(evicted))
    }
}

/// Never ends: `cas` runs it beside `serve`. Each pass reads its budget again (`budget`: a store beside this one may
/// have been made since, `cli/cas.rs`). A pass that fails is a line, and the next one tries again. Each tick, from the
/// first, at start, also measures the lanes' module caches for `Stats` (`modules`).
pub(crate) async fn reaper(
    service: Arc<Service>,
    budget: impl Fn() -> io::Result<u64>,
    every: Duration,
) -> Infallible {
    let mut tick = tokio::time::interval(every);
    loop {
        tick.tick().await;
        let reaped = match budget() {
            Ok(budget) => service.reap(budget, unix_ms()).await,
            Err(e) => Err(e),
        };
        if let Err(e) = reaped {
            service.log(&format!("reap failed: {e}"));
        }
        service.measure_modules().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each pass reads the budget again and reaps under it, so a store made beside this one since its start (Gradle's
    /// beside an Xcode build's) shrinks this one's share from the next pass: a budget no blob passes at start, none
    /// from the next tick, which takes the one blob; on the paused clock.
    #[tokio::test(start_paused = true)]
    async fn the_reaper_reads_its_budget_at_each_pass_and_reaps_under_it() {
        use super::super::Log;
        use std::sync::atomic::AtomicU64;
        let root = crate::tests::scratch("reap-budget");
        let store = crate::store::Store::open(&root.join("store/x")).unwrap().0;
        store.save(b"a blob of twenty-eight bytes").unwrap();
        let svc = Service::new(store, &root, Log::stderr());
        svc.last_rpc_unix_ms.store(0, Relaxed); // no build since: the reaper reads the wall clock, not the test's
        let read = Arc::new(AtomicU64::new(0));
        let budget = {
            let read = read.clone();
            move || {
                Ok(if read.fetch_add(1, Relaxed) == 0 {
                    u64::MAX
                } else {
                    0
                })
            }
        };
        let reaping = tokio::spawn(reaper(svc.clone(), budget, REAP_EVERY));
        tokio::time::sleep(REAP_EVERY / 2).await;
        assert_eq!(
            svc.store().blob_bytes(),
            28,
            "reaped under the start's budget"
        );
        tokio::time::sleep(REAP_EVERY * 2).await;
        reaping.abort();
        assert_eq!(read.load(Relaxed), 3, "read once a pass");
        assert_eq!(
            svc.store().blob_bytes(),
            0,
            "not reaped under the next pass's budget"
        );
    }

    /// Every blob a build stored can be evicted, the ones its values name included: over its budget the store shrinks to
    /// the mark and the evicted blobs' keys go with them, so the size limit holds however much a build puts.
    #[tokio::test]
    async fn blobs_named_by_values_are_evicted_once_over_the_budget() {
        let root = crate::tests::scratch("reap-named");
        let store = crate::store::Store::open(&root.join("store/x")).unwrap().0;
        for k in 0..10u8 {
            let id = store.save(&[k; 100]).unwrap();
            let v = crate::tests::naming(&[id]);
            store.put_value(&[k; 65], &v).unwrap();
        }
        let svc = Service::new(store, &root, super::super::Log::stderr());
        let evicted = svc.reap(500, u64::MAX).await.unwrap().unwrap();
        assert_eq!(evicted.blobs, evicted.keys, "a key left naming a gone blob");
        let left = svc.store().blob_bytes();
        assert!(
            left > 0 && left <= 500,
            "{left} bytes held over a limit of 500"
        );
        assert_eq!(svc.reap(500, u64::MAX).await.unwrap(), None);
    }
}
