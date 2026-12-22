//! What the service reports about itself: the `Stats` reply, and its `key=value` form for the status line, the drain
//! line and `draftvm-cache cas-stats`.

use super::{blocking, Service};
use crate::rpc::counts::StatsReply;
use crate::store::Held;
use std::io;
use std::sync::atomic::Ordering::Relaxed;

impl Service {
    /// The store's counts, the latency histogram and the refusal and error counters, now.
    pub async fn snapshot(&self) -> io::Result<StatsReply> {
        let store = self.store.clone();
        let held = blocking(move || store.held())
            .await
            .map_err(|e| io::Error::other(e.message().to_string()))?;
        Ok(self.reply(held))
    }

    /// When the service started, the start of its cumulative counts.
    pub fn started_unix_ms(&self) -> u64 {
        self.started_unix_ms
    }

    /// What builds reported since start (`Counts.Record`).
    pub fn outcomes(&self) -> super::Outcomes {
        crate::lock(&self.outcomes).clone()
    }

    /// The RPC latency since start in explicit buckets of `bounds_us` (`Latency::counts`), for the exported histogram.
    pub fn rpc_counts(&self, bounds_us: &[u64]) -> Vec<u64> {
        self.latency.counts(bounds_us)
    }

    fn reply(&self, held: Held) -> StatsReply {
        let l = self.latency.summary();
        let o = self.outcomes();
        let pack_key = |(status, reason): &(&str, &str)| {
            if reason.is_empty() {
                status.to_string()
            } else {
                format!("{status}:{reason}")
            }
        };
        StatsReply {
            builds: o.builds.iter().map(|(k, n)| (k.to_string(), *n)).collect(),
            packs: o.packs.iter().map(|(k, n)| (pack_key(k), *n)).collect(),
            blobs: held.blobs,
            blob_bytes: held.blob_bytes,
            keys: held.keys,
            rpcs: l.n,
            rpc_p50_ms: l.p50_us as f64 / 1000.0,
            rpc_p99_ms: l.p99_us as f64 / 1000.0,
            started_unix_ms: self.started_unix_ms,
            unsupported_calls: self.unsupported_calls.load(Relaxed),
            save_path_refusals: self.save_path_refusals.load(Relaxed),
            unverified: self.store.unverified() as u64,
            bad_blobs: self.bad_blobs.load(Relaxed),
            refused_puts: self.refused_puts.load(Relaxed),
            loads_cloned: self.clones.loads.load(Relaxed),
            saves_cloned: self.clones.saves.load(Relaxed),
            clone_fallbacks: self.clones.fallbacks.load(Relaxed),
            module_caches: self.module_caches.load(Relaxed),
            module_cache_bytes: self.module_cache_bytes.load(Relaxed),
            gradle_hits: self.gradle.hits.load(Relaxed),
            gradle_misses: self.gradle.misses.load(Relaxed),
            gradle_puts: self.gradle.puts.load(Relaxed),
            gradle_bytes_in: self.gradle.bytes_in.load(Relaxed),
            gradle_bytes_out: self.gradle.bytes_out.load(Relaxed),
            gradle_refused: self.gradle.refused.load(Relaxed),
            gradle_failed: self.gradle.failed.load(Relaxed),
            gradle_unauthorized: self.gradle.unauthorized.load(Relaxed),
            gradle_connections_open: self.gradle.open.load(Relaxed),
            gradle_artifacts_in_flight: self.gradle.gate.get().map_or(0, |g| g.in_flight()),
        }
    }

    /// The status line's fields once more at drain, once every server has drained: the drivers read its `rpc_p99_ms=`,
    /// so an unreadable store costs only its counts.
    pub(crate) async fn log_drain(&self) {
        let r = self.snapshot().await.unwrap_or_else(|e| {
            self.log(&format!("drain: the store's counts are unreadable: {e}"));
            self.reply(Held::default())
        });
        self.log(&format!("drain {}", fields(&r)));
    }

    /// One status line when requests, the RPCs' and Gradle's, arrived since `last` (what the call before returned);
    /// answers the requests answered since start, which the next call takes as its `last`.
    pub(super) async fn log_status(&self, last: u64) -> u64 {
        let r = match self.snapshot().await {
            Ok(r) if requests(&r) == last => return last,
            Ok(r) => r,
            Err(e) => {
                self.log(&format!("status: the store's counts are unreadable: {e}"));
                return last;
            }
        };
        self.log(&format!("status {}", fields(&r)));
        requests(&r)
    }
}

fn requests(r: &StatsReply) -> u64 {
    r.rpcs
        + r.gradle_hits
        + r.gradle_misses
        + r.gradle_puts
        + r.gradle_refused
        + r.gradle_failed
        + r.gradle_unauthorized
}

pub(crate) fn fields(r: &StatsReply) -> String {
    [
        ("blobs", r.blobs.to_string()),
        ("blob_bytes", r.blob_bytes.to_string()),
        ("keys", r.keys.to_string()),
        ("rpcs", r.rpcs.to_string()),
        ("rpc_p50_ms", format!("{:.3}", r.rpc_p50_ms)),
        ("rpc_p99_ms", format!("{:.3}", r.rpc_p99_ms)),
        ("refused_puts", r.refused_puts.to_string()),
        ("unsupported_calls", r.unsupported_calls.to_string()),
        ("save_path_refusals", r.save_path_refusals.to_string()),
        ("unverified", r.unverified.to_string()),
        ("bad_blobs", r.bad_blobs.to_string()),
        ("loads_cloned", r.loads_cloned.to_string()),
        ("saves_cloned", r.saves_cloned.to_string()),
        ("clone_fallbacks", r.clone_fallbacks.to_string()),
        ("module_caches", r.module_caches.to_string()),
        ("module_cache_bytes", r.module_cache_bytes.to_string()),
        ("gradle_hits", r.gradle_hits.to_string()),
        ("gradle_misses", r.gradle_misses.to_string()),
        ("gradle_puts", r.gradle_puts.to_string()),
        ("gradle_bytes_in", r.gradle_bytes_in.to_string()),
        ("gradle_bytes_out", r.gradle_bytes_out.to_string()),
        ("gradle_refused", r.gradle_refused.to_string()),
        ("gradle_failed", r.gradle_failed.to_string()),
        ("gradle_unauthorized", r.gradle_unauthorized.to_string()),
        (
            "gradle_connections_open",
            r.gradle_connections_open.to_string(),
        ),
        (
            "gradle_artifacts_in_flight",
            r.gradle_artifacts_in_flight.to_string(),
        ),
    ]
    .iter()
    .map(|(k, v)| format!("{k}={v}"))
    .collect::<Vec<_>>()
    .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply() -> StatsReply {
        StatsReply {
            blobs: 3,
            blob_bytes: 6,
            keys: 2,
            rpcs: 100,
            rpc_p50_ms: 0.3,
            rpc_p99_ms: 30.1,
            started_unix_ms: 5,
            unsupported_calls: 2,
            save_path_refusals: 1,
            unverified: 7,
            bad_blobs: 1,
            refused_puts: 11,
            loads_cloned: 8,
            saves_cloned: 9,
            clone_fallbacks: 10,
            module_caches: 2,
            module_cache_bytes: 469_000_000,
            gradle_hits: 12,
            gradle_misses: 13,
            gradle_puts: 14,
            gradle_bytes_in: 15,
            gradle_bytes_out: 16,
            gradle_refused: 17,
            gradle_failed: 18,
            gradle_unauthorized: 19,
            gradle_connections_open: 20,
            gradle_artifacts_in_flight: 21,
            ..Default::default()
        }
    }

    #[test]
    fn the_fields_are_in_the_documented_order() {
        assert_eq!(
            fields(&reply()),
            "blobs=3 blob_bytes=6 keys=2 rpcs=100 rpc_p50_ms=0.300 rpc_p99_ms=30.100 refused_puts=11 unsupported_calls=2 save_path_refusals=1 unverified=7 bad_blobs=1 loads_cloned=8 saves_cloned=9 clone_fallbacks=10 module_caches=2 module_cache_bytes=469000000 gradle_hits=12 gradle_misses=13 gradle_puts=14 gradle_bytes_in=15 gradle_bytes_out=16 gradle_refused=17 gradle_failed=18 gradle_unauthorized=19 gradle_connections_open=20 gradle_artifacts_in_flight=21"
        );
    }

    #[test]
    fn a_status_line_follows_gradles_requests_and_the_rpcs() {
        assert_eq!(
            requests(&reply()),
            100 + 12 + 13 + 14 + 17 + 18 + 19,
            "bytes and gauges are no requests"
        );
    }
}
