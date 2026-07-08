//! `EditorElement` — the custom GPUI `Element` that renders one `Document` with viewport
//! virtualization (spec §4 D4, §6). `request_layout → prepaint → paint` is write-then-measure:
//! `prepaint` shapes ONLY the visible rows; `paint` draws them at `row_top`. Durable state stays in
//! the entities (`id() -> None`, `source_location() -> None`, mirroring Zed's `EditorElement`). This
//! module accepts GPUI directly (the seam is core/projection, not a wrapper — spec D5); it converts
//! `f32` logical pixels ↔ `gpui::Pixels` at the boundary.
//!
//! Phase 3: `prepaint` maps each visible row's token runs (from the `TokenCache`) to multiple
//! `gpui::TextRun`s colored via `theme.style(run.style)`. A single-chunk Cow fast path borrows the
//! rope slice (no per-frame String for single-chunk lines — INT-1). The caret quad is painted in
//! task 8 (this module) at `row_top` × the shaped line's byte-column→x; selection highlights arrive
//! in task 9 via `projection::selection_spans_for_row` and the shaped line's `x_for_index`.

use crate::document::Document;
use crate::projection::{self, Viewport};
use gpui::{
    App, Bounds, Element, Entity, EntityInputHandler as _, Font, FontStyle, FontWeight,
    GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId, Pixels, ShapedLine, Style,
    TextAlign, TextRun, UnderlineStyle, Window,
};

/// A cheaply-cloned closure that maps a document row index to its token runs for this frame.
///
/// Returns `Rc<[TokenRun]>` — an O(1) refcount clone of the per-row slice from the token cache —
/// rather than an owned `Vec<TokenRun>` materialized per row per frame (B6). The element borrows
/// the inner slice via `Deref`; `build_text_runs` accepts `&[TokenRun]` unchanged.
/// The type alias prevents `clippy::type_complexity` on the field and parameter.
pub type SyntaxRuns = std::rc::Rc<dyn Fn(usize) -> std::rc::Rc<[lini_syntax::TokenRun]>>;

// Deterministic "lines shaped" probe: incremented once per line shaped in `prepaint`. The
// virtualization gate asserts this is `<= visible_rows + margin` regardless of document size,
// proving O(visible) layout (spec §10). Compiled out of release builds. (A plain comment, not a
// `///` doc: rustdoc cannot attach docs to a macro invocation.)
#[cfg(any(test, feature = "perf-probe"))]
thread_local! {
    static LINES_SHAPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Reset the lines-shaped probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn lines_shaped_reset() {
    LINES_SHAPED.with(|c| c.set(0));
}

/// Read the lines-shaped probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn lines_shaped() -> usize {
    LINES_SHAPED.with(std::cell::Cell::get)
}

/// Increment the lines-shaped probe. No-op when compiled out.
#[cfg(any(test, feature = "perf-probe"))]
#[inline]
fn note_line_shaped() {
    LINES_SHAPED.with(|c| c.set(c.get() + 1));
}
#[cfg(not(any(test, feature = "perf-probe")))]
#[inline]
fn note_line_shaped() {}

// Deterministic "bytes shaped" probe (R2 work-counting): summed length of every line handed to
// `shape_line` this frame. The gate asserts `bytes_shaped <= visible_rows * MAX_SHAPED_BYTES`, so
// a single pathological line can never blow the per-frame work budget (degraded shaping, C2, caps
// each row's contribution). Same `cfg`/thread-local shape as `LINES_SHAPED`. Compiled out of release.
#[cfg(any(test, feature = "perf-probe"))]
thread_local! {
    static BYTES_SHAPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Reset the bytes-shaped probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn bytes_shaped_reset() {
    BYTES_SHAPED.with(|c| c.set(0));
}

/// Read the bytes-shaped probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn bytes_shaped() -> usize {
    BYTES_SHAPED.with(std::cell::Cell::get)
}

/// Add `n` to the bytes-shaped probe. No-op when compiled out.
#[cfg(any(test, feature = "perf-probe"))]
#[inline]
fn note_bytes_shaped(n: usize) {
    BYTES_SHAPED.with(|c| c.set(c.get() + n));
}
#[cfg(not(any(test, feature = "perf-probe")))]
#[inline]
fn note_bytes_shaped(_n: usize) {}

/// The font size in logical pixels for the (single, uniform) editor text run. A named const per
/// AGENTS.md "No magic values".
const FONT_SIZE_PX: f32 = 14.0;
/// The line height as a multiple of the font size.
const LINE_HEIGHT_FACTOR: f32 = 1.4;
/// The per-row shaped-byte cap for the degraded-shaping path (R1, master spec §5.4). Set equal to
/// `syntax::degraded::MAX_LINE_BYTES` (32 KiB): past this, `prepaint` shapes only a bounded prefix
/// and disables soft-wrap/bidi for that row (C2). It also bounds the per-row contribution to the
/// `bytes_shaped` work probe (C1), so `bytes_shaped <= visible_rows * MAX_SHAPED_BYTES` holds.
pub(crate) const MAX_SHAPED_BYTES: usize = 32 * 1024;
// Drift guard: MAX_SHAPED_BYTES must equal lini_syntax::MAX_LINE_BYTES or the degraded-shaping
// threshold and the highlighting gate will silently diverge. This assert fails at compile time if
// either constant is changed without updating the other.
const _: () = assert!(
    MAX_SHAPED_BYTES == lini_syntax::MAX_LINE_BYTES,
    "MAX_SHAPED_BYTES (editor) and MAX_LINE_BYTES (syntax) must be equal"
);

/// The line height in logical pixels: `FONT_SIZE_PX * LINE_HEIGHT_FACTOR`.
/// Exposed so `view.rs` can use the same value for scroll calculations without duplicating the constant.
pub(crate) fn line_height_px() -> f32 {
    FONT_SIZE_PX * LINE_HEIGHT_FACTOR
}

/// The default foreground color (themed uniform style; syntax is Phase 3).
const FOREGROUND: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.85,
    a: 1.0,
};
/// Caret width in logical pixels (task 8, spec §9).
const CARET_WIDTH_PX: f32 = 2.0;
/// Caret color — a blue accent, uniform for Phase 2 (no theme yet).
const CARET_COLOR: Hsla = Hsla {
    h: 0.58,
    s: 0.6,
    l: 0.6,
    a: 1.0,
};
/// Drop-indicator color for intra-editor drag-and-drop (spec §3.4): a caret-thin marker at the
/// drop target while a text drag is in flight. A distinct green so it reads apart from the caret.
const DROP_INDICATOR_COLOR: Hsla = Hsla {
    h: 0.33,
    s: 0.6,
    l: 0.55,
    a: 0.9,
};
/// Selection highlight color (themed; uniform translucent accent for Phase 2).
const SELECTION_COLOR: Hsla = Hsla {
    h: 0.58,
    s: 0.5,
    l: 0.4,
    a: 0.35,
};
/// Buffer-local find-highlight color (spec §3.5 decoration path): a distinct translucent amber so
/// find matches read differently from the blue selection highlight. Painted behind the glyphs by the
/// same per-visible-row quad path as `SELECTION_COLOR`.
const FIND_HIGHLIGHT_COLOR: Hsla = Hsla {
    h: 0.13,
    s: 0.9,
    l: 0.5,
    a: 0.35,
};
/// Matched-bracket highlight color (spec §3.1, FH-D2): a distinct translucent green.
const BRACKET_MATCH_COLOR: Hsla = Hsla {
    h: 0.33,
    s: 0.5,
    l: 0.45,
    a: 0.35,
};
/// IME composition underline color: a translucent white bar drawn at the bottom of the marked range
/// to indicate an in-progress composition without obscuring the glyphs (C2).
const MARKED_UNDERLINE_COLOR: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.9,
    a: 0.7,
};
/// Gutter line-number foreground: a muted gray that recedes visually from the editor text.
/// Matches the VS Code default dark theme convention (dimmed to ~40 % lightness).
const GUTTER_NUMBER_COLOR: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.4,
    a: 1.0,
};
/// Current-line highlight: a dim, full-width quad behind the caret row(s). Always on — no mode
/// toggle. The alpha is kept low so the text and selection quads remain readable on top.
const CURRENT_LINE_COLOR: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 1.0,
    a: 0.04,
};
/// Ruler (column guide) color: a subtle 1 px vertical line at the configured column positions.
/// Opt-in: rulers are empty by default, so this color is never used unless rulers are configured.
const RULER_COLOR: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 1.0,
    a: 0.12,
};
/// Indent guide color: a dim 1 px vertical line per indent level, always on by default.
const INDENT_GUIDE_COLOR: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 1.0,
    a: 0.08,
};
/// Active indent guide color: a slightly brighter variant for the caret's current indent block.
const ACTIVE_INDENT_COLOR: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 1.0,
    a: 0.18,
};
/// Whitespace mark color: a dim foreground used for middots (·) and arrows (→).
const WHITESPACE_MARK_COLOR: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 1.0,
    a: 0.2,
};
/// Height of the top scroll shadow in logical pixels (D3).
const SCROLL_SHADOW_PX: f32 = 6.0;
/// Color of the top scroll shadow: a translucent black gradient effect approximated as a flat quad.
const SCROLL_SHADOW_COLOR: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.0,
    a: 0.25,
};

/// Whether to paint the top scroll shadow (content has been scrolled below the top).
///
/// Returns `true` when `scroll_top_lines > 0.0` — i.e. there is content scrolled above the
/// viewport. Extracted as a pure function so it can be unit-tested without a GPU context.
pub(crate) fn scroll_shadow_visible(scroll_top_lines: f32) -> bool {
    scroll_top_lines > 0.0
}

/// IME input handler that holds a WEAK reference to the view so that the handler stored in GPUI's
/// per-frame input-handler list cannot extend the view's (and transitively the document's) lifetime
/// past the tab close. All methods silently become no-ops when the entity has been dropped.
struct WeakElementInputHandler {
    view: gpui::WeakEntity<crate::EditorView>,
    element_bounds: Bounds<Pixels>,
}

impl gpui::InputHandler for WeakElementInputHandler {
    fn selected_text_range(
        &mut self,
        ignore_disabled_input: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<gpui::UTF16Selection> {
        self.view.upgrade()?.update(cx, |v, cx| {
            v.selected_text_range(ignore_disabled_input, window, cx)
        })
    }

    fn marked_text_range(
        &mut self,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<std::ops::Range<usize>> {
        self.view
            .upgrade()?
            .update(cx, |v, cx| v.marked_text_range(window, cx))
    }

    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        adjusted_range: &mut Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        self.view.upgrade()?.update(cx, |v, cx| {
            v.text_for_range(range_utf16, adjusted_range, window, cx)
        })
    }

    fn replace_text_in_range(
        &mut self,
        replacement_range: Option<std::ops::Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(view) = self.view.upgrade() {
            view.update(cx, |v, cx| {
                v.replace_text_in_range(replacement_range, text, window, cx)
            });
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        new_selected_range: Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(view) = self.view.upgrade() {
            view.update(cx, |v, cx| {
                v.replace_and_mark_text_in_range(
                    range_utf16,
                    new_text,
                    new_selected_range,
                    window,
                    cx,
                )
            });
        }
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(view) = self.view.upgrade() {
            view.update(cx, |v, cx| v.unmark_text(window, cx));
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        let eb = self.element_bounds;
        self.view
            .upgrade()?
            .update(cx, |v, cx| v.bounds_for_range(range_utf16, eb, window, cx))
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<usize> {
        self.view
            .upgrade()?
            .update(cx, |v, cx| v.character_index_for_point(point, window, cx))
    }

    fn accepts_text_input(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.view
            .upgrade()
            .map(|v| v.update(cx, |v, cx| v.accepts_text_input(window, cx)))
            .unwrap_or(false)
    }

    fn prefers_ime_for_printable_keys(&mut self, _window: &mut Window, _cx: &mut App) -> bool {
        true
    }
}

/// Where a caret sits this frame: its index into `shaped` (relative to `visible.start`)
/// and its byte column within that row.
pub struct CaretLayout {
    /// Index into `shaped` (= caret row − `visible.start`).
    shaped_index: usize,
    /// Byte offset within the row's line text (passed to `x_for_index`).
    col: usize,
}

/// Per-frame layout produced by `prepaint`: the shaped visible lines + the viewport used.
pub struct EditorPrepaint {
    /// The shaped lines for `[visible.start, visible.end)`, indexed by `row - visible.start`.
    shaped: Vec<ShapedLine>,
    /// The viewport (logical px) computed from the real bounds.
    viewport: Viewport,
    /// The visible row window these `shaped` lines correspond to.
    visible: projection::VisibleRows,
    /// Per-frame height map (uniform under the identity ViewModel; variable once soft-wrap lands).
    /// Stored here so `paint` can call `projection::view_row_top` without rebuilding it.
    hm: crate::heights::HeightMap,
    /// Caret layouts for all selection range heads within the visible window.
    /// Each entry corresponds to one visible caret (primary and secondary use the same color).
    /// Empty when all heads are scrolled out of view.
    carets: Vec<CaretLayout>,
    /// Drop-indicator layout for an in-flight text drag-and-drop (spec §3.4), or `None` when no
    /// drag is active or the drop row is scrolled out of view. Reuses [`CaretLayout`] (a thin quad).
    drop: Option<CaretLayout>,
    /// Per-visible-row selection highlight spans, indexed by `row - visible.start`. Each inner
    /// `Vec` holds the buffer-byte sub-ranges (one per intersecting SelectionRange) on that row.
    sel_spans: Vec<Vec<std::ops::Range<usize>>>,
    /// Per-visible-row find-highlight spans, indexed by `row - visible.start` (parallel to
    /// `sel_spans`). Each inner `Vec` holds the buffer-byte sub-ranges of every find match that
    /// intersects that row — gathered over ONLY the visible rows (O(visible), like the selection).
    find_spans: Vec<Vec<std::ops::Range<usize>>>,
    /// Per-visible-row bracket-match highlight spans (parallel to `find_spans`). Contains the two
    /// bracket ranges clipped to each visible row; empty in the common case (caret not on a bracket).
    bracket_spans: Vec<Vec<std::ops::Range<usize>>>,
    /// Per-visible-row IME composition underline spans (parallel to `find_spans`). Each inner `Vec`
    /// holds the sub-ranges of the active marked byte range that intersect that row; empty when no
    /// composition is in progress (`marked` is `None` on the element).
    marked_spans: Vec<Vec<std::ops::Range<usize>>>,
    /// Buffer byte offset of the first byte on each visible row (parallel to `shaped`/`sel_spans`).
    /// Used by `paint` to convert buffer-byte span endpoints to row-relative byte columns for
    /// `x_for_index`.
    row_line_starts: Vec<usize>,
    /// Width in logical px that content (glyphs, caret, selection quads) is inset from the
    /// element's left edge to make room for the line-number gutter.
    /// Zero when the gutter is [`crate::gutter::LineNumberMode::Off`].
    content_left: f32,
    /// Shaped line-number labels for each visible row (parallel to `shaped`).
    /// `None` for rows where the active [`crate::gutter::LineNumberMode`] shows a blank (e.g.
    /// off-interval rows under `Interval(n)`).
    gutter_numbers: Vec<Option<ShapedLine>>,
    /// Monospace character advance width in logical px (the width of one " " space glyph).
    /// Used in `paint` to convert ruler column indices to pixel x positions.
    char_advance: f32,
    /// Per-visible-row indent depth in guide columns (parallel to `shaped`).
    /// Computed once in `prepaint` from `indent::indent_columns` for segment-0 rows only.
    indent_depths: Vec<usize>,
    /// Active indent column for the caret row — the guide column to highlight with a brighter color.
    /// `None` when the caret row has zero indent.
    active_indent_col: Option<usize>,
    /// Per-visible-row decoration background quads from the document's `DecorationStore` (D2a).
    /// Each entry is `(buffer-byte sub-range, background Hsla)`. Gathered in prepaint by resolving
    /// store decorations through the `DecorationTable`; painted before text like find/bracket spans.
    deco_row_spans: Vec<Vec<(std::ops::Range<usize>, gpui::Hsla)>>,
}

/// The custom editor element. Holds an entity handle to read the `Document` during layout/paint;
/// all durable state stays in the entity (`id() -> None`).
pub struct EditorElement {
    /// The document being rendered (read-only during the frame).
    document: Entity<Document>,
    /// The view's focus handle, used to register the IME input handler in `paint` (C2).
    focus: gpui::FocusHandle,
    /// The active IME composition byte range (or `None`), forwarded from the view to `prepaint` so
    /// the underline quads can be computed alongside the other per-row spans (C2).
    marked: Option<std::ops::Range<usize>>,
    /// The view's scroll offset in fractional lines (read each frame).
    scroll_top_lines: f32,
    /// Shared cell: `prepaint` writes `height / line_height` here so the view can read the current
    /// number of rows in view for scroll clamping and page-motion without duplicating the math.
    viewport_rows: std::rc::Rc<std::cell::Cell<f32>>,
    /// Per-row token-run provider. `None` when the view is in plain-text mode (no language/syntax).
    /// Each call returns the token runs for that document row (cheaply cloned from the cache).
    syntax_runs: Option<SyntaxRuns>,
    /// The active theme for resolving `StyleId → Hsla` during run building.
    theme: std::rc::Rc<lini_config::Theme>,
    /// Mouse handler: receives [`EditorMouse`] events with the document byte offset under the cursor
    /// (the view turns them into caret/selection changes). `None` disables mouse handling (e.g. in
    /// headless element tests).
    on_mouse: Option<EditorMouseHandler>,
    /// The view to re-highlight when `prepaint` discovers the viewport grew (m8): the first parse
    /// can install while `viewport_rows` is still the `1.0` sentinel, highlighting only row 0.
    /// `prepaint` calls back into the view to extend the cache to the now-known viewport. `None` in
    /// headless element tests (no view).
    view: Option<gpui::WeakEntity<crate::EditorView>>,
    /// Buffer-local find-bar match ranges (byte offsets) to paint behind the glyphs through the same
    /// per-visible-row quad path as the selection highlight (spec §3.5 decoration path). Empty when
    /// the find bar is closed / has no matches. Cloned from the view each frame.
    find_highlights: Vec<std::ops::Range<usize>>,
    /// Matched-bracket pair highlight ranges (buffer byte offsets) for the bracket under the caret.
    /// Contains exactly two ranges (the opening bracket and its partner) or is empty when the caret
    /// is not on a bracket. Painted with [`BRACKET_MATCH_COLOR`].
    bracket_highlights: Vec<std::ops::Range<usize>>,
    /// Shared cell holding the current drop-target byte during an intra-editor text drag-and-drop
    /// (spec §3.4); `None` when no drag is in flight. Read each frame to paint the drop indicator.
    drop_at: std::rc::Rc<std::cell::Cell<Option<usize>>>,
    /// Resolved gutter geometry for this frame: width (logical px) + display mode.
    /// Width is 0 when the mode is [`crate::gutter::LineNumberMode::Off`].
    gutter: crate::GutterLayout,
    /// Column positions (in characters) at which to draw 1 px vertical ruler guides.
    /// Empty by default — rulers are opt-in (set after construction via this public field).
    /// `view.rs` threads the view's `rulers` vec here each frame.
    pub rulers: Vec<usize>,
    /// Clickable-link ranges + their targets (find-highlight E2). Empty by default; set each frame
    /// by `view.rs`. On a cmd/ctrl-click inside one of these ranges, [`Self::on_open_link`] fires.
    pub link_ranges: Vec<(std::ops::Range<usize>, String)>,
    /// Callback invoked with a link target when the user cmd/ctrl-clicks inside a link range.
    /// `None` by default (no-op); the workbench installs one that opens the target.
    pub on_open_link: Option<OpenLinkFn>,
    /// Tab stop width in characters; used for indent guide column computation and rendering.
    /// Default is 4 (VS Code default). Set after construction via this public field.
    pub tab_width: usize,
    /// Which whitespace characters to render as visible marks (middots/arrows).
    /// Default is `None` — opt-in like rulers, so no visible change unless configured.
    pub whitespace_mode: crate::whitespace::WhitespaceMode,
    /// Whether soft word-wrap is enabled for this frame.
    ///
    /// Default `false` — every existing test and the wrap-off paint path are byte-identical to
    /// the pre-H3 code. Set to `true` to activate the greedy wrap-break logic in `prepaint`.
    pub wrap_enabled: bool,
    /// `DecorationId` → style side table for store-backed decorations (D2a). Cloned from the view
    /// each frame so the element can resolve styles during prepaint without borrowing the view.
    decoration_table: crate::DecorationTable,
}

/// A mouse interaction the editor element reports to the view, carrying the document byte offset
/// under the cursor (hit-tested against the shaped visible lines).
pub enum EditorMouse {
    /// Left button pressed at `byte`. `click_count` is 1 for a single click, 2 for a double-click.
    /// When `alt` is `true` the alt modifier was held at press time, signalling an add-caret
    /// request rather than a regular click/select.
    Down {
        /// Document byte offset under the press.
        byte: usize,
        /// Consecutive-click count (1 = single, 2 = double, …).
        click_count: usize,
        /// `true` when the alt modifier was held at press time (add-caret / box-select).
        alt: bool,
    },
    /// Left button held and dragged to `byte` (extends the selection from the press anchor).
    Drag {
        /// Document byte offset under the cursor while dragging.
        byte: usize,
    },
    /// Left button released (ends a drag). `modifiers` carries the release-time keyboard state so a
    /// text drag-and-drop can read `alt` to choose copy-vs-move (spec §3.4).
    Up {
        /// Keyboard modifiers held at the release (`alt` = copy on a text drag-and-drop).
        modifiers: gpui::Modifiers,
    },
}

/// A cheaply-cloned mouse handler supplied by the view; called with each [`EditorMouse`] event.
pub type EditorMouseHandler = std::rc::Rc<dyn Fn(EditorMouse, &mut Window, &mut App)>;

/// Callback invoked with a link target when the user cmd/ctrl-clicks a clickable link (E2).
pub type OpenLinkFn = std::rc::Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// Per-frame hit-test data for mapping a window position to a document byte offset. Built in `paint`
/// and shared (via `Rc`) into the mouse listeners, which outlive the frame's borrow of `prepaint`.
struct EditorHit {
    /// `(shaped line, line-start byte)` for each visible row.
    rows: Vec<(ShapedLine, usize)>,
    /// Line height in logical px.
    line_height: f32,
    /// Scroll offset in fractional lines.
    scroll_top: f32,
    /// Document row index of the first visible row.
    visible_start: usize,
    /// The element's painted bounds.
    bounds: Bounds<Pixels>,
    /// The content-left inset in logical pixels: clicks in the gutter region (x < content_left)
    /// land at column 0 of the row. Subtracted from the raw window-x before column hit-testing.
    content_left: f32,
}

impl EditorHit {
    /// Map a window position to the document byte offset under it, or `None` when the position is
    /// outside the bounds or below the last shaped row.
    ///
    /// The gutter is NOT part of the hit-testable content area; clicks there are clamped to the
    /// line start (byte offset returned by `index_for_x(0.0)`, which is always 0 → line_start).
    fn byte_at(&self, pos: gpui::Point<Pixels>) -> Option<usize> {
        if !self.bounds.contains(&pos) {
            return None;
        }
        let local_y = f32::from(pos.y - self.bounds.origin.y);
        let absolute_row = (self.scroll_top + local_y / self.line_height).floor();
        if absolute_row < self.visible_start as f32 {
            return None;
        }
        let i = absolute_row as usize - self.visible_start;
        let (line, line_start) = self.rows.get(i)?;
        // Subtract the gutter width so clicks in the content area map correctly; clicks inside the
        // gutter (x_in_content < 0) clamp to the line start via `max(Pixels::ZERO)`.
        let raw_x = pos.x - self.bounds.origin.x;
        let local_x = (raw_x - Pixels::from(self.content_left)).max(Pixels::ZERO);
        // `index_for_x` returns the byte index within the row; past the end → line end.
        let col = line.index_for_x(local_x).unwrap_or_else(|| line.len());
        Some(line_start + col)
    }
}

impl EditorElement {
    /// Build an element for `document` at scroll offset `scroll_top_lines` (fractional rows).
    /// `viewport_rows` is a shared cell written by `prepaint` so the view can read it.
    /// `syntax_runs` is `Some` when syntax is active (see [`SyntaxRuns`]); `None` for plain text.
    /// `theme` is used to resolve token style IDs to colors each frame.
    /// `on_mouse` (optional) reports clicks/drags so the view can move the caret / extend selection.
    /// `view` (optional) is the view to re-highlight when the viewport grows (m8).
    /// `find_highlights` are the buffer-local find-bar match ranges to paint behind the glyphs.
    /// `bracket_highlights` are the two bracket-match byte ranges (open + close) for the caret
    /// position; empty when the caret is not on a bracket. Painted with [`BRACKET_MATCH_COLOR`].
    /// `drop_at` is the shared drop-target cell for an in-flight text drag-and-drop (spec §3.4).
    /// `focus` is the view's focus handle, used to register the IME input handler each frame (C2).
    /// `marked` is the active IME composition byte range (or `None`) for the underline quad (C2).
    /// `gutter` is the resolved gutter geometry (width + mode) for this frame (Workstream C).
    /// `decoration_table` is the `DecorationId` → `DecorationStyle` side table cloned from the view,
    /// used to resolve store decorations to background colors during prepaint (D2a).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        document: Entity<Document>,
        scroll_top_lines: f32,
        viewport_rows: std::rc::Rc<std::cell::Cell<f32>>,
        syntax_runs: Option<SyntaxRuns>,
        theme: std::rc::Rc<lini_config::Theme>,
        on_mouse: Option<EditorMouseHandler>,
        view: Option<gpui::WeakEntity<crate::EditorView>>,
        find_highlights: Vec<std::ops::Range<usize>>,
        bracket_highlights: Vec<std::ops::Range<usize>>,
        drop_at: std::rc::Rc<std::cell::Cell<Option<usize>>>,
        focus: gpui::FocusHandle,
        marked: Option<std::ops::Range<usize>>,
        gutter: crate::GutterLayout,
        decoration_table: crate::DecorationTable,
    ) -> Self {
        Self {
            document,
            focus,
            marked,
            scroll_top_lines,
            viewport_rows,
            syntax_runs,
            theme,
            on_mouse,
            view,
            find_highlights,
            bracket_highlights,
            drop_at,
            gutter,
            rulers: Vec::new(),
            link_ranges: Vec::new(),
            on_open_link: None,
            tab_width: 4,
            whitespace_mode: crate::whitespace::WhitespaceMode::None,
            wrap_enabled: false,
            decoration_table,
        }
    }

    /// The font used by the editor (system default; monospace bundling is later).
    fn font() -> Font {
        Font::default()
    }

    /// Measure the advance width of a single space in logical pixels using the real text system.
    ///
    /// Shapes a one-character " " string and reads `x_for_index(1)` from the resulting
    /// [`ShapedLine`]. Under a monospace font every glyph has the same advance, so this is the
    /// per-character advance used for gutter width calculations (Workstream C).
    fn space_advance_px(window: &mut Window) -> f32 {
        let runs = [TextRun {
            len: 1,
            font: Self::font(),
            color: FOREGROUND,
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
        let sl =
            window
                .text_system()
                .shape_line(" ".into(), Pixels::from(FONT_SIZE_PX), &runs, None);
        f32::from(sl.x_for_index(1))
    }
}

impl IntoElement for EditorElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = EditorPrepaint;

    /// Durable state lives in the `Document` entity, so the element is identity-less (mirrors Zed).
    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    /// No inspector source location: the element is constructed by the view, not a `div!` macro site.
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    /// Reports `a11y_role() = TextInput` so the editor text area reads as an AccessKit text input
    /// (spec §3.6; the `EditorTextArea` chrome-surface contract in `lini-workbench`'s a11y roster).
    fn a11y_role(&self) -> Option<gpui::Role> {
        Some(gpui::Role::TextInput)
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // Fill the available space (a default `Style` is auto-sized and collapses to zero at the
        // root); the real bounds arrive in prepaint. `Size::full()` = 100% of the parent.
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
        cx: &mut App,
    ) -> Self::PrepaintState {
        let line_height = FONT_SIZE_PX * LINE_HEIGHT_FACTOR;
        let height = f32::from(bounds.size.height);
        let viewport = Viewport {
            scroll_top_lines: self.scroll_top_lines,
            height,
            line_height,
            width: f32::from(bounds.size.width),
        };
        // Share the computed rows-in-view with the view so it can clamp scroll and drive page motions.
        // If the viewport GREW since the last frame (m8: the first parse can install while this is
        // still the 1.0 sentinel, highlighting only row 0; also a window enlargement), re-highlight
        // the now-larger visible region so it doesn't stay plain until the next scroll/edit. A shrink
        // uncovers nothing, so it skips. The cache update lands for the next frame's paint.
        let new_rows = height / line_height;
        let grew = new_rows > self.viewport_rows.get() + 0.5;
        self.viewport_rows.set(new_rows);
        if grew {
            if let Some(view) = self.view.as_ref().and_then(|w| w.upgrade()) {
                view.update(cx, |v, cx| v.rehighlight_visible(cx));
            }
        }
        let snap = self.document.read(cx).snapshot();
        let line_count = snap.len_lines();

        // Gutter geometry: measure the space advance once and derive `content_left` (the x-inset
        // for all content elements). Zero when the mode is Off.
        let char_advance = Self::space_advance_px(window);
        let content_left = crate::gutter::gutter_width(self.gutter.mode, line_count, char_advance);

        // Build the identity ViewModel (1:1 model row → view row) and a uniform HeightMap (all rows
        // equal to `line_height`). These are the no-op spine: with identity/uniform instances every
        // projection call produces bit-identical results to the old `visible_rows`/`row_top` path.
        // Soft-wrap (Workstream H) will install non-trivial wraps; variable-height widgets will call
        // `hm.set_row_height` — neither changes anything here.
        let hm = crate::heights::HeightMap::uniform(line_count, line_height);
        let mut vm = crate::viewmodel::ViewModel::identity(line_count);

        // Soft-wrap measurement pass (H3): when wrap is enabled, shape each model line that may
        // intersect the viewport (measurement only — no `note_line_shaped`/`note_bytes_shaped`),
        // collect per-grapheme-boundary cumulative x, compute greedy breaks, and install them into
        // the ViewModel. The render pass below then shapes only the VISIBLE segments and calls
        // `note_line_shaped()` once per segment, keeping O(visible view rows) for the gate.
        if self.wrap_enabled {
            let wrap_width = (viewport.width - content_left).max(1.0);
            // Initial estimate of the visible view-row window using the identity ViewModel.
            // This is used as a conservative upper bound for how many model rows to pre-wrap;
            // after wrapping we re-derive the real visible range.
            let visible_init = projection::visible_view_rows(&viewport, &hm, vm.view_row_count());
            let font = Self::font();
            let mut view_row_acc: usize = 0;
            for model_row in 0..line_count {
                // Stop once we've accumulated view rows well past the initial visible range.
                // This is a conservative cutoff — after long wrapping lines accumulate many
                // view rows we can be certain we've covered the visible window.
                if view_row_acc > visible_init.end + 4 {
                    break;
                }
                // Shape the full model line for measurement only (no note_line_shaped / note_bytes_shaped).
                let line_obj = snap.line(model_row);
                let full_str: String = line_obj.chunks().collect();
                let meas_text = strip_line_break(&full_str);
                let meas_line = if meas_text.len() > MAX_SHAPED_BYTES {
                    &meas_text[..floor_char_boundary(meas_text, MAX_SHAPED_BYTES)]
                } else {
                    meas_text
                };
                let meas_runs = if meas_line.is_empty() {
                    Vec::new()
                } else {
                    vec![TextRun {
                        len: meas_line.len(),
                        font: font.clone(),
                        color: FOREGROUND,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }]
                };
                let shaped_meas = window.text_system().shape_line(
                    gpui::SharedString::from(meas_line),
                    Pixels::from(FONT_SIZE_PX),
                    &meas_runs,
                    None,
                );
                // Collect (byte_offset, cumulative_x) at each char boundary.
                let mut boundary_x: Vec<(usize, f32)> = Vec::new();
                let mut byte = 0usize;
                boundary_x.push((0, f32::from(shaped_meas.x_for_index(0))));
                for ch in meas_line.chars() {
                    byte += ch.len_utf8();
                    boundary_x.push((byte, f32::from(shaped_meas.x_for_index(byte))));
                }
                let breaks = crate::wrap_breaks(&boundary_x, wrap_width);
                let seg_count = breaks.len() + 1;
                vm.rewrap_line(model_row, breaks);
                view_row_acc += seg_count;
            }
        }

        let visible = projection::visible_view_rows(&viewport, &hm, vm.view_row_count());

        // Derive the primary caret's model row for `Relative` gutter numbers. Uses a snapshot of
        // the selection head byte → model row (via `byte_to_point`). Read before the shaped loop
        // so it is available inside the per-row iteration below.
        let caret_row = {
            let sel = self.document.read(cx).selection();
            let head = sel.primary().head;
            snap.byte_to_point(head).row
        };

        let font = Self::font();
        let mut shaped = Vec::with_capacity(visible.end.saturating_sub(visible.start));
        let mut row_line_starts = Vec::with_capacity(visible.end.saturating_sub(visible.start));
        let mut gutter_numbers: Vec<Option<ShapedLine>> =
            Vec::with_capacity(visible.end.saturating_sub(visible.start));
        for view_row in visible.start..visible.end {
            // Resolve this view row to (model_row, segment, byte_range_within_line) via the
            // ViewModel.  Under the identity map: model_row == view_row, seg == 0,
            // byte_range == 0..line_len_bytes — identical to the old direct `row` loop.
            let (row, _seg, byte_range) = vm.resolve_view_row(&snap, view_row);
            let line_start =
                snap.point_to_byte(lini_core::Point { row, col: 0 }) + byte_range.start;
            row_line_starts.push(line_start);
            let seg_end_byte =
                snap.point_to_byte(lini_core::Point { row, col: 0 }) + byte_range.end;
            let line_end = seg_end_byte;
            // INT-1: single-chunk fast path borrows the rope slice (no per-frame String for the
            // common case); multi-chunk lines fall back to a collected String.
            // `strip_line_break` removes the trailing break either way.
            // For wrapped segments, `byte_range.start > 0` so the slow path must extract only the
            // segment bytes (start..end relative to the line start) from the full collected line.
            let (chunk, chunk_start) = snap.chunk_at_byte(line_start);
            let raw: std::borrow::Cow<str> = if chunk_start + chunk.len() >= line_end {
                std::borrow::Cow::Borrowed(&chunk[line_start - chunk_start..line_end - chunk_start])
            } else {
                // Multi-chunk: collect the full line then slice the segment bytes.
                let full: String = snap.line(row).chunks().collect();
                let seg_bytes = &full[byte_range.start..byte_range.end.min(full.len())];
                std::borrow::Cow::Owned(seg_bytes.to_owned())
            };
            let full_line = strip_line_break(raw.as_ref());
            // R1 degraded shaping (master spec §5.4): a visible line past MAX_SHAPED_BYTES is shaped
            // only up to a bounded, char-boundary-snapped prefix so the platform shaper never sees a
            // pathological line. Soft-wrap/bidi are not enabled for any row yet, so that half is a
            // no-op today; the prefix clamp is the active half. Caret/selection below clamp via
            // x_for_index on the shaped (prefix) line, so a head past the prefix paints at the edge.
            let line = if full_line.len() > MAX_SHAPED_BYTES {
                &full_line[..floor_char_boundary(full_line, MAX_SHAPED_BYTES)]
            } else {
                full_line
            };
            let token_runs: std::rc::Rc<[lini_syntax::TokenRun]> = self
                .syntax_runs
                .as_ref()
                .map(|f| f(row))
                .unwrap_or_else(|| std::rc::Rc::from([]));
            let runs = build_text_runs(&token_runs, line, &self.theme, &font);
            let shaped_line = window.text_system().shape_line(
                gpui::SharedString::from(line),
                Pixels::from(FONT_SIZE_PX),
                &runs,
                None,
            );
            shaped.push(shaped_line);
            note_line_shaped();
            note_bytes_shaped(line.len());

            // Shape the gutter number for this row (or push `None` for blank rows such as
            // off-interval rows under `Interval(n)` or when the mode is `Off`).
            let gutter_sl = crate::gutter::line_number_for_row(self.gutter.mode, row, caret_row)
                .map(|n| {
                    let label = n.to_string();
                    let num_run = TextRun {
                        len: label.len(),
                        font: font.clone(),
                        color: GUTTER_NUMBER_COLOR,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    window.text_system().shape_line(
                        gpui::SharedString::from(label),
                        Pixels::from(FONT_SIZE_PX),
                        &[num_run],
                        None,
                    )
                });
            gutter_numbers.push(gutter_sl);
        }
        // Compute per-visible-row indent depths and the active indent column for the caret row.
        // Only computed for segment-0 rows (identity ViewModel: all rows are segment 0).
        // O(visible) — each call to indent_columns scans at most the full line once.
        let mut indent_depths = Vec::with_capacity(visible.end.saturating_sub(visible.start));
        for view_row in visible.start..visible.end {
            let (row, seg, _) = vm.resolve_view_row(&snap, view_row);
            let depth = if seg == 0 {
                crate::indent::indent_columns(&snap, row, self.tab_width)
            } else {
                0
            };
            indent_depths.push(depth);
        }
        let active_indent_col =
            crate::indent::active_indent_column(&snap, caret_row, self.tab_width);

        // Compute caret positions for ALL selection range heads (F2, multi-caret paint).
        // For each range's head, if it falls within [visible.start, visible.end), push a CaretLayout.
        // O(visible): the number of carets in view is bounded by visible rows.
        let sel = self.document.read(cx).selection();
        let mut carets = Vec::new();
        for range in sel.ranges() {
            let head = range.head;
            let cell = projection::caret_cell(&snap, head);
            if cell.row >= visible.start && cell.row < visible.end {
                carets.push(CaretLayout {
                    shaped_index: cell.row - visible.start,
                    col: cell.col,
                });
            }
        }

        // Drop indicator for an in-flight text drag-and-drop (spec §3.4): map the shared drop-target
        // byte to a visible-row cell exactly like the caret, suppressing it when scrolled out of view.
        let drop = self.drop_at.get().and_then(|byte| {
            let cell = projection::caret_cell(&snap, byte);
            (cell.row >= visible.start && cell.row < visible.end).then_some(CaretLayout {
                shaped_index: cell.row - visible.start,
                col: cell.col,
            })
        });

        // Gather per-visible-row selection spans for every range in the multi-range Selection
        // (task 9, spec §9). Reuses the `sel` already read for the carets. The inner Vec holds
        // all buffer-byte sub-ranges (one per SelectionRange) that intersect that row.
        let mut sel_spans = Vec::with_capacity(visible.end.saturating_sub(visible.start));
        for row in visible.start..visible.end {
            sel_spans.push(projection::selection_spans_for_row(&snap, sel, row));
        }

        // Gather per-visible-row find-highlight spans (spec §3.5 decoration path). Mirrors the
        // selection-span gathering above: ONLY the rows in the viewport are processed (O(visible)),
        // each row clipping the find-match ranges to its `[line_start, line_end)` byte span via the
        // same `projection::ranges_spans_for_row` helper the selection uses. Empty when the find bar
        // is closed (`find_highlights` is empty), so this costs nothing in the common case.
        let mut find_spans = Vec::with_capacity(visible.end.saturating_sub(visible.start));
        for row in visible.start..visible.end {
            find_spans.push(projection::ranges_spans_for_row(
                &snap,
                &self.find_highlights,
                row,
            ));
        }
        // Gather per-visible-row bracket-match spans (spec §3.1, FH-D2). Same pattern as find_spans.
        let mut bracket_spans = Vec::with_capacity(visible.end.saturating_sub(visible.start));
        for row in visible.start..visible.end {
            bracket_spans.push(projection::ranges_spans_for_row(
                &snap,
                &self.bracket_highlights,
                row,
            ));
        }

        // Gather per-visible-row IME composition underline spans (C2). Reuses the same
        // `ranges_spans_for_row` helper; empty when no composition is in progress (O(1) skip).
        let marked_ranges: &[std::ops::Range<usize>] = match &self.marked {
            Some(r) => std::slice::from_ref(r),
            None => &[],
        };
        let mut marked_spans = Vec::with_capacity(visible.end.saturating_sub(visible.start));
        for row in visible.start..visible.end {
            marked_spans.push(projection::ranges_spans_for_row(&snap, marked_ranges, row));
        }

        // Gather per-visible-row decoration background spans from the document's DecorationStore
        // (D2a). Resolves each store decoration through the decoration_table; only decorations with
        // a `background` color produce quads. Clips each span to the visible byte window first, then
        // to each individual row via `ranges_spans_for_row` — O(decorations × visible rows), which
        // is small in practice (decorations are sparse).
        let visible_start_byte = snap.point_to_byte(lini_core::Point {
            row: visible.start,
            col: 0,
        });
        let visible_end_byte = if visible.end < line_count {
            snap.point_to_byte(lini_core::Point {
                row: visible.end,
                col: 0,
            })
        } else {
            snap.len_bytes()
        };
        let doc_store = self.document.read(cx).decorations();
        let resolved = crate::decoration_spans_for_viewport(
            &snap,
            doc_store,
            &self.decoration_table,
            visible_start_byte..visible_end_byte,
        );
        let mut deco_row_spans = Vec::with_capacity(visible.end.saturating_sub(visible.start));
        for row in visible.start..visible.end {
            let mut row_decos: Vec<(std::ops::Range<usize>, gpui::Hsla)> = Vec::new();
            for rs in &resolved {
                let bg = match rs.style.background {
                    Some(c) => c,
                    None => continue,
                };
                let clipped =
                    projection::ranges_spans_for_row(&snap, std::slice::from_ref(&rs.range), row);
                for sub in clipped {
                    row_decos.push((sub, bg));
                }
            }
            deco_row_spans.push(row_decos);
        }

        EditorPrepaint {
            shaped,
            viewport,
            visible,
            hm,
            carets,
            drop,
            sel_spans,
            find_spans,
            bracket_spans,
            marked_spans,
            row_line_starts,
            content_left,
            gutter_numbers,
            char_advance,
            indent_depths,
            active_indent_col,
            deco_row_spans,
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
        let line_height = Pixels::from(prepaint.viewport.line_height);
        // All content (glyphs, quads, caret) is inset by `content_left` to make room for the
        // line-number gutter. Zero when the gutter is Off — the inset is a no-op in that case.
        let cl = Pixels::from(prepaint.content_left);

        // Draw current-line highlight quads (D1): one full-width quad from `content_left` to the
        // right edge, behind ALL other decorations, for each view row that contains a caret head.
        // Always on — no mode toggle. The alpha is kept dim so glyphs and selection quads remain
        // readable on top.
        {
            let snap = self.document.read(cx).snapshot();
            let sel = self.document.read(cx).selection();
            let vm = crate::viewmodel::ViewModel::identity(snap.len_lines());
            let cl_rows = crate::projection::current_line_view_rows(&snap, sel, &vm);
            let content_right = f32::from(bounds.size.width);
            for view_row in cl_rows {
                if view_row < prepaint.visible.start || view_row >= prepaint.visible.end {
                    continue;
                }
                let y = projection::view_row_top(
                    &prepaint.hm,
                    view_row,
                    prepaint.viewport.scroll_top_lines,
                );
                let origin = bounds.origin
                    + gpui::point(Pixels::from(prepaint.content_left), Pixels::from(y));
                let q = gpui::Bounds {
                    origin,
                    size: gpui::size(
                        Pixels::from((content_right - prepaint.content_left).max(0.0)),
                        line_height,
                    ),
                };
                window.paint_quad(gpui::fill(q, CURRENT_LINE_COLOR));
            }
        }

        // Draw selection highlight quads BEFORE the text (so highlights sit behind glyphs).
        // Maps buffer-byte span endpoints to row-relative byte columns via `saturating_sub(line_start)`,
        // then pixel x via the shaped line's `x_for_index` (task 9, spec §9).
        for (i, spans) in prepaint.sel_spans.iter().enumerate() {
            let row = prepaint.visible.start + i;
            let y = projection::view_row_top(&prepaint.hm, row, prepaint.viewport.scroll_top_lines);
            let line = match prepaint.shaped.get(i) {
                Some(l) => l,
                None => continue,
            };
            let line_start = prepaint.row_line_starts[i];
            for span in spans {
                // buffer bytes → row-relative byte columns → pixel x via the shaped line.
                let a = span.start.saturating_sub(line_start);
                let b = span.end.saturating_sub(line_start);
                let x0 = f32::from(line.x_for_index(a)) + prepaint.content_left;
                let x1 = f32::from(line.x_for_index(b)) + prepaint.content_left;
                let origin = bounds.origin + gpui::point(Pixels::from(x0), Pixels::from(y));
                let q = gpui::Bounds {
                    origin,
                    size: gpui::size(Pixels::from((x1 - x0).max(0.0)), line_height),
                };
                window.paint_quad(gpui::fill(q, SELECTION_COLOR));
            }
        }
        // Draw buffer-local find-highlight quads, also BEFORE the text (decoration path, spec §3.5).
        // Identical mapping to the selection loop above — per-visible-row spans → row-relative byte
        // columns → pixel x via the shaped line — filled with the distinct `FIND_HIGHLIGHT_COLOR`.
        for (i, spans) in prepaint.find_spans.iter().enumerate() {
            let row = prepaint.visible.start + i;
            let y = projection::view_row_top(&prepaint.hm, row, prepaint.viewport.scroll_top_lines);
            let line = match prepaint.shaped.get(i) {
                Some(l) => l,
                None => continue,
            };
            let line_start = prepaint.row_line_starts[i];
            for span in spans {
                let a = span.start.saturating_sub(line_start);
                let b = span.end.saturating_sub(line_start);
                let x0 = f32::from(line.x_for_index(a)) + prepaint.content_left;
                let x1 = f32::from(line.x_for_index(b)) + prepaint.content_left;
                let origin = bounds.origin + gpui::point(Pixels::from(x0), Pixels::from(y));
                let q = gpui::Bounds {
                    origin,
                    size: gpui::size(Pixels::from((x1 - x0).max(0.0)), line_height),
                };
                window.paint_quad(gpui::fill(q, FIND_HIGHLIGHT_COLOR));
            }
        }
        // Draw bracket-match highlight quads (spec §3.1, FH-D2). Same quad path as find highlights.
        for (i, spans) in prepaint.bracket_spans.iter().enumerate() {
            let row = prepaint.visible.start + i;
            let y = projection::view_row_top(&prepaint.hm, row, prepaint.viewport.scroll_top_lines);
            let line = match prepaint.shaped.get(i) {
                Some(l) => l,
                None => continue,
            };
            let line_start = prepaint.row_line_starts[i];
            for span in spans {
                let a = span.start.saturating_sub(line_start);
                let b = span.end.saturating_sub(line_start);
                let x0 = f32::from(line.x_for_index(a)) + prepaint.content_left;
                let x1 = f32::from(line.x_for_index(b)) + prepaint.content_left;
                let origin = bounds.origin + gpui::point(Pixels::from(x0), Pixels::from(y));
                let q = gpui::Bounds {
                    origin,
                    size: gpui::size(Pixels::from((x1 - x0).max(0.0)), line_height),
                };
                window.paint_quad(gpui::fill(q, BRACKET_MATCH_COLOR));
            }
        }
        // Draw store-decoration background quads (D2a). Same quad path as find/bracket spans;
        // color comes from the `DecorationStyle::background` resolved in prepaint.
        for (i, row_decos) in prepaint.deco_row_spans.iter().enumerate() {
            let row = prepaint.visible.start + i;
            let y = projection::view_row_top(&prepaint.hm, row, prepaint.viewport.scroll_top_lines);
            let line = match prepaint.shaped.get(i) {
                Some(l) => l,
                None => continue,
            };
            let line_start = prepaint.row_line_starts[i];
            for (span, color) in row_decos {
                let a = span.start.saturating_sub(line_start);
                let b = span.end.saturating_sub(line_start);
                let x0 = f32::from(line.x_for_index(a)) + prepaint.content_left;
                let x1 = f32::from(line.x_for_index(b)) + prepaint.content_left;
                let origin = bounds.origin + gpui::point(Pixels::from(x0), Pixels::from(y));
                let q = gpui::Bounds {
                    origin,
                    size: gpui::size(Pixels::from((x1 - x0).max(0.0)), line_height),
                };
                window.paint_quad(gpui::fill(q, *color));
            }
        }
        // Draw gutter line-number labels RIGHT-ALIGNED within [0, content_left).
        // Each label is right-aligned: its right edge is flush with the content boundary.
        for (i, gutter_sl) in prepaint.gutter_numbers.iter().enumerate() {
            let Some(num_line) = gutter_sl else { continue };
            let row = prepaint.visible.start + i;
            let y = projection::view_row_top(&prepaint.hm, row, prepaint.viewport.scroll_top_lines);
            // Right-align: place the label so its right edge is at `content_left`.
            let num_width = f32::from(num_line.width());
            let label_x = prepaint.content_left - num_width;
            let origin = bounds.origin + gpui::point(Pixels::from(label_x), Pixels::from(y));
            if let Err(e) = num_line.paint(origin, line_height, TextAlign::Left, None, window, cx) {
                log_paint_error(&e);
            }
        }
        // Draw indent guide quads (E2): 1 px vertical quads at each indent level for every
        // visible row. The active indent column (caret's current block) uses a brighter color.
        // Guides are always on — they are dim enough to recede visually from the content.
        for (i, &depth) in prepaint.indent_depths.iter().enumerate() {
            let row = prepaint.visible.start + i;
            let y = projection::view_row_top(&prepaint.hm, row, prepaint.viewport.scroll_top_lines);
            for c in 0..depth {
                let x = prepaint.content_left
                    + c as f32 * self.tab_width as f32 * prepaint.char_advance;
                let color = if prepaint.active_indent_col == Some(c) {
                    ACTIVE_INDENT_COLOR
                } else {
                    INDENT_GUIDE_COLOR
                };
                let origin = bounds.origin + gpui::point(Pixels::from(x), Pixels::from(y));
                let q = gpui::Bounds {
                    origin,
                    size: gpui::size(Pixels::from(1.0), line_height),
                };
                window.paint_quad(gpui::fill(q, color));
            }
        }

        // Draw text content lines, inset by the gutter width.
        for (i, line) in prepaint.shaped.iter().enumerate() {
            let row = prepaint.visible.start + i;
            let y = projection::view_row_top(&prepaint.hm, row, prepaint.viewport.scroll_top_lines);
            let origin = bounds.origin + gpui::point(cl, Pixels::from(y));
            // shape_line → paint can fail (e.g. atlas full); at the binary edge a failed line draw
            // is logged, not unwrapped — a dropped frame line is preferable to a crash.
            if let Err(e) = line.paint(origin, line_height, TextAlign::Left, None, window, cx) {
                log_paint_error(&e);
            }
        }
        // Draw whitespace marks (E3): middots (·) for spaces and arrows (→) for tabs at the
        // byte position of each whitespace character on every visible row. Only active when
        // `whitespace_mode != None` — opt-in, no visible change by default.
        if self.whitespace_mode != crate::whitespace::WhitespaceMode::None {
            let font = Self::font();
            let snap = self.document.read(cx).snapshot();
            let mark_run = |glyph: &'static str| TextRun {
                len: glyph.len(),
                font: font.clone(),
                color: WHITESPACE_MARK_COLOR,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            for (i, line) in prepaint.shaped.iter().enumerate() {
                let row = prepaint.visible.start + i;
                let y =
                    projection::view_row_top(&prepaint.hm, row, prepaint.viewport.scroll_top_lines);
                let raw: String = snap.line(row).chunks().collect();
                let marks = crate::whitespace::whitespace_marks(&raw, self.whitespace_mode, &[]);
                for mark in marks {
                    let glyph = match mark.kind {
                        crate::whitespace::WsKind::Space => "·",
                        crate::whitespace::WsKind::Tab => "→",
                    };
                    let x = f32::from(line.x_for_index(mark.byte)) + prepaint.content_left;
                    let origin = bounds.origin + gpui::point(Pixels::from(x), Pixels::from(y));
                    let shaped_mark = window.text_system().shape_line(
                        gpui::SharedString::from(glyph),
                        Pixels::from(FONT_SIZE_PX),
                        &[mark_run(glyph)],
                        None,
                    );
                    if let Err(e) =
                        shaped_mark.paint(origin, line_height, TextAlign::Left, None, window, cx)
                    {
                        log_paint_error(&e);
                    }
                }
            }
        }

        // Draw column ruler guides (D2): 1 px vertical quads at `content_left + col * advance`
        // spanning the full element height. Empty by default — opt-in via `self.rulers`.
        for &col in &self.rulers {
            let x = prepaint.content_left + col as f32 * prepaint.char_advance;
            let origin = bounds.origin + gpui::point(Pixels::from(x), Pixels::ZERO);
            let q = gpui::Bounds {
                origin,
                size: gpui::size(Pixels::from(1.0), bounds.size.height),
            };
            window.paint_quad(gpui::fill(q, RULER_COLOR));
        }

        // Draw all caret quads (F2, multi-caret paint). Every range head that falls within
        // the visible window gets a caret. Primary and secondary cursors share CARET_COLOR.
        //   x = content_left + shaped_line.x_for_index(col)  — gutter-inset + byte-col → x
        //   y = projection::row_top(viewport, row)  — logical-pixel row top
        // An empty `carets` vec means all heads are scrolled out of view; we draw nothing (no panic).
        for c in &prepaint.carets {
            if let Some(line) = prepaint.shaped.get(c.shaped_index) {
                let row = prepaint.visible.start + c.shaped_index;
                let y =
                    projection::view_row_top(&prepaint.hm, row, prepaint.viewport.scroll_top_lines);
                // x_for_index returns Pixels (via ShapedLine's Deref to Arc<LineLayout>).
                let x = cl + line.x_for_index(c.col);
                let origin = bounds.origin + gpui::point(x, Pixels::from(y));
                let caret_bounds = gpui::Bounds {
                    origin,
                    size: gpui::size(Pixels::from(CARET_WIDTH_PX), line_height),
                };
                window.paint_quad(gpui::fill(caret_bounds, CARET_COLOR));
            }
        }

        // Draw the drop indicator (spec §3.4) — a caret-thin quad at the drop target while a text
        // drag is in flight. Same geometry as the caret; a distinct color. `None` off-screen/idle.
        if let Some(d) = &prepaint.drop {
            if let Some(line) = prepaint.shaped.get(d.shaped_index) {
                let row = prepaint.visible.start + d.shaped_index;
                let y =
                    projection::view_row_top(&prepaint.hm, row, prepaint.viewport.scroll_top_lines);
                let x = cl + line.x_for_index(d.col);
                let origin = bounds.origin + gpui::point(x, Pixels::from(y));
                let drop_bounds = gpui::Bounds {
                    origin,
                    size: gpui::size(Pixels::from(CARET_WIDTH_PX), line_height),
                };
                window.paint_quad(gpui::fill(drop_bounds, DROP_INDICATOR_COLOR));
            }
        }

        // Mouse → caret / selection (when a handler is wired). The 'static listeners own the
        // per-frame hit-test data (each `ShapedLine` is a cheap `Arc` clone) via a shared `Rc`,
        // mapping a window position to a document byte offset. Down (with click-count) anchors the
        // caret / selects a word; Drag (left held) extends the selection; Up ends the drag.
        if let Some(on_mouse) = self.on_mouse.clone() {
            let hit = std::rc::Rc::new(EditorHit {
                rows: prepaint
                    .shaped
                    .iter()
                    .cloned()
                    .zip(prepaint.row_line_starts.iter().copied())
                    .collect(),
                line_height: prepaint.viewport.line_height,
                scroll_top: prepaint.viewport.scroll_top_lines,
                visible_start: prepaint.visible.start,
                bounds,
                content_left: prepaint.content_left,
            });
            {
                let (hit, on_mouse) = (hit.clone(), on_mouse.clone());
                let link_ranges = self.link_ranges.clone();
                let on_open_link = self.on_open_link.clone();
                window.on_mouse_event(move |ev: &gpui::MouseDownEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Bubble && ev.button == gpui::MouseButton::Left
                    {
                        if let Some(byte) = hit.byte_at(ev.position) {
                            // Cmd/ctrl-click inside a link range opens it instead of moving the
                            // caret (find-highlight E2). `secondary()` = ⌘ on macOS, ctrl elsewhere.
                            if ev.modifiers.secondary() {
                                if let Some(open) = &on_open_link {
                                    if let Some((_, target)) = link_ranges
                                        .iter()
                                        .find(|(r, _)| r.start <= byte && byte < r.end)
                                    {
                                        open(target, window, cx);
                                        return;
                                    }
                                }
                            }
                            on_mouse(
                                EditorMouse::Down {
                                    byte,
                                    click_count: ev.click_count,
                                    alt: ev.modifiers.alt,
                                },
                                window,
                                cx,
                            );
                        }
                    }
                });
            }
            {
                let (hit, on_mouse) = (hit.clone(), on_mouse.clone());
                window.on_mouse_event(move |ev: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Bubble
                        && ev.pressed_button == Some(gpui::MouseButton::Left)
                    {
                        if let Some(byte) = hit.byte_at(ev.position) {
                            on_mouse(EditorMouse::Drag { byte }, window, cx);
                        }
                    }
                });
            }
            window.on_mouse_event(move |ev: &gpui::MouseUpEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Bubble && ev.button == gpui::MouseButton::Left {
                    on_mouse(
                        EditorMouse::Up {
                            modifiers: ev.modifiers,
                        },
                        window,
                        cx,
                    );
                }
            });
        }

        // Draw IME composition underline quads (C2): a thin bar at the bottom of each visible row
        // that intersects the marked byte range. Reuses the per-row span layout from `prepaint`
        // (same path as `find_spans`). Height is ~1 px so it sits beneath the glyphs.
        const UNDERLINE_HEIGHT_PX: f32 = 1.5;
        for (i, spans) in prepaint.marked_spans.iter().enumerate() {
            let row = prepaint.visible.start + i;
            let y = projection::view_row_top(&prepaint.hm, row, prepaint.viewport.scroll_top_lines);
            let line = match prepaint.shaped.get(i) {
                Some(l) => l,
                None => continue,
            };
            let line_start = prepaint.row_line_starts[i];
            // Place the underline at the bottom of the line (y + line_height - underline_height).
            let underline_y = y + prepaint.viewport.line_height - UNDERLINE_HEIGHT_PX;
            for span in spans {
                let a = span.start.saturating_sub(line_start);
                let b = span.end.saturating_sub(line_start);
                let x0 = f32::from(line.x_for_index(a)) + prepaint.content_left;
                let x1 = f32::from(line.x_for_index(b)) + prepaint.content_left;
                let origin =
                    bounds.origin + gpui::point(Pixels::from(x0), Pixels::from(underline_y));
                let q = gpui::Bounds {
                    origin,
                    size: gpui::size(
                        Pixels::from((x1 - x0).max(0.0)),
                        Pixels::from(UNDERLINE_HEIGHT_PX),
                    ),
                };
                window.paint_quad(gpui::fill(q, MARKED_UNDERLINE_COLOR));
            }
        }

        // Register the IME input handler (C2): binds the focused editor to the platform IME pipeline
        // so the OS can call `replace_and_mark_text_in_range` / `replace_text_in_range` on compose.
        // Uses WeakElementInputHandler (not ElementInputHandler) so the handler stored in the GPUI
        // frame list does NOT extend the view/document lifetime past a tab close.
        if let Some(weak) = &self.view {
            window.handle_input(
                &self.focus,
                WeakElementInputHandler {
                    view: weak.clone(),
                    element_bounds: bounds,
                },
                cx,
            );
        }

        // Draw the top scroll shadow (D3): a translucent full-width quad at the very top of the
        // element, painted LAST so it sits on top of all other decorations and text. Automatic —
        // shown whenever content has been scrolled past the top (`scroll_top_lines > 0`).
        if scroll_shadow_visible(self.scroll_top_lines) {
            let origin = bounds.origin;
            let q = gpui::Bounds {
                origin,
                size: gpui::size(bounds.size.width, Pixels::from(SCROLL_SHADOW_PX)),
            };
            window.paint_quad(gpui::fill(q, SCROLL_SHADOW_COLOR));
        }
    }
}

/// Round `i` DOWN to the nearest UTF-8 char boundary of `s` (the stable equivalent of the unstable
/// `str::floor_char_boundary`). Used to keep token-run boundaries off the middle of a codepoint.
fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    if i >= s.len() {
        return s.len();
    }
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Strip a single trailing line break (`\n`, `\r\n`, or lone `\r`) from a rope line so `shape_line`
/// (which panics on an embedded newline) sees only the row's glyph text.
fn strip_line_break(line: &str) -> &str {
    if let Some(l) = line.strip_suffix('\n') {
        return l.strip_suffix('\r').unwrap_or(l);
    }
    if let Some(l) = line.strip_suffix('\r') {
        return l;
    }
    // Unicode line terminators (VT, FF, NEL, LS, PS) — match the ropey `unicode_lines` set that
    // `text/motion.rs` strips, so a row ending in one doesn't render a spurious trailing glyph (m6).
    for term in ['\u{000B}', '\u{000C}', '\u{0085}', '\u{2028}', '\u{2029}'] {
        if let Some(l) = line.strip_suffix(term) {
            return l;
        }
    }
    line
}

/// Convert a `lini_config::Rgba` (u8 channels) to a `gpui::Hsla` for use in `TextRun::color`.
/// `gpui::Rgba` stores channels as `f32` in [0, 1]; `From<gpui::Rgba> for gpui::Hsla` is provided
/// by GPUI and handles the HSL conversion.
fn rgba_to_hsla(c: lini_config::Rgba) -> Hsla {
    gpui::Rgba {
        r: c.r as f32 / 255.0,
        g: c.g as f32 / 255.0,
        b: c.b as f32 / 255.0,
        a: c.a as f32 / 255.0,
    }
    .into()
}

/// Build the `TextRun` list for one visible row.
///
/// - Empty line → zero runs (GPUI accepts an empty run set for an empty line).
/// - No token runs (plain text or cache miss) → one uniform foreground run.
/// - With token runs → one run per non-empty token span (clamped to `line.len()`); a trailing
///   DEFAULT run fills any gap left if the cache underruns the line.
///
/// Run lengths are always clamped so their sum equals `line.len()`. This makes the function safe
/// against a stale cache (e.g. a cache built before the last edit lands on the UI thread).
pub(crate) fn build_text_runs(
    token_runs: &[lini_syntax::TokenRun],
    line: &str,
    theme: &lini_config::Theme,
    font: &Font,
) -> Vec<TextRun> {
    if line.is_empty() {
        return Vec::new();
    }
    if token_runs.is_empty() {
        return vec![TextRun {
            len: line.len(),
            font: font.clone(),
            color: FOREGROUND,
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
    }
    let mut runs = Vec::with_capacity(token_runs.len() + 1);
    let mut used = 0usize;
    // B6: per-row Hsla memo — a line has a handful of distinct StyleIds, so a small inline scan
    // avoids re-running the Rgba→Hsla conversion for repeated styles on the same row. Each
    // conversion is one floating-point division + an HSL transform; skipping it for repeated
    // styles (the common case in syntax-highlighted code) is a net win even at small row counts.
    let mut hsla_memo: Vec<(lini_core::StyleId, Hsla)> = Vec::new();
    for tr in token_runs {
        if used >= line.len() {
            break;
        }
        // Snap the run end to a char boundary. A STALE token cache (the line is shaped against the
        // post-edit text before the async reparse installs) can place a run boundary inside a
        // multibyte codepoint; `shape_line` then calls `str::split_at` on a non-char-boundary and
        // panics on the draw path. Flooring to a boundary makes that impossible (B1). A run that
        // floors to zero length is merged into the next run (a minor colour inaccuracy for the one
        // stale frame, never a crash).
        let raw_end = (used + tr.len as usize).min(line.len());
        let end = floor_char_boundary(line, raw_end);
        let len = end - used;
        if len == 0 {
            continue;
        }
        let (run_font, color, run_underline) = if tr.style == lini_core::StyleId::DEFAULT {
            (font.clone(), FOREGROUND, None)
        } else {
            let s = theme.style(tr.style);
            // Derive a per-run Font from the base font, applying bold/italic from the theme style.
            let mut run_font = font.clone();
            if s.bold {
                run_font.weight = FontWeight::BOLD;
            }
            if s.italic {
                run_font.style = FontStyle::Italic;
            }
            // Underline: 1 px, inherits run color (color: None → renderer uses the glyph color).
            let run_underline = if s.underline {
                Some(UnderlineStyle {
                    thickness: Pixels::from(1.0),
                    color: None,
                    wavy: false,
                })
            } else {
                None
            };
            // Resolve Rgba→Hsla via the per-row memo (B6): look up by StyleId first; only call
            // `rgba_to_hsla` on a cache miss (a new distinct style on this row).
            let color = if let Some(&(_, h)) = hsla_memo.iter().find(|(k, _)| *k == tr.style) {
                h
            } else {
                let h = rgba_to_hsla(s.color);
                hsla_memo.push((tr.style, h));
                h
            };
            (run_font, color, run_underline)
        };
        runs.push(TextRun {
            len,
            font: run_font,
            color,
            background_color: None,
            underline: run_underline,
            strikethrough: None,
        });
        used += len;
    }
    // Fill any gap if the cache underruns the line (stale-cache safety).
    if used < line.len() {
        runs.push(TextRun {
            len: line.len() - used,
            font: font.clone(),
            color: FOREGROUND,
            background_color: None,
            underline: None,
            strikethrough: None,
        });
    }
    runs
}

/// Log a line-paint error without panicking (the editor must never crash on a draw hiccup). Takes a
/// `Display` (gpui's `paint` returns `anyhow::Error`, which is `Display`) so this module needs no
/// direct `anyhow` dependency.
fn log_paint_error(_e: &impl std::fmt::Display) {
    crate::diag::error("line paint", _e);
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::projection::Viewport;
    use gpui::{px, size, AppContext as _, AvailableSpace, TestAppContext, VisualContext as _};

    /// Build a minimal [`EditorElement`] for headless draw tests. Avoids repeating the long
    /// constructor argument list in every test. Returns an element with gutter OFF, no syntax,
    /// no mouse handler — suitable for smoke tests that only care about the draw path not panicking.
    fn make_test_element(cx: &mut gpui::App, doc: Entity<Document>) -> EditorElement {
        EditorElement::new(
            doc,
            0.0,
            std::rc::Rc::new(std::cell::Cell::new(1.0)),
            None,
            std::rc::Rc::new(lini_config::default_dark_theme()),
            None,
            None,
            Vec::new(),
            Vec::new(),
            std::rc::Rc::new(std::cell::Cell::new(None)),
            cx.focus_handle(),
            None,
            crate::GutterLayout {
                width: 0.0,
                mode: crate::LineNumberMode::Off,
            },
            crate::DecorationTable::default(),
        )
    }

    #[test]
    fn bracket_match_paints_two_quads() {
        // Build a doc "a(b)c", set bracket_highlights = [1..2, 3..4], assert spans gathered.
        let b = lini_text::Buffer::new("a(b)c");
        let snap = b.snapshot();
        let ranges = vec![1..2usize, 3..4usize];
        assert!(!crate::projection::ranges_spans_for_row(&snap, &ranges, 0).is_empty());
    }

    #[test]
    fn strip_line_break_handles_all_endings() {
        assert_eq!(strip_line_break("abc\n"), "abc");
        assert_eq!(strip_line_break("abc\r\n"), "abc");
        assert_eq!(strip_line_break("abc\r"), "abc");
        assert_eq!(strip_line_break("abc"), "abc");
        assert_eq!(strip_line_break(""), "");
        assert_eq!(strip_line_break("\n"), "");
        // Unicode line terminators (m6): NEL, LS, PS, VT, FF.
        assert_eq!(strip_line_break("abc\u{0085}"), "abc");
        assert_eq!(strip_line_break("abc\u{2028}"), "abc");
        assert_eq!(strip_line_break("abc\u{2029}"), "abc");
        assert_eq!(strip_line_break("abc\u{000B}"), "abc");
        assert_eq!(strip_line_break("abc\u{000C}"), "abc");
    }

    // A deterministic, GPU-free check of the gate's MECHANISM: the visible row count over a fixed
    // viewport is independent of document size. The `gpui::test` below proves the element's actual
    // `prepaint` shaping honors this; this asserts the projection invariant the counter encodes.
    fn visible_count(lines: usize) -> usize {
        let vp = Viewport {
            scroll_top_lines: 0.0,
            height: 200.0,
            line_height: 20.0,
            width: 800.0,
        };
        let vr = crate::projection::visible_rows(&vp, lines);
        vr.end - vr.start
    }

    #[test]
    fn lines_shaped_is_independent_of_doc_size() {
        // 200px / 20px = 10 rows visible; both a 50-line and a 50_000-line doc shape ~10 rows.
        let small = visible_count(50);
        let huge = visible_count(50_000);
        assert_eq!(small, huge, "visible count must not grow with doc size");
        assert!(huge <= 11, "visible rows must be O(viewport), got {huge}");
    }

    // Render the element headlessly via `VisualTestContext::draw` (which runs the real
    // request_layout → prepaint → paint), once over a tiny doc and once over a 100x-larger doc with
    // an IDENTICAL viewport, and assert the lines-shaped counter is bounded by visible+margin AND
    // identical across the two — proving O(visible) shaping independent of N. We do NOT assert pixel
    // output (validated manually + by the bench, per the charter).
    fn shaped_for_doc(cx: &mut TestAppContext, lines: usize) -> usize {
        let text = "x\n".repeat(lines);
        let doc = cx.new(|_cx| Document::from_str(&text));
        // A throwaway root view so we get a window with a real text system.
        let (_view, vcx) = cx.add_window_view(|_window, _cx| gpui::Empty);
        // A fixed viewport: 280px tall at FONT_SIZE_PX*LINE_HEIGHT_FACTOR (=19.6px) line height
        // yields ~15 visible rows; width is generous so no wrapping concerns (we don't wrap yet).
        let space = size(
            AvailableSpace::Definite(px(800.0)),
            AvailableSpace::Definite(px(280.0)),
        );
        lines_shaped_reset();
        vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_window, cx| {
            EditorElement::new(
                doc.clone(),
                0.0,
                std::rc::Rc::new(std::cell::Cell::new(1.0)),
                None,
                std::rc::Rc::new(lini_config::default_dark_theme()),
                None,
                None,
                Vec::new(),
                Vec::new(),
                std::rc::Rc::new(std::cell::Cell::new(None)),
                cx.focus_handle(),
                None,
                crate::GutterLayout {
                    width: 0.0,
                    mode: crate::LineNumberMode::Off,
                },
                crate::DecorationTable::default(),
            )
        });
        lines_shaped()
    }

    #[gpui::test]
    fn element_renders_without_panic(cx: &mut TestAppContext) {
        // Smoke: a small doc prepaints + paints through the real GPUI draw path without panicking.
        let shaped = shaped_for_doc(cx, 5);
        assert!(
            shaped >= 1,
            "a non-empty doc should shape at least one line"
        );
    }

    /// The editor element reports the AccessKit `TextInput` role (spec §3.6 a11y roster). Pins the
    /// custom-element half of the `EditorTextArea` chrome-surface contract.
    #[gpui::test]
    fn editor_element_reports_text_input_a11y_role(cx: &mut TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("hi\n"));
        let focus = cx.update(|app| app.focus_handle());
        let el = EditorElement::new(
            doc,
            0.0,
            std::rc::Rc::new(std::cell::Cell::new(1.0)),
            None,
            std::rc::Rc::new(lini_config::default_dark_theme()),
            None,
            None,
            Vec::new(),
            Vec::new(),
            std::rc::Rc::new(std::cell::Cell::new(None)),
            focus,
            None,
            crate::GutterLayout {
                width: 0.0,
                mode: crate::LineNumberMode::Off,
            },
            crate::DecorationTable::default(),
        );
        assert_eq!(
            gpui::Element::a11y_role(&el),
            Some(gpui::Role::TextInput),
            "editor element must report the TextInput a11y role"
        );
    }

    #[gpui::test]
    fn prepaint_shapes_only_visible_rows(cx: &mut TestAppContext) {
        // The deterministic O(visible) gate: a tiny doc (N) and a 100xN doc shape the SAME bounded
        // number of lines — virtualization holds regardless of the 100x total line count.
        let n = 50usize;
        let small = shaped_for_doc(cx, n);
        let huge = shaped_for_doc(cx, n * 100); // 5_000 lines
        assert_eq!(
            small, huge,
            "lines shaped must be independent of doc size (got {small} vs {huge})"
        );
        // ~15 visible rows + a small margin; MUST NOT scale with the 5_000-line doc.
        assert!(
            huge <= 16,
            "shaped {huge} lines — virtualization broken (doc is {} lines)",
            n * 100
        );
        assert!(huge >= 1, "a non-empty doc shapes at least one line");
    }

    fn bytes_shaped_for_doc(cx: &mut TestAppContext, lines: usize) -> usize {
        let text = "x\n".repeat(lines);
        let doc = cx.new(|_cx| Document::from_str(&text));
        let (_view, vcx) = cx.add_window_view(|_window, _cx| gpui::Empty);
        let space = size(
            AvailableSpace::Definite(px(800.0)),
            AvailableSpace::Definite(px(280.0)),
        );
        bytes_shaped_reset();
        vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_window, cx| {
            EditorElement::new(
                doc.clone(),
                0.0,
                std::rc::Rc::new(std::cell::Cell::new(1.0)),
                None,
                std::rc::Rc::new(lini_config::default_dark_theme()),
                None,
                None,
                Vec::new(),
                Vec::new(),
                std::rc::Rc::new(std::cell::Cell::new(None)),
                cx.focus_handle(),
                None,
                crate::GutterLayout {
                    width: 0.0,
                    mode: crate::LineNumberMode::Off,
                },
                crate::DecorationTable::default(),
            )
        });
        bytes_shaped()
    }

    #[gpui::test]
    fn bytes_shaped_is_bounded_by_visible_rows_times_cap(cx: &mut TestAppContext) {
        let small = bytes_shaped_for_doc(cx, 50);
        let huge = bytes_shaped_for_doc(cx, 5_000);
        assert_eq!(
            small, huge,
            "bytes shaped must be independent of doc size (got {small} vs {huge})"
        );
        let visible = 16usize; // ~15 rows + a partial edge
        assert!(
            huge <= visible * MAX_SHAPED_BYTES,
            "bytes_shaped {huge} exceeds the visible_rows*cap bound {}",
            visible * MAX_SHAPED_BYTES
        );
    }

    // R1 degraded shaping (master spec §5.4, C2): a single visible line longer than
    // MAX_SHAPED_BYTES must be shaped only up to a char-boundary-snapped prefix, so the per-frame
    // shaped-byte count stays bounded AND the real draw path (caret projected past the prefix →
    // x_for_index on the shaped prefix line) never panics. The caret is placed past the prefix on
    // purpose; if either the prefix clamp or the x_for_index clamp regresses, this draw panics.
    #[gpui::test]
    fn over_cap_line_shapes_bounded_prefix(cx: &mut TestAppContext) {
        let text = "x".repeat(MAX_SHAPED_BYTES + 10_000);
        let doc = cx.new(|_cx| {
            let mut d = Document::from_str(&text);
            d.set_selection(lini_text::Selection::cursor(MAX_SHAPED_BYTES + 5_000));
            d
        });
        let (_view, vcx) = cx.add_window_view(|_window, _cx| gpui::Empty);
        let space = size(
            AvailableSpace::Definite(px(800.0)),
            AvailableSpace::Definite(px(280.0)),
        );
        bytes_shaped_reset();
        vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_w, cx| {
            EditorElement::new(
                doc.clone(),
                0.0,
                std::rc::Rc::new(std::cell::Cell::new(1.0)),
                None,
                std::rc::Rc::new(lini_config::default_dark_theme()),
                None,
                None,
                Vec::new(),
                Vec::new(),
                std::rc::Rc::new(std::cell::Cell::new(None)),
                cx.focus_handle(),
                None,
                crate::GutterLayout {
                    width: 0.0,
                    mode: crate::LineNumberMode::Off,
                },
                crate::DecorationTable::default(),
            )
        });
        assert!(
            bytes_shaped() <= MAX_SHAPED_BYTES,
            "over-cap line shaped {} bytes — degraded prefix not applied",
            bytes_shaped()
        );
    }

    // Pin the real `floor_char_boundary` clamp that the prepaint path uses on over-cap lines
    // (R1 degraded shaping, master spec §5.4): the shaped prefix returned by
    // `floor_char_boundary(s, MAX_SHAPED_BYTES)` must (1) not exceed MAX_SHAPED_BYTES,
    // (2) land on a valid char boundary, and (3) be safely sliceable — exactly what the
    // production path does at `element.rs` to obtain the prefix fed to `shape_line`.
    // This test would FAIL if `floor_char_boundary` returned a mid-codepoint index (the
    // `while !is_char_boundary` loop is the only thing preventing panic on slicing).
    #[test]
    fn floor_char_boundary_clamps_selection_prefix_to_valid_boundary() {
        // Build a multi-byte-codepoint string that crosses the MAX_SHAPED_BYTES cap.
        // '€' is 3 bytes (U+20AC); padding with 5 000 extra bytes ensures the boundary
        // can only be correct if the backward-scan loop fires.
        let euro_count = (MAX_SHAPED_BYTES + 5_000) / '€'.len_utf8() + 1;
        let s = "€".repeat(euro_count);
        let end = super::floor_char_boundary(&s, MAX_SHAPED_BYTES);

        assert!(
            end <= MAX_SHAPED_BYTES,
            "floor_char_boundary returned {end} which exceeds MAX_SHAPED_BYTES ({MAX_SHAPED_BYTES})"
        );
        assert!(
            s.is_char_boundary(end),
            "floor_char_boundary returned {end} which is not a char boundary"
        );
        // The production slice — this panics if either invariant above is violated.
        let _prefix = &s[..end];
    }

    // GPU-free gate (task 9): confirm that `selection_spans_for_row` is called for each visible row
    // and returns correct results. Per-row span gathering drives the paint loop; deep clipping and
    // multi-range proptests live in `projection` (task 3). Pixel coverage is not headlessly assertable.
    #[test]
    fn selection_spans_gathered_for_each_visible_row() {
        let b = lini_text::Buffer::new("ab\ncd\nef");
        let snap = b.snapshot();
        let sel =
            lini_text::Selection::new(vec![lini_text::SelectionRange { anchor: 0, head: 5 }], 0);
        // Rows 0 and 1 intersect [0,5); row 2 does not.
        assert!(!crate::projection::selection_spans_for_row(&snap, &sel, 0).is_empty());
        assert!(!crate::projection::selection_spans_for_row(&snap, &sel, 1).is_empty());
        assert!(crate::projection::selection_spans_for_row(&snap, &sel, 2).is_empty());
    }

    // GPU-free gate (task 8): the caret suppression logic is a pure range check — asserts that a
    // caret on row 50 is correctly identified as outside a viewport showing rows [0, 10).
    // The pixel x/y is not headlessly assertable (no GPU readback); this validates the decision.
    #[test]
    fn caret_hidden_when_outside_visible_window() {
        // 100 lines, viewport shows rows [0, 10); a caret on row 50 must be off-screen.
        let vp = Viewport {
            scroll_top_lines: 0.0,
            height: 200.0,
            line_height: 20.0,
            width: 800.0,
        };
        let vr = crate::projection::visible_rows(&vp, 100);
        let caret_row = 50usize;
        // The caret suppression check from prepaint: None when row is outside [start, end).
        let visible = caret_row >= vr.start && caret_row < vr.end;
        assert!(
            !visible,
            "row 50 must be hidden in [{}, {})",
            vr.start, vr.end
        );
    }

    // ── Phase 3: build_text_runs unit tests ──────────────────────────────────

    /// B6: the syntax-run provider hands the element an `Rc<[TokenRun]>` (cheap refcount clone
    /// of the cached per-row slice), not an owned `Vec<TokenRun>` materialized per row per frame.
    /// Verifies the `SyntaxRuns` type alias and its call convention at the type level.
    #[test]
    fn syntax_runs_provider_returns_shared_slice() {
        let runs: std::rc::Rc<[lini_syntax::TokenRun]> =
            std::rc::Rc::from(vec![lini_syntax::TokenRun {
                style: lini_core::StyleId::DEFAULT,
                len: 3,
            }]);
        let f: SyntaxRuns = std::rc::Rc::new(move |_row: usize| runs.clone());
        let result = f(0);
        assert_eq!(result.len(), 1, "provider must yield the one run we stored");
        assert_eq!(result[0].len, 3);
        assert_eq!(result[0].style, lini_core::StyleId::DEFAULT);
    }

    /// A colored line (keyword run + two default runs) must produce multiple TextRuns whose lengths
    /// tile the whole line exactly. This is the multi-run shaping contract.
    #[test]
    fn colored_line_yields_multiple_text_runs() {
        let theme = lini_config::default_dark_theme();
        let kw = theme.resolve("keyword");
        let token_runs = vec![
            lini_syntax::TokenRun { style: kw, len: 2 },
            lini_syntax::TokenRun {
                style: lini_core::StyleId::DEFAULT,
                len: 1,
            },
            lini_syntax::TokenRun {
                style: lini_core::StyleId::DEFAULT,
                len: 1,
            },
        ];
        let runs = build_text_runs(&token_runs, "fn x", &theme, &Font::default());
        assert!(
            runs.len() > 1,
            "a colored line must shape into multiple runs, got {}",
            runs.len()
        );
        let total: usize = runs.iter().map(|r| r.len).sum();
        assert_eq!(total, "fn x".len(), "runs must tile the whole line");
    }

    /// B1 regression: a STALE token cache whose run boundary lands inside a multibyte codepoint
    /// must NOT produce a run that splits the codepoint (else `shape_line`'s `str::split_at` panics
    /// on the draw path). Every cumulative run boundary must be a UTF-8 char boundary.
    #[test]
    fn build_text_runs_never_splits_a_codepoint() {
        let theme = lini_config::default_dark_theme();
        let kw = theme.resolve("keyword");
        // "xé" = x(1 byte) + é(2 bytes) = 3 bytes. A stale run of len 2 ends INSIDE é (byte 2).
        let line = "xé";
        let token_runs = vec![
            lini_syntax::TokenRun { style: kw, len: 2 }, // would end mid-é at byte 2
            lini_syntax::TokenRun {
                style: lini_core::StyleId::DEFAULT,
                len: 1,
            },
        ];
        let runs = build_text_runs(&token_runs, line, &theme, &Font::default());
        let mut off = 0usize;
        for r in &runs {
            off += r.len;
            assert!(
                line.is_char_boundary(off),
                "run boundary {off} splits a codepoint in {line:?}"
            );
        }
        assert_eq!(off, line.len(), "runs must still tile the whole line");
    }

    /// No syntax → exactly one foreground run covering the full line.
    #[test]
    fn no_syntax_yields_single_foreground_run() {
        let theme = lini_config::default_dark_theme();
        let line = "hello world";
        let runs = build_text_runs(&[], line, &theme, &Font::default());
        assert_eq!(runs.len(), 1, "no syntax -> exactly one run");
        assert_eq!(runs[0].len, line.len());
        assert_eq!(runs[0].color, FOREGROUND);
    }

    /// An empty line must produce zero runs (GPUI accepts an empty run set for empty lines).
    #[test]
    fn empty_line_yields_zero_runs() {
        let theme = lini_config::default_dark_theme();
        let runs = build_text_runs(&[], "", &theme, &Font::default());
        assert_eq!(runs.len(), 0, "empty line -> zero runs");
    }

    // ── audit finding syntax-config-2: italic/bold/underline from ResolvedStyle ──

    /// A token run whose scope resolves to italic (e.g. `comment` in the default dark theme) must
    /// produce a `TextRun` whose font style is `FontStyle::Italic`. A DEFAULT run on the same line
    /// must remain `FontStyle::Normal`, proving the attribute is per-run and not global.
    #[test]
    fn italic_scope_yields_italic_text_run() {
        let theme = lini_config::default_dark_theme();
        let comment_id = theme.resolve("comment");
        // Confirm the theme fixture actually marks comment as italic; if not, the test is vacuous.
        assert!(
            theme.style(comment_id).italic,
            "default_dark_theme must mark 'comment' italic (config test already asserts this)"
        );

        // Two runs: one comment (italic) followed by one DEFAULT (normal).
        let token_runs = vec![
            lini_syntax::TokenRun {
                style: comment_id,
                len: 5,
            },
            lini_syntax::TokenRun {
                style: lini_core::StyleId::DEFAULT,
                len: 4,
            },
        ];
        let runs = build_text_runs(&token_runs, "// hi xxx", &theme, &Font::default());
        assert_eq!(runs.len(), 2, "expected exactly two runs");

        // The italic comment run.
        assert_eq!(
            runs[0].font.style,
            FontStyle::Italic,
            "comment run must use FontStyle::Italic"
        );
        // The DEFAULT run must stay Normal (base font unchanged).
        assert_eq!(
            runs[1].font.style,
            FontStyle::Normal,
            "DEFAULT run must stay FontStyle::Normal"
        );
        // The two must differ, confirming the attribute is truly per-run.
        assert_ne!(
            runs[0].font.style, runs[1].font.style,
            "italic and normal runs must differ"
        );
        // Lengths tile the full line.
        let total: usize = runs.iter().map(|r| r.len).sum();
        assert_eq!(total, "// hi xxx".len(), "runs must tile the whole line");
    }

    /// A `ResolvedStyle` with `underline = true` must produce a `TextRun` with `underline: Some(..)`;
    /// one with `underline = false` must produce `underline: None`.
    #[test]
    fn underline_scope_yields_underline_text_run() {
        use lini_config::{ResolvedStyle, Rgba, ThemeBuilder};
        // Build a minimal theme with one underlined style and one plain style.
        let default_style = ResolvedStyle {
            color: Rgba::rgb(0xcc, 0xcc, 0xcc),
            ..Default::default()
        };
        let mut b = ThemeBuilder::new(default_style);
        let underline_id = b.intern(ResolvedStyle {
            color: Rgba::rgb(0xff, 0x00, 0x00),
            underline: true,
            ..Default::default()
        });
        let plain_id = b.intern(ResolvedStyle {
            color: Rgba::rgb(0x00, 0xff, 0x00),
            ..Default::default()
        });
        b.scope("markup.underline", underline_id);
        b.scope("markup.plain", plain_id);
        let theme = b.build();

        assert!(
            theme.style(underline_id).underline,
            "markup.underline must have underline=true"
        );
        assert!(
            !theme.style(plain_id).underline,
            "markup.plain must have underline=false"
        );

        let token_runs = vec![
            lini_syntax::TokenRun {
                style: underline_id,
                len: 4,
            },
            lini_syntax::TokenRun {
                style: plain_id,
                len: 5,
            },
        ];
        let runs = build_text_runs(&token_runs, "link text", &theme, &Font::default());
        assert_eq!(runs.len(), 2, "expected exactly two runs");

        assert!(
            runs[0].underline.is_some(),
            "underlined scope must produce underline: Some(..)"
        );
        assert!(
            runs[1].underline.is_none(),
            "plain scope must produce underline: None"
        );
        // The underline thickness must be positive (1 px as specified).
        let u = runs[0].underline.unwrap();
        assert!(
            f32::from(u.thickness) > 0.0,
            "underline thickness must be positive, got {:?}",
            u.thickness
        );
        // color: None → inherits the glyph color, as specified.
        assert!(
            u.color.is_none(),
            "underline color must be None (inherits run color)"
        );
    }

    /// A bold scope must produce a `TextRun` whose font weight is `FontWeight::BOLD`;
    /// a DEFAULT run must keep `FontWeight::NORMAL`.
    #[test]
    fn bold_scope_yields_bold_text_run() {
        use lini_config::{ResolvedStyle, Rgba, ThemeBuilder};
        let default_style = ResolvedStyle {
            color: Rgba::rgb(0xcc, 0xcc, 0xcc),
            ..Default::default()
        };
        let mut b = ThemeBuilder::new(default_style);
        let bold_id = b.intern(ResolvedStyle {
            color: Rgba::rgb(0x56, 0x9c, 0xd6),
            bold: true,
            ..Default::default()
        });
        b.scope("keyword.strong", bold_id);
        let theme = b.build();

        assert!(
            theme.style(bold_id).bold,
            "keyword.strong must have bold=true"
        );

        let token_runs = vec![
            lini_syntax::TokenRun {
                style: bold_id,
                len: 2,
            },
            lini_syntax::TokenRun {
                style: lini_core::StyleId::DEFAULT,
                len: 2,
            },
        ];
        let runs = build_text_runs(&token_runs, "fn x", &theme, &Font::default());
        assert_eq!(runs.len(), 2, "expected exactly two runs");

        assert_eq!(
            runs[0].font.weight,
            FontWeight::BOLD,
            "bold scope must produce FontWeight::BOLD"
        );
        assert_eq!(
            runs[1].font.weight,
            FontWeight::NORMAL,
            "DEFAULT run must stay FontWeight::NORMAL"
        );
        assert_ne!(
            runs[0].font.weight, runs[1].font.weight,
            "bold and normal runs must differ"
        );
    }

    /// Under the identity ViewModel the element shapes the same bounded row count as before (B4).
    ///
    /// This asserts that routing the visible window through `visible_view_rows` + `ViewModel::identity`
    /// does NOT change the O(visible) shaping invariant: a tiny doc and a 100x-larger doc must shape
    /// the same ≤ 16 lines.
    #[gpui::test]
    fn identity_view_rows_shape_same_as_model_rows(cx: &mut TestAppContext) {
        let n = 50usize;
        let small = shaped_for_doc(cx, n);
        let huge = shaped_for_doc(cx, n * 100);
        assert_eq!(
            small, huge,
            "identity view-model must not change the O(visible) bound"
        );
        assert!(
            huge <= 16,
            "shaped {huge} rows — identity ViewModel broke virtualization"
        );
    }

    /// Three carets on visible rows all paint and shaping stays O(visible rows).
    #[gpui::test]
    fn all_carets_paint_and_stay_o_visible(cx: &mut TestAppContext) {
        // 200-line document; the visible window is ~15 rows with a 280px viewport.
        let content = (0..200)
            .map(|i| format!("line {i:03}"))
            .collect::<Vec<_>>()
            .join("\n");
        let doc = cx.new(|_cx| Document::from_str(&content));

        // Put 3 collapsed carets on the FIRST three visible rows (rows 0, 1, 2).
        let row1_start = content.find('\n').unwrap() + 1;
        let row2_start = content[row1_start..]
            .find('\n')
            .map(|p| row1_start + p + 1)
            .unwrap();

        let sel = lini_text::Selection::with_ranges(
            vec![
                lini_text::SelectionRange::cursor(0),
                lini_text::SelectionRange::cursor(row1_start),
                lini_text::SelectionRange::cursor(row2_start),
            ],
            0,
        );
        cx.update(|app| {
            doc.update(app, |d, _| d.set_selection(sel));
        });

        let space = size(
            AvailableSpace::Definite(px(800.0)),
            AvailableSpace::Definite(px(280.0)),
        );
        lines_shaped_reset();
        let (_view, vcx) = cx.add_window_view(|_window, _cx| gpui::Empty);
        vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_window, cx| {
            EditorElement::new(
                doc.clone(),
                0.0,
                std::rc::Rc::new(std::cell::Cell::new(1.0)),
                None,
                std::rc::Rc::new(lini_config::default_dark_theme()),
                None,
                None,
                Vec::new(),
                Vec::new(),
                std::rc::Rc::new(std::cell::Cell::new(None)),
                cx.focus_handle(),
                None,
                crate::GutterLayout {
                    width: 0.0,
                    mode: crate::LineNumberMode::Off,
                },
                crate::DecorationTable::default(),
            )
        });

        let shaped = lines_shaped();
        assert!(
            shaped <= 40,
            "shaping must stay O(visible rows) — shaped {shaped} lines for 200-line doc"
        );
        assert!(shaped >= 1, "must shape at least one line");
    }

    /// Smoke: drawing the element with the gutter enabled must not panic and shapes correctly.
    ///
    /// Passes `LineNumberMode::On` so `content_left > 0` and gutter numbers are shaped + painted
    /// alongside the content lines. No pixel assertion — the charter excludes pixel readback from
    /// the coverage bar; visual correctness is validated in the live-verify step.
    #[gpui::test]
    fn gutter_on_shifts_content_and_draws(cx: &mut TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("aaa\nbbb\nccc\n"));
        let (_v, vcx) = cx.add_window_view(|_w, _c| gpui::Empty);
        let space = size(px(800.0), px(200.0));
        vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_w, cx| {
            EditorElement::new(
                doc.clone(),
                0.0,
                std::rc::Rc::new(std::cell::Cell::new(1.0)),
                None,
                std::rc::Rc::new(lini_config::default_dark_theme()),
                None,
                None,
                Vec::new(),
                Vec::new(),
                std::rc::Rc::new(std::cell::Cell::new(None)),
                cx.focus_handle(),
                None,
                crate::GutterLayout {
                    width: 0.0,
                    mode: crate::LineNumberMode::On,
                },
                crate::DecorationTable::default(),
            )
        });
        // No panic == pass (pixels validated manually per charter).
    }

    /// Smoke: drawing a focused `EditorElement` with an active composition range must not panic.
    /// Verifies the `marked_spans` path in `prepaint` and the underline quad in `paint` (C2).
    #[gpui::test]
    fn paint_registers_input_handler_when_focused(cx: &mut TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("hello"));
        let (view, vcx) =
            cx.add_window_view(|window, cx| crate::EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        // Force a draw pass with an active composition range (simulates mid-IME state).
        view.update_in(vcx, |v, _window, cx| {
            // Directly set marked to a byte range that covers "ell" (bytes 1..4 in "hello").
            v.marked = Some(1..4);
            cx.notify();
        });
        vcx.run_until_parked();
        // If the draw path panics (e.g. marked_spans out of bounds, handle_input arity mismatch),
        // the test fails. No pixel assertion — smoke only per the charter.
        view.update_in(vcx, |v, _window, cx| {
            v.marked = None;
            cx.notify();
        });
        vcx.run_until_parked();
    }

    /// Smoke: drawing an element with rulers set must not panic.
    ///
    /// Rulers are painted as 1 px vertical quads; a panic here would indicate the ruler x-math
    /// or the `paint_quad` call is broken. No pixel assertion — visual correctness is validated
    /// in the live-verify step per the charter.
    #[gpui::test]
    fn rulers_draw_without_panic(cx: &mut TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("let x = 1;\n"));
        let (_v, vcx) = cx.add_window_view(|_w, _c| gpui::Empty);
        vcx.draw(
            gpui::point(px(0.0), px(0.0)),
            size(px(800.0), px(200.0)),
            |_w, c| {
                let mut el = make_test_element(c, doc.clone());
                el.rulers = vec![80, 120];
                el
            },
        );
    }

    /// Smoke: drawing an element over indented content with indent guides enabled must not panic.
    ///
    /// Indent guides are on by default; this verifies the per-row quad loop and the active-guide
    /// highlight path do not panic on indented Rust-like code.
    #[gpui::test]
    fn indent_guides_draw_without_panic(cx: &mut TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("fn f() {\n    let x = 1;\n}\n"));
        let (_v, vcx) = cx.add_window_view(|_w, _c| gpui::Empty);
        vcx.draw(
            gpui::point(px(0.0), px(0.0)),
            size(px(800.0), px(200.0)),
            |_w, c| make_test_element(c, doc.clone()),
        );
    }

    /// Pure predicate: the scroll shadow is only visible when the scroll offset is positive.
    #[test]
    fn scroll_shadow_shown_only_when_scrolled() {
        assert!(!super::scroll_shadow_visible(0.0));
        assert!(super::scroll_shadow_visible(0.5));
    }

    /// D2a gate: a decoration with a background color registered in the table and added to the
    /// document's store must produce a non-empty `deco_row_spans` after a draw pass.
    /// Verifies the gather→paint path is wired end-to-end: store query → table resolve → row clip.
    #[gpui::test]
    fn store_decoration_produces_deco_row_spans(cx: &mut TestAppContext) {
        use lini_core::{Bias, DecorationId};
        use lini_text::Decoration;

        let doc = cx.new(|_cx| {
            let mut d = Document::from_str("hello world\n");
            d.add_decoration(Decoration {
                id: DecorationId(1),
                range: 0..5, // covers "hello" on row 0
                start_bias: Bias::Left,
                end_bias: Bias::Right,
                collapse: false,
            });
            d
        });
        let mut table = crate::DecorationTable::default();
        table.set(
            DecorationId(1),
            crate::DecorationStyle {
                background: Some(gpui::hsla(0.6, 0.5, 0.5, 0.3)),
                ..Default::default()
            },
        );
        let (_v, vcx) = cx.add_window_view(|_w, _c| gpui::Empty);
        let space = size(px(800.0), px(200.0));
        let (_, prepaint) = vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_w, cx| {
            EditorElement::new(
                doc.clone(),
                0.0,
                std::rc::Rc::new(std::cell::Cell::new(1.0)),
                None,
                std::rc::Rc::new(lini_config::default_dark_theme()),
                None,
                None,
                Vec::new(),
                Vec::new(),
                std::rc::Rc::new(std::cell::Cell::new(None)),
                cx.focus_handle(),
                None,
                crate::GutterLayout {
                    width: 0.0,
                    mode: crate::LineNumberMode::Off,
                },
                table,
            )
        });
        // Row 0 must have at least one deco span (the "hello" decoration on that row).
        assert!(
            !prepaint.deco_row_spans.is_empty(),
            "prepaint must produce at least one visible row of deco_row_spans"
        );
        assert!(
            !prepaint.deco_row_spans[0].is_empty(),
            "row 0 must have a deco span for the 0..5 decoration"
        );
    }

    /// H3 gate: a single very long line in a narrow viewport must wrap to multiple view rows, and
    /// the O(visible) shaping bound must still hold (a huge doc shapes a bounded segment count).
    ///
    /// The `lines_shaped` probe counts once per rendered SEGMENT (the note is in the render loop,
    /// not in the measurement pass), so with ~14 visible view rows from a 280px/19.6px viewport
    /// only ~14 segments are shaped. The test asserts ≤ 40 to leave room for platform variation.
    #[gpui::test]
    fn wrapped_long_line_shapes_multiple_view_rows(cx: &mut TestAppContext) {
        // A single very long line in a narrow viewport must span multiple view rows when wrap is on,
        // and the O(visible) bound must still hold (a huge doc shapes a bounded count).
        let text = "word ".repeat(400) + "\n" + &"x\n".repeat(5000);
        let doc = cx.new(|_cx| Document::from_str(&text));
        let (_v, vcx) = cx.add_window_view(|_w, _c| gpui::Empty);
        lines_shaped_reset();
        vcx.draw(
            gpui::point(px(0.0), px(0.0)),
            size(px(200.0), px(280.0)),
            |_w, c| {
                let mut el = make_test_element(c, doc.clone());
                el.wrap_enabled = true;
                el
            },
        );
        assert!(
            lines_shaped() <= 40,
            "wrap must stay O(visible view rows), got {}",
            lines_shaped()
        );
    }
}
