//! A dev-only frame-time HUD overlay (spec §10): renders frame ms / p99 fed by a
//! `core::latency::LatencyHistogram`. Feature-gated (`dev-hud`) so it never ships in a normal build;
//! the histogram is a pure value type (the clock is the view's frame callback, injected here).
//!
//! `DurationNanos` is pure nanoseconds — no `as_millis_f64` accessor exists; we convert via
//! `d.0 as f64 / 1_000_000.0` inline. `LatencyHistogram::percentile` returns a `DurationNanos`.

#[cfg(any(test, feature = "dev-hud"))]
use core::fmt::Write as _;
#[cfg(any(test, feature = "dev-hud"))]
use lini_core::latency::LatencyHistogram;

/// Convert a [`lini_core::latency::DurationNanos`] to milliseconds as `f64`.
/// `DurationNanos.0` is nanoseconds; 1 ms = 1 000 000 ns.
#[cfg(any(test, feature = "dev-hud"))]
#[inline]
fn nanos_to_ms(d: lini_core::latency::DurationNanos) -> f64 {
    d.0 as f64 / 1_000_000.0
}

/// Format the HUD label from a latency histogram: p50 + p99 frame time in milliseconds.
/// Pure (no clock) — the histogram is fed elsewhere; this only formats.
#[cfg(any(test, feature = "dev-hud"))]
pub fn hud_label(hist: &LatencyHistogram) -> String {
    let mut s = String::new();
    let _ = write!(
        s,
        "frame p50 {:.2}ms  p99 {:.2}ms",
        nanos_to_ms(hist.percentile(50.0)),
        nanos_to_ms(hist.percentile(99.0)),
    );
    s
}

/// The HUD element: a small translucent badge rendered in the corner. Only compiled under `dev-hud`.
#[cfg(feature = "dev-hud")]
pub fn hud(hist: &LatencyHistogram) -> impl gpui::IntoElement {
    use gpui::{div, prelude::*, rgb};
    div()
        .absolute()
        .top_2()
        .right_2()
        .bg(rgb(0x000000))
        .child(hud_label(hist))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_core::latency::{DurationNanos, LatencyHistogram};

    #[test]
    fn hud_label_reports_percentiles() {
        let mut h = LatencyHistogram::default();
        // ~8 ms in nanoseconds (8_000_000 ns). No `from_millis` exists; use raw nanoseconds.
        for _ in 0..100 {
            h.record(DurationNanos(8_000_000));
        }
        let label = hud_label(&h);
        assert!(
            label.contains("p50") && label.contains("p99") && label.contains("ms"),
            "got {label}"
        );
    }

    #[test]
    fn hud_label_empty_histogram_formats_zero() {
        let h = LatencyHistogram::default();
        let label = hud_label(&h);
        // An empty histogram returns DurationNanos(0) for any percentile → 0.00ms.
        assert!(label.contains("0.00ms"), "got {label}");
    }
}
