//! The service's own RPC latency, server side, for L1's and L2's gate: a fixed histogram of 100 µs buckets to 100 ms,
//! cumulative since start, reported by `Stats`, the status line and the line when the service drains (`stats.rs`),
//! which the drivers read from `--log` by its `rpc_p99_ms=`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
/// 100 µs: a tenth of the sample's p50 (0.4 to 1.3 ms, the Python stand-in), fine enough for an 8 ms gate.
const WIDTH_US: u64 = 100;
/// 1,000 buckets to 100 ms and one for everything slower.
const BUCKETS: usize = 1001;

pub(super) struct Latency {
    buckets: Vec<AtomicU64>,
    max_us: AtomicU64,
}

#[derive(Debug, PartialEq)]
pub(super) struct Summary {
    pub n: u64,
    /// The upper edge of the bucket holding the quantile, in µs; the overflow bucket reports the maximum.
    pub p50_us: u64,
    pub p99_us: u64,
    pub max_us: u64,
}

impl Latency {
    pub(super) fn new() -> Latency {
        Latency {
            buckets: (0..BUCKETS).map(|_| AtomicU64::new(0)).collect(),
            max_us: AtomicU64::new(0),
        }
    }

    pub(super) fn record(&self, d: Duration) {
        let us = d.as_micros().min(u64::MAX as u128) as u64;
        let i = ((us / WIDTH_US) as usize).min(BUCKETS - 1);
        self.buckets[i].fetch_add(1, Ordering::Relaxed);
        self.max_us.fetch_max(us, Ordering::Relaxed);
    }

    /// The counts since start in OpenTelemetry's explicit buckets of `bounds_us` (ascending, each a multiple of
    /// `WIDTH_US`): `[i]` is the RPCs under `bounds_us[i]` and at or over the bound before, the last those at or over
    /// the last bound, so one more count than bounds. A bucket's values are under its edge, as `summary` reports them.
    pub(super) fn counts(&self, bounds_us: &[u64]) -> Vec<u64> {
        let mut out = vec![0; bounds_us.len() + 1];
        for (i, b) in self.buckets.iter().enumerate() {
            let below = (i as u64 + 1) * WIDTH_US;
            let at = if i == BUCKETS - 1 {
                bounds_us.len()
            } else {
                bounds_us.partition_point(|&edge| edge < below)
            };
            out[at] += b.load(Ordering::Relaxed);
        }
        out
    }

    /// All zeros before the first RPC.
    pub(super) fn summary(&self) -> Summary {
        let counts: Vec<u64> = self
            .buckets
            .iter()
            .map(|b| b.load(Ordering::Relaxed))
            .collect();
        let n: u64 = counts.iter().sum();
        let max_us = self.max_us.load(Ordering::Relaxed);
        let quantile = |q_per_mille: u64| {
            let rank = (n * q_per_mille).div_ceil(1000);
            let mut seen = 0;
            for (i, c) in counts.iter().enumerate() {
                seen += c;
                if seen >= rank {
                    return if i == BUCKETS - 1 {
                        max_us
                    } else {
                        (i as u64 + 1) * WIDTH_US
                    };
                }
            }
            max_us
        };
        if n == 0 {
            return Summary {
                n,
                p50_us: 0,
                p99_us: 0,
                max_us,
            };
        }
        Summary {
            n,
            p50_us: quantile(500),
            p99_us: quantile(990),
            max_us,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_recorded_summarises_as_zeros() {
        let s = Latency::new().summary();
        assert_eq!(
            s,
            Summary {
                n: 0,
                p50_us: 0,
                p99_us: 0,
                max_us: 0
            }
        );
    }

    /// 100 RPCs: 98 at 0.25 ms, one at 7.95 ms, one at 0.5 s. The 50th and 99th ranks fall in the 0.2-0.3 ms and
    /// 7.9-8.0 ms buckets, reported by their upper edges; the slow one is past the last bucket and only the max says it.
    #[test]
    fn quantiles_are_bucket_edges_and_the_overflow_reports_the_max() {
        let l = Latency::new();
        for _ in 0..98 {
            l.record(Duration::from_micros(250));
        }
        l.record(Duration::from_micros(7950));
        l.record(Duration::from_millis(500));
        let s = l.summary();
        assert_eq!(
            s,
            Summary {
                n: 100,
                p50_us: 300,
                p99_us: 8000,
                max_us: 500_000
            }
        );
    }

    #[test]
    fn a_quantile_in_the_overflow_bucket_is_the_max() {
        let l = Latency::new();
        l.record(Duration::from_millis(150));
        l.record(Duration::from_millis(120));
        let s = l.summary();
        assert_eq!(
            (s.n, s.p50_us, s.p99_us, s.max_us),
            (2, 150_000, 150_000, 150_000)
        );
    }

    /// 0.25 ms and 0.95 ms under the 1 ms bound, 1 ms itself and 7.95 ms under 8 ms, 8 ms over it, 0.5 s past the
    /// histogram's last bucket: in the last count whatever the bounds.
    #[test]
    fn counts_fall_in_the_bound_above_and_the_overflow_in_the_last() {
        let l = Latency::new();
        for us in [250, 950, 1000, 7950, 8000, 500_000] {
            l.record(Duration::from_micros(us));
        }
        assert_eq!(l.counts(&[1000, 8000]), vec![2, 2, 2]);
        assert_eq!(
            l.counts(&[1000, 8000, 100_000, 200_000]),
            vec![2, 2, 1, 0, 1]
        );
        assert_eq!(l.counts(&[]), vec![6]);
        assert_eq!(Latency::new().counts(&[1000]), vec![0, 0]);
    }

    #[test]
    fn a_bucket_edge_belongs_to_the_bucket_above() {
        let l = Latency::new();
        l.record(Duration::from_micros(99));
        assert_eq!(l.summary().p50_us, 100);
        let l = Latency::new();
        l.record(Duration::from_micros(100));
        assert_eq!(l.summary().p50_us, 200);
    }
}
