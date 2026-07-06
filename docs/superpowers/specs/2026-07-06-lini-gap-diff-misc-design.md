# Lini Gap — Diff Editor & Misc Polish (Design)

**Status:** draft · **Date:** 2026-07-06 · **Umbrella:** VS Code editor-gap roadmap · **Roadmap phase:** 5

**Goal:** Add a side-by-side / inline **diff editor** (with moved-code detection, revert-block, and hidden unchanged regions) built on a pure line-diff algorithm, plus two small global toggles — **editor font zoom** and a **tab-focus (tab-trapping) accessibility mode**.

---

## 1. Summary

This area closes three VS Code parity gaps at opposite ends of the size spectrum.

The **diff editor** is the XL enabler-consumer of the phase. It is not one new widget but a *composition* of primitives owned by sibling gap specs plus one new pure algorithm this spec owns:

- **Owns (new, pure):** a line-diff algorithm in `lini-text` (`crates/text/src/diff.rs`) — Myers/LCS over line hashes producing `LineHunk`s, a moved-block post-pass, a folded-region computer, and a revert-to-`Transaction` builder. It lives in the pure L1 crate next to `change.rs`, so it is headlessly proptestable and reuses the `Snapshot` line API (`len_lines`/`line`/`point_to_byte`) with **zero** `gpui`.
- **Depends on (do NOT redefine):**
  - the **decorations model** (edit-tracked interval tree + gutter/content-left split) — owned by `docs/superpowers/specs/2026-07-06-lini-gap-core-model-view-design.md`. The diff editor uses line-background decorations for added/removed lines and inline decorations for intra-line char diffs.
  - **view zones** (content/overlay/zone widgets + in-editor message bar) — owned by `docs/superpowers/specs/2026-07-06-lini-gap-widgets-ui-design.md`. The diff editor uses view zones for *alignment spacers* (keep the two sides row-aligned) and for the *"⋯ N unchanged lines"* collapse bars.
  - the **word/subword classifier** — owned by `docs/superpowers/specs/2026-07-06-lini-gap-word-line-editing-design.md` — is optionally reused by the intra-line (char-level) diff refinement; not required for the line-level MVP.

  Until those enablers land, the diff editor degrades gracefully: line backgrounds can be painted through the **existing per-visible-row quad path** (the same seam that draws selection and find highlights in `crates/editor/src/element.rs`), and alignment spacers can be omitted (the two panes scroll independently). The spec calls out exactly where each enabler slots in so the diff editor can be built line-level first and enriched later.

**Font zoom** and **tab-focus** are S features: each is a single global read at one hot spot. Font size today is a hard const (`FONT_SIZE_PX = 14.0` in `crates/editor/src/element.rs`); zoom threads a `gpui::Global` through the element's `shape_line` call and the view's scroll math. Tab-focus adds a `Tab` action the editor view conditionally consumes (insert `\t`) or propagates (let GPUI move focus) based on a global flag.

How it fits the layering: the diff algorithm is pure L1 (`text`); the diff *view* is L5 (`workbench`), composing two L4 `EditorView`s exactly as `SplitView` already composes panes. The two toggles live where their state is read — the globals and the `EditorView` handlers in L4 (`editor`), the toggle command in L5 (`workbench`). All editing (revert-block) still funnels through `Buffer::apply(Transaction)`.

This unlocks: reviewing changes without leaving the editor, comfortable reading at any DPI, and keyboard-only navigation for accessibility.

## 2. Decisions

| # | Decision | Choice |
|---|----------|--------|
| DM-D1 | Line-diff algorithm | **Myers (greedy) over per-line hashes**, backtracked into `LineHunk`s, adjacent delete+insert coalesced into `Replace`. Recommended default. A histogram refinement is deferred (DM-D2). Hashes (not string compares) keep the edit graph O(lines). |
| DM-D2 | Intra-line (char) diff | **Deferred to the enrichment pass**; line-level MVP paints whole changed lines. When added, reuse the same `diff` module over bytes within a `Replace` hunk and render via inline decorations (core-model-view). |
| DM-D3 | Moved-code detection | **Post-pass** that hashes every multi-line `Delete` block and every `Insert` block and matches equal content sequences (≥ `MIN_MOVE_LINES`). Emitted as `MovedBlock` pairs, rendered with a distinct color, never as add/remove. |
| DM-D4 | Revert-block granularity | **Per `LineHunk`**, producing one `Transaction` on the *modified* buffer that replaces the new-side line span with the old-side text (via `Buffer::apply`). Reverting a hunk is the single edit chokepoint — no bespoke mutation. |
| DM-D5 | Hidden unchanged regions | Pure `folded_regions(context)` collapses any `Equal` hunk longer than `2*context + MIN_FOLD` into a fold, keeping `context` lines of breathing room around each change. Rendered as a view-zone collapse bar (widgets-ui); **on by default**, expandable. |
| DM-D6 | Side-by-side vs inline | Support **both**, switched by a `DiffLayout` enum on the `DiffView`; **side-by-side is the default**. Side-by-side = two `EditorView`s + alignment zones; inline = one read-only `EditorView` over a synthesized interleaved buffer. |
| DM-D7 | Diff editor editability | The **modified (right) side is editable**; the original (left) side is **read-only**. Edits re-run the diff (debounced) so hunks track live. Inline mode is read-only (it is a synthesized view). |
| DM-D8 | Diff line coloring seam | **Prefer the decorations model** (line-background + gutter decorations). Where it is not yet available, fall back to the **existing per-visible-row quad path** in `element.rs` (a full-width quad per changed row, like the find highlight). Recommended: ship the quad-path fallback first, swap to decorations when the enabler lands. |
| DM-D9 | Font-size state | A **`gpui::Global` `EditorFontSize(f32)`** read by `EditorElement::prepaint` and the view's scroll math. Default = `FONT_SIZE_PX` (14.0). Zoom in/out step by `ZOOM_STEP_PX`, clamped `[ZOOM_MIN_PX, ZOOM_MAX_PX]`; reset restores the config `font_size` (or the default). Recommended over a per-view field: zoom is app-global in VS Code. |
| DM-D10 | Zoom repaint | Zoom handlers mutate the global then call **`window.refresh()`** to repaint every editor (a global change does not auto-notify entities). |
| DM-D11 | Tab-focus state | A **`gpui::Global` `TabFocusMode(bool)`** (default `false` = Tab is *trapped* and inserts a tab). When `true`, the editor's `Tab` handler **propagates** so GPUI's focus traversal moves focus. Toggled by a `workbench.toggleTabFocus` command (⌥⌘M). Recommended over per-view state: it is an accessibility-wide mode. |
| DM-D12 | Tab indent unit | `Tab` inserts a literal **`\t`** (one hard tab) for the MVP. Soft-tab / configurable width is out of scope here (word/line-editing spec territory). |

## 3. Architecture

### 3.1 Diff editor (side-by-side + inline, moved-code, revert-block, hidden regions)

**Pure model — `crates/text/src/diff.rs` (new), exported from `crates/text/src/lib.rs`.**

The algorithm consumes two `Snapshot`s (the same immutable view `Document::snapshot()` already hands off-thread). It hashes each line once, runs Myers over the hash vectors, and backtracks to hunks. Everything is `f32`-free, `gpui`-free, and proptestable.

```rust
//! Line-level diff (spec §3.1): Myers over per-line hashes → coalesced hunks,
//! a moved-block post-pass, folded regions, and a revert-to-Transaction builder.

use crate::{Snapshot, Transaction, Origin, TextError};
use std::ops::Range;

/// What happened to a contiguous run of lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineHunkKind {
    /// Lines identical on both sides.
    Equal,
    /// Lines present only in the old document (removed).
    Delete,
    /// Lines present only in the new document (added).
    Insert,
    /// Old lines replaced by new lines (a coalesced Delete+Insert).
    Replace,
}

/// One diff hunk: aligned old/new line-index ranges. For `Insert`, `old` is empty
/// (`start == end` at the splice point); for `Delete`, `new` is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineHunk {
    /// What happened.
    pub kind: LineHunkKind,
    /// Line indices `[start, end)` in the OLD document.
    pub old: Range<usize>,
    /// Line indices `[start, end)` in the NEW document.
    pub new: Range<usize>,
}

/// The full line diff: hunks in document order (their old/new ranges tile both docs).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LineDiff {
    /// Hunks in ascending order; concatenated they cover every line of both docs.
    pub hunks: Vec<LineHunk>,
}

/// A block of lines moved (not added/removed) from `old` to `new`, detected by the
/// moved-code post-pass (DM-D3). Both ranges hold the SAME line content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedBlock {
    /// Line span in the old document.
    pub old: Range<usize>,
    /// Line span in the new document.
    pub new: Range<usize>,
}

impl LineDiff {
    /// Diff `old` → `new` at line granularity (DM-D1). O((old+new) * edit-distance)
    /// via greedy Myers over line hashes; adjacent Delete+Insert coalesce to Replace.
    pub fn compute(old: &Snapshot, new: &Snapshot) -> LineDiff { /* Myers + backtrack */ }

    /// Moved blocks (DM-D3): Delete blocks whose content equals an Insert block
    /// (≥ MIN_MOVE_LINES) are paired and reported here instead of as add/remove.
    pub fn moved_blocks(&self, old: &Snapshot, new: &Snapshot) -> Vec<MovedBlock> { /* … */ }

    /// New-document line ranges to COLLAPSE (DM-D5): `Equal` runs longer than
    /// `2*context + MIN_FOLD`, shrunk by `context` lines on each side.
    pub fn folded_regions(&self, context: usize) -> Vec<Range<usize>> { /* … */ }

    /// A `Transaction` that reverts `hunk` on the MODIFIED buffer (DM-D4): replaces the
    /// new-side line span with the old-side text. Funnels through `Buffer::apply`.
    pub fn revert_hunk(
        hunk: &LineHunk, old: &Snapshot, new: &Snapshot,
    ) -> Result<Transaction, TextError> { /* point_to_byte line bounds → Transaction::edit */ }
}
```

**Render / interaction — `crates/workbench/src/diff/` (new module).**

A `DiffView` (L5 GPUI `Render`) composes two `lini_editor::EditorView`s exactly as `SplitView` composes `Pane`s. It owns the `LineDiff` (recomputed off-thread on modified-side edits, debounced), the `DiffLayout` (DM-D6), and the fold state.

```rust
// crates/workbench/src/diff/view.rs
pub enum DiffLayout { SideBySide, Inline }

pub struct DiffView {
    original: Entity<lini_editor::EditorView>, // read-only (DM-D7)
    modified: Entity<lini_editor::EditorView>, // editable
    diff: LineDiff,
    moved: Vec<MovedBlock>,
    folds: Vec<std::ops::Range<usize>>,
    layout: DiffLayout,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}
```

- **Side-by-side (default):** a `div().flex_row()` with the two editors, mirroring `SplitView::render_node`'s `Axis::Horizontal` arm. The `LineDiff` drives:
  - **Line backgrounds** — added lines green, removed red, moved-block lines a distinct hue. MVP: paint a full-width quad per changed *visible* row through the existing quad path in `element.rs` (new `DiffDecoration` list handed to `EditorElement::new`, gathered per visible row via `projection::ranges_spans_for_row`-style clipping). Enrichment: line-background decorations from the decorations model (core-model-view).
  - **Alignment spacers** — a `Delete` on the left has no right-side counterpart; a `view zone` (widgets-ui) of `hunk.old.len()` blank rows is inserted on the right (and symmetrically) so equal lines stay horizontally aligned. Until view zones land, the panes scroll independently (documented degradation).
- **Inline (DM-D6):** one read-only `EditorView` over a synthesized buffer that interleaves context/removed/added lines with per-line `-`/`+` gutter markers (a `DiffDecoration` per synthesized row). No alignment zones needed.
- **Moved-code (DM-D3):** `moved_blocks` lines render in the moved hue and (with widgets-ui) a connector label "moved from line N".
- **Revert-block (DM-D4):** a gutter affordance (`crates/workbench/src/diff/gutter.rs`) per non-`Equal` hunk on the modified side. Clicking builds `LineDiff::revert_hunk` and applies it via `modified.update(cx, |v, cx| v.document().update(cx, |d, _| d.apply(tx)))` — the standard `Buffer::apply` chokepoint. Re-diff follows the edit.
- **Hidden unchanged regions (DM-D5):** `folded_regions(context)` yields collapsed new-side ranges; each renders as a view-zone "⋯ N unchanged lines" bar (widgets-ui) that expands on click. The MVP without view zones simply passes the folds to the editor as non-rendered rows via a projection filter (documented as a follow-up if the fold enabler is not yet present).

**Opening a diff:** a `diff.open` command (`crates/workbench/src/commands_setup.rs` + keymap) opens the focused file's on-disk vs in-memory version, or two explicitly chosen buffers, mounting a `DiffView` in the focused pane's tab slot.

Files: **Create** `crates/text/src/diff.rs`, `crates/workbench/src/diff/mod.rs`, `crates/workbench/src/diff/view.rs`, `crates/workbench/src/diff/gutter.rs`. **Modify** `crates/text/src/lib.rs` (export `diff::*`), `crates/editor/src/element.rs` (accept a `diff_decorations: Vec<DiffDecoration>` param + a per-visible-row quad loop mirroring `find_spans`), `crates/editor/src/view.rs` (`set_diff_decorations` + plumb into `EditorElement::new`), `crates/workbench/src/lib.rs` (`pub mod diff`), `crates/workbench/src/commands_setup.rs` (`diff.open`).

### 3.2 Editor font zoom in/out/reset

**Pure/state model — `crates/editor/src/zoom.rs` (new).** A `gpui::Global` holding the effective font size (DM-D9), plus pure clamping.

```rust
//! Global editor font zoom (spec §3.2, DM-D9/D10).
use gpui::{App, Global};

/// The base (unzoomed) editor font size in logical pixels — mirrors element::FONT_SIZE_PX.
pub const BASE_FONT_SIZE_PX: f32 = 14.0;
/// One zoom step in logical pixels.
pub const ZOOM_STEP_PX: f32 = 1.0;
/// Clamp bounds so shaping never sees a degenerate size.
pub const ZOOM_MIN_PX: f32 = 6.0;
pub const ZOOM_MAX_PX: f32 = 48.0;

/// App-global effective editor font size, adjusted by zoom in/out/reset.
#[derive(Debug, Clone, Copy)]
pub struct EditorFontSize(pub f32);
impl Global for EditorFontSize {}
impl Default for EditorFontSize {
    fn default() -> Self { Self(BASE_FONT_SIZE_PX) }
}

/// Read the effective font size, defaulting to BASE when the global is unset (headless tests).
pub fn font_size(cx: &App) -> f32 {
    cx.try_global::<EditorFontSize>().map(|f| f.0).unwrap_or(BASE_FONT_SIZE_PX)
}
/// Effective line height for the current zoom (font_size * LINE_HEIGHT_FACTOR).
pub fn line_height(cx: &App) -> f32 { font_size(cx) * crate::element::LINE_HEIGHT_FACTOR }

/// Clamp a proposed font size into the allowed range. Pure; unit-tested.
pub fn clamp_font_size(px: f32) -> f32 { px.clamp(ZOOM_MIN_PX, ZOOM_MAX_PX) }
```

**Render/interaction.** `EditorElement::prepaint` replaces its two hard `FONT_SIZE_PX` uses (the `line_height` at the top and `Pixels::from(FONT_SIZE_PX)` at `shape_line`) with `crate::zoom::font_size(cx)` and its derived line height. The view's scroll math (`current_viewport_bytes`, `ensure_caret_visible`, `apply_scroll_delta`, `on_scroll_wheel`, page motions — all currently call `crate::element::line_height_px()`) reads `crate::zoom::line_height(cx)` instead, so scrolling stays consistent at any zoom. New `ZoomIn`/`ZoomOut`/`ZoomReset` actions in `crates/editor/src/input.rs` (added to `actions!`, `default_keymap`, and `bind_command` as `editor.zoomIn`/`editor.zoomOut`/`editor.zoomReset`), bound to `cmd-=`, `cmd--`, `cmd-0`. Handlers in `EditorView` mutate the global and refresh (DM-D10):

```rust
fn on_zoom_in(&mut self, _: &ZoomIn, window: &mut Window, cx: &mut Context<Self>) {
    let next = crate::zoom::clamp_font_size(crate::zoom::font_size(cx) + crate::zoom::ZOOM_STEP_PX);
    cx.set_global(crate::zoom::EditorFontSize(next));
    window.refresh(); // repaint every editor (global change doesn't notify entities)
}
```

**Config wiring.** `Workbench::reconcile_config` seeds `EditorFontSize` from the resolved `settings.font_size` (`GeneralSettings::font_size: Option<u32>` in `crates/config/src/schema.rs`) at boot and on reload, and `ZoomReset` restores that config value (or `BASE_FONT_SIZE_PX`).

Files: **Create** `crates/editor/src/zoom.rs`. **Modify** `crates/editor/src/lib.rs` (`pub mod zoom`), `crates/editor/src/element.rs` (read `font_size(cx)`; expose `LINE_HEIGHT_FACTOR` to the zoom module), `crates/editor/src/input.rs` (three actions + bindings), `crates/editor/src/view.rs` (three handlers + `on_action` wiring + swap `line_height_px()` for `zoom::line_height(cx)`), `crates/workbench/src/workbench.rs` (seed the global in `reconcile_config`).

### 3.3 Tab-focus (tab-trapping) accessibility mode

**State model — `crates/editor/src/tab_focus.rs` (new).** A `gpui::Global` boolean (DM-D11).

```rust
//! Global tab-focus (tab-trapping) mode (spec §3.3, DM-D11/D12).
use gpui::{App, Global};

/// When `false` (default) Tab is TRAPPED in the editor and inserts a tab (DM-D12).
/// When `true` Tab MOVES FOCUS (accessibility): the editor propagates the key.
#[derive(Debug, Clone, Copy, Default)]
pub struct TabFocusMode(pub bool);
impl Global for TabFocusMode {}

/// Read the mode, defaulting to trapping (false) when unset.
pub fn tab_moves_focus(cx: &App) -> bool {
    cx.try_global::<TabFocusMode>().map(|m| m.0).unwrap_or(false)
}
```

**Interaction.** A new `InsertTab` action in `crates/editor/src/input.rs` (`actions!`, `default_keymap` binding `tab → InsertTab` in the `Editor` context, and `bind_command` id `editor.insertTab`), and a pure builder reusing `insert_text`:

```rust
/// Insert one hard tab at the primary selection (reuses the insert_text chokepoint, DM-D12).
pub fn insert_tab(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    insert_text(buf, sel, "\t")
}
```

The `EditorView` handler reads the global and either propagates (move focus) or edits:

```rust
fn on_insert_tab(&mut self, _: &InsertTab, _window: &mut Window, cx: &mut Context<Self>) {
    if crate::tab_focus::tab_moves_focus(cx) {
        cx.propagate(); // let GPUI's focus traversal handle Tab
        return;
    }
    self.edit_with(crate::input::insert_tab, cx);
}
```

**Toggle command.** `workbench.toggleTabFocus` (⌥⌘M) in `crates/workbench/src/keymap.rs` (a `ToggleTabFocus` action) + `crates/workbench/src/commands_setup.rs` registration; the `Workbench` handler flips `TabFocusMode` via `cx.update_global` and refreshes. Registering it at the workbench keeps the flag reachable regardless of which surface has focus.

Files: **Create** `crates/editor/src/tab_focus.rs`. **Modify** `crates/editor/src/lib.rs` (`pub mod tab_focus`), `crates/editor/src/input.rs` (`InsertTab` + `insert_tab` + bindings), `crates/editor/src/view.rs` (`on_insert_tab` handler + wiring), `crates/workbench/src/keymap.rs` (`ToggleTabFocus` action + binding), `crates/workbench/src/workbench.rs` (`on_toggle_tab_focus` handler + `on_action`), `crates/workbench/src/commands_setup.rs` (register `workbench.toggleTabFocus`).

## 4. Definition of Done

**Diff editor**
- [ ] `LineDiff::compute` proptest: applying the hunks reconstructs `new` from `old`; `Equal` hunks have byte-identical old/new line content; hunks tile both docs with no gaps/overlaps.
- [ ] Adjacent `Delete`+`Insert` coalesce into a single `Replace`.
- [ ] `moved_blocks` detects a block relocated ≥ `MIN_MOVE_LINES` and reports it as moved, not add+remove; symmetric (moving A above B ≡ moving B below A yields one block).
- [ ] `folded_regions(context)` never folds a changed line and keeps `context` lines around every change; a short equal run is not folded.
- [ ] `revert_hunk` builds a `Transaction` that, applied to the modified buffer, makes that hunk `Equal` on re-diff; round-trips through `Buffer::apply`.
- [ ] `DiffView` renders side-by-side (two editors) and inline (one editor) through `VisualTestContext::draw` without panic; changed rows paint a background quad; virtualization holds (`lines_shaped` O(visible)).
- [ ] Clicking a revert affordance mutates only the modified buffer and clears that hunk.
- [ ] Enabler dependencies (decorations, view zones) are referenced, not reimplemented; degradation paths documented.

**Font zoom**
- [ ] `clamp_font_size` proptest: output always in `[ZOOM_MIN_PX, ZOOM_MAX_PX]`; identity inside range.
- [ ] Zoom-in then zoom-out returns to the starting size; reset restores config/base.
- [ ] `EditorElement::prepaint` shapes at `zoom::font_size(cx)`: an element test with the global set to 28.0 shapes larger glyph advances / line height than the default (asserted via `bytes_shaped`/line-height math).
- [ ] Scroll math uses the same zoomed line height (no caret-visibility drift after zoom).

**Tab-focus**
- [ ] Default (mode `false`): `tab` inserts `\t` (dispatch test).
- [ ] Mode `true`: `tab` propagates and does NOT edit the buffer (dispatch test asserts buffer unchanged + focus moves).
- [ ] `workbench.toggleTabFocus` flips the global; the palette lists the command.

## 5. Non-goals / explicitly deferred

- Intra-line (character-level) diff coloring inside a `Replace` hunk (DM-D2) — line-level only for MVP.
- 3-way / merge-conflict diff editor.
- Diffing against a live git index/HEAD (SCM integration) — the diff editor takes two buffers/snapshots; where they come from (disk vs memory, git) is a later SCM feature.
- Soft-tabs, configurable tab width, and auto-indent (DM-D12 ships one hard `\t`) — owned by the word/line-editing gap.
- Per-view (non-global) zoom, and mouse-wheel `cmd`+scroll zoom — global keyboard zoom only.
- Persisting zoom / tab-focus mode across sessions.
- The decorations model, view-zone framework, and word classifier themselves — consumed here, owned by their specs.

## 6. Testing strategy

- **Headless proptests (pure L1, `lini-text`):** `diff.rs` gets the reconstruction, tiling, coalescing, moved-block symmetry, fold-preservation, and revert-round-trip proptests above — no `gpui`, run on any CI runner (mirrors `change.rs`'s proptest style with `#![proptest_config(ProptestConfig::with_cases(1024))]`). `zoom::clamp_font_size` gets a range proptest; `insert_tab` a unit test on the resulting `Transaction`.
- **`VisualTestContext::draw` element/view tests (`lini-editor`, `lini-workbench`):** `DiffView` side-by-side and inline draw-without-panic; a changed-row background quad is emitted (per-visible-row loop exercised like the existing `selection_spans_gathered_for_each_visible_row`); zoom global at a large size shapes taller rows; `tab` dispatch inserts `\t` in trap mode and is a no-op in move-focus mode (using `cx.bind_keys(default_keymap())` + `simulate_keystrokes("tab")` like the existing `enter_inserts_newline_via_dispatch`).
- **Probe/gate tests:** reuse `lini_editor::lines_shaped` / `bytes_shaped` probes to assert the diff editor and any zoom level keep O(visible) shaping (a large-font huge doc must shape the same bounded row count as a small one). Revert-block asserts the edit went through `Buffer::apply` (version bump).
- **Command coverage:** `commands_setup` tests assert `diff.open` and `workbench.toggleTabFocus` appear in the registry and dispatch table (matching the existing `every_registered_command_has_a_dispatch_entry`).

## 7. Risks & mitigations

- **Enabler coupling (diff editor blocked on decorations + view zones).** Mitigation: DM-D8 fallback to the existing per-visible-row quad path lets the line-level diff ship *before* those enablers; alignment spacers and collapse bars are additive. The plan orders the pure algorithm and the quad-path render first, decorations/zones later.
- **Two-side alignment without view zones is confusing (rows drift).** Mitigation: ship side-by-side with independent scroll + clear line backgrounds first; gate the "aligned scroll" DoD item on the view-zone enabler and document the interim behavior.
- **Global font/tab state doesn't repaint editors.** Mitigation: DM-D10 `window.refresh()` after any global mutation; a draw test asserts the shaped size changed after a zoom action.
- **Myers cost on very large / very different files.** Mitigation: line hashing keeps the graph over lines (not bytes); a size cap (fall back to a coarse "whole file replaced" hunk past `MAX_DIFF_LINES`) mirrors the syntax `should_highlight` degradation, keeping the UI thread responsive; the diff runs off-thread on the `Snapshot`.
- **Revert-block races a concurrent edit.** Mitigation: `revert_hunk` builds against the snapshot the diff was computed from; `Buffer::apply` validates ranges and is atomic (a stale range errors and is logged, never panics), and the debounced re-diff reconciles.
- **`cmd-=`/`cmd--`/`cmd-0` collide with existing bindings.** Mitigation: these are unused in the current keymap (verified against `default_keymap` and `splits_keymap`); add them data-driven so the user keymap can override.
