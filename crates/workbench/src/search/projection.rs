//! Pure, framework-free layout math + row flattening for the content-search results list
//! (spec D10a/D11). Mirrors [`crate::explorer::projection`] exactly: pixel quantities are plain
//! `f32` **logical pixels** and this module imports NO `gpui` types, so it compiles and unit-tests
//! headlessly without building the GPU stack. The element converts `f32` ↔ `gpui::Pixels` at the
//! boundary. This is the State/View seam: all layout + flattening logic lives here, deterministic
//! and testable.
//!
//! The results model is an ordered list of [`FileGroup`]s (one per file, in arrival order).
//! [`flatten`] turns that grouped model into a flat `Vec<ResultRow>` — a file-**header** row
//! followed by one **match** row per hit — which is the row sequence the virtualizing element
//! realizes O(visible) of.

use lini_search::Match;
use std::path::PathBuf;

pub use crate::virtualization::{
    floor_char_boundary, row_top, visible_rows, Viewport, VisibleRows, FONT_SIZE_PX, ROW_HEIGHT_PX,
};

// ── Results model ──────────────────────────────────────────────────────────────

/// One file's worth of streamed matches, in arrival order.
///
/// The results model is `Vec<FileGroup>`: groups are appended as batches stream in, and matches
/// are appended to the trailing group when a batch continues the same file (the sequential walk
/// emits a file's hits contiguously). See [`crate::search::panel::SearchPanel`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileGroup {
    /// Absolute path of the file these matches belong to.
    pub path: PathBuf,
    /// The hits for this file, in the order the engine emitted them.
    pub matches: Vec<Match>,
}

/// A single flattened results row: either a file header or one match line.
///
/// Flattening preserves group order: each group contributes a [`ResultRow::Header`] immediately
/// followed by one [`ResultRow::Match`] per hit. The element shapes only the visible subset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultRow {
    /// A file-header row for the group at `group_index`.
    Header {
        /// Index into the `Vec<FileGroup>` this header names.
        group_index: usize,
    },
    /// A match row: the `match_index`-th hit of the group at `group_index`.
    Match {
        /// Index into the `Vec<FileGroup>` this match belongs to.
        group_index: usize,
        /// Index into `FileGroup::matches` of the hit this row renders.
        match_index: usize,
    },
}

/// Flatten the grouped results model into the flat row sequence the element virtualizes over.
///
/// For each group in order: one [`ResultRow::Header`] then one [`ResultRow::Match`] per hit.
/// O(total rows) — called once per model change by the view, NEVER inside `prepaint` (only the
/// visible window of the returned slice is ever shaped).
pub fn flatten(groups: &[FileGroup]) -> Vec<ResultRow> {
    let total: usize = groups.iter().map(|g| g.matches.len() + 1).sum();
    let mut rows = Vec::with_capacity(total);
    for (group_index, group) in groups.iter().enumerate() {
        rows.push(ResultRow::Header { group_index });
        for match_index in 0..group.matches.len() {
            rows.push(ResultRow::Match {
                group_index,
                match_index,
            });
        }
    }
    rows
}

// ── Inline highlight span ───────────────────────────────────────────────────────

/// The in-line byte span of a match within its `line_text` snippet, clamped to the snippet AND
/// snapped to UTF-8 char boundaries.
///
/// `lini_search::Match` carries `col` (1-based byte column of the match start within the line)
/// and `byte_range` (ABSOLUTE file offsets). The in-line highlight is therefore
/// `[col - 1, col - 1 + (byte_range.end - byte_range.start))`, defensively clamped to
/// `[0, snippet.len()]` so a snippet truncated/normalized differently from the original line can
/// never produce an out-of-range run. BOTH ends are then floored to the snippet's nearest char
/// boundary: a `col`/`byte_range` that lands mid-codepoint (e.g. inside the 2-byte `é` of
/// `"café x"`) would otherwise build a `TextRun` whose `len` slices a UTF-8 codepoint, panicking
/// the platform shaper on the draw path (the same class as the prior B1 blocker — see
/// `editor::element::build_text_runs`). Returns `None` when the resulting span is empty after
/// clamping and snapping (nothing to highlight).
pub fn highlight_span(m: &Match, snippet: &str) -> Option<std::ops::Range<usize>> {
    let snippet_len = snippet.len();
    let raw_start = (m.col.saturating_sub(1)) as usize;
    let len = m.byte_range.end.saturating_sub(m.byte_range.start);
    // Floor start and end INDEPENDENTLY from the raw (pre-floor) start so that flooring
    // start never silently shortens the highlight: end is derived from raw_start + len,
    // not from the already-floored start. Both are then boundary-safe and snippet-clamped.
    let start = floor_char_boundary(snippet, raw_start.min(snippet_len));
    let end = floor_char_boundary(snippet, raw_start.saturating_add(len).min(snippet_len));
    if start >= end {
        None
    } else {
        Some(start..end)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use proptest::prelude::*;
    use std::path::PathBuf;

    fn vp(scroll: f32, height: f32, rh: f32) -> Viewport {
        Viewport {
            scroll_top_rows: scroll,
            height,
            row_height: rh,
            width: 300.0,
        }
    }

    fn mk_match(
        path: &str,
        line: u32,
        col: u32,
        span: std::ops::Range<usize>,
        text: &str,
    ) -> Match {
        Match {
            path: PathBuf::from(path),
            line,
            col,
            byte_range: span,
            line_text: text.to_owned(),
        }
    }

    fn group(path: &str, n: usize) -> FileGroup {
        FileGroup {
            path: PathBuf::from(path),
            matches: (0..n)
                .map(|i| mk_match(path, i as u32 + 1, 1, 0..3, "abc def"))
                .collect(),
        }
    }

    // ── flatten ────────────────────────────────────────────────────────────────

    #[test]
    fn flatten_emits_header_then_matches_per_group() {
        let groups = vec![group("/a.rs", 2), group("/b.rs", 1)];
        let rows = flatten(&groups);
        // group 0: header + 2 matches; group 1: header + 1 match = 5 rows.
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0], ResultRow::Header { group_index: 0 });
        assert_eq!(
            rows[1],
            ResultRow::Match {
                group_index: 0,
                match_index: 0
            }
        );
        assert_eq!(
            rows[2],
            ResultRow::Match {
                group_index: 0,
                match_index: 1
            }
        );
        assert_eq!(rows[3], ResultRow::Header { group_index: 1 });
        assert_eq!(
            rows[4],
            ResultRow::Match {
                group_index: 1,
                match_index: 0
            }
        );
    }

    #[test]
    fn flatten_empty_model_is_empty() {
        assert!(flatten(&[]).is_empty());
    }

    #[test]
    fn flatten_group_with_no_matches_is_just_a_header() {
        // A group can momentarily exist with no matches only if constructed so; flatten still emits
        // exactly its header. (The panel never builds an empty group, but flatten must be total.)
        let groups = vec![FileGroup {
            path: PathBuf::from("/empty.rs"),
            matches: Vec::new(),
        }];
        let rows = flatten(&groups);
        assert_eq!(rows, vec![ResultRow::Header { group_index: 0 }]);
    }

    // ── highlight_span ─────────────────────────────────────────────────────────

    #[test]
    fn highlight_span_maps_col_and_len_to_inline_offset() {
        // "xx hello": match "hello" starts at byte 3 → col 4; absolute range width 5.
        let m = mk_match("/a.rs", 1, 4, 100..105, "xx hello");
        let span = highlight_span(&m, "xx hello").expect("non-empty span");
        assert_eq!(span, 3..8, "col-1=3, len=5 → 3..8 over the snippet");
        assert_eq!(&"xx hello"[span], "hello");
    }

    #[test]
    fn highlight_span_clamps_to_snippet_length() {
        // A match whose computed end runs past a (shorter) snippet must clamp, never panic.
        let m = mk_match("/a.rs", 1, 6, 200..211, "abcdef"); // col 6 → start 5, len 11 → end 16
        let span = highlight_span(&m, "abcdef").expect("clamped non-empty span");
        assert_eq!(span, 5..6, "start clamps to 5, end clamps to snippet len 6");
    }

    #[test]
    fn highlight_span_empty_when_start_past_end() {
        // col beyond the snippet → start clamps to len, end clamps to len → empty → None.
        let m = mk_match("/a.rs", 1, 99, 300..305, "abc");
        assert!(highlight_span(&m, "abc").is_none());
    }

    #[test]
    fn highlight_span_snaps_both_ends_to_char_boundaries() {
        // F3 regression: "café x" = c a f é(2 bytes: 3..5)  x  — bytes:
        //   0:c 1:a 2:f 3..5:é 5:' ' 6:x. A match whose clamped span END lands at byte 4 (mid-é)
        //   must floor to byte 3 (the é's start), never split the 2-byte codepoint.
        let snippet = "café x";
        // col 1 → start 0; len 4 → raw end 4 (INSIDE é). Both ends must snap to char boundaries.
        let m = mk_match("/a.rs", 1, 1, 0..4, snippet);
        let span = highlight_span(&m, snippet).expect("non-empty after snapping");
        assert!(
            snippet.is_char_boundary(span.start),
            "start {} splits a codepoint in {snippet:?}",
            span.start
        );
        assert!(
            snippet.is_char_boundary(span.end),
            "end {} splits a codepoint in {snippet:?}",
            span.end
        );
        // The raw end (4) floors to 3 (é starts at 3), so the highlight is "caf".
        assert_eq!(span, 0..3);
        assert_eq!(&snippet[span], "caf");
    }

    #[test]
    fn highlight_span_preserves_match_width_on_multibyte_snippet() {
        // "café x": 'é' is 2 bytes (bytes 3..5). A match on " x" starts at col 6 (byte 5),
        // width 2 → must yield bytes 5..7 unchanged (start is already a char boundary).
        // Under the old code: start was floored from byte 5 (already boundary → 5),
        // then end = start(5) + len(2) = 7. In this case both give the same result.
        // The REAL regression is when start floors DOWN: a col landing at byte 4 (mid-é)
        // floors start to 3 but raw_start+len = 4+2 = 6 ≠ 3+2 = 5, so the old end (5)
        // was shorter by 1 byte than the faithful end (6).
        let snippet = "café x";
        // Match " x" at col 6 (byte 5), absolute width 2.
        let m = mk_match("/x", 1, 6, 100..102, snippet);
        let span = highlight_span(&m, snippet).expect("non-empty span");
        assert_eq!(
            span,
            5..7,
            "two-byte match width preserved on a char boundary"
        );
        assert_eq!(&snippet[span], " x");

        // A col landing MID-codepoint (byte 4 = inside é): old code would compute
        // end = floor(4) + 2 = 3 + 2 = 5; new code computes end = floor(4 + 2) = floor(6) = 6.
        let m2 = mk_match("/x", 1, 5, 100..102, snippet); // col 5 → raw_start 4 (mid-é)
        let span2 = highlight_span(&m2, snippet).expect("non-empty");
        // end must be floor(raw_start(4) + len(2)) = floor(6) = 6 (char boundary).
        assert_eq!(
            span2.end, 6,
            "end computed from raw_start, not floored start"
        );
        assert!(
            snippet.is_char_boundary(span2.start),
            "start is a char boundary"
        );
        assert!(
            snippet.is_char_boundary(span2.end),
            "end is a char boundary"
        );
        assert!(span2.end <= snippet.len());
    }

    // ── viewport geometry (mirrors explorer::projection unit tests) ─────────────

    #[test]
    fn visible_rows_clamps_and_keeps_partial_edges() {
        let vr = visible_rows(&vp(5.5, 220.0, 22.0), 100);
        assert_eq!(vr.start, 5);
        assert_eq!(vr.end, 16);
    }

    #[test]
    fn visible_rows_empty_doc_is_empty_window() {
        assert_eq!(
            visible_rows(&vp(0.0, 220.0, 22.0), 0),
            VisibleRows { start: 0, end: 0 }
        );
    }

    #[test]
    fn visible_rows_zero_row_height_returns_empty() {
        assert_eq!(
            visible_rows(&vp(0.0, 220.0, 0.0), 50),
            VisibleRows { start: 0, end: 0 }
        );
    }

    #[test]
    fn row_top_at_zero_scroll_equals_row_times_height() {
        let top = row_top(&vp(0.0, 440.0, 22.0), 3);
        assert!((top - 66.0).abs() < 1e-3, "got {top}");
    }

    proptest! {
        #[test]
        fn visible_rows_never_exceeds_row_count(
            scroll in 0.0f32..1000.0,
            height in 1.0f32..2000.0,
            rh in 1.0f32..80.0,
            rows in 0usize..5000
        ) {
            let vr = visible_rows(&vp(scroll, height, rh), rows);
            prop_assert!(vr.start <= vr.end);
            prop_assert!(vr.end <= rows);
        }

        #[test]
        fn visible_count_at_most_rows_in_view_plus_one(
            scroll in 0.0f32..1000.0,
            height in 1.0f32..2000.0,
            rh in 1.0f32..80.0,
            rows in 1usize..5000
        ) {
            let v = vp(scroll, height, rh);
            let vr = visible_rows(&v, rows);
            let count = vr.end - vr.start;
            let max_visible = (v.height / v.row_height).ceil() as usize + 1;
            prop_assert!(count <= max_visible, "count={count} max={max_visible}");
        }

        #[test]
        fn flatten_total_matches_headers_plus_hits(
            counts in prop::collection::vec(0usize..6, 0..5)
        ) {
            let groups: Vec<FileGroup> = counts
                .iter()
                .enumerate()
                .map(|(i, &n)| group(&format!("/f{i}.rs"), n))
                .collect();
            let rows = flatten(&groups);
            let expected: usize = counts.iter().map(|&n| n + 1).sum();
            prop_assert_eq!(rows.len(), expected);
            // The header count equals the group count.
            let headers = rows.iter().filter(|r| matches!(r, ResultRow::Header { .. })).count();
            prop_assert_eq!(headers, groups.len());
        }
    }
}
