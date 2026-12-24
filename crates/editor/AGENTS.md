# `lini-editor` — Charter (AGENTS.md)

## Purpose

The GPU editor surface (L4): a custom GPUI `Element` that renders one `text::Buffer` (held as
`Document`) with strict viewport virtualization, cursor + multi-range selection, keyboard editing
through the single `Buffer::apply` chokepoint, and keyboard + scroll-wheel scrolling. It owns the
pure `projection` layout math (visible range, byte↔logical position, selection-per-row clipping,
scroll-into-view) and the thin GPUI element/view/input glue. It also owns the syntax **scheduling +
shaping seam** (Phase 3, shipped): `EditorSyntax` lives here (the engine is in `lini-syntax`);
the view interpolates the tree on edit, spawns `reparse` off-thread via the gpui background executor,
and shapes each visible row into multi-run `gpui::TextRun`s colored via `theme.style(run.style)`.
It does NOT own files/explorer/tabs (Phase 4), commands/keymap data (Phase 5), mouse selection, or
IME (Phase 2.5).

## Public API contract

- `Document` (wraps `text::Buffer`) — **disk-agnostic**: carries file identity and a dirty baseline
  but never reads/writes disk; actual I/O and line-ending handling live in the workbench buffer-store
  (Phase 4 Task 10).
  - `Document::empty()` / `Document::from_str(&str)` — scratch constructors (no path, not dirty).
  - `Document::from_file(path: PathBuf, text: &str) -> Self` — file-backed constructor: path set,
    `saved_version` = initial `version()` so a freshly-loaded file is not dirty.
  - `apply(Transaction) -> Result<ChangeSet, TextError>` — the single edit chokepoint.
  - `snapshot() -> Snapshot` — cheap O(1) immutable clone for off-thread reads.
  - `selection() -> &Selection` / `set_selection(Selection)` — read/write ephemeral cursor state.
  - `version() -> u64` — monotonic edit counter (never decreases; undo/redo also increment it).
  - `undo() -> bool` / `redo() -> bool` — history navigation.
  - `path() -> Option<&Path>` — the file identity (`None` for scratch buffers).
  - `saved_version() -> u64` — the `version()` at last open/save.
  - `is_dirty() -> bool` — `version() != saved_version`; version-based, not content-hash-based.
    After an edit+undo the document remains dirty because the counter is monotonic.
  - `mark_saved(version: u64)` — called by the workbench after writing a snapshot to disk.
  - `pub(crate) buffer_ref() -> &Buffer` — crate-internal rope access.
- `EditorView` (`impl Render`) and `EditorView::new(Entity<Document>, &mut Window, &mut Context)`;
  `ScrollState` (ephemeral scroll offset, `top_lines: f32`).
- `projection` (pure, no gpui): `Viewport`, `VisibleRows`, `visible_rows`, `row_top`, `caret_cell`,
  `selection_spans_for_row`, `scroll_into_view` — framework-free, proptested.
- `default_keymap() -> Vec<KeyBinding>` — the hardcoded Phase-2 keymap; call in `main.rs` and tests.
- `clamp_scroll(proposed: f32, line_count: usize, rows_in_view: f32) -> f32` — pure scroll helper.
- The `actions!` set and `EditorElement` are internal; only the view is mounted by the binary.
  `EditorElement` is internal (constructed by the view), mirroring Zed (`id() -> None`, durable
  state in the entity).
- `lines_shaped()` / `lines_shaped_reset()` are exposed ONLY under `#[cfg(any(test, feature =
  "perf-probe"))]` — the deterministic virtualization gate's read/reset hooks; not a release surface.
  and `bytes_shaped()` / `bytes_shaped_reset()` — the per-frame shaped-byte work probe (R2); same
  `cfg`-gating.
- `editor::diag::error(context: &str, err: &dyn std::fmt::Display)` — non-fatal diagnostic sink
  (E1, Phase 5.1). In production: `eprintln!("[lini] {context}: {err}")`. In tests: pushes to a
  thread-local buffer drained by `editor::diag::taken_logs()`. Library crates (`config`, `fs`, …)
  do NOT call this — they return typed warnings/errors to their callers; only `workbench` (and the
  thin binary for binary-edge observations) call through this facade.

## Allowed dependencies

The layering law (AGENTS.md Constitution + `xtask CRATE_DEPS`) permits `editor` to depend on
`core`, `text`, `syntax`, and `commands`. Phase 2 uses only `core` + `text`; `syntax` (highlighting)
arrives in Phase 3, `commands` in Phase 5.

Currently used:
- `lini-core` (L0 — `Point`, latency value types)
- `lini-text` (L1 — `Buffer`, `Snapshot`, `Transaction`, `ChangeSet`, `Selection`, `motion`,
  `TextSlice`, `TextError`)
- `lini-syntax` (L2 — `Syntax`, `reparse`, `highlight`, `HighlightMap`, `TokenCache`, `TokenRun`,
  `LanguageId`, `SyntaxError`, `input_edit_from_change`; the editor renders themed, syntax-highlighted
  text — D6)
- `lini-config` (L1 — `Theme`, `default_dark_theme`; the editor renders themed, syntax-highlighted
  text — D6)
- `tree-sitter` (external; pinned at the workspace rev — the `syntax` public API surfaces tree-sitter
  types (`Query`/`Tree`/`InputEdit`), so the editor names them directly)
- `gpui`, `gpui_platform` (the GPU framework; pinned at the workspace rev)
- dev: `proptest`, `criterion`

Permitted but not yet added:
- `lini-commands` (L3 — arrives Phase 5)

## Invariants

- Virtualization: `prepaint` shapes ONLY the visible rows; work per frame is O(visible rows +
  selection ranges), independent of file size (the 120 Hz gate's algorithmic guarantee).
- Degraded shaping (R1, master spec §5.4): a visible line longer than `MAX_SHAPED_BYTES`
  (= `syntax::MAX_LINE_BYTES`, 32 KiB) is shaped only to a char-boundary-snapped prefix;
  caret/selection columns clamp to that prefix via `x_for_index` (no panic).
- The State/View seam: ALL layout math lives in the pure `projection` module (plain `f32` logical
  pixels, no gpui import); the element converts `f32` ↔ `gpui::Pixels` at the boundary.
- All edits flow through `Document::apply` → `Buffer::apply`; the view never mutates the rope.
- Per-line/per-range reads use the zero-copy `Snapshot::line`/`byte_slice` (`TextSlice`).
- Building requires full Xcode (Metal shader compilers) or the `gpui_platform/runtime_shaders`
  feature (`--features gpui_platform/runtime_shaders` at the binary), which compiles shaders at
  runtime and removes the Xcode/Metal-Toolchain build-time requirement.
- gpui is pinned at rev `f99df1a155673598965d35b73528557cedcfe6f2` (validated for build + launch);
  bump only as a reviewed refactor referencing Zed's migration notes.

## Patterns

Custom `Element` (`request_layout → prepaint → paint`, write-then-measure). View holds
`Entity<Document>` + `ScrollState` + `FocusHandle`; `cx.observe(&document, …) → cx.notify()`.
Keyboard via `actions!` + `on_key_down`; key → `text::Transaction` via `text::motion` + `Selection`.
The caret quad is painted at `row_top` × the shaped line's byte-column→x; the caret cell
comes from `projection::caret_cell` (maps selection head byte → `Point { row, col }`), and the
pixel x comes from `shaped_line.x_for_index(col)` (via `ShapedLine`'s `Deref` to `Arc<LineLayout>`).
The caret is suppressed (no draw, no panic) when the caret row is outside `[visible.start, visible.end)`.
Selection highlights are per-row quads from `projection::selection_spans_for_row`, painted behind
text for EVERY range of the multi-range selection. Buffer-byte span endpoints are converted to
row-relative byte columns via `saturating_sub(line_start)` before being passed to `x_for_index`;
off-screen rows and collapsed selections (anchor == head → no span) draw nothing.

### Real gpui `Element` API at rev `f99df1a1` (task 5 — recorded for tasks 8/9)

The pinned `Element` trait has TWO required methods the research brief/plan omitted — implement both:

```rust
fn id(&self) -> Option<gpui::ElementId>;                               // -> None (state in entity)
fn source_location(&self) -> Option<&'static std::panic::Location<'static>>;  // -> None (no macro site)
```

All three lifecycle methods carry `inspector_id: Option<&InspectorElementId>` AFTER the
`id: Option<&GlobalElementId>` param (the plan's NOTE anticipated this — it IS present on this rev):

```rust
fn request_layout(&mut self, id: Option<&GlobalElementId>, inspector_id: Option<&InspectorElementId>,
                  window: &mut Window, cx: &mut App) -> (LayoutId, Self::RequestLayoutState);
fn prepaint(&mut self, id, inspector_id, bounds: Bounds<Pixels>,
            request: &mut Self::RequestLayoutState, window: &mut Window, cx: &mut App) -> Self::PrepaintState;
fn paint(&mut self, id, inspector_id, bounds: Bounds<Pixels>, request: &mut Self::RequestLayoutState,
         prepaint: &mut Self::PrepaintState, window: &mut Window, cx: &mut App);
```

Layout / shaping / paint (exact arities on this rev):

```rust
window.request_layout(style: Style, children: impl IntoIterator<Item = LayoutId>, cx: &mut App) -> LayoutId
window.text_system().shape_line(text: SharedString, font_size: Pixels, runs: &[TextRun],
                                force_width: Option<Pixels>) -> ShapedLine            // NOT a Result; panics on '\n'
ShapedLine::paint(origin: Point<Pixels>, line_height: Pixels, align: TextAlign,
                  align_width: Option<Pixels>, window: &mut Window, cx: &mut App) -> gpui::Result<()>  // = anyhow::Result
ShapedLine::x_for_index(byte: usize) -> Pixels   // via Deref to LineLayout — tasks 8/9 caret/selection x
ShapedLine::width() -> Pixels
```

Deltas / gotchas the implementer must honor:

- An auto-sized `Style::default()` element collapses to **zero** at the layout root — set
  `Style { size: gpui::Size::full(), .. }` in `request_layout` so `bounds` has real height (else
  `visible_rows` is empty and nothing shapes). Found via the headless draw test.
- `Snapshot::line(row)` INCLUDES the row's trailing line break; `shape_line` `debug_assert!`s no
  newline — strip a trailing `\n`/`\r\n`/`\r` before shaping (`strip_line_break` in `element.rs`).
- `anyhow` is NOT re-exported at the `gpui` crate root (only `gpui::Result` + hidden
  `gpui::private::anyhow`); `log_paint_error` takes `&impl std::fmt::Display` so the crate needs no
  direct `anyhow` dep. `paint`'s `Err` is logged, never `unwrap`ped (a dropped frame line > a crash).

### Syntax scheduling + shaping seam (Phase 3 — shipped)

`EditorSyntax` is the editor-side holder: a `Syntax` (per-buffer tree-sitter state from
`lini-syntax`) + a compiled `Arc<Query>` + a `HighlightMap` built from the `config::Theme` +
`Option<Rc<TokenCache>>` (last successful highlight result) + a generation `AtomicUsize`.

**Off-thread parse lifecycle:**

1. On edit: the view calls `Syntax::edit(&InputEdit)` to interpolate the tree, bumps the generation,
   then spawns a reparse:
   ```rust
   cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
       let tree = cx.background_executor().spawn(fut).await;
       this.update(cx, |view, cx| view.install_if_current(tree, gen, cx))
   })
   ```
2. `install_if_current(tree, gen, cx)` discards the result if a newer generation has been started
   (supersession check); otherwise writes the tree into `EditorSyntax` and calls `cx.notify()`.
3. `invalidate()` (clear the tree + bump the generation, so the next parse is a full reparse) runs on
   undo/redo, which produce no `ChangeSet` to interpolate the old tree with. `degrade()` (clear the
   tree AND the token cache → renders plain) runs only when `should_highlight` returns `false` (file
   too large or a pathological line), at the spawn chokepoint.
4. Scrolling re-highlights the newly-visible region from the EXISTING tree (`rehighlight` at the
   `apply_scroll_delta` chokepoint — O(visible), no background parse), so scrolling keeps colors
   instead of falling back to plain until the next edit.

**Multi-run prepaint shaping:** `prepaint` shapes each visible row by producing one `gpui::TextRun`
per `TokenRun` (styled with `theme.style(run.style).color`). The INT-1 fast path: a row whose
entire visible span falls in one token run uses a `Cow::Borrowed` string slice rather than a
heap-allocated `String`. When no tree is available, `prepaint` falls back to one uniform foreground
run — rendering never blocks on the parser.

### Headless element-draw harness (the gate test)

`gpui` exposes `VisualTestContext::draw<E: Element>(origin: Point<Pixels>, space: impl
Into<Size<AvailableSpace>>, f: impl FnOnce(&mut Window, &mut App) -> E) -> (RequestLayoutState,
PrepaintState)` — it runs the REAL `request_layout → prepaint → paint`. Get a `&mut
VisualTestContext` from `TestAppContext::add_window_view(|_w,_cx| gpui::Empty)`. So the element is
driven directly headlessly — no `test_support::draw_once` seam was needed (the plan's fallback).

### Scrolling (task 10 — complete)

Scroll state lives in `EditorView::scroll: ScrollState { top_lines: f32 }`. The current rows-in-view
travels from `EditorElement::prepaint` to `EditorView` via a shared `Rc<Cell<f32>>` (`viewport_rows`):
`prepaint` writes `height / line_height` each frame; the view reads it for clamping and page motions.

`input::clamp_scroll(proposed, line_count, rows_in_view) -> f32` is a pure, unit-tested function that
caps the offset at `max(0, line_count − rows_in_view)`. All scroll mutations go through
`EditorView::apply_scroll_delta(delta_lines, line_count, cx)`, which calls `clamp_scroll`.

`on_scroll_wheel` converts the GPUI `ScrollWheelEvent` via `ev.delta.pixel_delta(line_height)`, takes
the y component, negates and divides by `line_height` to get fractional lines (negative y = scroll
down = increase `top_lines`), then calls `apply_scroll_delta`.

`on_page_up` / `on_page_down` read `viewport_rows`, scroll by ±one viewport height, then call
`move_selection` to move the caret by the same page delta (caret follows the scroll).

`ensure_caret_visible` is called at the end of every `move_selection` and `edit_with`: it reads the
selection head, builds a `Viewport` from the current state, calls `projection::scroll_into_view`, and
notifies only if the offset actually changed. This guarantees the caret is always in view after any
cursor motion or edit, without an extra `cx.notify()` on unchanged state.

`element::line_height_px() -> f32` (`pub(crate)`) is the single source of truth shared between
`element.rs` and `view.rs` — no duplication of `FONT_SIZE_PX * LINE_HEIGHT_FACTOR`.

## Anti-patterns

- Do NOT abstract GPUI behind a god-wrapper — the seam is core/projection, not a GPUI facade
  (spec D5; research §6). Accept `Window`/`App`/`Element`/`ShapedLine` directly in the element.
- Do NOT shape lines outside the visible range, or per-`div()`-per-line — one custom `Element`.
- Do NOT put `gpui` types in `projection` — it stays pure, deterministic, headlessly proptestable.
- Do NOT mutate the rope outside `Document::apply`.

## Keyboard input (task 7 — complete)

`input.rs` owns:

- The `actions!` set: **21 actions** — `MoveLeft/Right/Up/Down`, `WordLeft/Right` (dormant
  placeholders; move one grapheme for now, Phase-2.5 word-boundary logic pending), `LineStart/End`,
  `DocStart/End`, `SelectLeft/Right/Up/Down`, `Backspace`, `DeleteForward`, `InsertNewline`,
  `Undo`, `Redo`, `PageUp`, `PageDown`. (`PageUp`/`PageDown` were added in the scrolling task;
  the original count of 19 did not include them.)
- `default_keymap() -> Vec<KeyBinding>` — the hardcoded Phase-2 keymap; called in `main.rs` and
  in tests via `cx.bind_keys(default_keymap())`.
- Pure translation functions (`insert_text`, `backspace`, `delete_forward`, `move_left`,
  `move_right`, `select_left`, `select_right`, `move_vertical`, `line_start`, `line_end`,
  `doc_start`, `doc_end`, `clamp_scroll`) — all take `&Buffer` + `&Selection`, return `Transaction`
  or `Selection`; fully headless unit-testable.
  `move_vertical(buf, sel, delta: isize, extend)` honors the FULL magnitude of `delta` (so page
  motions work), clamps the target column to the line's CONTENT end (before any trailing `\n`),
  then snaps to a grapheme boundary.  Goal-column memory is deferred to a later phase.

`EditorView` wires these via two helper methods, with `MoveUp`/`MoveDown` (↑/↓) and
`SelectUp`/`SelectDown` (shift+↑/↓) using `move_vertical` for true row-by-row motion:

- `edit_with(build, cx)` — builds and applies a `Transaction` through `Document::apply`; atomic
  (a rejected edit leaves the buffer untouched, no panic).
- `move_selection(compute, cx)` — computes a new `Selection` and calls `Document::set_selection`
  (no history entry).

`on_key_down` handles printable characters (when `key_char` is `Some` and no ctrl/platform/alt
modifier is held) by calling `insert_text` through `edit_with`.

`Document` gains `undo()`, `redo()`, `set_selection()`, and `pub(crate) buffer_ref()`.

## How to extend

New motions/actions extend `input.rs`'s `actions!` + keymap; new layout math extends `projection`
with a proptest first. Syntax runs/colors arrive with `syntax` (Phase 3).

## Features

| Feature | Purpose |
|---|---|
| `perf-probe` | Exposes `lines_shaped()` / `lines_shaped_reset()` for the O(visible) virtualization gate (task 5), and `bytes_shaped()` / `bytes_shaped_reset()` (work-counting gate, R2). Off in release; on in tests automatically. |
| `dev-hud` | Activates the frame-time HUD overlay (`hud::hud`), the `hud_label` formatter, and the `frame_hist: LatencyHistogram` field in `EditorView`. Never compiled in normal builds. The clock read (`std::time::Instant`) lives in the view (`render`), keeping `core::latency` pure (spec D5). |

## Tests

`projection` is the gate: unit + proptests, fully headless, ≥90% coverage. GPU glue
(`element`/`view`/`input`/scroll) is covered by `gpui::test` headless smoke tests + the deterministic
lines-shaped gate; `paint` draw calls (pixel output) are not held to the line-coverage bar — a
documented exception, since pixel colors are not headlessly assertable (spec §11).

### Perf instrumentation (task 11)

- **`hud::tests::hud_label_reports_percentiles`** / **`hud_label_empty_histogram_formats_zero`** —
  unit tests for the pure formatting path (always compiled; no GPU needed).
- **Criterion bench `benches/frametime.rs`** — drives `projection::visible_rows` + `selection_spans_for_row` over a ~1 MB / 20 000-line buffer, and applies a 1 000-char typing burst via `Buffer::apply`. Reports per-iteration wall-clock cost. **Informational, not a hard CI gate**: wall-clock measurements are flaky on shared runners.
- **`prepaint_shapes_only_visible_rows`** (task 5, `--features perf-probe`) — the **hard, deterministic CI assertion**: lines shaped is bounded by `≤16` regardless of document size (O(visible) virtualization). Re-confirmed in task 11 over the same 20 k-line bench buffer; re-confirmed again with the multi-run syntax path active (task 14). The 120 Hz figure is *measured* (bench + manual ProMotion run), not unit-gated.
