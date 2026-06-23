//! Pure, framework-free layout math for the fuzzy-overlay picker (spec D10b/D11).
//!
//! Mirrors [`crate::search::projection`] exactly: pixel quantities are plain `f32`
//! **logical pixels** and this module imports NO `gpui` types, so it compiles and
//! unit-tests headlessly without building the GPU stack. The element converts
//! `f32` ↔ `gpui::Pixels` at the boundary. This is the State/View seam: all
//! layout logic lives here, deterministic and testable.
//!
//! A picker row has a `label` (left-aligned) and an optional `detail` string
//! (right-aligned). The virtualizing element realizes O(visible) rows; the probe
//! [`overlay_realized`] counts shaped rows per frame as the CI gate (D11).

pub use crate::virtualization::{
    floor_char_boundary, row_top, visible_rows, Viewport, VisibleRows, FONT_SIZE_PX, ROW_HEIGHT_PX,
};

// ── Tests ──────────────────────────────────────────────────────────────────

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

    // ── visible_rows ─────────────────────────────────────────────────────

    #[test]
    fn visible_rows_clamps_and_keeps_partial_edges() {
        let vr = visible_rows(&vp(5.5, 220.0, 22.0), 100);
        assert_eq!(vr.start, 5);
        assert_eq!(vr.end, 16);
    }

    #[test]
    fn visible_rows_empty_is_empty_window() {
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

    // ── floor_char_boundary ───────────────────────────────────────────────

    #[test]
    fn floor_char_boundary_snap_inside_multibyte() {
        // "café": bytes 0..5, é at 3..5. Index 4 (mid-é) must floor to 3.
        let s = "café";
        assert_eq!(floor_char_boundary(s, 4), 3);
    }

    #[test]
    fn floor_char_boundary_at_char_boundary_is_identity() {
        let s = "café";
        assert_eq!(floor_char_boundary(s, 3), 3);
    }

    #[test]
    fn floor_char_boundary_past_end_clamps_to_len() {
        let s = "hello";
        assert_eq!(floor_char_boundary(s, 99), s.len());
    }

    // ── proptest invariants ───────────────────────────────────────────────

    proptest! {
        #[test]
        fn visible_rows_never_exceeds_row_count(
            scroll in 0.0f32..1000.0,
            height in 1.0f32..2000.0,
            rh    in 1.0f32..80.0,
            rows  in 0usize..5000
        ) {
            let vr = visible_rows(&vp(scroll, height, rh), rows);
            prop_assert!(vr.start <= vr.end);
            prop_assert!(vr.end <= rows);
        }

        #[test]
        fn visible_count_at_most_rows_in_view_plus_one(
            scroll in 0.0f32..1000.0,
            height in 1.0f32..2000.0,
            rh    in 1.0f32..80.0,
            rows  in 1usize..5000
        ) {
            let v = vp(scroll, height, rh);
            let vr = visible_rows(&v, rows);
            let count = vr.end - vr.start;
            let max_visible = (v.height / v.row_height).ceil() as usize + 1;
            prop_assert!(count <= max_visible, "count={count} max={max_visible}");
        }
    }
}
