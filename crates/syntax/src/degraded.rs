//! Degraded-mode thresholds: skip highlighting entirely on pathological files (huge documents or
//! long minified lines) so the editor never hangs — render plain text instead (spec §10; brief §8).

use lini_text::Snapshot;

/// Skip highlighting above this total byte size (a huge file).
const MAX_HIGHLIGHT_BYTES: usize = 4 * 1024 * 1024;
/// Skip highlighting when any line exceeds this (a minified single line defeats the viewport bound).
const MAX_LINE_BYTES: usize = 32 * 1024;

/// Whether `snapshot` is safe to highlight, or so pathological that the editor should render it plain.
/// O(lines), but cheap in practice: normal files have short lines (fast per-line); pathological files
/// have few lines and short-circuit on the first over-long line.
pub fn should_highlight(snapshot: &Snapshot) -> bool {
    if snapshot.len_bytes() > MAX_HIGHLIGHT_BYTES {
        return false;
    }
    let lines = snapshot.len_lines();
    for row in 0..lines {
        let start = snapshot.point_to_byte(lini_core::Point { row, col: 0 });
        // point_to_byte clamps a past-end row, so use len_bytes for the last line.
        let end = if row + 1 < lines {
            snapshot.point_to_byte(lini_core::Point {
                row: row + 1,
                col: 0,
            })
        } else {
            snapshot.len_bytes()
        };
        if end.saturating_sub(start) > MAX_LINE_BYTES {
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
}
