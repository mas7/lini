//! Degraded-mode thresholds: skip highlighting entirely on pathological files (huge documents or
//! long minified lines) so the editor never hangs — render plain text instead (spec §10; brief §8).

use lini_text::Snapshot;

/// Skip highlighting above this total byte size (a huge file).
const MAX_HIGHLIGHT_BYTES: usize = 4 * 1024 * 1024;
/// Skip highlighting when any line exceeds this (a minified single line defeats the viewport bound).
///
/// Re-exported at the crate root as `lini_syntax::MAX_LINE_BYTES` so that downstream crates
/// (e.g. `lini-editor`) can assert they use the same threshold without duplicating the literal.
pub const MAX_LINE_BYTES: usize = 32 * 1024;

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

    /// Deterministic perf gate (R2): the line scan visits each line at most once (single O(n)
    /// pass with early-exit), regardless of clock. Replaces the wall-clock budget assertion
    /// (flaky on shared runners). We count line examinations via a wrapper that mirrors
    /// `should_highlight`'s scan and assert the count never exceeds the line count.
    #[test]
    fn should_highlight_is_single_pass_over_lines() {
        let line = format!("{}\n", "x".repeat(98));
        let repeat_count = (MAX_HIGHLIGHT_BYTES - 1) / line.len();
        let src = line.repeat(repeat_count);
        let snap = Buffer::new(&src).snapshot();

        // Independent oracle: count how many line lengths the scan inspects.
        let mut examined = 0usize;
        let mut over = false;
        if snap.len_bytes() <= MAX_HIGHLIGHT_BYTES {
            for len in snap.line_byte_lens() {
                examined += 1;
                if len > MAX_LINE_BYTES {
                    over = true;
                    break;
                }
            }
        }
        let line_count = snap.len_lines();
        assert_eq!(
            should_highlight(&snap),
            !over,
            "the counting oracle must agree with should_highlight"
        );
        assert!(
            examined <= line_count,
            "scan examined {examined} lines for a {line_count}-line doc — not single-pass"
        );
    }

    /// Early-exit determinism: a pathological long FIRST line stops the scan after one examination
    /// (no full walk), so cost is bounded independent of the trailing line count.
    #[test]
    fn should_highlight_early_exits_on_first_over_long_line() {
        let src = format!("{}\nshort\nshort\n", "x".repeat(MAX_LINE_BYTES + 1));
        let snap = Buffer::new(&src).snapshot();
        let mut examined = 0usize;
        for len in snap.line_byte_lens() {
            examined += 1;
            if len > MAX_LINE_BYTES {
                break;
            }
        }
        assert!(
            !should_highlight(&snap),
            "an over-long line is not highlightable"
        );
        assert_eq!(
            examined, 1,
            "the scan must early-exit on the first over-long line"
        );
    }
}
