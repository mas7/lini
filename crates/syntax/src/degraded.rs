//! Degraded-mode thresholds: skip highlighting entirely on pathological files (huge documents or
//! long minified lines) so the editor never hangs — render plain text instead (spec §10; brief §8).

use lini_text::Snapshot;

/// Skip highlighting above this total byte size (a huge file).
const MAX_HIGHLIGHT_BYTES: usize = 4 * 1024 * 1024;
/// Skip highlighting when any line exceeds this (a minified single line defeats the viewport bound).
const MAX_LINE_BYTES: usize = 32 * 1024;

/// Whether `snapshot` is safe to highlight, or so pathological that the editor should render it plain.
///
/// Checks two conditions (both must pass):
/// 1. The total byte length is ≤ `MAX_HIGHLIGHT_BYTES` (O(1), checked first so huge files
///    short-circuit before touching individual lines).
/// 2. No single line exceeds `MAX_LINE_BYTES` (a minified single-line file defeats the viewport
///    bound and stalls the parser).
///
/// The line scan is a **single O(n) pass** — `Snapshot::line_byte_lens()` uses ropey's linear
/// B-tree walk (O(1) amortised per line), so the total cost is O(n) with an early-exit on the
/// first over-long line. This avoids the previous O(n·log n) approach of calling `point_to_byte`
/// twice per line (each call descends the B-tree in O(log n)).
pub fn should_highlight(snapshot: &Snapshot) -> bool {
    if snapshot.len_bytes() > MAX_HIGHLIGHT_BYTES {
        return false;
    }
    for line_len in snapshot.line_byte_lens() {
        if line_len > MAX_LINE_BYTES {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Buffer;

    #[test]
    fn normal_file_is_highlighted() {
        assert!(should_highlight(&Buffer::new("fn main() {}\n").snapshot()));
    }

    #[test]
    fn pathological_long_line_is_skipped() {
        // A single minified line longer than MAX_LINE_BYTES (exercises the LAST-line clamp path).
        let long = "x".repeat(MAX_LINE_BYTES + 1);
        assert!(!should_highlight(&Buffer::new(&long).snapshot()));
    }

    #[test]
    fn long_last_line_after_short_lines_is_skipped() {
        // Guards the clamp: a long line as the final line must still be detected.
        let src = format!("a\nb\n{}", "x".repeat(MAX_LINE_BYTES + 1));
        assert!(!should_highlight(&Buffer::new(&src).snapshot()));
    }

    /// Perf gate: `should_highlight` on a ~3.9 MiB short-line buffer must finish under budget.
    ///
    /// This document is just under the `MAX_HIGHLIGHT_BYTES` threshold (~4 MiB), so the
    /// full O(n) line scan executes. In release builds the budget is 8 ms (the 8.33 ms UI-thread
    /// budget); in debug builds we allow 500 ms (unoptimised ropey is much slower) — this still
    /// catches O(n²) regressions that would blow past seconds, while not making CI fragile.
    ///
    /// The check now runs off-thread (see `spawn_reparse`), so it no longer blocks the UI
    /// thread at all — but verifying the scan stays linear is still useful.
    #[test]
    fn should_highlight_perf_under_budget_on_large_file() {
        // Build a ~3.9 MiB file with short lines (≈ 100 bytes each → ~40 000 lines).
        // Total bytes stay under MAX_HIGHLIGHT_BYTES (4 MiB) so the full scan runs.
        let line = format!("{}\n", "x".repeat(98)); // 99 bytes per line incl. \n
        let repeat_count = (MAX_HIGHLIGHT_BYTES - 1) / line.len();
        let src = line.repeat(repeat_count);
        assert!(
            src.len() < MAX_HIGHLIGHT_BYTES,
            "sanity: {len} bytes must be under MAX_HIGHLIGHT_BYTES",
            len = src.len()
        );

        let snap = Buffer::new(&src).snapshot();
        let start = std::time::Instant::now();
        let result = should_highlight(&snap);
        let elapsed = start.elapsed();

        assert!(result, "a ~3.9 MiB short-line file must be highlightable");

        // Release: 8 ms (matches the 8.33 ms UI-thread frame budget).
        // Debug: 500 ms (unoptimised ropey runs ~8× slower; still catches O(n²) regressions).
        #[cfg(debug_assertions)]
        let budget_ms = 500u128;
        #[cfg(not(debug_assertions))]
        let budget_ms = 8u128;

        assert!(
            elapsed.as_millis() < budget_ms,
            "should_highlight took {elapsed:?} — exceeds {budget_ms} ms budget on a {len}-byte file",
            len = src.len()
        );
    }
}
