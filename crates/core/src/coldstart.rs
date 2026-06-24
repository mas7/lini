//! Cold-start (main→first-paint) latency recorder (R3). `core` stays pure: the caller measures
//! the wall-clock span (a `std::time::Instant` in the binary) and injects the already-measured
//! [`DurationNanos`]; this type just records the single first-paint sample into a histogram and
//! reports it. No clock here. **Informational in Phase 5.1** — no CI gate (Phase 6 owns that).

use crate::latency::{DurationNanos, LatencyHistogram};

/// Records the one-shot main→first-paint latency. [`ColdStart::record_first_paint`] is idempotent
/// after the first call (only the FIRST frame is the cold-start frame); later calls are ignored.
///
/// # Why pure / clock-free
///
/// `core` is L0: no clock, no I/O, no random. The binary (`lini`) captures the monotonic start
/// time before entering the GPUI run loop and hands the elapsed [`DurationNanos`] to this type.
/// All tests are therefore fully deterministic — just pass fixed durations.
#[derive(Debug, Clone, Default)]
pub struct ColdStart {
    first_paint: Option<DurationNanos>,
    hist: LatencyHistogram,
}

impl ColdStart {
    /// A new, unrecorded cold-start tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Record the main→first-paint span (caller-measured). No-op after the first call; only the
    /// very first frame is the cold-start frame.
    pub fn record_first_paint(&mut self, span: DurationNanos) {
        if self.first_paint.is_none() {
            self.first_paint = Some(span);
            self.hist.record(span);
        }
    }

    /// The recorded first-paint span, if any.
    pub fn first_paint(&self) -> Option<DurationNanos> {
        self.first_paint
    }

    /// The histogram (one sample after `record_first_paint`), for percentile/merge parity with
    /// the rest of the perf surface.
    pub fn histogram(&self) -> &LatencyHistogram {
        &self.hist
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn records_first_paint_once() {
        let mut cs = ColdStart::new();
        assert!(cs.first_paint().is_none(), "no sample before record");
        cs.record_first_paint(DurationNanos(5_000_000)); // 5 ms
        assert_eq!(cs.first_paint(), Some(DurationNanos(5_000_000)));
        // Idempotent: a later frame does not overwrite the cold-start sample.
        cs.record_first_paint(DurationNanos(99_000_000));
        assert_eq!(
            cs.first_paint(),
            Some(DurationNanos(5_000_000)),
            "only the first paint is the cold-start sample"
        );
        assert_eq!(cs.histogram().count(), 1, "exactly one sample recorded");
    }

    #[test]
    fn percentile_reflects_the_single_sample() {
        let mut cs = ColdStart::new();
        cs.record_first_paint(DurationNanos(8_000_000)); // 8 ms
                                                         // The one sample lands in its log bucket; p100 lower bound is <= the sample.
        assert!(cs.histogram().percentile(100.0) <= DurationNanos(8_000_000));
        assert!(cs.histogram().percentile(100.0) > DurationNanos(0));
    }

    #[test]
    fn new_has_no_sample() {
        let cs = ColdStart::new();
        assert!(cs.first_paint().is_none());
        assert_eq!(cs.histogram().count(), 0);
    }

    #[test]
    fn histogram_empty_before_record() {
        let cs = ColdStart::default();
        assert_eq!(cs.histogram().percentile(50.0), DurationNanos(0));
    }
}
