# Lini Phase 1 — `core` + `text` Design

**Date:** 2026-06-20
**Status:** Approved (design forks settled interactively); awaiting plan execution.
**Prerequisite:** Phase 0.5 (governance hardening) merged — provides the hardened `new-crate`, the
layering dep-graph guard, the staged `[workspace.dependencies]` (`ropey`, `unicode-segmentation`,
`thiserror`, `proptest`, `criterion`), and the ≥90% coverage gate that activates with these crates.
**Umbrella:** [`2026-06-20-lini-core-ide-design.md`](./2026-06-20-lini-core-ide-design.md) §4.

## 1. Summary

Phase 1 builds the **pure, headless editor heart**: the `core` crate (shared position vocabulary)
and the `text` crate (rope buffer, transactions, anchors, selection, undo, conversions, motion). No
GPUI, no I/O — everything is unit/property-testable without a GPU. This is the most-depended-on code
in Lini, so it is designed once, correctly, with proptest as the gate.

## 2. Settled design forks

| Fork | Decision |
|---|---|
| Edit representation | **CodeMirror 6-style section-based `ChangeSet`** (`map_pos` · `compose` · `invert`). |
| Undo policy | **Time + origin coalescing** (consecutive same-origin edits within a window = one step). |
| Selection | **Multi-range from day 1** (ordered, non-overlapping ranges). |
| `text` scope | Data core **+ grapheme/line motion primitives** (unicode-correct). Word motion + search deferred. |

## 3. `core` (L0) — position vocabulary

Tiny in Phase 1: the shared types that `text` (and later `search`/`syntax`) use, with **no rope and
no GPUI**.

```rust
// core::position
/// A row/column position. `col` is a BYTE offset within the line (tree-sitter–compatible).
pub struct Point { pub row: usize, pub col: usize }

/// Tie-break direction for anchors and grapheme/boundary queries.
pub enum Bias { Left, Right }

// Newtypes used at API boundaries to keep units explicit (deref to usize internally):
pub struct ByteOffset(pub usize);
pub struct CharOffset(pub usize);
pub struct Utf16Offset(pub usize);
```

Geometry, IDs, and latency instrumentation are **deferred to Phase 2** (nothing headless needs them).

## 4. `text` (L1) — the editor data core

**Dependencies:** `core`, `ropey`, `unicode-segmentation`, `thiserror` (all from
`[workspace.dependencies]`).

### 4.1 Public types

```rust
pub struct Buffer { rope: Rope, selection: Selection, history: History, version: u64 }
pub struct Snapshot { rope: Rope, version: u64 }            // cheap O(1) clone; read + convert only

pub struct ChangeSet { /* CM6 sections: alternating retained / replaced runs */ }
pub struct Transaction { changes: ChangeSet, selection: Option<Selection>, origin: Origin, add_to_history: bool }
pub enum Origin { Type, Paste, Command, Extension, Undo, Redo }

pub struct Anchor { offset: usize, bias: Bias }            // survives edits by mapping through ChangeSets
pub struct SelectionRange { anchor: usize, head: usize }
pub struct Selection { ranges: Vec<SelectionRange>, primary: usize }  // sorted, non-overlapping invariant
pub struct History { /* undo/redo stacks; time+origin coalescing, windows are named consts */ }

#[derive(thiserror::Error)]
pub enum TextError { /* OffsetOutOfBounds, InvalidRange, ... */ }
```

### 4.2 `ChangeSet` (the keystone)

A `ChangeSet` is a sequence of sections describing a document change. Operations:
- `apply(&Rope) -> Rope` (or applied in-place by `Buffer`).
- `map_pos(pos: usize, bias: Bias) -> usize` — remap any position; positions inside a replaced run
  collapse to the run edge per bias.
- `compose(self, other) -> ChangeSet` — fold two sequential changes into one.
- `invert(&Rope) -> ChangeSet` — the inverse change (for undo).
Built via a `ChangeBuilder` (retain/insert/delete) or `ChangeSet::replace(range, text)` helpers.

### 4.3 `Buffer` API (the single edit chokepoint + single conversion site)

- `apply(&mut self, tx: Transaction) -> Result<ChangeSet, TextError>` — validates, applies, maps the
  selection (or sets `tx.selection`), records undo (coalesced), bumps version, **returns the applied
  `ChangeSet`** so external owners (decorations, later) remap their own anchors.
- `snapshot(&self) -> Snapshot`; `undo(&mut self) -> Option<Transaction>`; `redo(...)`.
- **Unit conversions live here only** (`Buffer`/`Snapshot` methods backed by ropey):
  `byte_to_char`, `char_to_byte`, `byte_to_utf16`, `utf16_to_byte`, `byte_to_point`, `point_to_byte`.
  The Constitution's "units never leak" rule; enforced by `text`'s charter.
- Motion primitives (grapheme-correct via `unicode-segmentation` over rope chunks):
  `next_grapheme_boundary`, `prev_grapheme_boundary`, `line_start`, `line_end`, `clip_to_grapheme`.

### 4.4 Data flow

- **Apply:** validate → apply sections to rope → map/replace selection → coalesce into history (if
  `add_to_history`, by origin within a time window) → bump version → return `ChangeSet`.
- **Undo/redo:** pop the coalesced group → return a `Transaction` (`origin = Undo/Redo`,
  `add_to_history = false`); `apply` runs it and moves the entry to the opposite stack.
- **Snapshot/threading seam:** `snapshot()` is an O(1) rope clone; a background thread reads/converts
  it while the buffer keeps editing. Phase 1 proves the seam with a thread smoke test (no GPUI).

## 5. Testing (proptest is the gate; ≥90% coverage on `core` + `text`; all deterministic/seeded)

- **Buffer vs oracle:** random edit sequences match a naïve `String`; line counts/content match; CRLF
  never split.
- **ChangeSet laws:** `apply(A);apply(B) == apply(compose(A,B))`; `apply(c);apply(invert(c))` restores
  rope + selection; `map_pos` round-trips under bias.
- **History:** random edits → full undo restores content + selection; redo restores; coalescing groups
  typing and splits on origin/time.
- **Selection:** multi-range stays sorted/non-overlapping/in-bounds after arbitrary edits.
- **Motion:** grapheme boundaries on emoji/ZWJ/combining/CRLF match a `unicode-segmentation` oracle;
  idempotent at bounds; `line_start/end` correct on CRLF and the last line.
- **Conversions:** `byte↔char↔utf16↔Point` round-trip on random unicode (incl. astral planes for UTF-16).

## 6. Build sub-steps (each via the playbooks, TDD, ends green under the Phase-0.5 gates)

1. `cargo xtask new-crate core` → author `crates/core/AGENTS.md` (charter first) → `core::position`.
2. `cargo xtask new-crate text` → author `crates/text/AGENTS.md` → wire `[dependencies]` (core, ropey,
   unicode-segmentation, thiserror) matching the charter (the layering guard checks this).
3. `Buffer` over ropey (construct/read/len/line).
4. `ChangeSet` (sections, apply, map_pos, compose, invert) + proptest.
5. `Transaction` + `Buffer::apply` (edit + selection map + return changeset).
6. `Selection` (multi-range invariants + mapping) + proptest.
7. `History` (undo/redo + time+origin coalescing) + proptest.
8. Conversions (the single site) + round-trip proptest.
9. Grapheme/line motion (unicode-segmentation) + proptest vs oracle.
10. `Snapshot` + off-thread smoke test.
11. **Gate:** `cargo xtask check` + `cargo xtask coverage` (now ≥90% on core+text) + `preflight` (layering
    guard validates `text → core`) all green; charters in sync with Cargo.toml.

## 7. Risks

- **CM6 ChangeSet `map_pos`/`compose`/`invert` correctness** is subtle → proptest the algebraic laws
  before building anything on top.
- **Grapheme boundaries over a rope** (not a flat `&str`) → extract a bounded chunk around the offset
  for `unicode-segmentation`; proptest against a flat-string oracle.
- **Anchor bias at deletion edges** → explicit bias tests; document the collapse rule.
- **Coverage gate activates here** → expect to write thorough proptest suites to clear ≥90%.

## 8. Open items for the plan

- Exact `ChangeSet` section encoding (e.g. `Vec<Section{ len: usize, insert: Option<String> }>` vs
  CM6's flat `Vec<i32>` + separate inserted text) — recommend a typed `Vec<Section>` for readability.
- `History` coalescing window value (a named const in `text` or `core::constants`).
- Whether `Anchor`/offsets are `usize` byte offsets throughout (recommended) with `Point` only at
  conversion boundaries.
