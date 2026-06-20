# `lini-text` — Charter (AGENTS.md)

## Purpose

The pure, headless editor data core: rope buffer, transactions/ChangeSet, anchors, multi-range
selection, undo history, the single unit-conversion site, and grapheme/line motion. No GPUI, no I/O.

## Public API contract

`Buffer` (with `apply`, `undo`/`redo`, `snapshot`, the byte/char/utf16/`Point` conversions, and the
grapheme/line motion primitives: `next_grapheme_boundary`, `prev_grapheme_boundary`,
`line_start`, `line_end`, `clip_to_grapheme`), `Snapshot`, `ChangeSet`, `Transaction`/`Origin`,
`Selection`/`SelectionRange`, `TextSlice`, and `TextError`. Undo/redo `History` is internal (driven via `Buffer`);
anchoring is offset-based, remapped through `ChangeSet` (no separate `Anchor` type yet). Internals
(rope wrapping, section encoding) stay private. The `Section` encoding is crate-private;
`ChangeSet` exposes only safe constructors (`replace`, `compose`, `invert`, `apply`/`apply_into`, `map_pos`).

`line`/`byte_slice` return a zero-copy `TextSlice<'_>` (`chunks()`/`Display`/`len_bytes`) on both
`Buffer` and `Snapshot`; `text()` still returns an owned `String`. `ropey::RopeSlice` is not
exposed in the public API — it is wrapped inside `TextSlice`.

`Snapshot::chunk_at_byte(byte) -> (&str, usize)` (chunk + its start byte; total/clamping) — the
zero-copy accessor for `syntax`'s parser callback (spec §5, §11). Concatenating chunks from 0
reconstructs the text without materializing a whole-document `String`.

The six conversions live on **both** `Buffer` and `Snapshot` (an off-thread snapshot can read *and* convert).

`TextError` carries `LengthMismatch`, `MismatchedChangeSets`, `InvertLengthMismatch`, `NotCharBoundary`, and `InvalidRange` (the change-set algebra and edit chokepoint fail loud and recoverable).

`ChangeSet::replace` is fallible (`-> Result<_, TextError>`); it returns `InvalidRange` when the range is malformed. `Transaction::edit` propagates this as `-> Result<_, TextError>`. `ChangeSet::compose` is fallible (`-> Result<_, TextError>`); it returns `MismatchedChangeSets` when `self.new_len() != other.old_len()`. `ChangeSet::invert` is fallible (`-> Result<_, TextError>`); it returns `InvertLengthMismatch` when `old`'s byte length doesn't match the change's declared old length. `ChangeSet::apply` is `-> Result<Rope, TextError>` (clones the rope and delegates to `apply_into`); `ChangeSet::apply_into(&mut Rope) -> Result<(), TextError>` mutates the rope in place. Both return `NotCharBoundary` when a Keep/Remove boundary falls mid-multibyte.

## Allowed dependencies

- `lini-core` (L0 — position vocabulary)
- `ropey` (rope buffer), `unicode-segmentation` (grapheme boundaries), `thiserror` (error enum)
- dev: `proptest`, `criterion`

## Invariants

- All rope mutation flows through one private mutator (`set_rope_via` → `apply_into`); `apply`, `undo`, and `redo` all use it (the single edit chokepoint).
- `Buffer::apply` is atomic — it applies into a rope clone and computes the inverse before committing, so a validation error leaves the buffer (rope, selection, version, history) untouched.
- All unit conversions live in one private module (`rope_ops`) over `&Rope`; `Buffer` and `Snapshot` both delegate — exactly one implementation. Units never leak elsewhere.
- The six conversions are total — out-of-range inputs clamp to the nearest valid boundary (`point_to_byte` clamps `row` to a real line and `col` to that line's byte length); they never panic.
- Never split a CRLF pair (ropey guarantees this; pinned by tests) (`crlf_never_split_by_edits` proptest).
- `ChangeSet::replace` rejects malformed ranges (`start>end` or `end>old_len`); char-boundary validation happens at apply time.
- `ChangeSet` sections are always well-formed (no empty or adjacent same-kind sections; at most one `Insert` per old offset), maintained by `replace`/`compose` and asserted by `is_well_formed` (crate-private).
- `compose` errors (`MismatchedChangeSets`) on misaligned change-sets in all builds — never silently drops a section.
- `invert` slices only the removed runs out of the old rope via `byte_slice` (never materializes the whole document) and errors (`InvertLengthMismatch`) on a length mismatch in all builds — replaces the former debug-only assert.
- `apply`/`apply_into` mutate incrementally (O(edit), ropey `insert`/`remove` under one byte cursor) and validate every Keep/Remove boundary with `is_char_boundary` (`NotCharBoundary` on a mid-multibyte boundary, in all builds).
- Selection mapping is position-biased: the lower offset uses `Bias::Left`, the higher uses `Bias::Right`, a collapsed caret uses `Bias::Right` (typing advances the caret).

## Patterns

Functional core: edits are `ChangeSet`s; positions/selection remap through them; undo is inverted,
coalesced change-sets. Cheap `Snapshot` clones for off-thread reads.

## Anti-patterns

- Do NOT mutate the rope outside `apply`.
- Do NOT materialize the whole rope to apply an edit — mutate the clone in place.
- Do NOT add unit-conversion logic outside `rope_ops` (the single conversion site).
- Do NOT depend on GPUI or any higher layer.

## How to extend

New decoration/marker kinds as RangeSets over the buffer; see `docs/workflows/add-a-decoration-kind.md`.

## Tests

proptest is the gate (rope vs oracle, ChangeSet laws, undo/redo, selection mapping, motion,
conversions). Unit tests beside each module. Coverage ≥90%.
Keystone proptest suites (apply-equivalence, compose, invert, caret, redo) run at 1024 cases.
A deterministic scaling gate (`apply_into_is_o_edit_independent_of_size`) proves `apply` is O(edit);
the `apply_into_1mb` criterion bench tracks wall-time against the 8.33 ms budget.
