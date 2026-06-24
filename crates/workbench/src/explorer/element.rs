//! `ExplorerElement` — the custom GPUI `Element` that renders the file tree with viewport
//! virtualization. `request_layout → prepaint → paint` realizes ONLY the visible rows; all other
//! rows are never shaped. Durable state stays in the entities (`id() -> None`,
//! `source_location() -> None`, mirroring Zed's element model).
//!
//! This module accepts GPUI directly (the seam is `projection`, not a wrapper — spec D5); it
//! converts `f32` logical pixels ↔ `gpui::Pixels` at the boundary.
//!
//! # DEFERRED: sticky folder headers
//!
//! Pinning the ancestor folder of the top-most visible row requires walking backwards through the
//! flattened row list to find the ancestor spine — an **O(N) backward scan per frame** that would
//! violate the O(visible) guarantee that is the entire purpose of this Element. The correct
//! implementation needs a precomputed ancestor-spine index (e.g., stored alongside the flattened
//! rows by the view) that does not yet exist. Until that index is available, sticky headers are
//! deferred. Indent guides and disclosure triangles (both O(visible)) are implemented here.

use crate::explorer::projection::{self, Viewport};
use gpui::{
    App, Bounds, Element, Font, GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId,
    Pixels, ShapedLine, Style, TextAlign, TextRun, Window,
};
use lini_fs::{FileKind, NodeId, VisibleRow};

// ── perf-probe: rows_realized counter ────────────────────────────────────────
//
// Incremented once per row shaped in `prepaint`. The virtualization gate asserts this is
// `<= visible_rows + margin` regardless of tree size, proving O(visible) layout (spec §10).
// Compiled out of release builds; zero runtime cost in production.

#[cfg(any(test, feature = "perf-probe"))]
thread_local! {
    static ROWS_REALIZED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Reset the rows-realized probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn rows_realized_reset() {
    ROWS_REALIZED.with(|c| c.set(0));
}

/// Read the rows-realized probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn rows_realized() -> usize {
    ROWS_REALIZED.with(std::cell::Cell::get)
}

/// Increment the rows-realized probe. No-op when compiled out.
#[cfg(any(test, feature = "perf-probe"))]
#[inline]
fn note_row_realized() {
    ROWS_REALIZED.with(|c| c.set(c.get() + 1));
}
#[cfg(not(any(test, feature = "perf-probe")))]
#[inline]
fn note_row_realized() {}

// ── Chrome color constants ────────────────────────────────────────────────────
//
// The explorer is IDE chrome (not syntax-highlighted content), so colors are named chrome consts —
// not theme lookups. Values target a dark-theme default; a future theme-wiring pass can replace
// these with theme.chrome(ChromeToken::ExplorerRowFg) etc. without touching layout/paint logic.

/// Foreground color for regular file names (light grey, readable on a dark background).
const ROW_FG: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.80,
    a: 1.0,
};

/// Foreground color for directory names. Matches `ROW_FG` in v1; a future theme pass can
/// distinguish directories with a blue tint if desired.
const DIR_FG: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.80,
    a: 1.0,
};

/// Background color painted behind the selected row (translucent blue accent).
const SELECTION_BG: Hsla = Hsla {
    h: 0.60,
    s: 0.55,
    l: 0.38,
    a: 0.35,
};

/// Color of the thin vertical indent-guide line painted at each row's own depth level.
/// Very faint so it recedes behind the row text.
const INDENT_GUIDE: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.30,
    a: 0.6,
};

/// Width of the indent guide line in logical pixels.
const INDENT_GUIDE_WIDTH_PX: f32 = 1.0;

// ── PrepaintState ─────────────────────────────────────────────────────────────

/// Per-frame state produced by `prepaint`: the shaped visible rows + geometry.
pub struct ExplorerPrepaint {
    /// Shaped text lines for `[visible.start, visible.end)`, indexed by `row - visible.start`.
    shaped: Vec<ShapedLine>,
    /// Metadata parallel to `shaped`: `(depth, NodeId)` for each visible row.
    row_meta: Vec<(u32, NodeId)>,
    /// The viewport (logical px) computed from the real bounds.
    viewport: Viewport,
    /// The visible row window these shaped lines correspond to.
    visible: projection::VisibleRows,
}

// ── ExplorerElement ───────────────────────────────────────────────────────────

/// A virtualizing GPUI `Element` for the file-explorer tree.
///
/// Renders ONLY the rows inside the current viewport from the pre-flattened `rows` slice —
/// `prepaint` shapes `O(visible)` rows and `paint` draws them. `rows_realized()` is the perf
/// probe that the CI gate asserts is bounded by the viewport size regardless of tree depth.
///
/// The view (Task 12) owns the `Workspace`, calls `flatten()`, and hands the resulting
/// `Vec<VisibleRow>` to this element via `Rc`. No `Workspace` or fs state lives here.
pub struct ExplorerElement {
    /// The full flattened row list for this frame, shared from the view via cheap `Rc` clone.
    rows: std::rc::Rc<Vec<VisibleRow>>,
    /// Current scroll offset in fractional rows.
    scroll_top_rows: f32,
    /// Selected node, or `None` when nothing is selected.
    selected: Option<NodeId>,
    /// Shared cell: `prepaint` writes `height / row_height` here so the view can clamp scroll
    /// and drive page-motion without duplicating the math. Mirrors the editor's pattern.
    viewport_rows: std::rc::Rc<std::cell::Cell<f32>>,
    /// Shared cell: `prepaint` writes the row area's absolute top `y` (logical px) here so the
    /// view's mouse handler can map a click's window `y` back to a row index.
    content_top: std::rc::Rc<std::cell::Cell<f32>>,
}

impl ExplorerElement {
    /// Build an element for the given flattened row slice at scroll offset `scroll_top_rows`
    /// (fractional rows). `selected` is the currently highlighted `NodeId`, if any.
    /// `viewport_rows` is a shared cell written by `prepaint` for the view's scroll clamping.
    pub fn new(
        rows: std::rc::Rc<Vec<VisibleRow>>,
        scroll_top_rows: f32,
        selected: Option<NodeId>,
        viewport_rows: std::rc::Rc<std::cell::Cell<f32>>,
        content_top: std::rc::Rc<std::cell::Cell<f32>>,
    ) -> Self {
        Self {
            rows,
            scroll_top_rows,
            selected,
            viewport_rows,
            content_top,
        }
    }

    /// The font used by the explorer (system default; monospace bundling is a later task).
    fn font() -> Font {
        Font::default()
    }

    /// Build the display string for a tree row: a disclosure prefix + the bare entry name.
    ///
    /// - Expanded directory → `"▾ "` prefix.
    /// - Collapsed directory → `"▸ "` prefix.
    /// - File → `"  "` (two spaces, so file names align with dir names regardless of depth).
    fn display_text(row: &VisibleRow) -> String {
        let prefix = match row.kind {
            FileKind::Dir if row.expanded => "▾ ",
            FileKind::Dir => "▸ ",
            FileKind::File => "  ",
        };
        format!("{}{}", prefix, row.name)
    }
}

impl IntoElement for ExplorerElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for ExplorerElement {
    type RequestLayoutState = ();
    type PrepaintState = ExplorerPrepaint;

    /// Durable state lives in `lini-fs` entities, so the element is identity-less (mirrors Zed).
    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    /// No inspector source location: the element is constructed by the view, not a `div!` macro site.
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    /// Reports `a11y_role() = Tree` so the explorer is an AccessKit tree landmark (spec §3.6,
    /// [`crate::a11y::ChromeSurface::ExplorerTree`]).
    fn a11y_role(&self) -> Option<gpui::Role> {
        Some(gpui::Role::Tree)
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // Fill the available space; the real bounds arrive in prepaint. Mirrors the editor.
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
        // Share computed rows-in-view with the view so it can clamp scroll and drive page motion.
        self.viewport_rows.set(height / projection::ROW_HEIGHT_PX);
        // Share the row area's absolute top so the view can map click-y → row index.
        self.content_top.set(f32::from(bounds.origin.y));

        let row_count = self.rows.len();
        let visible = projection::visible_rows(&viewport, row_count);

        let font = Self::font();
        let mut shaped = Vec::with_capacity(visible.end.saturating_sub(visible.start));
        let mut row_meta = Vec::with_capacity(visible.end.saturating_sub(visible.start));

        for row_idx in visible.start..visible.end {
            let row = &self.rows[row_idx];
            let display = Self::display_text(row);
            let color = match row.kind {
                FileKind::Dir => DIR_FG,
                FileKind::File => ROW_FG,
            };
            // One `TextRun` covering the entire display string.
            let runs = if display.is_empty() {
                Vec::new()
            } else {
                vec![TextRun {
                    len: display.len(),
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }]
            };
            let shaped_line = window.text_system().shape_line(
                gpui::SharedString::from(display),
                Pixels::from(projection::FONT_SIZE_PX),
                &runs,
                None,
            );
            shaped.push(shaped_line);
            row_meta.push((row.depth, row.id));
            note_row_realized();
        }

        ExplorerPrepaint {
            shaped,
            row_meta,
            viewport,
            visible,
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

        for (i, (depth, node_id)) in prepaint.row_meta.iter().enumerate() {
            let doc_row = prepaint.visible.start + i;
            let y = projection::row_top(&prepaint.viewport, doc_row);
            let origin_y = bounds.origin.y + Pixels::from(y);
            let indent = projection::indent_x(*depth);

            // 1. Selection highlight — painted BEHIND the text.
            if self.selected == Some(*node_id) {
                let sel_bounds = gpui::Bounds {
                    origin: gpui::point(bounds.origin.x, origin_y),
                    size: gpui::size(bounds.size.width, row_height_px),
                };
                window.paint_quad(gpui::fill(sel_bounds, SELECTION_BG));
            }

            // 2. Indent guide — one thin vertical line at this row's own depth (O(visible), NOT
            //    O(depth)). Only drawn when depth > 0 so root children have no guide.
            if *depth > 0 {
                let guide_x = bounds.origin.x + Pixels::from(indent);
                let guide_bounds = gpui::Bounds {
                    origin: gpui::point(guide_x, origin_y),
                    size: gpui::size(Pixels::from(INDENT_GUIDE_WIDTH_PX), row_height_px),
                };
                window.paint_quad(gpui::fill(guide_bounds, INDENT_GUIDE));
            }

            // 3. Row text — shaped line painted at (indent, y) within the element bounds.
            if let Some(line) = prepaint.shaped.get(i) {
                let text_origin = gpui::point(bounds.origin.x + Pixels::from(indent), origin_y);
                if let Err(e) = line.paint(
                    text_origin,
                    row_height_px,
                    TextAlign::Left,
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

/// Log a row-paint error without panicking. Takes a `Display` (gpui's `paint` returns
/// `anyhow::Error`) so this module needs no direct `anyhow` dependency. A dropped row is
/// preferable to a crash (AGENTS.md error rule — no `unwrap`/`expect` on the draw path).
fn log_paint_error(_e: &impl std::fmt::Display) {
    lini_editor::diag::error("explorer row paint", _e);
}

// ── Tests ──────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::explorer::projection::Viewport;
    use gpui::{px, size, AvailableSpace, TestAppContext};
    use lini_fs::{FileKind, FileSystemProvider as _, InMemoryFs, NoIgnore, VisibleRow, Workspace};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    // ── Test-row helpers ──────────────────────────────────────────────────────

    /// Build a real `Vec<VisibleRow>` via `InMemoryFs + Workspace::flatten()`.
    ///
    /// We use this path because `NodeId(pub(crate) u32)` cannot be constructed from outside
    /// `lini_fs`. `InMemoryFs` is the headless provider; `flatten()` gives us real `NodeId`s.
    ///
    /// The layout is deliberately flat: `n` files directly under an expanded `/root`. `expand`
    /// eagerly loads the children, so `flatten()` returns exactly `n` depth-0 rows — enough to
    /// drive the O(visible) gate (which only needs the tree to be far taller than the viewport).
    fn flat_rows(n: usize) -> Vec<VisibleRow> {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/root")).unwrap();
        for i in 0..n {
            let path = format!("/root/file_{i:04}.txt");
            fs.write(Path::new(&path), b"x").unwrap();
        }
        let mut ws = Workspace::open(PathBuf::from("/root"), Arc::new(fs), Box::new(NoIgnore));
        ws.expand(ws.root_id()).unwrap();
        ws.flatten()
    }

    // ── Pure projection gate ──────────────────────────────────────────────────

    /// A deterministic, GPU-free check of the gate's MECHANISM: the visible row count over a
    /// fixed viewport is independent of tree size. The `gpui::test` below proves the element's
    /// actual `prepaint` shaping honors this; this asserts the projection invariant the counter
    /// encodes.
    fn visible_count(rows: usize) -> usize {
        let rh = crate::virtualization::ROW_HEIGHT_PX;
        let vp = Viewport {
            scroll_top_rows: 0.0,
            height: rh * 10.0,
            row_height: rh,
            width: 300.0,
        };
        let vr = crate::explorer::projection::visible_rows(&vp, rows);
        vr.end - vr.start
    }

    #[test]
    fn rows_realized_is_independent_of_tree_size() {
        // ROW_HEIGHT_PX * 10 px tall; both a 50-row and a 5_000-row tree shape ~10 rows.
        let small = visible_count(50);
        let huge = visible_count(5_000);
        assert_eq!(small, huge, "visible count must not grow with tree size");
        assert!(huge <= 11, "visible rows must be O(viewport), got {huge}");
    }

    // ── O(visible) gate via real draw ─────────────────────────────────────────

    /// Draw the element headlessly through `VisualTestContext::draw` (the real
    /// `request_layout → prepaint → paint`), once over a small tree and once over a 100× larger
    /// tree with an IDENTICAL viewport, and assert the `rows_realized()` counter is (a) IDENTICAL
    /// across the two draws and (b) bounded by the visible window + a small constant — proving
    /// O(visible) realization regardless of tree size.
    fn realized_for_rows(cx: &mut TestAppContext, rows: Vec<VisibleRow>) -> usize {
        let (_view, vcx) = cx.add_window_view(|_window, _cx| gpui::Empty);
        // Fixed viewport: ROW_HEIGHT_PX * 10 tall = 10 visible rows.
        let rh = crate::virtualization::ROW_HEIGHT_PX;
        let space = size(
            AvailableSpace::Definite(px(300.0)),
            AvailableSpace::Definite(px(rh * 10.0)),
        );
        rows_realized_reset();
        let rows_rc = std::rc::Rc::new(rows);
        vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_window, _cx| {
            ExplorerElement::new(
                rows_rc.clone(),
                0.0,
                None,
                std::rc::Rc::new(std::cell::Cell::new(1.0)),
                std::rc::Rc::new(std::cell::Cell::new(0.0)),
            )
        });
        rows_realized()
    }

    #[gpui::test]
    fn element_renders_without_panic(cx: &mut TestAppContext) {
        // Smoke: a small tree prepaints + paints through the real GPUI draw path without panicking.
        let rows = flat_rows(5);
        let realized = realized_for_rows(cx, rows);
        assert!(
            realized >= 1,
            "a non-empty tree should realize at least one row"
        );
    }

    #[gpui::test]
    fn prepaint_realizes_only_visible_rows(cx: &mut TestAppContext) {
        // The deterministic O(visible) gate: a 50-row tree and a 5_000-row tree realize the SAME
        // bounded number of rows — virtualization holds regardless of the 100× total row count.
        let n = 50usize;
        let small = realized_for_rows(cx, flat_rows(n));
        let huge = realized_for_rows(cx, flat_rows(n * 100)); // 5_000 rows
        assert_eq!(
            small, huge,
            "rows realized must be independent of tree size (got {small} vs {huge})"
        );
        // 10 visible rows + a small margin; MUST NOT scale with the 5_000-row tree.
        assert!(
            huge <= 11,
            "realized {huge} rows — virtualization broken (tree has {} rows)",
            n * 100
        );
        assert!(huge >= 1, "a non-empty tree realizes at least one row");
    }

    // ── display_text helper tests ─────────────────────────────────────────────

    /// Helper: build a synthetic `VisibleRow` using a real `NodeId` from a tiny workspace.
    fn one_row(kind: FileKind, expanded: bool) -> VisibleRow {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/r")).unwrap();
        match kind {
            FileKind::Dir => fs.create_dir(Path::new("/r/child")).unwrap(),
            FileKind::File => fs.write(Path::new("/r/child.txt"), b"x").unwrap(),
        }
        let mut ws = Workspace::open(PathBuf::from("/r"), Arc::new(fs), Box::new(NoIgnore));
        ws.expand(ws.root_id()).unwrap();
        let mut rows = ws.flatten();
        rows[0].expanded = expanded;
        rows.into_iter().next().unwrap()
    }

    #[test]
    fn display_text_expanded_dir_has_open_triangle() {
        let row = one_row(FileKind::Dir, true);
        let text = ExplorerElement::display_text(&row);
        assert!(
            text.starts_with("▾ "),
            "expanded dir must start with ▾, got {text:?}"
        );
    }

    #[test]
    fn display_text_collapsed_dir_has_closed_triangle() {
        let row = one_row(FileKind::Dir, false);
        let text = ExplorerElement::display_text(&row);
        assert!(
            text.starts_with("▸ "),
            "collapsed dir must start with ▸, got {text:?}"
        );
    }

    #[test]
    fn display_text_file_has_two_space_prefix() {
        let row = one_row(FileKind::File, false);
        let text = ExplorerElement::display_text(&row);
        assert!(
            text.starts_with("  "),
            "file must start with two spaces, got {text:?}"
        );
    }

    /// The explorer element reports the AccessKit `Tree` role (spec §3.6 a11y roster). Pins the
    /// custom-element half of the `ChromeSurface::ExplorerTree` contract.
    #[test]
    fn explorer_element_reports_tree_role() {
        let el = ExplorerElement::new(
            std::rc::Rc::new(Vec::new()),
            0.0,
            None,
            std::rc::Rc::new(std::cell::Cell::new(1.0)),
            std::rc::Rc::new(std::cell::Cell::new(0.0)),
        );
        assert_eq!(gpui::Element::a11y_role(&el), Some(gpui::Role::Tree));
    }
}
