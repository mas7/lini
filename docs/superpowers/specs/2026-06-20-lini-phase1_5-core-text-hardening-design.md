# Lini Phase 1.5 — Core & Governance Hardening Design

**Date:** 2026-06-20 · **Umbrella:** `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md`
**Predecessors:** Phase 1 (`crates/core` + `crates/text`, PR #4 `2d9de85`); review
`docs/superpowers/reviews/2026-06-20-phase1-core-text-review.md`.
**Status:** approved design — ready for implementation plan.

## 1. Summary

A focused hardening phase, modeled on Phase 0.5, that remediates the confirmed defects from the
Phase 1 review **before** the Phase 2 GPUI shell is built. It makes the edit hot path incremental
(the keystone fix), gives the change-set algebra a loud, recoverable failure contract, fixes the
caret-advance bug, makes the conversion site total and `Snapshot`-accessible, closes the remaining
correctness/test gaps, lands deterministic perf instrumentation for the 8.33 ms budget, and closes
the governance-engine enforcement holes that let non-compliant code merge through a green gate.

It produces no new user-facing feature; it produces a `crates/text` that is correct under ill-formed
input, O(edit) per keystroke, and measurable — the foundation Phase 2's "120 Hz on a large file"
gate depends on.

## 2. Context & motivation

The Phase 1 review (7 adversarial dimensions, each finding independently refuted; build gate verified
green) found the governance scaffold and the `ChangeSet` happy-path algebra to be genuinely strong,
but surfaced two confirmed criticals and seven confirmed highs. The decisive one — `ChangeSet::apply`
materializing and rebuilding the entire rope on every edit (O(n)/keystroke) — makes Phase 2's own
120 Hz gate unreachable, and the caret/`Snapshot`/conversion defects surface the instant a GPU shell
renders a cursor and wires IME. The chosen sequencing is therefore **harden first** (this phase), then
brainstorm Phase 2 on the result.

## 3. Settled decisions

- **D1 — Sequencing.** Phase 1.5 lands before any Phase 2 GPU code (mirrors Phase 0.5 → Phase 1).
- **D2 — Failure contract (hybrid).** The change-set *algebra* fails loud and recoverable
  (`Result<_, TextError>`); the *conversion site* is total (clamps/saturates). Rationale: a change-set
  mismatch is silent document corruption and must never be swallowed; a position from UI/IME/search is
  inherently fuzzy and snapping to a boundary is conventional editor behavior on a very hot path.
- **D3 — Incremental `apply` = Approach A** (clone-then-mutate, single left-to-right byte cursor over
  ropey `insert`/`remove`). The materializing implementation is retained as a `#[cfg(test)]` oracle.
  The single-splice fast path (Approach B) is deferred until profiling justifies it.
- **D4 — Scope = comprehensive + latency harness.** All confirmed criticals/highs, all confirmed
  mediums, the test-gap closures, AND the perf-instrumentation harness.
- **D5 — `core` stays pure.** Latency instrumentation in `core` is *value types + aggregation only*
  (deterministic, clock injected); wall-clock sampling lives in the criterion/xtask perf harness now
  and the GPUI frame loop in Phase 2.

## 4. Scope

**In:** `crates/text` correctness + incrementality + tests; `crates/core` latency value types;
`xtask` governance fixes (layering adjacency, target/rename dep resolution, hook, drift check) and a
`perf` harness; charter + doc reconciliation.

**Out (deferred, with explicit notes where a doc currently implies otherwise):** `Anchor` as a
distinct type (remains offset-based, already documented); GPUI/rendering/frametime *sampling* (Phase
2); the change-set single-splice fast path (Approach B); any new crate.

## 5. `crates/text` changes

### 5.1 Incremental `apply` — C1 (keystone)

Replace whole-document materialization with in-place mutation of a cheaply-cloned rope.

```rust
// New: mutate the (already O(1)-cloned) rope in place. Validates char boundaries (see 5.2).
pub fn apply_into(&self, rope: &mut Rope) -> Result<(), TextError>;

// Public apply keeps its shape but becomes fallible; clones then delegates.
pub fn apply(&self, rope: &Rope) -> Result<Rope, TextError> {
    let mut out = rope.clone();        // ropey structure-shared clone, O(1)
    self.apply_into(&mut out)?;
    Ok(out)
}
```

Algorithm (single byte cursor into the *evolving* rope):

- `Keep(n)`  → `cursor += n`.
- `Insert(t)` → `let c = rope.byte_to_char(cursor); rope.insert(c, t); cursor += t.len();`
- `Remove(n)` → `let a = rope.byte_to_char(cursor); let b = rope.byte_to_char(cursor + n);
  rope.remove(a..b);` (cursor unchanged — removed span is gone).

Complexity **O(Σ edit bytes + sections·log n)**; no full copy. `Buffer::apply`
(`buffer.rs`) becomes `let mut new = self.rope.clone(); tx.changes.apply_into(&mut new)?; self.rope = new;`
(or applies into a clone so a validation error leaves the buffer untouched — atomicity preserved).

The pre-existing materializing apply is kept **only** under `#[cfg(test)]` as `apply_materialized`,
the oracle for the equivalence proptest in §10.

### 5.2 Fallible algebra + char-boundary guard — C2, H3

`TextError` gains variants (using `thiserror`, the library-error discipline):

```rust
pub enum TextError {
    LengthMismatch { expected: usize, got: usize },     // existing
    MismatchedChangeSets { left_new: usize, right_old: usize },  // C2: compose
    InvertLengthMismatch { rope: usize, change_old: usize },     // C2: invert
    NotCharBoundary { offset: usize },                  // H3
    InvalidRange { start: usize, end: usize, old_len: usize },   // replace bounds
}
```

- `compose(self, other) -> Result<ChangeSet, TextError>` — returns `MismatchedChangeSets` instead of
  the `debug_assert!`; never silently drops sections.
- `invert(&self, old: &Rope) -> Result<ChangeSet, TextError>` — returns `InvertLengthMismatch`; slices
  **only the removed runs** via `old.byte_slice(pos..pos+n).chunks().collect()` (perf A2), never the
  whole document.
- `replace(old_len, range, text) -> Result<ChangeSet, TextError>` — validates
  `range.start <= range.end <= old_len`, else `InvalidRange`. (Char-boundary alignment is checked at
  apply time, where the rope is available, not at construction.)
- `apply_into` validates each cumulative `Keep`/`Remove` boundary with `rope.is_char_boundary`, else
  `NotCharBoundary` — in **all** builds.

Ripple: `history.rs` coalescing (`inverse.compose(prev.inverse)`, `prev.forward.compose(forward)`) and
`Buffer::apply`'s `invert` call propagate the `Result`. History invariants are maintained on
well-formed input (the change-sets always line up), so the `?` paths are unreachable in practice but
make corruption impossible rather than silent.

### 5.3 Total conversion site — H2

The six conversions clamp inputs before delegating to ropey, becoming total functions (no panics):

- `byte_to_char` / `byte_to_utf16` / `byte_to_point`: clamp byte arg to `[0, len_bytes]`.
- `char_to_byte`: clamp char arg to `[0, len_chars]`. `utf16_to_byte`: clamp to `[0, len_utf16]`.
- `point_to_byte`: clamp `row` to `[0, len_lines-1]`, then clamp `col` to the **byte length of that
  line** so the result never points past the line. Returns a valid in-document byte offset for any
  input.

Proptest: inputs beyond `len` produce the clamped boundary value and never panic.

### 5.4 Caret bias — H1

`SelectionRange::map` adopts CM6-style, position-based bias:

```rust
fn map(&self, c: &ChangeSet) -> Self {
    let (lo_bias, hi_bias) = (Bias::Left, Bias::Right);
    if self.head == self.anchor {                 // collapsed caret → follows inserted text
        let p = c.map_pos(self.head, Bias::Right);
        Self { anchor: p, head: p }
    } else if self.head > self.anchor {           // forward: head (higher) grows with text
        Self { anchor: c.map_pos(self.anchor, lo_bias), head: c.map_pos(self.head, hi_bias) }
    } else {                                       // reverse
        Self { anchor: c.map_pos(self.anchor, hi_bias), head: c.map_pos(self.head, lo_bias) }
    }
}
```

Rule: the lower offset uses `Left`, the higher uses `Right`, a collapsed caret uses `Right`. Proptests
assert (a) typing N bytes at a caret advances it exactly N; (b) typing at a forward selection's head
includes the inserted text; (c) the `Bias::Left` `map_pos` branch is asserted directly (closes T2).

### 5.5 `Snapshot` conversions — H4

Factor the six conversions and the read accessors into one private module (e.g. `text::rope_ops`)
operating on `&Rope` / `&RopeSlice`. `Buffer` and `Snapshot` both delegate to it. The
single-conversion-site invariant is preserved by construction (exactly one implementation); both types
expose the identical surface, so an off-thread `Snapshot` can read **and** convert. The text charter's
"Public API contract" is updated to list the conversions on both types.

### 5.6 Chokepoint-respecting undo/redo — medium A4

`undo()`/`redo()` currently assign `self.rope` from an inverse change directly. Route them through the
same private mutator `apply_into` uses (e.g. `self.set_rope_via(change)`), so the invariant "all rope
mutation flows through one path" holds literally, not just morally. Behavior unchanged; the inverse
change-set is already correct.

### 5.7 CRLF invariant test — medium A5

Add the test the charter already claims exists: deleting only the `\n` of a `\r\n` (and adjacent edit
cases) must not strip the pair incorrectly, and ropey must never expose a split CRLF across a leaf
boundary. Pin with a proptest over random CRLF-laden documents + edits.

### 5.8 Zero-copy windowed reads — medium A6

Read accessors stop allocating a `String` per call. Introduce a thin borrowed wrapper that keeps ropey
private:

```rust
pub struct TextSlice<'a>(/* RopeSlice<'a> */);   // exposes chunks() -> impl Iterator<&str>, Display, len_bytes
pub fn byte_slice(&self, range: Range<usize>) -> TextSlice<'_>;
pub fn line(&self, row: usize) -> TextSlice<'_>;
```

`text()` may keep returning `String` (whole-document convenience), but per-line/per-range reads — the
ones Phase 2 calls every frame to shape visible lines — are zero-copy. Same surface on `Snapshot`.

### 5.9 `clip_to_grapheme` — medium (spec A3)

Implement the missing fifth motion primitive listed in the Phase 1 design §4.3: snap an arbitrary byte
offset to the nearest grapheme-cluster boundary (left). Unit + proptest against the
`unicode-segmentation` oracle, consistent with the existing grapheme-motion tests.

### 5.10 `Section` encapsulation — medium K3

Stop re-exporting `Section` from `lib.rs` (it is an internal encoding per the charter). `ChangeSet`
exposes only safe constructors (`replace`, and a validated builder if needed) and an internal
`is_well_formed()` invariant (Insert-precedes-co-located-Remove; at most one Insert per old offset)
asserted by the checked constructors and by a proptest. If pattern-matching by other crates is ever
needed, expose a read-only view type later — not now (YAGNI).

## 6. Perf instrumentation — latency/frametime harness (D4, D5)

- **`core::latency` (pure):** value types only — a `DurationNanos` newtype and a `LatencyHistogram`
  (fixed log-bucketed; `record(DurationNanos)`, `percentile(f64)`, `merge`). Deterministic, no clock.
  Resolves the umbrella's "core latency module" without breaking `core`'s purity rule (the clock is
  injected by callers; tests feed fixed durations).
- **`crates/text/benches/edits.rs`:** add `apply_into_1mb` — insert a single char into a pre-loaded
  ~1 MB buffer (the case the old bench hid). Criterion tracks wall-time against the 8.33 ms budget for
  humans/CI.
- **Deterministic scaling gate (the real CI assertion):** a `#[cfg(any(test, feature = "perf-probe"))]`
  thread-local "bytes moved" counter incremented inside `apply_into` (by inserted + removed bytes per
  section — never by `Keep` spans). A test applies the *same* one-char edit to buffers of size N and
  100·N and asserts the counter is **identical** (independent of N), proving O(edit) and that no
  full-document copy occurs. Deterministic — no wall-clock in the gate. The counter compiles out of
  release builds.
- **`cargo xtask perf`:** runs the criterion benches and prints a budget report; optionally diffs a
  committed baseline (informational, not a hard gate).

## 7. Governance hardening (`xtask`)

- **H5 — per-crate adjacency.** Replace the coarse numeric `LAYERS` rule with an explicit allow-list
  mirroring the AGENTS.md arrows, e.g.

  ```rust
  const CRATE_DEPS: &[(&str, &[&str])] = &[
      ("text", &["core"]), ("fs", &["core"]), ("config", &["core"]),
      ("syntax", &["core", "text"]), ("search", &["core", "fs"]), ("commands", &["core", "config"]),
      ("extension", &["core", "config", "commands"]),
      ("editor", &["core", "text", "syntax", "commands"]),   // + external `gpui`, allowed
      ("workbench", &["core", "text", "fs", "config", "search", "commands", "editor", "extension"]),
      ("lini", &["workbench", "editor", "config"]),
  ];
  ```

  Any internal dep not in the source crate's allowed set is a violation. The numeric `layer_of` check
  is kept as a redundant sanity assertion. Tests: `editor→fs` and `search→text` are flagged.
  (The exact arrow set is reconciled against AGENTS.md §layering during implementation; the table above
  is the design intent, AGENTS.md is the source of truth.)
- **H6 — complete dep extraction.** Recurse `[target.'cfg(...)'.{dependencies,dev-dependencies,
  build-dependencies}]` tables, and resolve each dep by its **package name** (`package = "lini-…"` when
  present, else the table key) before the `lini-` prefix test. Fixtures for both the target-table and
  the rename evasion.
- **H7 + G4 — hook.** Canonicalize with `realpath` and compare against `realpath(crates)`
  (case-correct on the case-insensitive macOS FS), and **add `Bash` to the matched tools** so shell
  redirection into a charterless crate is gated. Add a `Crates/`-variant test mirroring the existing
  `cratesX` test.
- **G5 — drift check.** Tighten the doc↔Cargo drift check so short crate names can't satisfy it via a
  bare substring match.

## 8. Doc & charter reconciliation

Required by the Prime Directive (charters/docs must match reality):

- `crates/text/AGENTS.md`: fallible `compose`/`invert`/`replace`/`apply`; new `TextError` variants;
  `Snapshot` conversions; `TextSlice`; `Section` no longer public; `clip_to_grapheme`.
- `crates/core/AGENTS.md`: add the pure `latency` value types to Purpose/Public API; this is the one
  place core's "latency instrumentation" lands (pure types only).
- Umbrella spec §5.8/§10 + `docs/book/src/architecture.md`: latency instrumentation is delivered in
  Phase 1.5 as pure `core` types + a perf harness (was ambiguously attributed to Phase 1/Phase 2).
- `README.md`: "Status: Phase 0" → current (Phases 0/0.5/1 shipped; 1.5 in progress).
- Umbrella spec: remove the internal self-contradiction over whether preflight's dep-drift check is
  implemented (it is).
- `AGENTS.md`: drop the stale index comment "No crates exist yet (Phase 0)" (two crates exist) and the
  "(vacuous until Phase 1 crates land)" coverage aside (Phase 1 landed); the Phase-1 design's `Anchor`
  mention gets a "deferred — offset-based" annotation so spec and charter agree.

## 9. Public API delta (`crates/text`)

| Item | Before | After |
|---|---|---|
| `ChangeSet::apply` | `(&Rope) -> Rope` | `(&Rope) -> Result<Rope, TextError>` |
| `ChangeSet::apply_into` | — | `(&mut Rope) -> Result<(), TextError>` (new) |
| `ChangeSet::compose` | `(self, ChangeSet) -> ChangeSet` | `-> Result<ChangeSet, TextError>` |
| `ChangeSet::invert` | `(&Rope) -> ChangeSet` | `-> Result<ChangeSet, TextError>` |
| `ChangeSet::replace` | `-> ChangeSet` | `-> Result<ChangeSet, TextError>` |
| `Section` | re-exported | crate-private |
| six conversions | `Buffer` only, may panic | `Buffer` **and** `Snapshot`, total (clamped) |
| `byte_slice` / `line` | `-> String` | `-> TextSlice<'_>` (zero-copy), on both types |
| `motion::clip_to_grapheme` | missing | implemented |
| `TextError` | `LengthMismatch` | + `MismatchedChangeSets`, `InvertLengthMismatch`, `NotCharBoundary`, `InvalidRange` |

`Buffer::apply` already returns `Result<ChangeSet, TextError>` — unchanged in shape.

## 10. Testing strategy

- **Equivalence:** proptest `apply_into` (incremental) == `apply_materialized` (oracle) over random
  documents + multi-region change-sets, **including mid-multibyte and CRLF**; raise the keystone suites
  to **1024 cases** (a `proptest_config`/`PROPTEST_CASES`), closing T3.
- **Loud failure:** proptest that mismatched `compose`/`invert` inputs and mid-char `apply` boundaries
  return the right `TextError` (never a silent `Ok` or panic) — closes C2/H3.
- **Caret:** the three assertions in §5.4 (closes H1/T2).
- **Conversions:** total-function proptest over out-of-range inputs (closes H2).
- **Undo/redo:** proptest the full round-trip and `redo`, incl. multibyte (closes T4); assert the
  chokepoint path (§5.6).
- **Selection:** proptest multi-range mapping + merge-after-map invariants (closes T5).
- **CRLF:** §5.7. **`clip_to_grapheme`:** oracle proptest (§5.9).
- **Perf:** the deterministic scaling gate (§6) + the criterion bench.
- **Governance:** unit tests for per-crate adjacency violations, target-table + rename evasions, and
  the `Crates/`/Bash hook cases.
- Coverage stays ≥90 % on `core`/`text`; `cargo doc` stays warning-free (`missing_docs`).

## 11. Gate / definition of done

1. The §6 scaling test proves `apply` is O(edit), and the 1 MB criterion bench is reported under the
   8.33 ms budget.
2. Every confirmed review finding (C1, C2, H1–H7, the listed mediums, T2–T5) has a guarding test that
   fails before the fix and passes after.
3. `cargo xtask preflight` rejects the per-crate, target-table, and rename layering evasions, and the
   hook blocks the `Crates/` and Bash cases.
4. Charters + docs reconciled; no doc claims an unshipped capability and no shipped capability is
   undocumented.
5. `cargo xtask check` green; CI superset (coverage, book, commit-lint) green.

## 12. Risks & mitigations

- **`Result` ripple churn.** Making the algebra fallible touches `history.rs`, `buffer.rs`, and tests.
  → The `?` paths are unreachable on well-formed input; mechanical and well-bounded. TDD per change-set
  op keeps it contained.
- **Scaling gate flakiness.** A wall-clock budget on shared CI is flaky. → The *gate* is the
  deterministic bytes-touched scaling assertion; wall-time is criterion-tracked but not a hard pass/fail.
- **ropey char-index conversions in `apply_into`.** `byte_to_char` per section adds log n; negligible vs
  the eliminated O(n) copy, and correct for multibyte. Pinned by the equivalence proptest.
- **Over-scoping.** Comprehensive + harness is a large phase. → It is still strictly remediation of
  verified findings + the two approved choices; no new features. Plan decomposes it into small,
  independently-testable tasks.

## 13. Deferred (explicitly)

`Anchor` as a type (offset-based remains); the single-splice `apply` fast path (Approach B); frametime
*sampling* and the dev frame-time HUD (Phase 2); any GPUI/rendering code; new crates.
