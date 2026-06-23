//! `SearchResultsElement` — the custom GPUI `Element` that renders streamed content-search results
//! with viewport virtualization (spec D10a/D11). `request_layout → prepaint → paint` realizes ONLY
//! the visible rows; all other rows are never shaped. Durable state stays in the view
//! (`id() -> None`, `source_location() -> None`, mirroring Zed's element model and
//! [`crate::explorer::element::ExplorerElement`]).
//!
//! Two row kinds are shaped: file-**header** rows (the group's path) and **match** rows (the hit's
//! `line_text` snippet). A match row paints the matched span as an INLINE HIGHLIGHT run — a second
//! `TextRun` with a highlight background over `line_text[col-1 .. col-1+len]` (the "matches as
//! decorations", D10a) — computed by [`crate::search::projection::highlight_span`].
//!
//! This module accepts GPUI directly (the seam is `projection`, not a wrapper — spec D5); it
//! converts `f32` logical pixels ↔ `gpui::Pixels` at the boundary.

use crate::search::projection::{self, FileGroup, ResultRow, Viewport};
use gpui::{
    App, Bounds, Element, Font, GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId,
    Pixels, ShapedLine, Style, TextAlign, TextRun, Window,
};

// ── perf-probe: results_realized counter ─────────────────────────────────────
//
// Incremented once per row shaped in `prepaint` (header or match). The virtualization gate asserts
// this is `<= visible_rows + margin` regardless of total match count, proving O(visible) layout
// (spec D11). Compiled out of release builds; zero runtime cost in production. Mirrors the
// explorer's `rows_realized` probe exactly.

#[cfg(any(test, feature = "perf-probe"))]
thread_local! {
    static RESULTS_REALIZED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Reset the results-realized probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn results_realized_reset() {
    RESULTS_REALIZED.with(|c| c.set(0));
}

/// Read the results-realized probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn results_realized() -> usize {
    RESULTS_REALIZED.with(std::cell::Cell::get)
}

/// Increment the results-realized probe. No-op when compiled out.
#[cfg(any(test, feature = "perf-probe"))]
#[inline]
fn note_row_realized() {
    RESULTS_REALIZED.with(|c| c.set(c.get() + 1));
}
#[cfg(not(any(test, feature = "perf-probe")))]
#[inline]
fn note_row_realized() {}

// ── Chrome color constants ──────────────────────────────────────────────────────
//
// The results list is IDE chrome (not syntax-highlighted content), so colors are named chrome
// consts — not theme lookups. Values target a dark-theme default; a future theme-wiring pass can
// replace these with theme tokens without touching layout/paint logic.

/// Foreground color for file-header rows (brighter than match snippets so headers stand out).
const HEADER_FG: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.90,
    a: 1.0,
};

/// Foreground color for match-snippet rows (light grey, readable on a dark background).
const MATCH_FG: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.72,
    a: 1.0,
};

/// Background color painted behind the matched span inside a snippet (translucent amber accent).
const MATCH_HIGHLIGHT_BG: Hsla = Hsla {
    h: 0.12,
    s: 0.85,
    l: 0.50,
    a: 0.45,
};

/// Horizontal inset (logical px) applied to match-snippet rows so they sit visually under their
/// header. Named const per AGENTS.md "No magic values".
const MATCH_INDENT_PX: f32 = 14.0;

// ── PrepaintState ─────────────────────────────────────────────────────────────

/// Per-frame state produced by `prepaint`: the shaped visible rows + geometry.
pub struct SearchResultsPrepaint {
    /// Shaped text lines for `[visible.start, visible.end)`, indexed by `row - visible.start`.
    shaped: Vec<ShapedLine>,
    /// Per-shaped-row horizontal inset (logical px): 0 for headers, [`MATCH_INDENT_PX`] for matches.
    indents: Vec<f32>,
    /// The viewport (logical px) computed from the real bounds.
    viewport: Viewport,
    /// The visible row window these shaped lines correspond to.
    visible: projection::VisibleRows,
}

// ── SearchResultsElement ────────────────────────────────────────────────────────

/// A virtualizing GPUI `Element` for the content-search results list.
///
/// Renders ONLY the rows inside the current viewport from the pre-flattened `rows` slice —
/// `prepaint` shapes `O(visible)` rows and `paint` draws them. [`results_realized`] is the perf
/// probe that the CI gate asserts is bounded by the viewport size regardless of total match count.
///
/// The view ([`crate::search::panel::SearchPanel`]) owns the grouped results model, calls
/// [`projection::flatten`], and hands the resulting `Vec<ResultRow>` plus the groups to this
/// element via `Rc`. No search state lives here.
pub struct SearchResultsElement {
    /// The grouped results model for this frame, shared from the view via cheap `Rc` clone.
    groups: std::rc::Rc<Vec<FileGroup>>,
    /// The flattened row list for this frame (header + match rows), shared via `Rc`.
    rows: std::rc::Rc<Vec<ResultRow>>,
    /// Current scroll offset in fractional rows.
    scroll_top_rows: f32,
    /// Shared cell: `prepaint` writes `height / row_height` here so the view can clamp scroll
    /// and drive page-motion without duplicating the math. Mirrors the explorer's pattern.
    viewport_rows: std::rc::Rc<std::cell::Cell<f32>>,
    /// Shared cell: `prepaint` writes the row area's absolute top `y` (logical px) here so the
    /// view's click handler (Task 14) can map a click's window `y` back to a row index.
    content_top: std::rc::Rc<std::cell::Cell<f32>>,
}

impl SearchResultsElement {
    /// Build an element for the given grouped model + flattened row slice at scroll offset
    /// `scroll_top_rows` (fractional rows). `viewport_rows`/`content_top` are shared cells written
    /// by `prepaint` for the view's scroll clamping and click-mapping (Task 14).
    pub fn new(
        groups: std::rc::Rc<Vec<FileGroup>>,
        rows: std::rc::Rc<Vec<ResultRow>>,
        scroll_top_rows: f32,
        viewport_rows: std::rc::Rc<std::cell::Cell<f32>>,
        content_top: std::rc::Rc<std::cell::Cell<f32>>,
    ) -> Self {
        Self {
            groups,
            rows,
            scroll_top_rows,
            viewport_rows,
            content_top,
        }
    }

    /// The font used by the results list (system default; monospace bundling is a later task).
    fn font() -> Font {
        Font::default()
    }

    /// Display string for a file-header row: the group's path (best-effort lossy string).
    fn header_text(group: &FileGroup) -> String {
        group.path.to_string_lossy().into_owned()
    }

    /// Build the shaped line for one visible [`ResultRow`], plus its horizontal inset.
    ///
    /// - Header → the file path, one `HEADER_FG` run, no inset.
    /// - Match → the `line_text` snippet with a base `MATCH_FG` run split by the highlight span so
    ///   the matched bytes carry a `MATCH_HIGHLIGHT_BG` background (the inline decoration, D10a),
    ///   inset by [`MATCH_INDENT_PX`].
    ///
    /// Returns `None` when the row indexes outside the model (defensive; never happens for a row
    /// produced by [`projection::flatten`] over the same `groups`).
    fn shape_row(
        groups: &[FileGroup],
        row: &ResultRow,
        font: &Font,
        window: &mut Window,
    ) -> Option<(ShapedLine, f32)> {
        match *row {
            ResultRow::Header { group_index } => {
                let group = groups.get(group_index)?;
                let text = Self::header_text(group);
                let runs = single_run(&text, font, HEADER_FG);
                let line = window.text_system().shape_line(
                    gpui::SharedString::from(text),
                    Pixels::from(projection::FONT_SIZE_PX),
                    &runs,
                    None,
                );
                Some((line, 0.0))
            }
            ResultRow::Match {
                group_index,
                match_index,
            } => {
                let m = groups.get(group_index)?.matches.get(match_index)?;
                let snippet = m.line_text.clone();
                let runs = match_runs(&snippet, m, font);
                let line = window.text_system().shape_line(
                    gpui::SharedString::from(snippet),
                    Pixels::from(projection::FONT_SIZE_PX),
                    &runs,
                    None,
                );
                Some((line, MATCH_INDENT_PX))
            }
        }
    }
}

/// One `TextRun` covering the whole string in `color` (or no runs for an empty string).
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

/// Build the `TextRun`s for a match snippet: a base `MATCH_FG` run, split so the matched span
/// (per [`projection::highlight_span`]) carries `MATCH_HIGHLIGHT_BG` — exactly one highlighted run.
///
/// When the span is absent (empty/out-of-range after clamping) the snippet is a single plain run,
/// so the snippet always shapes even if the decoration cannot be placed.
fn match_runs(snippet: &str, m: &lini_search::Match, font: &Font) -> Vec<TextRun> {
    if snippet.is_empty() {
        return Vec::new();
    }
    let base = |len: usize, bg: Option<Hsla>| TextRun {
        len,
        font: font.clone(),
        color: MATCH_FG,
        background_color: bg,
        underline: None,
        strikethrough: None,
    };
    match projection::highlight_span(m, snippet) {
        Some(span) => {
            let mut runs = Vec::with_capacity(3);
            if span.start > 0 {
                runs.push(base(span.start, None));
            }
            runs.push(base(span.end - span.start, Some(MATCH_HIGHLIGHT_BG)));
            if span.end < snippet.len() {
                runs.push(base(snippet.len() - span.end, None));
            }
            runs
        }
        None => vec![base(snippet.len(), None)],
    }
}

impl IntoElement for SearchResultsElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for SearchResultsElement {
    type RequestLayoutState = ();
    type PrepaintState = SearchResultsPrepaint;

    /// Durable state lives in the view, so the element is identity-less (mirrors Zed).
    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    /// No inspector source location: the element is constructed by the view, not a `div!` macro site.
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
        // Fill the available space; the real bounds arrive in prepaint. Mirrors the explorer.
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
        // Share the row area's absolute top so the view (Task 14) can map click-y → row index.
        self.content_top.set(f32::from(bounds.origin.y));

        let row_count = self.rows.len();
        let visible = projection::visible_rows(&viewport, row_count);

        let font = Self::font();
        let cap = visible.end.saturating_sub(visible.start);
        let mut shaped = Vec::with_capacity(cap);
        let mut indents = Vec::with_capacity(cap);

        for row_idx in visible.start..visible.end {
            let Some(row) = self.rows.get(row_idx) else {
                continue;
            };
            if let Some((line, indent)) = Self::shape_row(&self.groups, row, &font, window) {
                shaped.push(line);
                indents.push(indent);
                note_row_realized();
            }
        }

        SearchResultsPrepaint {
            shaped,
            indents,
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

        for (i, line) in prepaint.shaped.iter().enumerate() {
            let doc_row = prepaint.visible.start + i;
            let y = projection::row_top(&prepaint.viewport, doc_row);
            let origin_y = bounds.origin.y + Pixels::from(y);
            let indent = prepaint.indents.get(i).copied().unwrap_or(0.0);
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

/// Log a row-paint error without panicking. Takes a `Display` (gpui's `paint` returns
/// `anyhow::Error`) so this module needs no direct `anyhow` dependency. A dropped row is preferable
/// to a crash (AGENTS.md error rule — no `unwrap`/`expect` on the draw path).
fn log_paint_error(_e: &impl std::fmt::Display) {
    #[cfg(not(test))]
    eprintln!("search: results row paint failed (frame row skipped): {_e}");
}

// ── Tests ────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::search::projection::{flatten, FileGroup};
    use gpui::{px, size, AvailableSpace, TestAppContext};
    use lini_search::Match;
    use std::path::PathBuf;

    fn mk_match(line: u32, col: u32, span: std::ops::Range<usize>, text: &str) -> Match {
        Match {
            path: PathBuf::from("/f.rs"),
            line,
            col,
            byte_range: span,
            line_text: text.to_owned(),
        }
    }

    /// Build `files` groups each with `per_file` identical matches — enough total rows to drive the
    /// O(visible) gate (which only needs the list far taller than the viewport).
    fn groups_with(files: usize, per_file: usize) -> Vec<FileGroup> {
        (0..files)
            .map(|f| FileGroup {
                path: PathBuf::from(format!("/f{f:04}.rs")),
                matches: (0..per_file)
                    .map(|i| mk_match(i as u32 + 1, 1, 0..3, "abc def ghi"))
                    .collect(),
            })
            .collect()
    }

    /// Draw the element headlessly through the real `request_layout → prepaint → paint`, returning
    /// the `results_realized()` counter. Fixed viewport: 220px tall at 22px row height = 10 rows.
    fn realized_for(cx: &mut TestAppContext, groups: Vec<FileGroup>) -> usize {
        let (_view, vcx) = cx.add_window_view(|_window, _cx| gpui::Empty);
        let space = size(
            AvailableSpace::Definite(px(300.0)),
            AvailableSpace::Definite(px(220.0)),
        );
        let rows = flatten(&groups);
        results_realized_reset();
        let groups_rc = std::rc::Rc::new(groups);
        let rows_rc = std::rc::Rc::new(rows);
        vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_window, _cx| {
            SearchResultsElement::new(
                groups_rc.clone(),
                rows_rc.clone(),
                0.0,
                std::rc::Rc::new(std::cell::Cell::new(1.0)),
                std::rc::Rc::new(std::cell::Cell::new(0.0)),
            )
        });
        results_realized()
    }

    #[gpui::test]
    fn element_renders_without_panic(cx: &mut TestAppContext) {
        // Smoke: a small model prepaints + paints through the real GPUI draw path without panicking.
        let realized = realized_for(cx, groups_with(2, 2));
        assert!(realized >= 1, "a non-empty model realizes at least one row");
    }

    /// The deterministic O(visible) gate (the search analogue of the explorer's
    /// `prepaint_realizes_only_visible_rows`): a 50-match result set and a 5000-match result set
    /// realize the SAME bounded number of rows over an identical 10-row viewport.
    #[gpui::test]
    fn prepaint_realizes_only_visible_rows(cx: &mut TestAppContext) {
        // 50 matches across 5 files (55 rows) vs 5000 matches across 5 files (5005 rows).
        let small = realized_for(cx, groups_with(5, 10));
        let huge = realized_for(cx, groups_with(5, 1000));
        assert_eq!(
            small, huge,
            "rows realized must be independent of total match count (got {small} vs {huge})"
        );
        // 10 visible rows + a small margin; MUST NOT scale with the 5005-row list.
        assert!(
            huge <= 11,
            "realized {huge} rows — virtualization broken (list has 5005 rows)"
        );
        assert!(huge >= 1, "a non-empty model realizes at least one row");
    }

    /// A match's `byte_range`/`col` maps to exactly one highlighted run at the right offset in the
    /// shaped row. We assert on the run set `match_runs` produces (the input to the shaper), which
    /// is the load-bearing decoration state — pixels are not asserted.
    #[test]
    fn snippet_highlight_is_one_run_at_the_match_offset() {
        // "xx hello world": "hello" at byte 3 → col 4, width 5.
        let snippet = "xx hello world";
        let m = mk_match(1, 4, 100..105, snippet);
        let runs = match_runs(snippet, &m, &SearchResultsElement::font());

        // Exactly one run carries the highlight background.
        let highlighted: Vec<&TextRun> = runs
            .iter()
            .filter(|r| r.background_color == Some(MATCH_HIGHLIGHT_BG))
            .collect();
        assert_eq!(highlighted.len(), 1, "exactly one highlighted run");

        // The run set partitions the snippet: pre (3) + match (5) + post (rest) = snippet len.
        let total: usize = runs.iter().map(|r| r.len).sum();
        assert_eq!(total, snippet.len(), "runs must cover the whole snippet");

        // The highlighted run is the SECOND run (after the 3-byte "xx " prefix) and is 5 bytes.
        assert_eq!(runs[0].len, 3, "prefix run covers bytes before the match");
        assert_eq!(
            highlighted[0].len, 5,
            "highlight run covers 'hello' (5 bytes)"
        );
    }

    #[test]
    fn snippet_without_highlight_is_single_plain_run() {
        // An out-of-range col (beyond the snippet) yields no decoration → one plain run.
        let snippet = "abc";
        let m = mk_match(1, 99, 300..305, snippet);
        let runs = match_runs(snippet, &m, &SearchResultsElement::font());
        assert_eq!(runs.len(), 1, "no decoration → single run");
        assert!(
            runs[0].background_color.is_none(),
            "the single run carries no highlight"
        );
    }

    /// F3 regression (the search analogue of the editor's
    /// `build_text_runs_never_splits_a_codepoint`): a `Match` whose clamped highlight span would end
    /// inside a multibyte codepoint must NOT produce a `TextRun` boundary that splits it — else
    /// `shape_line` slices a UTF-8 codepoint and panics the platform shaper on the draw path. Every
    /// cumulative run boundary must be a char boundary, and the runs must still tile the snippet.
    #[test]
    fn match_runs_never_splits_a_codepoint() {
        // "café" = c a f é(2 bytes: 3..5) — 5 bytes. col 1 → start 0; byte_range 0..4 ends at byte 4,
        // INSIDE é. Without the char-boundary snap the highlight run would be 4 bytes (mid-é).
        let snippet = "café";
        let m = mk_match(1, 1, 0..4, snippet);
        let runs = match_runs(snippet, &m, &SearchResultsElement::font());

        let mut off = 0usize;
        for r in &runs {
            off += r.len;
            assert!(
                snippet.is_char_boundary(off),
                "run boundary {off} splits a codepoint in {snippet:?}"
            );
        }
        assert_eq!(off, snippet.len(), "runs must tile the whole snippet");

        // Shaping the real row through GPUI must not panic with these runs.
        let highlighted = runs
            .iter()
            .filter(|r| r.background_color == Some(MATCH_HIGHLIGHT_BG))
            .count();
        assert_eq!(highlighted, 1, "exactly one highlighted run");
    }

    #[test]
    fn highlight_at_line_start_has_no_prefix_run() {
        // Match at col 1 (line start): no prefix run, highlight is the FIRST run.
        let snippet = "hello world";
        let m = mk_match(1, 1, 0..5, snippet);
        let runs = match_runs(snippet, &m, &SearchResultsElement::font());
        assert_eq!(
            runs[0].background_color,
            Some(MATCH_HIGHLIGHT_BG),
            "the first run is the highlight when the match starts at col 1"
        );
        assert_eq!(runs[0].len, 5);
    }
}
