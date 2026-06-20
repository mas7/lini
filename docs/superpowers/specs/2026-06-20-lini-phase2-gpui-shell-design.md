# Lini Phase 2 — GPUI Shell + Minimal Editor Surface Design

**Date:** 2026-06-20 · **Umbrella:** `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md` (§4 data
flow, §5 performance, §10 Phase 2). **Depends on:** Phase 1.5 hardened `text`/`core` API (the §9
public-API delta of `docs/superpowers/specs/2026-06-20-lini-phase1_5-core-text-hardening-design.md` is
the contract this phase codes against). **GPUI research:**
`docs/superpowers/research/2026-06-20-gpui-standalone-brief.md`.
**Status:** approved design — ready for implementation plan.

## 1. Summary

The first GPU phase: a native window opens and renders one in-memory `text::Buffer` through a custom
GPUI element with strict viewport virtualization, keyboard editing routed through the single
`Buffer::apply` chokepoint, cursor + multi-range selection rendering, and keyboard + scroll-wheel
scrolling, using GPUI's write-then-measure frame. It ships no syntax highlighting, no explorer/files,
no search/commands, no mouse-selection, no IME — those are later phases. **Gate: typing holds 120 Hz on
a large file.**

The phase is organized around one discipline: **the State/View seam** (umbrella §4.2). Nearly all
logic lives in a pure, framework-free `projection` module (deterministic, proptested); GPUI is accepted
directly in a thin element/view layer and never abstracted. The swappable boundary is the
core/projection seam, not a wrapper around GPUI's types (per the research's wrapper finding).

## 2. Settled decisions

- **D1 — GPUI pin.** `gpui` + `gpui_platform` pinned at **one git `rev`** of `zed-industries/zed`
  (≥ the 120 fps frame-pacing work), identical rev for both. Not crates.io `0.2.2` (stale vs the
  custom-`Element`/`ShapedLine::paint` APIs we need; had standalone build failure #46966). The exact
  rev is selected and validated by the plan's first task (a window-opens spike). `runtime_shaders`
  feature available as a CI/non-Xcode escape hatch.
- **D2 — Scope.** Core keyboard surface + the 120 Hz gate (the "Core surface" tier). No mouse-selection,
  IME, or syntax.
- **D3 — Crates.** Two new crates, charter-first: `crates/editor` (L4) and `crates/lini` (L6 binary).
  No `workbench`/`commands`/`syntax` yet.
- **D4 — Custom `Element`, not `div()`-per-line.** The editor surface is one custom
  `Element` doing `request_layout → prepaint → paint`; only visible rows are shaped. (Research:
  the sole path to O(visible rows) and the 120 Hz gate.)
- **D5 — The seam.** Pure `projection` module owns all layout math (visible range, byte↔logical
  position, selection-per-row clipping, scroll-into-view); the element owns shaping→pixels and draw.

## 3. Crate structure (charter-first, layering law)

Both crates are scaffolded with `cargo xtask new-crate <name>` (charter authored before source — the
Phase 0.5 create-first hook + preflight enforce it). The Phase 1.5 per-crate adjacency allow-list gains
rows for them.

### `crates/editor` (L4) → `core`, `text`, `gpui`, `gpui_platform`
- **`Document`** — wraps `text::Buffer` (the durable State). Held by the view as `Entity<Document>`.
  Exposes `snapshot()`, `apply(Transaction) -> Result<…>`, selection/version reads. No view state.
- **`EditorView`** — the GPUI view (`impl Render`): holds `Entity<Document>`, `ScrollState`,
  `FocusHandle`; `cx.observe(&document, |_, _, cx| cx.notify())` so edits re-render. `render` returns
  the `EditorElement`, tracking focus and the key context.
- **`EditorElement`** — `impl Element`: `request_layout` (request the surface bounds),
  `prepaint` (compute the visible row range, shape only those lines, build the caret/selection layout
  — the "measure"), `paint` (emit glyph + cursor + selection draw calls — the "write"). `id() -> None`;
  durable state stays in the entities (mirrors Zed's `EditorElement`).
- **`projection` (pure, no GPUI):** the testable core (§5).
- **`input` (keyboard):** the `actions!` set, the hardcoded Phase-2 keymap, and the key→`Transaction`
  translation using `text::motion` + `text::Selection`.

### `crates/lini` (L6, binary) → `editor`, `gpui`, `gpui_platform`
`main.rs`: `gpui_platform::application().run(|cx| { … cx.open_window(opts, |_, cx| cx.new(|cx|
EditorView::new(Document::from_arg_or_empty(), cx))) … })`. Optional CLI arg loads a file into the
`Document` (a dev convenience to exercise the gate on a real large file — NOT the explorer; that is
Phase 4). Reads the file via `std::fs` for now; the `fs` provider is Phase 4.

## 4. Data flow — one keystroke (synchronous; no async between UI and buffer)

1. GPUI delivers the key event to `EditorView` (UI thread) — via `on_key_down` (printable text) or a
   dispatched action (motions/edits).
2. The view translates it to a `text::Transaction` (an edit and/or a selection move), using
   `text::motion` for cursor movement.
3. `document.update(cx, |doc, cx| { doc.apply(tx)?; cx.notify(); })` — `Buffer::apply` (the 1.5
   incremental chokepoint) mutates the rope, remaps the selection, records undo, bumps the version,
   **synchronously, in-process** (umbrella §4.3, Xi's lesson).
4. `cx.notify()` schedules a re-render; `EditorElement::prepaint` reshapes only the visible lines and
   recomputes caret/selection layout; `paint` redraws.
5. After a cursor-moving edit, `scroll_into_view` adjusts `ScrollState` so the caret stays visible.

## 5. The pure `projection` module (the testable heart)

Framework-free functions over a `Snapshot` + a viewport descriptor. Pixel quantities are plain `f32`
**logical pixels** — the projection imports NO `gpui` types, so it compiles and proptests headlessly
without building the GPU stack; the element converts `f32` ↔ `gpui::Pixels` at the boundary.

```rust
pub struct Viewport { pub scroll_top_lines: f32, pub height: f32, pub line_height: f32, pub width: f32 }
pub struct VisibleRows { pub start: usize, pub end: usize }            // [start, end)

/// Visible row window, clamped to the document. start = floor(scroll_top); end = ceil(scroll_top +
/// height/line_height). O(1). The basis of virtualization — only these rows are ever shaped.
pub fn visible_rows(vp: &Viewport, line_count: usize) -> VisibleRows;

/// Top-left y of a row in element space (logical px): line_height * (row as f32 - scroll_top_lines).
pub fn row_top(vp: &Viewport, row: usize) -> f32;

/// The (row, byte-column-within-line) of a buffer byte offset, via Snapshot::byte_to_point.
pub fn caret_cell(snap: &Snapshot, byte: usize) -> Point;   // core::Point {row, col(bytes)}

/// For a visible row, the byte sub-ranges covered by each SelectionRange (selection clipped to the
/// row's [line_start, line_end) byte span). Deterministic; drives selection-highlight rects.
pub fn selection_spans_for_row(snap: &Snapshot, sel: &Selection, row: usize) -> Vec<Range<usize>>;

/// New scroll_top so the caret row is fully visible (minimal scroll; respects a margin in lines).
pub fn scroll_into_view(vp: &Viewport, caret_row: usize, line_count: usize) -> f32;
```

The element turns a row's byte columns into pixels via the shaped line
(`ShapedLine::x_for_index(byte_col)`); the projection deliberately stops at logical (row, byte-col)
so it stays pure and deterministic. This split is what makes ~all of Phase 2's logic unit/proptestable
without a GPU.

## 6. Viewport virtualization (the gate mechanism)

`EditorElement::prepaint`:
- `let vr = projection::visible_rows(&vp, snap.len_lines());`
- shape **only** `snap.line(row)` for `row in vr.start..vr.end` (using the 1.5 zero-copy `TextSlice` →
  `window.text_system().shape_line(text, font_size, &[TextRun…], None)`), indexed by `row - vr.start`.
- compute caret pixel (`row_top` + `shaped.x_for_index(col)`) and selection rects
  (`selection_spans_for_row` → `x_for_index` per span).

`paint`: draw each shaped line at `row_top(vp, row)`; paint selection quads behind text; paint the
caret quad. Full document height (`line_count * line_height`) feeds the scrollbar metrics. **Work per
frame is O(visible rows + selection ranges), independent of file size** — the design invariant the gate
depends on, alongside the 1.5 incremental `apply`.

## 7. Input — keyboard only

- `actions!(editor, [MoveLeft, MoveRight, MoveUp, MoveDown, WordLeft, WordRight, LineStart, LineEnd,
  DocStart, DocEnd, SelectLeft/Right/Up/Down/…, Backspace, DeleteForward, InsertNewline, Undo, Redo]);`
  handled via `on_action(cx.listener(…))`.
- Printable text: `on_key_down` — when the key event carries committed text and no modifier action
  consumes it, build an insert `Transaction` at each selection range.
- Motions use `text::motion` (grapheme/line) and produce a new `Selection` (collapsing or extending per
  the action); edits go through `Document::apply`.
- `FocusHandle` minted in the view; `.track_focus(&fh)` + `.key_context("Editor")` in `render`. A small
  hardcoded Phase-2 keymap maps chords to actions (the data-driven `commands` keymap is Phase 5).
- **Deferred:** `EntityInputHandler`/IME. The UTF-16 seam it will need already exists (1.5 `Snapshot`
  conversions) — noted so Phase 2.5 is a clean addition, not a refactor.

## 8. Scrolling

`ScrollState { top_lines: f32 }`. `on_scroll_wheel(cx.listener(…))` → `delta.pixel_delta(line_height)`
→ adjust `top_lines` (clamped to `[0, max_scroll]`) → `cx.notify()`. Keyboard `scroll_into_view`
(§5) keeps the caret visible after motion/edit. PageUp/PageDown move by `visible_rows` height.

## 9. Rendering

System default monospace (`window.text_system()` default; bundling a font is later polish). One
`TextRun` per line with the theme's default foreground over a themed background (no syntax → uniform
style). Cursor: a 1–2 px quad at the caret pixel. Selection: per-row highlight quads from
`selection_spans_for_row`, rendered for **every** range of the multi-range `Selection`. Write-then-
measure: shaping happens in `prepaint`, draw calls in `paint` — no layout thrash.

## 10. Performance & the 120 Hz gate

Three legs: (1) incremental `apply` (1.5) — O(edit) per keystroke; (2) viewport virtualization (this
phase) — O(visible) per frame; (3) GPUI frame pacing (CADisplayLink + triple-buffering) — present iff
the pinned rev includes the 120 fps work (validated by the spike, §11 plan task 1).

Measured by:
- A **dev-only frame-time HUD** overlay (frame ms / p99) fed by the `core::latency` histogram (1.5).
- A **criterion frametime/throughput bench** that drives a scripted typing burst over a large
  (~1 MB / ~20k-line) buffer and reports per-frame cost.
- The **deterministic CI proxy** (mirrors 1.5's scaling gate): a "lines shaped" counter (a
  `#[cfg(any(test, feature="perf-probe"))]` thread-local incremented in `prepaint`) asserted to be
  `≤ visible_rows + margin` regardless of document size — proving O(visible) layout with no wall-clock
  flakiness in the gate.

The wall-clock 120 Hz figure itself is a criterion/manual measurement (not a hard CI unit test); the
deterministic proxy + the 1.5 scaling gate together guarantee the *algorithmic* properties the figure
depends on.

## 11. Testing strategy

- **`projection` (pure):** unit + proptests — `visible_rows` clamping/edges (empty doc, scroll past
  end, partial top/bottom rows); `row_top` monotonic; `caret_cell` round-trips with `point_to_byte`;
  `selection_spans_for_row` clips correctly across line boundaries and for multi-range/empty/whole-line
  selections; `scroll_into_view` minimal + idempotent when already visible. This is the bulk of the
  logic and is fully deterministic/headless.
- **GPUI glue:** `gpui::test` headless context smoke tests — the view renders without panic; a
  dispatched key event mutates the `Document` (assert via `snapshot().text()`); a scroll-wheel event
  updates `ScrollState`; an edit triggers exactly one re-render. Plus the lines-shaped gate test.
- **`lini` bin:** a smoke test that the app builds the window/view (headless) and an empty/loaded
  `Document` renders.
- Coverage: the pure crates keep ≥90 %; `editor`'s GPU draw glue is covered by smoke tests, not held to
  the line-coverage bar on untestable `paint` calls (documented exception in the charter).

## 12. Risks & mitigations

- **GPUI pre-1.0 churn** ("often breaking"). → Pin one rev; bump deliberately as reviewed refactors,
  reading Zed's migration notes. The element/input surface is isolated to a few files.
- **Full-Xcode build requirement** (metal/metallib). → `runtime_shaders` escape hatch; GitHub
  `macos-latest` ships Xcode. Documented in the `lini`/`editor` charters + CI.
- **Heavier CI** (building the gpui dependency tree). → Cache the gpui build (`rust-cache`); accept a
  one-time cold-build cost. Possibly gate the GPU build/test job behind the editor crates only.
- **Frame-pacing absent from the chosen rev** (silent 60 fps cap). → Plan task 1 spike explicitly
  verifies 120 Hz on a ProMotion panel before any editor code is built on the rev.
- **Wrapper temptation.** → Do NOT abstract GPUI; seam stays at core/projection (D5). Enforced by the
  `editor` charter's anti-patterns.

## 13. Deferred (explicitly)

Mouse selection (click-to-place, drag-select, pixel→byte hit-testing); IME / `EntityInputHandler`;
syntax highlighting (Phase 3); the `fs` provider, explorer, tabs/splits (Phase 4); `commands`/keymap
data + palette (Phase 5); minimap, soft-wrap, bidi, a bundled font, multiple windows; the production
file-open flow (Phase 2 uses a plain `std::fs` CLI load).
