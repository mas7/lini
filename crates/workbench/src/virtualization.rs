//! Shared uniform-row virtualization kernel for all workbench list elements.
//!
//! `Viewport`, `VisibleRows`, `visible_rows`, `row_top`, `ROW_HEIGHT_PX`, `FONT_SIZE_PX`,
//! and `floor_char_boundary` were copy-pasted four ways across explorer, overlay, and
//! search projection modules. This module is the single source of truth; each projection
//! module re-exports from here and adds only its own element-specific types.

/// Row height in logical pixels — uniform for every workbench list row.
/// Named const per AGENTS.md "No magic values".
pub const ROW_HEIGHT_PX: f32 = 22.0;

/// Font size used for row labels in logical pixels.
/// Named const per AGENTS.md "No magic values".
pub const FONT_SIZE_PX: f32 = 13.0;

/// The visible viewport in logical pixels + fractional rows.
///
/// Scroll offset uses fractional rows (not pixels) so viewport math is symmetric
/// with the editor's fractional-lines scroll model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// Scroll offset from the top, in fractional rows.
    pub scroll_top_rows: f32,
    /// Viewport height in logical pixels.
    pub height: f32,
    /// Row height in logical pixels (always [`ROW_HEIGHT_PX`] for uniform rows).
    pub row_height: f32,
    /// Viewport width in logical pixels.
    pub width: f32,
}

/// A half-open row window `[start, end)` — the only rows the element ever realizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleRows {
    /// First visible row (inclusive).
    pub start: usize,
    /// One past the last visible row (exclusive).
    pub end: usize,
}

/// The visible row window, clamped to `row_count`.
///
/// `start = floor(scroll_top_rows)`;
/// `end   = ceil(scroll_top_rows + height / row_height)`.
/// `floor`/`ceil` keep partially-visible edge rows. Both ends clamp to `[0, row_count]`.
/// O(1) — only these rows are realized in each element's `prepaint`.
pub fn visible_rows(vp: &Viewport, row_count: usize) -> VisibleRows {
    if row_count == 0 || vp.row_height <= 0.0 {
        return VisibleRows { start: 0, end: 0 };
    }
    let rows_in_view = vp.height / vp.row_height;
    let start = vp.scroll_top_rows.floor().max(0.0) as usize;
    let end_f = (vp.scroll_top_rows + rows_in_view).ceil().max(0.0);
    let start = start.min(row_count);
    let end = (end_f as usize).min(row_count).max(start);
    VisibleRows { start, end }
}

/// Top-left y of a row in element space (logical px): `row_height * (row - scroll_top_rows)`.
/// May be negative for a partially-scrolled-off top row (intentional — the element clips).
pub fn row_top(vp: &Viewport, row: usize) -> f32 {
    vp.row_height * (row as f32 - vp.scroll_top_rows)
}

/// Round `i` DOWN to the nearest UTF-8 char boundary of `s`.
///
/// The stable equivalent of the unstable `str::floor_char_boundary`. Used so
/// highlight-run boundaries and picker-label truncation can never land mid-codepoint
/// and split a `TextRun` (which panics the platform shaper — class B1/F3).
pub fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    if i >= s.len() {
        return s.len();
    }
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use proptest::prelude::*;

    fn vp(scroll: f32, height: f32, rh: f32) -> Viewport {
        Viewport {
            scroll_top_rows: scroll,
            height,
            row_height: rh,
            width: 300.0,
        }
    }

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

    #[test]
    fn floor_char_boundary_snap_inside_multibyte() {
        assert_eq!(floor_char_boundary("café", 4), 3);
    }

    #[test]
    fn floor_char_boundary_at_boundary_is_identity() {
        assert_eq!(floor_char_boundary("café", 3), 3);
    }

    #[test]
    fn floor_char_boundary_past_end_clamps_to_len() {
        assert_eq!(floor_char_boundary("hello", 99), 5);
    }

    proptest! {
        #[test]
        fn visible_rows_never_exceeds_row_count(
            scroll in 0.0f32..1000.0, height in 1.0f32..2000.0,
            rh in 1.0f32..80.0, rows in 0usize..5000
        ) {
            let vr = visible_rows(&vp(scroll, height, rh), rows);
            prop_assert!(vr.start <= vr.end);
            prop_assert!(vr.end <= rows);
        }

        #[test]
        fn visible_count_at_most_rows_in_view_plus_one(
            scroll in 0.0f32..1000.0, height in 1.0f32..2000.0,
            rh in 1.0f32..80.0, rows in 1usize..5000
        ) {
            let v = vp(scroll, height, rh);
            let vr = visible_rows(&v, rows);
            let count = vr.end - vr.start;
            let max_visible = (v.height / v.row_height).ceil() as usize + 1;
            prop_assert!(count <= max_visible, "count={count} max={max_visible}");
        }

        #[test]
        fn row_top_is_monotonic_in_row(
            scroll in 0.0f32..100.0, rh in 1.0f32..80.0, r in 0usize..500
        ) {
            let v = vp(scroll, 200.0, rh);
            prop_assert!(row_top(&v, r + 1) > row_top(&v, r));
        }
    }
}
