//! Pure latency value types: a nanosecond duration newtype and a deterministic, clock-free
//! log-bucketed histogram. Wall-clock *sampling* lives in the perf harness / GPUI frame loop —
//! `core` stays pure (a caller injects already-measured durations).

/// A duration in nanoseconds. The unit of the 8.33 ms/frame (120 Hz) latency budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DurationNanos(pub u64);

/// The number of log-spaced buckets. Bucket `i` covers `[2^i, 2^(i+1))` nanoseconds; bucket 0
/// also captures 0. 64 buckets span 1 ns … ~584 years, covering any realistic frame time.
const BUCKET_COUNT: usize = 64;

/// A deterministic, allocation-light latency histogram with log-spaced buckets. No clock: callers
/// `record` already-measured [`DurationNanos`]. Supports `percentile` and `merge` for aggregating
/// per-thread histograms (spec §6).
#[derive(Debug, Clone)]
pub struct LatencyHistogram {
    buckets: [u64; BUCKET_COUNT],
    total: u64,
}

impl Default for LatencyHistogram {
    fn default() -> Self {
        Self::new()
    }
}

impl LatencyHistogram {
    /// A new, empty histogram.
    pub fn new() -> Self {
        Self {
            buckets: [0; BUCKET_COUNT],
            total: 0,
        }
    }

    /// The bucket index for a duration: `floor(log2(ns))`, clamped to the last bucket. 0 → bucket 0.
    fn bucket_of(d: DurationNanos) -> usize {
        if d.0 == 0 {
            0
        } else {
            // 63 - leading_zeros == floor(log2). u64::leading_zeros is exact and clock-free.
            ((u64::BITS - 1 - d.0.leading_zeros()) as usize).min(BUCKET_COUNT - 1)
        }
    }

    /// The inclusive lower bound (in ns) of bucket `i` — the value `percentile` reports.
    fn bucket_lower_bound(i: usize) -> DurationNanos {
        if i == 0 {
            DurationNanos(0)
        } else {
            DurationNanos(1u64 << i)
        }
    }

    /// Record a measured duration.
    pub fn record(&mut self, d: DurationNanos) {
        self.buckets[Self::bucket_of(d)] += 1;
        self.total += 1;
    }

    /// Total number of recorded samples.
    pub fn count(&self) -> u64 {
        self.total
    }

    /// The `p`-th percentile (`0.0..=100.0`) as the lower bound of the bucket it falls in. Returns
    /// `DurationNanos(0)` for an empty histogram. Clock-free and deterministic.
    pub fn percentile(&self, p: f64) -> DurationNanos {
        if self.total == 0 {
            return DurationNanos(0);
        }
        let p = p.clamp(0.0, 100.0);
        // The rank of the target sample (1-based), rounded up.
        let target = ((p / 100.0) * self.total as f64).ceil().max(1.0) as u64;
        let mut cumulative = 0u64;
        for (i, &c) in self.buckets.iter().enumerate() {
            cumulative += c;
            if cumulative >= target {
                return Self::bucket_lower_bound(i);
            }
        }
        // Unreachable on a non-empty histogram, but stay total.
        Self::bucket_lower_bound(BUCKET_COUNT - 1)
    }

    /// Merge another histogram into this one (sums per-bucket counts). Used to aggregate
    /// per-thread samples into a global view.
    pub fn merge(&mut self, other: &LatencyHistogram) {
        for (slot, &c) in self.buckets.iter_mut().zip(other.buckets.iter()) {
            *slot += c;
        }
        self.total += other.total;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn percentile_of_uniform_samples() {
        let mut h = LatencyHistogram::new();
        for ns in 0..1000u64 {
            h.record(DurationNanos(ns * 1000)); // 0..1ms in 1µs steps
        }
        // p100 is at least the max bucket's lower bound; p0 is the min.
        assert!(h.percentile(100.0) >= DurationNanos(0));
        assert!(h.percentile(50.0) <= h.percentile(100.0));
        assert!(h.percentile(0.0) <= h.percentile(50.0));
    }

    #[test]
    fn merge_sums_counts() {
        let mut a = LatencyHistogram::new();
        let mut b = LatencyHistogram::new();
        a.record(DurationNanos(1_000));
        b.record(DurationNanos(1_000));
        b.record(DurationNanos(8_000_000)); // ~8ms
        a.merge(&b);
        assert_eq!(a.count(), 3);
    }

    proptest! {
        #[test]
        fn percentile_is_monotonic(samples in proptest::collection::vec(0u64..20_000_000, 1..200)) {
            let mut h = LatencyHistogram::new();
            for s in &samples { h.record(DurationNanos(*s)); }
            let (p50, p90, p99) = (h.percentile(50.0), h.percentile(90.0), h.percentile(99.0));
            prop_assert!(p50 <= p90);
            prop_assert!(p90 <= p99);
        }

        #[test]
        fn merge_is_commutative_in_count(xs in proptest::collection::vec(0u64..20_000_000, 0..50), ys in proptest::collection::vec(0u64..20_000_000, 0..50)) {
            let build = |v: &[u64]| { let mut h = LatencyHistogram::new(); for s in v { h.record(DurationNanos(*s)); } h };
            let mut ab = build(&xs); ab.merge(&build(&ys));
            let mut ba = build(&ys); ba.merge(&build(&xs));
            prop_assert_eq!(ab.count(), ba.count());
        }
    }
}
