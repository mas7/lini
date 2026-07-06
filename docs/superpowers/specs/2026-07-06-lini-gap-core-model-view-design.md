# Lini Gap — Core Model & View (Decorations, Wrap, Gutter, Minimap) (Design)

**Status:** draft · **Date:** 2026-07-06 · **Umbrella:** VS Code editor-gap roadmap · **Roadmap phase:** 2

**Goal:** Build the structural layer VS Code calls the "view model": an edit-tracked decorations store, a model↔view coordinate converter (soft wrap + variable line heights), and the gutter/overview/minimap surfaces that read them — replacing lini's rigid 1-model-row = 1-view-row projection with reusable primitives every later area depends on.

---

## 1. Summary

Today lini renders with a hard 1:1 mapping: `projection::visible_rows` counts **model** lines, `row_top` is `line_height * (row − scroll)`, and `element.rs` shapes exactly one `ShapedLine` per model row at a fixed height with glyphs pinned to `bounds.origin.x`. There is no store of "things attached to ranges" (markers, squiggles, gutter icons), no way to wrap a long line, no variable row height, and no gutter/minimap/overview chrome. This is the STRUCTURAL area: it introduces the missing spine so the marker-shaped features (diagnostics squiggles, breakpoints, folding, inline widgets, zones) have something to attach to and a coordinate system that survives wrapping.

This area OWNS the biggest enablers named in the roadmap and MUST design them as reusable primitives that other specs reference (do not redefine them there):

- **Decorations model** — an edit-tracked interval store in `core`/`text`, remapped through the existing `ChangeSet` on every edit (mirrors `Selection::map`), queried per-viewport at paint. Referenced by `docs/superpowers/specs/2026-07-06-lini-gap-widgets-ui-design.md` (view zones / widgets), `docs/superpowers/specs/2026-07-06-lini-gap-language-features-design.md` (LSP squiggles), and the intellisense spec.
- **View-model coordinate converter** — `ViewModel` mapping model `Point` ↔ `ViewPoint` (view row/col) so a model line can span N view rows. Replaces the 1:1 projection.
- **Variable line heights** — a Fenwick prefix-sum `HeightMap` over view rows; prerequisite for inline widgets and zones (widgets spec depends on this).
- **Gutter/content-left split** — a `content_left` inset in the element so line numbers, folding, and breakpoints have a home.

How it fits lini's layering:

- `core` (L0): `DecorationId` newtype only (theme-agnostic vocabulary, like `StyleId`).
- `text` (L1, PURE, proptested): `Decoration` + `DecorationStore` — the edit-tracked interval tree. It already has `ChangeSet`, `Bias`, and `map_pos`; the store reuses them, so it stays gpui-free and proptestable.
- `editor` (L4): the pure layout math (`heights.rs`, `wrap.rs`, `viewmodel.rs`) lives beside the existing `projection.rs` (which is already "pure, framework-free layout math … imports NO gpui"). GPUI is touched only in `element.rs` (gutter split, decoration quads, wrapped-segment painting) and in two new small custom `Element`s (`overview.rs`, `minimap.rs`) composed by `EditorView::render`.
- `workbench` (L5): unchanged wiring seams; the pane already hosts the editor view.

Everything reuses the two existing seams: **`Buffer::apply(Transaction)`** (the single edit chokepoint — the decoration store is remapped from the `ChangeSet` it returns) and the **per-visible-row quad path** in `element.rs::paint` (selection/find highlights already draw quads behind glyphs; current-line, decoration backgrounds, rulers, indent guides, whitespace, and scroll shadow reuse that path).

## 2. Decisions

| # | Decision | Choice |
|---|----------|--------|
| CMV-D1 | Where the decorations store lives | `DecorationId` in `core`; the edit-tracked `DecorationStore` in `text` (it needs `ChangeSet`/`Bias`, already there, and must be pure + proptested). **Recommended default.** Visual payload (color/gutter glyph/overview tint) lives in an `editor`-side table keyed by `DecorationId`, so `text` never learns about gpui/colors. |
| CMV-D2 | Interval-store structure | Sorted-by-start `Vec<Decoration>` with a max-end augmentation for O(log n + k) viewport stabbing; a proptest checks it against a brute-force oracle. A balanced RB interval tree is a later drop-in behind the same `query` API (deferred; §5). |
| CMV-D3 | Edit-tracking mechanism | `DecorationStore::map(&ChangeSet)` remaps each endpoint via the existing `ChangeSet::map_pos(pos, bias)`, per-endpoint `Bias` (start=Right, end=Left by default so a marker "sticks" to its text). Collapsed ranges drop when `collapse=true`. Driven by the `ChangeSet` returned from `Buffer::apply`. **Recommended default** — reuses the exact path `Selection::map` uses. |
| CMV-D4 | Coordinate authority | Introduce `ViewModel` (view row/col) as the single coordinate authority NOW, initially an identity map (1 view row per model row). Gutter, current-line, decorations, caret, selection all project through it from day one, so enabling wrap later (WS-H) changes only the mapping, not every call site. **Recommended default.** |
| CMV-D5 | Vertical layout | A `HeightMap` (Fenwick/BIT prefix-sum over VIEW rows) replaces `line_height * row`. Default every row = `line_height_px()`, so with no overrides it is bit-identical to today. `y_for_view_row` = prefix sum; `view_row_at_y` = binary search. |
| CMV-D6 | Column metric for guides/rulers/whitespace | Measure one space advance per frame via `window.text_system().shape_line(" ")` → `x_for_index(1)` (the editor targets monospace; bundling is later). A single named helper `space_advance_px`; all column-based decorations use it. |
| CMV-D7 | Soft-wrap break model | Greedy width-based wrapping at grapheme/break opportunities: the element measures cumulative x on the shaped line and records byte break offsets where x exceeds `wrap_width`; `ViewModel` stores `LineWrap { breaks }` per model row + a Fenwick prefix-sum of view-row counts for O(log n) model↔view. Wrap width = content width (minus gutter). Wrap is a per-view toggle; **default off** (identity map) so nothing regresses until opted in. |
| CMV-D8 | Full-file color source for the minimap | The syntax reparse already runs off-thread and produces per-line token runs; extend it to also emit a compact `LineColorDigest` (a few dominant `StyleId` runs per line) for the WHOLE file. The minimap element paints downsampled colored blocks from the digest + decoration minimap tints; grey where no digest yet. |
| CMV-D9 | Overview ruler & minimap placement | Two thin custom `Element`s to the RIGHT of the content, composed by `EditorView::render` in a `div().flex().flex_row()`. They read the same `DecorationStore` (full-doc `all()`) and (minimap) the `LineColorDigest`. |
| CMV-D10 | Gutter rendering | `element.rs` gains a `content_left: f32` inset. The gutter (`[0, content_left)`) paints right-aligned line-number `ShapedLine`s per visible view row; the content shifts to `bounds.origin.x + content_left`. Gutter width derives from digit count of `line_count` (+ padding). Modes Off/On/Relative/Interval computed purely in `gutter.rs`. |

## 3. Architecture

Shared new plumbing referenced below:

- `core`: `DecorationId(pub u32)` (mirrors `StyleId`).
- `text`: `decoration.rs` → `Decoration`, `DecorationStore`.
- `editor`: `heights.rs` (`HeightMap`), `wrap.rs` (`LineWrap`, greedy break finder), `viewmodel.rs` (`ViewModel`, `ViewPoint`), `gutter.rs` (`GutterLayout`, `LineNumberMode`), `indent.rs` (indentation analysis), `decorations.rs` (editor-side `DecorationStyle` table + viewport gather), `overview.rs`, `minimap.rs`; and edits to `projection.rs`, `element.rs`, `view.rs`, `document.rs`, `syntax_state.rs`.
- `Document` gains a `DecorationStore` and remaps it inside its edit path from the `ChangeSet` that `Buffer::apply` returns.

### 3.1 Decorations model (interval-tree range store + paint-time viewport query)

**Pure model (`core` + `text`).** `core` adds the handle; `text` adds the edit-tracked store.

```rust
// crates/core/src/decoration.rs
/// A theme-agnostic handle to a decoration's visual payload (resolved in the editor layer),
/// mirroring `StyleId`. The pure store carries only ranges + this id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DecorationId(pub u32);
```

```rust
// crates/text/src/decoration.rs
use lini_core::{Bias, DecorationId};
use crate::ChangeSet;
use std::ops::Range;

/// One attached range. Byte offsets into the document; endpoints carry an independent `Bias`
/// used when the store is remapped through a `ChangeSet` after an edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoration {
    pub id: DecorationId,
    pub range: Range<usize>,
    pub start_bias: Bias, // default Right: text inserted at start pushes the marker right
    pub end_bias: Bias,   // default Left:  text inserted at end does NOT grow the marker
    pub collapse: bool,   // drop the decoration if its range collapses to empty after an edit
}

/// Edit-tracked interval store: sorted by `range.start`, augmented with a running max end for
/// O(log n + k) viewport stabbing. Remapped on every edit via `map`, exactly like `Selection::map`.
#[derive(Debug, Clone, Default)]
pub struct DecorationStore {
    items: Vec<Decoration>, // invariant: sorted by range.start
    max_end: Vec<usize>,    // max_end[i] = max end over items[0..=i] (augmentation)
}

impl DecorationStore {
    pub fn insert(&mut self, d: Decoration);                 // keeps sorted + rebuilds max_end suffix
    pub fn remove(&mut self, id: DecorationId) -> bool;
    pub fn all(&self) -> &[Decoration];                      // full-doc (overview/minimap)
    /// Every decoration whose range intersects `[range.start, range.end)`. O(log n + k).
    pub fn query(&self, range: Range<usize>) -> Vec<&Decoration>;
    /// Remap all endpoints through `c` (start with `start_bias`, end with `end_bias`); drop
    /// collapsed ranges where `collapse`. Re-sorts + rebuilds `max_end`.
    pub fn map(&mut self, c: &ChangeSet);
}
```

**Render/interaction (`editor`).** `document.rs` gains `decorations: DecorationStore` and remaps it in its edit path:

```rust
// crates/editor/src/document.rs (additions)
pub fn add_decoration(&mut self, d: lini_text::Decoration);
pub fn remove_decoration(&mut self, id: DecorationId) -> bool;
pub fn decorations(&self) -> &lini_text::DecorationStore;
// inside apply(): after Buffer::apply returns Ok(change), call self.decorations.map(&change).
```

The editor-side visual table + per-viewport gather:

```rust
// crates/editor/src/decorations.rs
pub struct DecorationStyle {
    pub background: Option<gpui::Hsla>,   // line/range background quad (reuses the quad path)
    pub overview: Option<gpui::Hsla>,     // overview-ruler tick color
    pub minimap: Option<gpui::Hsla>,      // minimap tint
    pub gutter: Option<GutterMarker>,     // future: breakpoint/fold glyph slot
}
/// Per-visible-row byte sub-ranges of every decoration intersecting the row, resolved to their
/// `DecorationStyle`. Built in prepaint over ONLY the visible byte span → O(visible + k).
pub fn decoration_spans_for_viewport(
    store: &DecorationStore, styles: &DecorationTable, visible_bytes: Range<usize>,
) -> Vec<ResolvedSpan>;
```

`element.rs::prepaint` calls `decoration_spans_for_viewport` (using the same per-row clipping as `projection::ranges_spans_for_row`) and `paint` draws each `background` as a quad **before** glyphs, reusing the existing selection/find quad loop verbatim. This is the primitive every other marker feature reads.

### 3.2 Line-number gutter (off/on/relative/interval)

**Pure model (`editor/gutter.rs`).**

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineNumberMode { Off, On, Relative, Interval(usize) }

pub struct GutterLayout { pub width: f32, pub mode: LineNumberMode }

/// Gutter pixel width from the widest number to render (`line_count` digits) × `char_advance` + pad.
pub fn gutter_width(mode: LineNumberMode, line_count: usize, char_advance: f32) -> f32;
/// The number to display on `model_row` given the primary caret row (for Relative), or `None` to
/// leave the row blank (Interval mode between marks, or the caret row in Relative → shows absolute).
pub fn line_number_for_row(mode: LineNumberMode, model_row: usize, caret_row: usize) -> Option<usize>;
```

**Render (`editor/element.rs`).** Add `content_left: f32` (= `gutter.width`). In `prepaint`, shape a right-aligned number `ShapedLine` per visible view row whose `wrap_index == 0` (only the first view segment of a wrapped model line gets a number — matches VS Code). In `paint`, draw numbers in `[0, content_left)` and offset ALL content x by `content_left` (glyphs, caret, selection, find, decoration quads). The gutter number uses a dimmed themed color. `EditorElement::new` takes the `GutterLayout`; `EditorView` owns the `LineNumberMode` (config-driven later).

### 3.3 Current-line highlight

**Pure model.** The view rows containing a caret head: derived from `Selection` heads → model `Point` → `ViewModel::model_to_view(...).view_row`. A pure helper `current_line_view_rows(snap, sel, &ViewModel) -> SmallVec<usize>`.

**Render.** For each such view row, paint one full-width quad (`0 … content width`, at `y_for_view_row`) with a subtle themed `CURRENT_LINE_COLOR` **behind** glyphs — the same `window.paint_quad` call the selection loop uses, drawn first so selection/find sit on top. No new model state.

### 3.4 Indent guides

**Pure model (`editor/indent.rs`).** Indentation analysis over the snapshot:

```rust
/// Indent depth (in guide columns) of `row`, using `tab_width`; a blank line inherits the
/// max of its nearest non-blank neighbors (VS Code behavior) so guides bridge blank lines.
pub fn indent_columns(snap: &Snapshot, row: usize, tab_width: usize) -> usize;
/// The active guide column for the caret row (for the highlighted "active" guide), or None.
pub fn active_indent_column(snap: &Snapshot, caret_row: usize, tab_width: usize) -> Option<usize>;
```

**Render.** For each visible view row, for each indent column `c` in `0..indent_columns`, paint a 1px vertical quad at `x = content_left + c * tab_width * char_advance` spanning the row height. The active guide (caret's block) uses a brighter color. Reuses `char_advance` (CMV-D6) and the quad path; O(visible × depth).

### 3.5 Whitespace rendering (middots / arrows per mode)

**Pure model.** `WhitespaceMode { None, Boundary, Trailing, Selection, All }` + a per-row classifier:

```rust
// editor/whitespace.rs
pub enum WhitespaceMode { None, Boundary, Trailing, Selection, All }
/// Byte offsets within the row's line text where a whitespace glyph should be drawn, tagged
/// Space (middot ·) or Tab (arrow →), filtered by `mode` (+ selection spans for Selection mode).
pub fn whitespace_marks(line: &str, mode: WhitespaceMode, sel_cols: &[Range<usize>]) -> Vec<WsMark>;
```

**Render.** In `paint`, after glyphs, for each `WsMark` draw a small centered `ShapedLine` of `·` or `→` (dim color) at the mark's `x_for_index(col)` on the row's shaped line. Only visible rows → O(visible × marks). No model mutation.

### 3.6 Rulers / column guides (80/120)

**Pure model.** Just config: `rulers: Vec<usize>` (columns). No per-row work.

**Render.** In `paint`, for each ruler column `c`, draw one 1px vertical quad spanning the full content height at `x = content_left + c * char_advance`. O(#rulers). Reuses `char_advance` (CMV-D6) and the quad path.

### 3.7 Scroll shadow decoration

**Pure model.** None — a boolean from scroll state: `scroll_top_lines > 0.0` (top shadow) and (with wrap/gutter) `content scrolled horizontally` later.

**Render.** When scrolled, paint a short translucent vertical-gradient quad at the top edge of the content (a few px tall) to signal "more above". Implemented as a single `paint_quad` with a low-alpha fill (a true gradient can replace the fill later). O(1).

### 3.8 Overview ruler (whole-doc marker strip)

**Pure model.** Full-doc projection of decorations onto a thin strip: each decoration's start model row → `y = strip_top + (row / line_count) * strip_height`. Pure helper:

```rust
// editor/overview.rs
pub fn overview_ticks(store: &DecorationStore, styles: &DecorationTable, line_count: usize,
                      strip_height: f32) -> Vec<OverviewTick>; // (y, height, color)
```

**Render.** A custom `Element` (`OverviewRuler`) of fixed width, to the right of content (CMV-D9). `paint` draws one small colored quad per tick + a translucent "viewport" rectangle showing the visible fraction (`scroll_top / line_count`). O(#decorations). Clicking maps `y → row → scroll` (a mouse handler like `EditorHit`).

### 3.9 Minimap

**Pure model.** Two inputs: the whole-file `LineColorDigest` (CMV-D8, produced by syntax) and `DecorationStore::all()` minimap tints. A pure downsampler maps `line_count` model rows onto the minimap's pixel height:

```rust
// editor/minimap.rs
pub struct MinimapLayout { pub row_px: f32, pub visible: Range<usize>, pub slider: Range<f32> }
pub fn minimap_layout(line_count: usize, minimap_height: f32, scroll_top: f32,
                      rows_in_view: f32) -> MinimapLayout;
/// The color blocks to paint: per visible minimap row, the dominant color runs (from the digest),
/// downsampled to `row_px` tall. O(minimap rows) — independent of file size beyond the digest.
pub fn minimap_blocks(digest: &LineColorDigest, layout: &MinimapLayout,
                      styles: &DecorationTable, store: &DecorationStore) -> Vec<MinimapBlock>;
```

**Render.** A custom `Element` (`Minimap`) to the right of the overview ruler. `paint` draws colored quads (blocks, NOT glyphs — scaled 1:1 char→sub-pixel is deferred; v1 draws per-run colored bars) plus a translucent slider rect over the visible region. Drag/click the slider → scroll (mouse handler). The `LineColorDigest` is computed off-thread in `syntax_state.rs` alongside the existing reparse and cached on the view; the minimap greys rows with no digest yet.

### 3.10 Soft word-wrap + view-model coordinate converter

The coordinate authority (CMV-D4/D7). Built in two stages: (B) the identity `ViewModel` seam that everything projects through, then (H) the real greedy wrapper that fills it in.

**Pure model (`editor/viewmodel.rs`, `editor/wrap.rs`).**

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewPoint { pub view_row: usize, pub col: usize } // col = byte col within the view row

/// Per model row: byte offsets (within the line text) at which the row wraps to a new view row.
/// Empty ⇒ the model row is exactly one view row (identity / wrap-off).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineWrap { pub breaks: Vec<usize> }

pub struct ViewModel {
    wraps: Vec<LineWrap>,   // indexed by model row
    prefix: Fenwick,        // prefix sum of (breaks.len()+1) = view rows per model row
}
impl ViewModel {
    pub fn identity(line_count: usize) -> Self;                     // wrap-off seam (stage B)
    pub fn view_row_count(&self) -> usize;
    pub fn model_to_view(&self, snap: &Snapshot, p: Point) -> ViewPoint;
    pub fn view_to_model(&self, snap: &Snapshot, v: ViewPoint) -> Point;
    /// (model_row, wrap_segment_index, byte range of the segment within the line).
    pub fn resolve_view_row(&self, snap: &Snapshot, view_row: usize) -> (usize, usize, Range<usize>);
    pub fn rewrap_line(&mut self, model_row: usize, breaks: Vec<usize>); // stage H updates one line
}
```

```rust
// editor/wrap.rs — pure greedy break finder; widths measured in the element and passed in.
/// Given the cumulative x advance at each grapheme boundary of a shaped line and a `wrap_width`,
/// return the byte offsets where the line must break (greedy, break at the last boundary that fits;
/// never mid-grapheme). Deterministic, headlessly proptestable (no gpui).
pub fn wrap_breaks(boundary_x: &[(usize /*byte*/, f32 /*x*/)], wrap_width: f32) -> Vec<usize>;
```

**Render (`element.rs` + `projection.rs`).** `projection` gains view-aware variants that everything now calls:

- `visible_view_rows(vp, &HeightMap) -> VisibleRows` (uses `HeightMap::view_row_at_y`).
- `view_row_top(&HeightMap, view_row, scroll) -> f32`.

In `prepaint`, iterate visible **view** rows; for each, `ViewModel::resolve_view_row` gives `(model_row, seg, byte_range)`; shape the model line once (cache across its segments) and take the segment's sub-slice for `shape_line`; caret/selection/decoration spans clip to the segment's byte range via the existing `row_byte_bounds` logic generalized to a byte sub-range. With wrap OFF, `ViewModel::identity` makes every helper collapse to today's behavior (one segment = whole line), so stage B is a provable no-op refactor. Stage H sets `wrap_enabled`, computes `boundary_x` while shaping, calls `wrap_breaks`, and `rewrap_line`s the model row when its width changes.

### 3.11 Variable line heights (per-line prefix-sum layout)

**Pure model (`editor/heights.rs`).**

```rust
/// Prefix-sum of per-view-row heights over a Fenwick/BIT. Default every row = `base`; an override
/// (e.g. a zone/inline-widget decoration adds vertical space) is O(log n) to set and query.
pub struct HeightMap { base: f32, tree: Fenwick /* stores (height - base) deltas */, rows: usize }
impl HeightMap {
    pub fn uniform(rows: usize, base: f32) -> Self;                 // degenerates to today
    pub fn set_row_height(&mut self, view_row: usize, height: f32);
    pub fn y_for_view_row(&self, view_row: usize) -> f32;          // prefix sum, O(log n)
    pub fn view_row_at_y(&self, y: f32) -> (usize, f32);           // binary search, O(log n)
    pub fn total_height(&self) -> f32;
}
```

**Render.** `projection::view_row_top`/`visible_view_rows` (§3.10) read the `HeightMap` instead of multiplying by `line_height`. With `HeightMap::uniform`, `y_for_view_row(r) == base * r`, bit-identical to `row_top` today. Decorations that request extra height (zones — owned by the widgets spec) call `set_row_height`; this area only provides the map + wiring. This is the prerequisite the widgets/zones spec references.

## 4. Definition of Done

- **Decorations model:** `DecorationStore::query` returns exactly the intersecting decorations (proptest vs brute-force oracle); `map` remaps endpoints through a `ChangeSet` matching `map_pos` semantics per bias, drops collapsed ranges when `collapse`; `Document::apply` remaps the store from the returned `ChangeSet`; a background-colored decoration renders as a quad behind glyphs (VisualTestContext draw, no panic).
- **Line-number gutter:** Off shows no gutter (content_left = 0); On shows absolute numbers right-aligned; Relative shows distances with the caret row absolute; Interval(n) shows every nth; gutter width matches digit count; content x is offset by `content_left`; caret/selection still land correctly (draw test).
- **Current-line highlight:** the caret's view row(s) get a full-width quad behind glyphs; multi-caret highlights each head row; no highlight past the document.
- **Indent guides:** guide quads at each indent column; blank lines bridge; the active guide (caret block) is brighter; tabs use `tab_width`.
- **Whitespace rendering:** each mode draws the correct marks (All = every ws; Trailing = only trailing; Boundary = leading/trailing; Selection = within selection); middot for space, arrow for tab.
- **Rulers:** vertical guides at the configured columns at the correct x; none when empty.
- **Scroll shadow:** a top shadow quad appears iff `scroll_top_lines > 0`.
- **Overview ruler:** one tick per decoration at the proportional y; a viewport rectangle tracks scroll; clicking scrolls to the row.
- **Minimap:** colored blocks reflect the `LineColorDigest` + decoration tints; a slider tracks the visible region and drags to scroll; greys where no digest; O(minimap rows) paint.
- **Soft word-wrap + view-model:** with wrap OFF, `ViewModel::identity` makes rendering bit-identical to pre-change (regression proptests on model↔view round-trips + the existing element gate still passes); with wrap ON, a long line spans multiple view rows, caret/selection/decorations project correctly across segments, and `lines_shaped` stays O(visible view rows).
- **Variable line heights:** `HeightMap::uniform` reproduces `row_top`; setting a row's height shifts all rows below by exactly the delta (`y_for_view_row` prefix-sum proptest); `view_row_at_y` is the inverse of `y_for_view_row`.
- The virtualization gate (`element::lines_shaped <= visible + margin`) and `cargo xtask check` stay green throughout.

## 5. Non-goals / explicitly deferred

- Balanced RB interval tree (sorted-Vec + max-end augmentation ships first behind the same `query` API).
- Sub-pixel glyph-accurate minimap rendering (v1 paints per-run colored bars, not shrunken glyphs); minimap search decorations beyond the decoration store.
- Code folding (a separate roadmap area; the `ViewModel` is designed to admit folded ranges later as zero-height/hidden segments, but folding logic is out of scope here).
- Horizontal scrolling / scroll shadow on the left edge (top shadow only for v1; horizontal arrives with wrap-off long lines later).
- Ligature/BiDi-aware wrap (greedy monospace break only; the degraded-shaping cap in `element.rs` is respected).
- The gutter's breakpoint/fold glyph column (the `GutterMarker` slot is reserved; rendering those glyphs belongs to language-features/debug specs).
- Config-file wiring of modes (`LineNumberMode`, `WhitespaceMode`, `rulers`, wrap toggle) beyond a view-level setter — the config schema is owned by the customization area.

## 6. Testing strategy

- **Headless proptests (pure logic, ≥90% for `text`):**
  - `DecorationStore`: `query` equals a brute-force filter oracle for random ranges; `map` composed over random edits equals rebuilding from remapped endpoints; sorted + max-end invariants hold after every op.
  - `HeightMap`: `y_for_view_row(r) == base*r` under `uniform`; after `set_row_height`, `y_for_view_row(r+1) - y_for_view_row(r)` equals the set height and rows below shift by the delta; `view_row_at_y(y_for_view_row(r)) == r`.
  - `ViewModel`: `view_to_model(model_to_view(p)) == p` for identity AND wrapped maps; `view_row_count == Σ(breaks+1)`; `resolve_view_row` byte ranges tile the line.
  - `wrap_breaks`: never breaks mid-grapheme; each produced segment's width ≤ `wrap_width` (except an unbreakable single grapheme); monotonic offsets.
  - `gutter`, `indent`, `whitespace`, `overview_ticks`, `minimap_layout/blocks`: table-driven + proptests on totality (no panic on out-of-range rows, empty docs, multibyte).
- **VisualTestContext::draw element tests** (GPU-free, no pixel assertions per charter): decoration background quad, gutter offset + numbers, current-line quad, indent guides, whitespace marks, rulers, scroll shadow, overview ticks, minimap blocks each draw without panic over small + 100× docs; the wrapped element still honors the `lines_shaped` bound.
- **Probe/gate tests:** extend the existing `lini_editor::lines_shaped` gate so it counts view rows and stays `<= visible + margin` with wrap ON (a wrapped 5-line-tall long line in a 5_000-line doc shapes O(visible)); a new `decorations_queried` probe (optional) bounds decoration work to O(visible + k). `Document::apply` remap keeps a `bytes_moved`-style invariant (decoration remap is O(#decorations), not O(doc)).

## 7. Risks & mitigations

- **Coordinate rewrite blast radius (projection touches caret/selection/find/mouse).** Mitigation: CMV-D4 — land `ViewModel::identity` + `HeightMap::uniform` as a proven no-op refactor FIRST (regression proptests + existing gates green), then turn wrap on behind a flag. Every helper collapses to today's math when identity.
- **Wrap width depends on shaped glyph widths (only known in the element).** Mitigation: keep `wrap_breaks` pure over a precomputed `boundary_x` slice the element measures; the element caches per-line breaks keyed by (version, wrap_width) to avoid re-measuring unchanged lines.
- **Minimap needs whole-file colors but only the viewport is highlighted today.** Mitigation: CMV-D8 emits a compact `LineColorDigest` from the existing off-thread reparse (bounded, one summary per line); grey fallback before it lands; never blocks the UI thread (same supersession pattern as `spawn_reparse`).
- **Decoration store cost on large edits.** Mitigation: `map` is O(#decorations) via `map_pos` (no doc copy), mirroring `Selection::map`; viewport `query` is O(log n + k); proptest the invariants; RB-tree upgrade path preserved.
- **Non-monospace default font breaks column math (guides/rulers/whitespace).** Mitigation: CMV-D6 measures a real space advance each frame rather than assuming a constant; if the font is proportional the guides degrade gracefully (still drawn at measured columns) until monospace bundling lands.
- **Variable heights + wrap interaction.** Mitigation: `HeightMap` is keyed by VIEW row, and `ViewModel` produces view rows first; heights are applied after wrap, so a wrapped line's segments each get `base` height and a zone override targets a specific view row. Proptests cover both maps composed.
