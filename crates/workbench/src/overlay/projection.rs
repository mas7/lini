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

/// Row height in logical pixels (uniform for every picker row).
/// Named const per AGENTS.md "No magic values". Matches the explorer and search
/// panel row heights so the three lists share a visual rhythm.
pub const ROW_HEIGHT_PX: f32 = 22.0;

/// Font size used for picker-row labels/details in logical pixels.
/// Named const per AGENTS.md "No magic values".
pub const FONT_SIZE_PX: f32 = 13.0;

// ── Viewport geometry (mirrors search::projection) ─────────────────────────

/// The visible viewport in logical pixels + fractional rows.
///
/// Scroll offset uses fractional rows (not pixels) so viewport math is
/// symmetric with the explorer's and search-panel's scroll models and keeps
/// clamping arithmetic simple in the view.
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

/// A half-open row window `[start, end)` — the only rows ever realized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleRows {
    /// First visible row (inclusive).
    pub start: usize,
    /// One past the last visible row (exclusive).
    pub end: usize,
}

/// The visible row window, clamped to the row list.
///
/// `start = floor(scroll_top_rows)`;
/// `end   = ceil(scroll_top_rows + height / row_height)`.
/// `floor`/`ceil` keep partially-visible edge rows. Both ends clamp to
/// `[0, row_count]`. O(1) — only these rows are realized in
/// `OverlayElement::prepaint`.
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

/// Top-left y of a row in element space (logical px):
/// `row_height * (row - scroll_top_rows)`.
///
/// May be negative for a partially-scrolled-off top row (intentional — the
/// element clips).
pub fn row_top(vp: &Viewport, row: usize) -> f32 {
    vp.row_height * (row as f32 - vp.scroll_top_rows)
}

// ── Char-boundary helpers ──────────────────────────────────────────────────

/// Round `i` DOWN to the nearest UTF-8 char boundary of `s` (the stable
/// equivalent of the unstable `str::floor_char_boundary`).
///
/// Mirrors `search::projection::floor_char_boundary` — used so highlight-run
/// boundaries can never land mid-codepoint and split a `TextRun` (which panics
/// the platform shaper, class B1/F3 regressions).
pub fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    if i >= s.len() {
        return s.len();
    }
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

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
