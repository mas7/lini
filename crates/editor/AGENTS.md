# `lini-editor` — Charter (AGENTS.md)

## Purpose

The GPU editor surface (L4): a custom GPUI `Element` that renders one `text::Buffer` (held as
`Document`) with strict viewport virtualization, cursor + multi-range selection, keyboard editing
through the single `Buffer::apply` chokepoint, and keyboard + scroll-wheel scrolling. It owns the
pure `projection` layout math (visible range, byte↔logical position, selection-per-row clipping,
scroll-into-view) and the thin GPUI element/view/input glue. It does NOT own syntax highlighting
(Phase 3), files/explorer/tabs (Phase 4), commands/keymap data (Phase 5), mouse selection, or IME
(Phase 2.5).

## Public API contract

- `Document` (wraps `text::Buffer`; `apply(Transaction) -> Result<ChangeSet, TextError>`,
  `snapshot() -> Snapshot`, `selection()`, `version()`) — the durable State, held by the view as
  `Entity<Document>`.
- `EditorView` (`impl Render`) and `EditorView::new(Entity<Document>, &mut Window, &mut Context)`.
- `projection` (pure, no gpui): `Viewport`, `VisibleRows`, `visible_rows`, `row_top`, `caret_cell`,
  `selection_spans_for_row`, `scroll_into_view` — framework-free, proptested.
- The `actions!` set and the Phase-2 keymap are internal; only the view is mounted by the binary.
  `EditorElement` is internal (constructed by the view), mirroring Zed (`id() -> None`, durable
  state in the entity).

## Allowed dependencies

- `lini-core` (L0 — `Point`, latency value types)
- `lini-text` (L1 — `Buffer`, `Snapshot`, `Transaction`, `ChangeSet`, `Selection`, `motion`,
  `TextSlice`, `TextError`)
- `gpui`, `gpui_platform` (the GPU framework; pinned at the workspace rev)
- dev: `proptest`, `criterion`
- (`syntax`/`commands` are NOT dependencies yet — added when those crates exist.)

## Invariants

- Virtualization: `prepaint` shapes ONLY the visible rows; work per frame is O(visible rows +
  selection ranges), independent of file size (the 120 Hz gate's algorithmic guarantee).
- The State/View seam: ALL layout math lives in the pure `projection` module (plain `f32` logical
  pixels, no gpui import); the element converts `f32` ↔ `gpui::Pixels` at the boundary.
- All edits flow through `Document::apply` → `Buffer::apply`; the view never mutates the rope.
- Per-line/per-range reads use the zero-copy `Snapshot::line`/`byte_slice` (`TextSlice`).

## Patterns

Custom `Element` (`request_layout → prepaint → paint`, write-then-measure). View holds
`Entity<Document>` + `ScrollState` + `FocusHandle`; `cx.observe(&document, …) → cx.notify()`.
Keyboard via `actions!` + `on_key_down`; key → `text::Transaction` via `text::motion` + `Selection`.

## Anti-patterns

- Do NOT abstract GPUI behind a god-wrapper — the seam is core/projection, not a GPUI facade
  (spec D5; research §6). Accept `Window`/`App`/`Element`/`ShapedLine` directly in the element.
- Do NOT shape lines outside the visible range, or per-`div()`-per-line — one custom `Element`.
- Do NOT put `gpui` types in `projection` — it stays pure, deterministic, headlessly proptestable.
- Do NOT mutate the rope outside `Document::apply`.

## How to extend

New motions/actions extend `input.rs`'s `actions!` + keymap; new layout math extends `projection`
with a proptest first. Syntax runs/colors arrive with `syntax` (Phase 3).

## Tests

`projection` is the gate: unit + proptests, fully headless, ≥90% coverage. GPU glue
(`element`/`view`/`input`/scroll) is covered by `gpui::test` headless smoke tests + the deterministic
lines-shaped gate; `paint` draw calls (pixel output) are not held to the line-coverage bar — a
documented exception, since pixel colors are not headlessly assertable (spec §11).
