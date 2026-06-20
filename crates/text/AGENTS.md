# `lini-text` — Charter (AGENTS.md)

## Purpose

The pure, headless editor data core: rope buffer, transactions/ChangeSet, anchors, multi-range
selection, undo history, the single unit-conversion site, and grapheme/line motion. No GPUI, no I/O.

## Public API contract

`Buffer`, `Snapshot`, `ChangeSet`/`Section`, `Transaction`/`Origin`, `Anchor`, `SelectionRange`/
`Selection`, `History`, `TextError`, the byte/char/utf16/Point conversions, and the grapheme/line
motion primitives. Internals (rope wrapping, section encoding) stay private.

## Allowed dependencies

- `lini-core` (L0 — position vocabulary)
- `ropey` (rope buffer), `unicode-segmentation` (grapheme boundaries), `thiserror` (error enum)
- dev: `proptest`, `criterion`

## Invariants

- All buffer mutation goes through `Buffer::apply(Transaction)` (the single edit chokepoint).
- All unit conversions live in `buffer.rs` (the single conversion site); units never leak elsewhere.
- Never split a CRLF pair (ropey guarantees this; pinned by tests).

## Patterns

Functional core: edits are `ChangeSet`s; positions/selection remap through them; undo is inverted,
coalesced change-sets. Cheap `Snapshot` clones for off-thread reads.

## Anti-patterns

- Do NOT mutate the rope outside `apply`.
- Do NOT add unit-conversion logic outside the single conversion site.
- Do NOT depend on GPUI or any higher layer.

## How to extend

New decoration/marker kinds as RangeSets over the buffer; see `docs/workflows/add-a-decoration-kind.md`.

## Tests

proptest is the gate (rope vs oracle, ChangeSet laws, undo/redo, selection mapping, motion,
conversions). Unit tests beside each module. Coverage ≥90%.
