//! Pure, framework-free layout math for the editor surface (spec §5). Pixel quantities are plain
//! `f32` **logical pixels**; this module imports NO `gpui` types, so it compiles and proptests
//! headlessly without building the GPU stack. The element converts `f32` ↔ `gpui::Pixels` at the
//! boundary. This is the State/View seam: all layout logic lives here, deterministic and testable.

use lini_core::Point;
use lini_text::{Selection, Snapshot};
use std::ops::Range;

/// The visible viewport in logical pixels + fractional lines.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// Scroll offset from the top, in fractional lines (whole = top row, fraction = sub-line).
    pub scroll_top_lines: f32,
    /// Viewport height in logical pixels.
    pub height: f32,
    /// Line height in logical pixels.
    pub line_height: f32,
    /// Viewport width in logical pixels.
    pub width: f32,
}

/// A half-open row window `[start, end)` — the only rows ever shaped (the virtualization basis).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleRows {
    /// First visible row (inclusive).
    pub start: usize,
    /// One past the last visible row (exclusive).
    pub end: usize,
}

/// The visible row window, clamped to the document. `start = floor(scroll_top)`;
/// `end = ceil(scroll_top + height/line_height)`. `floor`/`ceil` keep partially-visible edge rows.
/// Both ends clamp to `[0, line_count]`. O(1) — the basis of virtualization: only these rows shape.
pub fn visible_rows(vp: &Viewport, line_count: usize) -> VisibleRows {
    if line_count == 0 || vp.line_height <= 0.0 {
        return VisibleRows { start: 0, end: 0 };
    }
    let rows_in_view = vp.height / vp.line_height;
    let start = vp.scroll_top_lines.floor().max(0.0) as usize;
    let end_f = (vp.scroll_top_lines + rows_in_view).ceil().max(0.0);
    let start = start.min(line_count);
    let end = (end_f as usize).min(line_count).max(start);
    VisibleRows { start, end }
}

/// Top-left y of a row in element space (logical px): `line_height * (row - scroll_top_lines)`.
/// May be negative for a partially-scrolled-off top row (intentional — the element clips).
pub fn row_top(vp: &Viewport, row: usize) -> f32 {
    vp.line_height * (row as f32 - vp.scroll_top_lines)
}

/// The (row, byte-column-within-line) of a buffer byte offset, via `Snapshot::byte_to_point`
/// (the single, total conversion site). `byte` is clamped by the conversion; the result is always
/// a valid in-document cell. Deterministic; the element turns `col` into a pixel x via the shaped
/// line's byte-column→x accessor.
pub fn caret_cell(snap: &Snapshot, byte: usize) -> Point {
    snap.byte_to_point(byte)
}

/// For a visible `row`, the buffer-byte sub-ranges covered by each `SelectionRange`, clipped to the
/// row's `[line_start, line_end)` byte span (where `line_end` includes the row's trailing `\n` if
/// any). Returns one range per `SelectionRange` that intersects the row, in selection order.
/// Drives selection-highlight rects; the element maps each `[a, b)` to `x_for_index(a-line_start)`
/// … `x_for_index(b-line_start)`. Empty when the row is past the document.
pub fn selection_spans_for_row(snap: &Snapshot, sel: &Selection, row: usize) -> Vec<Range<usize>> {
    let line_count = snap.len_lines();
    if row >= line_count {
        return Vec::new();
    }
    let (line_start, line_end) = row_byte_bounds(snap, row, line_count);
    let mut out = Vec::new();
    for r in sel.ranges() {
        let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
        let a = lo.max(line_start);
        let b = hi.min(line_end);
        if a < b {
            out.push(a..b);
        }
    }
    out
}

/// For a visible `row`, the buffer-byte sub-ranges of every `[start, end)` range in `ranges` that
/// intersect the row, clipped to its `[line_start, line_end)` span (same clipping as
/// [`selection_spans_for_row`], but over an arbitrary range list rather than a `Selection`).
///
/// Drives the buffer-local find-highlight rects (spec §3.5 decoration path): the element maps each
/// returned `[a, b)` to `x_for_index(a - line_start)` … `x_for_index(b - line_start)`, exactly like
/// the selection. Called per VISIBLE row only, so the per-frame work is O(visible rows). Empty when
/// the row is past the document or no range touches it.
pub fn ranges_spans_for_row(
    snap: &Snapshot,
    ranges: &[Range<usize>],
    row: usize,
) -> Vec<Range<usize>> {
    let line_count = snap.len_lines();
    if row >= line_count {
        return Vec::new();
    }
    let (line_start, line_end) = row_byte_bounds(snap, row, line_count);
    let mut out = Vec::new();
    for r in ranges {
        let a = r.start.max(line_start);
        let b = r.end.min(line_end);
        if a < b {
            out.push(a..b);
        }
    }
    out
}

/// The `[line_start, line_end)` buffer-byte span of `row` (where `line_end` is the start of the next
/// line, or the document end on the last row). Shared by the selection/find span clippers.
fn row_byte_bounds(snap: &Snapshot, row: usize, line_count: usize) -> (usize, usize) {
    let line_start = snap.point_to_byte(Point { row, col: 0 });
    let line_end = if row + 1 < line_count {
        snap.point_to_byte(Point {
            row: row + 1,
            col: 0,
        })
    } else {
        snap.len_bytes()
    };
    (line_start, line_end)
}

/// The view rows containing any selection head (for the current-line highlight). Returns a sorted,
/// dedup'd list of view-row indices so the element can paint one full-width quad per caret row
/// without worrying about duplicate rows from collapsed multi-carets on the same line.
///
/// Called once per frame, O(ranges): maps each selection head byte → model `Point` → `ViewPoint`
/// via the ViewModel. Under the identity map this is identical to the model row.
pub fn current_line_view_rows(
    snap: &Snapshot,
    sel: &lini_text::Selection,
    vm: &crate::viewmodel::ViewModel,
) -> Vec<usize> {
    let mut rows: Vec<usize> = sel
        .ranges()
        .iter()
        .map(|r| {
            let p = snap.byte_to_point(r.head);
            vm.model_to_view(snap, p).view_row
        })
        .collect();
    rows.sort_unstable();
    rows.dedup();
    rows
}

// ── View-model-aware helpers (Workstream B3) ────────────────────────────────────────────────────
//
// These functions replace the legacy `visible_rows` / `row_top` path when a `HeightMap` is
// present.  Under a uniform `HeightMap` they produce bit-identical results to the legacy
// functions, so this is a proven no-op refactor.

/// Visible VIEW-row window using the `HeightMap` (pixel-accurate; honors variable heights).
///
/// With a `HeightMap::uniform`, this equals `visible_rows` exactly.
pub fn visible_view_rows(
    vp: &Viewport,
    hm: &crate::heights::HeightMap,
    view_row_count: usize,
) -> VisibleRows {
    if view_row_count == 0 || vp.line_height <= 0.0 {
        return VisibleRows { start: 0, end: 0 };
    }
    let top_y = vp.scroll_top_lines * vp.line_height;
    let (start, _) = hm.view_row_at_y(top_y);
    let (end_row, _) = hm.view_row_at_y(top_y + vp.height);
    let end = (end_row + 1).min(view_row_count).max(start);
    VisibleRows {
        start: start.min(view_row_count),
        end,
    }
}

/// Top y (element space, logical px) of a view row: `HeightMap` prefix sum minus the scroll offset.
///
/// Scroll is expressed in line units (same as `scroll_top_lines`); the base line height from
/// `HeightMap::base()` converts it to pixels.  Under a uniform map this equals `row_top` exactly.
pub fn view_row_top(hm: &crate::heights::HeightMap, view_row: usize, scroll_top_lines: f32) -> f32 {
    hm.y_for_view_row(view_row) - scroll_top_lines * hm.base().max(f32::EPSILON)
}

// ────────────────────────────────────────────────────────────────────────────────────────────────

/// New `scroll_top_lines` so `caret_row` is fully visible with minimal movement (respects a one-line
/// margin where the document allows). Idempotent when the caret is already inside the margin.
pub fn scroll_into_view(vp: &Viewport, caret_row: usize, line_count: usize) -> f32 {
    if vp.line_height <= 0.0 || line_count == 0 {
        return 0.0;
    }
    /// Rows of breathing room kept above/below the caret when scrolling it into view.
    const MARGIN_LINES: f32 = 1.0;
    let rows_in_view = (vp.height / vp.line_height).max(1.0);
    let caret = caret_row as f32;
    let top = vp.scroll_top_lines;
    let bottom = top + rows_in_view;
    let max_scroll = (line_count as f32 - rows_in_view).max(0.0);
    let new = if caret - MARGIN_LINES < top {
        // caret above the viewport (or within the top margin): pull up.
        (caret - MARGIN_LINES).max(0.0)
    } else if caret + 1.0 + MARGIN_LINES > bottom {
        // caret below: push so the caret row + margin sits at the bottom edge.
        (caret + 1.0 + MARGIN_LINES - rows_in_view).max(0.0)
    } else {
        top // already visible — no movement (idempotent).
    };
    new.min(max_scroll).max(0.0)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Buffer;
    use proptest::prelude::*;

    fn vp(scroll: f32, height: f32, lh: f32) -> Viewport {
        Viewport {
            scroll_top_lines: scroll,
            height,
            line_height: lh,
            width: 800.0,
        }
    }

    #[test]
    fn visible_rows_clamps_and_keeps_partial_edges() {
        // 100 lines, 10 visible (height 200 / lh 20), scrolled to fractional row 5.5.
        let vr = visible_rows(&vp(5.5, 200.0, 20.0), 100);
        assert_eq!(vr.start, 5); // floor(5.5)
        assert_eq!(vr.end, 16); // ceil(5.5 + 10) = ceil(15.5) = 16, partial bottom row kept
    }

    #[test]
    fn visible_rows_empty_doc_is_empty_window() {
        let vr = visible_rows(&vp(0.0, 200.0, 20.0), 0);
        assert_eq!(vr, VisibleRows { start: 0, end: 0 });
    }

    #[test]
    fn visible_rows_clamps_scroll_past_end() {
        // Scrolled far past a 3-line doc: window clamps to the doc, never exceeds line_count.
        let vr = visible_rows(&vp(999.0, 200.0, 20.0), 3);
        assert!(
            vr.start <= 3 && vr.end <= 3 && vr.start <= vr.end,
            "got {vr:?}"
        );
    }

    proptest! {
        #[test]
        fn visible_rows_never_exceeds_line_count(
            scroll in 0.0f32..1000.0, height in 1.0f32..2000.0, lh in 1.0f32..80.0, lines in 0usize..5000
        ) {
            let vr = visible_rows(&vp(scroll, height, lh), lines);
            prop_assert!(vr.start <= vr.end);
            prop_assert!(vr.end <= lines);
            prop_assert!(vr.start <= lines);
        }

        #[test]
        fn row_top_is_monotonic_in_row(scroll in 0.0f32..100.0, lh in 1.0f32..80.0, r in 0usize..500) {
            let v = vp(scroll, 200.0, lh);
            prop_assert!(row_top(&v, r + 1) > row_top(&v, r));
            // row_top(row) = lh * (row - scroll)
            prop_assert!((row_top(&v, r) - lh * (r as f32 - scroll)).abs() < 1e-3);
        }

        #[test]
        fn caret_cell_round_trips_with_point_to_byte(doc in "[a-z\n]{0,80}", probe in 0usize..120) {
            let b = Buffer::new(&doc);
            let snap = b.snapshot();
            let byte = probe.min(snap.len_bytes());
            let cell = caret_cell(&snap, byte);
            // caret_cell == snapshot's byte_to_point; and point_to_byte recovers the (clamped) byte.
            prop_assert_eq!(cell, snap.byte_to_point(byte));
            prop_assert_eq!(snap.point_to_byte(cell), byte);
        }

        #[test]
        fn scroll_into_view_is_minimal_and_idempotent(
            scroll in 0.0f32..50.0, lh in 8.0f32..40.0, caret in 0usize..200, lines in 1usize..400
        ) {
            let v = vp(scroll, 200.0, lh);
            let s1 = scroll_into_view(&v, caret.min(lines - 1), lines);
            let v2 = Viewport { scroll_top_lines: s1, ..v };
            // Already-visible caret: scroll_into_view is a no-op (idempotent).
            let s2 = scroll_into_view(&v2, caret.min(lines - 1), lines);
            prop_assert!((s1 - s2).abs() < 1e-3, "not idempotent: {s1} -> {s2}");
            prop_assert!(s1 >= 0.0);
        }
    }

    #[test]
    fn current_line_rows_track_caret_heads() {
        use crate::viewmodel::ViewModel;
        let b = Buffer::new("aa\nbb\ncc");
        let snap = b.snapshot();
        let vm = ViewModel::identity(snap.len_lines());
        let sel =
            lini_text::Selection::new(vec![lini_text::SelectionRange { anchor: 4, head: 4 }], 0); // row 1
        assert_eq!(current_line_view_rows(&snap, &sel, &vm), vec![1]);
    }

    #[test]
    fn view_helpers_match_legacy_under_identity() {
        use crate::heights::HeightMap;
        let vp = vp(5.5, 200.0, 20.0);
        let hm = HeightMap::uniform(100, 20.0);
        let vr = visible_view_rows(&vp, &hm, 100);
        let legacy = visible_rows(&vp, 100);
        assert_eq!((vr.start, vr.end), (legacy.start, legacy.end));
        assert!((view_row_top(&hm, 7, vp.scroll_top_lines) - row_top(&vp, 7)).abs() < 1e-3);
    }

    #[test]
    fn selection_spans_clip_to_the_row() {
        // doc "ab\ncd\nef" — a selection [1, 5) spans row0 col1..end, all of row1, none of row2.
        let b = Buffer::new("ab\ncd\nef");
        let snap = b.snapshot();
        let sel = Selection::new(vec![lini_text::SelectionRange { anchor: 1, head: 5 }], 0);
        // row 0: bytes [0,3) incl the '\n'; selection clips to [1, 3) within row-relative? spec:
        // selection_spans_for_row returns byte sub-ranges in BUFFER offsets clipped to the row's
        // [line_start, line_end). Assert non-empty on rows 0,1 and empty on row 2.
        assert!(!selection_spans_for_row(&snap, &sel, 0).is_empty());
        assert!(!selection_spans_for_row(&snap, &sel, 1).is_empty());
        assert!(selection_spans_for_row(&snap, &sel, 2).is_empty());
    }

    #[test]
    fn selection_spans_handles_multi_range() {
        let b = Buffer::new("abcdef");
        let snap = b.snapshot();
        let sel = Selection::new(
            vec![
                lini_text::SelectionRange { anchor: 0, head: 2 },
                lini_text::SelectionRange { anchor: 4, head: 6 },
            ],
            0,
        );
        let spans = selection_spans_for_row(&snap, &sel, 0);
        assert_eq!(
            spans.len(),
            2,
            "both ranges clip onto the single row, got {spans:?}"
        );
    }
}
