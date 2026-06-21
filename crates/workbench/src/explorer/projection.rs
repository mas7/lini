//! Pure, framework-free layout math for the explorer tree (spec §5). Pixel quantities are plain
//! `f32` **logical pixels**; this module imports NO `gpui` types, so it compiles and proptests
//! headlessly without building the GPU stack. The element converts `f32` ↔ `gpui::Pixels` at the
//! boundary. This is the State/View seam: all layout logic lives here, deterministic and testable.

/// Row height in logical pixels — the uniform height used for every tree row.
/// Kept as a named const per AGENTS.md "No magic values".
pub const ROW_HEIGHT_PX: f32 = 22.0;

/// Horizontal indent added per depth level in logical pixels.
/// Named const per AGENTS.md "No magic values".
pub const INDENT_PER_DEPTH_PX: f32 = 14.0;

/// Font size used for row labels in logical pixels.
/// Named const per AGENTS.md "No magic values".
pub const FONT_SIZE_PX: f32 = 13.0;

/// The visible viewport in logical pixels + fractional rows.
///
/// Scroll offset uses fractional rows (not pixels) so viewport math is symmetric with the editor's
/// fractional-lines scroll and keeps clamping arithmetic simple in the view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// Scroll offset from the top, in fractional rows (whole = top row, fraction = sub-row scroll).
    pub scroll_top_rows: f32,
    /// Viewport height in logical pixels.
    pub height: f32,
    /// Row height in logical pixels (always [`ROW_HEIGHT_PX`] for uniform tree rows).
    pub row_height: f32,
    /// Viewport width in logical pixels.
    pub width: f32,
}

/// A half-open row window `[start, end)` — the only rows ever realized (the virtualization basis).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleRows {
    /// First visible row (inclusive).
    pub start: usize,
    /// One past the last visible row (exclusive).
    pub end: usize,
}

/// The visible row window, clamped to the tree. `start = floor(scroll_top_rows)`;
/// `end = ceil(scroll_top_rows + height/row_height)`. `floor`/`ceil` keep partially-visible edge
/// rows. Both ends clamp to `[0, row_count]`. O(1) — the basis of virtualization: only these
/// rows are realized in `ExplorerElement::prepaint`.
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

/// Horizontal pixel offset for the text origin at a given nesting `depth`.
///
/// `depth = 0` → `0.0 px` (root children flush to the left edge, before any indent);
/// `depth = 1` → [`INDENT_PER_DEPTH_PX`] px, and so on. O(1).
pub fn indent_x(depth: u32) -> f32 {
    depth as f32 * INDENT_PER_DEPTH_PX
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

    // ── Unit tests ────────────────────────────────────────────────────────────

    #[test]
    fn visible_rows_clamps_and_keeps_partial_edges() {
        // 100 rows, 10 visible (height 220 / rh 22), scrolled to fractional row 5.5.
        let vr = visible_rows(&vp(5.5, 220.0, 22.0), 100);
        assert_eq!(vr.start, 5); // floor(5.5)
        assert_eq!(vr.end, 16); // ceil(5.5 + 10) = ceil(15.5) = 16, partial bottom row kept
    }

    #[test]
    fn visible_rows_empty_doc_is_empty_window() {
        let vr = visible_rows(&vp(0.0, 220.0, 22.0), 0);
        assert_eq!(vr, VisibleRows { start: 0, end: 0 });
    }

    #[test]
    fn visible_rows_clamps_scroll_past_end() {
        // Scrolled far past a 3-row tree: window clamps to the tree, never exceeds row_count.
        let vr = visible_rows(&vp(999.0, 220.0, 22.0), 3);
        assert!(
            vr.start <= 3 && vr.end <= 3 && vr.start <= vr.end,
            "got {vr:?}"
        );
    }

    #[test]
    fn visible_rows_zero_row_height_returns_empty() {
        let vr = visible_rows(&vp(0.0, 220.0, 0.0), 50);
        assert_eq!(vr, VisibleRows { start: 0, end: 0 });
    }

    #[test]
    fn row_top_at_zero_scroll_equals_row_times_height() {
        let v = vp(0.0, 440.0, 22.0);
        // Row 3 at zero scroll: 3 * 22.0 = 66.0
        let top = row_top(&v, 3);
        assert!((top - 66.0).abs() < 1e-3, "got {top}");
    }

    #[test]
    fn row_top_partially_scrolled_can_be_negative() {
        // Scroll by 1.5 rows: row 0 is at -1.5*22 = -33.
        let v = vp(1.5, 220.0, 22.0);
        let top = row_top(&v, 0);
        assert!(
            top < 0.0,
            "expected negative top for scrolled-off row, got {top}"
        );
    }

    #[test]
    fn indent_x_zero_depth_is_zero() {
        assert_eq!(indent_x(0), 0.0);
    }

    #[test]
    fn indent_x_depth_three() {
        assert!((indent_x(3) - 3.0 * INDENT_PER_DEPTH_PX).abs() < 1e-3);
    }

    // ── Proptest suite ────────────────────────────────────────────────────────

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
            prop_assert!(vr.start <= rows);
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
            // A viewport can show at most ceil(height/row_height) rows, which is
            // floor(height/row_height) + 1 at most when there is a partial row.
            let max_visible = (v.height / v.row_height).ceil() as usize + 1;
            prop_assert!(
                count <= max_visible,
                "count={count} max_visible={max_visible} scroll={scroll} height={height} rh={rh} rows={rows}"
            );
        }

        #[test]
        fn row_top_is_monotonic_in_row(
            scroll in 0.0f32..100.0,
            rh in 1.0f32..80.0,
            r in 0usize..500
        ) {
            let v = vp(scroll, 200.0, rh);
            prop_assert!(row_top(&v, r + 1) > row_top(&v, r));
            // row_top(row) = rh * (row - scroll)
            prop_assert!((row_top(&v, r) - rh * (r as f32 - scroll)).abs() < 1e-3);
        }

        #[test]
        fn large_tree_never_exceeds_viewport_visible_count(
            scroll in 0.0f32..10.0,
            height in 44.0f32..440.0,
            rh in 10.0f32..30.0,
            small_rows in 20usize..100,
        ) {
            // The large tree (100× the small one) must never show more rows than the viewport can
            // hold — that is the core virtualization invariant. A 100× bigger tree must not produce
            // a 100× bigger visible count.
            let large_rows = small_rows * 100;
            let large_vr = visible_rows(&vp(scroll, height, rh), large_rows);
            let large_count = large_vr.end - large_vr.start;
            // Viewport capacity: at most ceil(height/rh) whole rows + 1 partial edge row.
            let max_visible = (height / rh).ceil() as usize + 1;
            prop_assert!(
                large_count <= max_visible,
                "large_count={large_count} must be <= viewport capacity {max_visible}"
            );
            // And the small tree's visible count must be <= the large tree's (can't show more
            // than what exists; with the same scroll the clamp only ever reduces).
            let small_vr = visible_rows(&vp(scroll, height, rh), small_rows);
            let small_count = small_vr.end - small_vr.start;
            prop_assert!(small_count <= large_count,
                "small tree can show at most as many rows as the large tree from same scroll");
        }
    }
}
