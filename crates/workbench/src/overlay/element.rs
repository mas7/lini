//! `OverlayElement` — the custom GPUI `Element` that renders the fuzzy-overlay
//! picker with viewport virtualization (spec D10b/D11).
//!
//! `request_layout → prepaint → paint` realizes ONLY the visible scored rows;
//! all other rows are never shaped. Durable state stays in
//! [`crate::overlay::FuzzyOverlay`]. This element is identity-less
//! (`id() -> None`, `source_location() -> None`), mirroring
//! [`crate::search::element::SearchResultsElement`] and
//! [`crate::explorer::element::ExplorerElement`] exactly.
//!
//! Each row paints the `label` left-aligned and, when present, the `detail`
//! right-aligned (Task 18 uses it for the resolved keybinding; Task 16 uses it
//! for the dir/kind). The SELECTED row is highlighted with a background fill.
//!
//! This module accepts GPUI directly (the seam is `projection`, not a wrapper —
//! spec D5); it converts `f32` logical pixels ↔ `gpui::Pixels` at the boundary.

use std::cell::Cell;
use std::marker::PhantomData;
use std::rc::Rc;

use gpui::{
    App, Bounds, Element, Font, GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId,
    Pixels, ShapedLine, Style, TextAlign, TextRun, Window,
};

use crate::overlay::projection::{self, Viewport};

// ── perf-probe: overlay_realized counter ─────────────────────────────────
//
// Incremented once per row shaped in `prepaint`. The virtualization gate
// asserts this is `<= visible_rows + margin` regardless of total candidate
// count, proving O(visible) layout (spec D11). Compiled out of release
// builds; zero runtime cost in production. Mirrors the explorer's
// `rows_realized` probe and the search panel's `results_realized` probe
// exactly.

#[cfg(any(test, feature = "perf-probe"))]
thread_local! {
    static OVERLAY_REALIZED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Reset the overlay-realized probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn overlay_realized_reset() {
    OVERLAY_REALIZED.with(|c| c.set(0));
}

/// Read the overlay-realized probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn overlay_realized() -> usize {
    OVERLAY_REALIZED.with(std::cell::Cell::get)
}

/// Increment the realized probe. No-op when compiled out.
#[cfg(any(test, feature = "perf-probe"))]
#[inline]
fn note_row_realized() {
    OVERLAY_REALIZED.with(|c| c.set(c.get() + 1));
}
#[cfg(not(any(test, feature = "perf-probe")))]
#[inline]
fn note_row_realized() {}

// ── Chrome color constants ─────────────────────────────────────────────────
//
// The picker is IDE chrome (not syntax-highlighted content), so colors are
// named chrome consts — not theme lookups. Values target a dark-theme default;
// a future theme-wiring pass can replace these with theme tokens without
// touching layout/paint logic.

/// Foreground color for picker label text.
const LABEL_FG: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.88,
    a: 1.0,
};

/// Foreground color for the right-aligned detail text (dimmer than the label).
const DETAIL_FG: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.60,
    a: 1.0,
};

/// Background highlight color for the SELECTED row.
const SELECTED_ROW_BG: Hsla = Hsla {
    h: 0.6,
    s: 0.65,
    l: 0.45,
    a: 0.35,
};

// ── OverlayRow — one shaped picker row ────────────────────────────────────

/// Per-frame data for one shaped picker row: the shaped label line, the
/// optional shaped detail line, and the row's original index in the
/// scored/display list (used by `paint` to detect the selected row).
pub struct OverlayRow {
    /// Shaped label text (left-aligned).
    pub label: ShapedLine,
    /// Optional shaped detail text (right-aligned). `None` when the
    /// `PickerItem` has no detail.
    pub detail: Option<ShapedLine>,
    /// Position of this row in the scored/display list (i.e.
    /// `visible.start + shaped_index`), used to detect whether this row
    /// is the selected one.
    pub row_index: usize,
}

// ── PrepaintState ──────────────────────────────────────────────────────────

/// Per-frame state produced by `prepaint`.
pub struct OverlayPrepaint {
    /// Shaped visible rows.
    pub rows: Vec<OverlayRow>,
    /// The viewport computed from the real bounds.
    pub viewport: Viewport,
    /// The visible row window these rows correspond to.
    pub visible: projection::VisibleRows,
    /// Currently selected scored row index (clamped by the view).
    pub selected: usize,
}

// ── OverlayElement ─────────────────────────────────────────────────────────

/// A virtualizing GPUI `Element` for the fuzzy-overlay picker.
///
/// Shapes ONLY the rows inside the current viewport from the display-row
/// slice — `prepaint` realizes `O(visible)` rows and `paint` draws them.
/// [`overlay_realized`] is the perf probe the CI gate asserts is bounded by
/// the viewport size regardless of total candidate count (spec D11).
///
/// The view ([`crate::overlay::FuzzyOverlay`]) owns the candidate list and
/// the `Vec<Scored>` filter result; it hands this element the visible slice
/// via cheap `Rc` clones. No picker state lives in the element.
///
/// Generic over `K` so the same element type is used by Quick-Open
/// (K = file-path/symbol-key) and the command palette (K = `CommandId`).
/// The element does NOT inspect `K`; it only needs the `(label, detail)`
/// strings and the selected index.
pub struct OverlayElement<K> {
    /// The displayable rows for this frame (already filtered + ordered by the
    /// view's `FuzzyMatcher` run). Each entry carries `(label, detail)`.
    rows: Rc<Vec<(String, Option<String>)>>,
    /// Current scroll offset in fractional rows.
    scroll_top_rows: f32,
    /// Index into `rows` of the currently selected picker entry.
    selected: usize,
    /// Shared cell: `prepaint` writes the row area's absolute top `y`
    /// (logical px) so the view's click handler can map a click's window `y`
    /// back to a row index.
    content_top: Rc<Cell<f32>>,
    /// Phantom so the element is typed over `K` to match the view.
    _key: PhantomData<fn() -> K>,
}

impl<K: Clone + 'static> OverlayElement<K> {
    /// Build an element for the given rows at scroll offset `scroll_top_rows`
    /// (fractional rows). `selected` is the currently highlighted row index.
    /// `content_top` is a shared cell written by `prepaint` for click mapping.
    pub fn new(
        rows: Rc<Vec<(String, Option<String>)>>,
        scroll_top_rows: f32,
        selected: usize,
        content_top: Rc<Cell<f32>>,
    ) -> Self {
        Self {
            rows,
            scroll_top_rows,
            selected,
            content_top,
            _key: PhantomData,
        }
    }

    /// The font used by the picker list (system default).
    fn font() -> Font {
        Font::default()
    }

    /// Build a `Vec<TextRun>` containing a single run over the whole `text`
    /// in the given `color`. Returns an empty vec when `text` is empty (no
    /// zero-length runs fed to the shaper).
    fn single_run(text: &str, font: &Font, color: Hsla) -> Vec<TextRun> {
        if text.is_empty() {
            Vec::new()
        } else {
            vec![TextRun {
                len: text.len(),
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }]
        }
    }

    /// Shape one visible picker row into an [`OverlayRow`].
    ///
    /// Returns `None` when `row_idx` is out of range (defensive; never
    /// happens for indices produced by `visible_rows` over `rows`).
    fn shape_row(
        rows: &[(String, Option<String>)],
        row_idx: usize,
        font: &Font,
        window: &mut Window,
    ) -> Option<OverlayRow> {
        let (label, detail) = rows.get(row_idx)?;
        let label_runs = Self::single_run(label, font, LABEL_FG);
        let shaped_label = window.text_system().shape_line(
            gpui::SharedString::from(label.clone()),
            Pixels::from(projection::FONT_SIZE_PX),
            &label_runs,
            None,
        );

        let shaped_detail = detail.as_deref().map(|d| {
            let detail_runs = Self::single_run(d, font, DETAIL_FG);
            window.text_system().shape_line(
                gpui::SharedString::from(d.to_owned()),
                Pixels::from(projection::FONT_SIZE_PX),
                &detail_runs,
                None,
            )
        });

        Some(OverlayRow {
            label: shaped_label,
            detail: shaped_detail,
            row_index: row_idx,
        })
    }
}

impl<K: Clone + 'static> IntoElement for OverlayElement<K> {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl<K: Clone + 'static> Element for OverlayElement<K> {
    type RequestLayoutState = ();
    type PrepaintState = OverlayPrepaint;

    /// Durable state lives in the view; the element is identity-less (mirrors
    /// Zed's element model).
    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    /// No inspector source location: the element is constructed by the view,
    /// not a `div!` macro site.
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // Fill the available space; the real bounds arrive in prepaint.
        // Mirrors the explorer and search panel.
        let style = Style {
            size: gpui::Size::full(),
            ..Default::default()
        };
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let height = f32::from(bounds.size.height);
        let viewport = Viewport {
            scroll_top_rows: self.scroll_top_rows,
            height,
            row_height: projection::ROW_HEIGHT_PX,
            width: f32::from(bounds.size.width),
        };
        // Share the row area's absolute top so the view can map click-y → row.
        self.content_top.set(f32::from(bounds.origin.y));

        let row_count = self.rows.len();
        let visible = projection::visible_rows(&viewport, row_count);

        let font = Self::font();
        let cap = visible.end.saturating_sub(visible.start);
        let mut shaped_rows = Vec::with_capacity(cap);

        for row_idx in visible.start..visible.end {
            if let Some(row) = Self::shape_row(&self.rows, row_idx, &font, window) {
                shaped_rows.push(row);
                note_row_realized();
            }
        }

        OverlayPrepaint {
            rows: shaped_rows,
            viewport,
            visible,
            selected: self.selected,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let row_height_px = Pixels::from(projection::ROW_HEIGHT_PX);

        for (i, row) in prepaint.rows.iter().enumerate() {
            let doc_row = prepaint.visible.start + i;
            let y = projection::row_top(&prepaint.viewport, doc_row);
            let origin_y = bounds.origin.y + Pixels::from(y);

            // Paint a selection highlight behind the row text using `gpui::fill`
            // (the same helper the explorer uses — avoids PaintQuad struct literal
            // churn when the GPUI API adds/removes fields).
            if row.row_index == prepaint.selected {
                let row_bounds = Bounds {
                    origin: gpui::point(bounds.origin.x, origin_y),
                    size: gpui::Size {
                        width: bounds.size.width,
                        height: row_height_px,
                    },
                };
                window.paint_quad(gpui::fill(row_bounds, SELECTED_ROW_BG));
            }

            // Paint the label left-aligned.
            let label_origin = gpui::point(bounds.origin.x, origin_y);
            if let Err(e) = row.label.paint(
                label_origin,
                row_height_px,
                TextAlign::Left,
                None,
                window,
                cx,
            ) {
                log_paint_error(&e);
            }

            // Paint the detail right-aligned (if present).
            if let Some(detail_line) = &row.detail {
                let detail_width = detail_line.width;
                let detail_x = bounds.origin.x + bounds.size.width - detail_width;
                let detail_origin = gpui::point(detail_x, origin_y);
                if let Err(e) = detail_line.paint(
                    detail_origin,
                    row_height_px,
                    TextAlign::Right,
                    None,
                    window,
                    cx,
                ) {
                    log_paint_error(&e);
                }
            }
        }
    }
}

/// Log a row-paint error without panicking. Takes a `Display` (gpui's `paint`
/// returns `anyhow::Error`) so this module needs no direct `anyhow` dependency.
/// A dropped row is preferable to a crash (AGENTS.md error rule — no
/// `unwrap`/`expect` on the draw path).
fn log_paint_error(_e: &impl std::fmt::Display) {
    #[cfg(not(test))]
    eprintln!("overlay: picker row paint failed (frame row skipped): {_e}");
}

// ── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use gpui::{px, size, AvailableSpace, TestAppContext};

    /// Build `n` rows of `(label, detail)` pairs — enough to drive the O(visible) gate.
    fn make_rows(n: usize) -> Vec<(String, Option<String>)> {
        (0..n)
            .map(|i| (format!("item-{i:04}"), Some(format!("detail-{i}"))))
            .collect()
    }

    /// Draw the element headlessly through the real `request_layout → prepaint →
    /// paint` cycle, returning the `overlay_realized()` counter.
    /// Fixed viewport: 220px tall at 22px row height = 10 rows.
    fn realized_for(
        cx: &mut TestAppContext,
        rows: Vec<(String, Option<String>)>,
        selected: usize,
    ) -> usize {
        let (_view, vcx) = cx.add_window_view(|_window, _cx| gpui::Empty);
        let space = size(
            AvailableSpace::Definite(px(400.0)),
            AvailableSpace::Definite(px(220.0)),
        );
        overlay_realized_reset();
        let rows_rc = Rc::new(rows);
        let content_top = Rc::new(Cell::new(0.0_f32));
        vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_window, _cx| {
            OverlayElement::<u32>::new(rows_rc.clone(), 0.0, selected, content_top.clone())
        });
        overlay_realized()
    }

    #[gpui::test]
    fn element_renders_without_panic(cx: &mut TestAppContext) {
        // Smoke: a small model prepaints + paints without panicking.
        let realized = realized_for(cx, make_rows(5), 0);
        assert!(
            realized >= 1,
            "a non-empty model must realize at least one row"
        );
    }

    /// The deterministic O(visible) gate (the overlay analogue of the explorer's
    /// `prepaint_realizes_only_visible_rows`): a 50-item result set and a 5000-item
    /// result set realize the SAME bounded number of rows over an identical 10-row
    /// viewport.
    #[gpui::test]
    fn prepaint_realizes_only_visible_rows(cx: &mut TestAppContext) {
        let small = realized_for(cx, make_rows(50), 0);
        let huge = realized_for(cx, make_rows(5000), 0);
        assert_eq!(
            small, huge,
            "rows realized must be independent of candidate count (got {small} vs {huge})"
        );
        // 10 visible rows + a small margin; MUST NOT scale with the 5000-row list.
        assert!(
            huge <= 11,
            "realized {huge} rows — virtualization broken (list has 5000 rows)"
        );
        assert!(huge >= 1, "a non-empty model must realize at least one row");
    }

    #[gpui::test]
    fn empty_row_list_realizes_zero(cx: &mut TestAppContext) {
        let realized = realized_for(cx, vec![], 0);
        assert_eq!(realized, 0, "an empty list must realize 0 rows");
    }
}
