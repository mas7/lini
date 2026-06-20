# Lini Phase 1.5 — Core & Governance Hardening Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Remediate the confirmed Phase 1 review findings — make the edit hot path incremental and the change-set algebra fail loud, fix the caret/conversion/Snapshot defects, close the governance enforcement holes, and land deterministic perf instrumentation — before the Phase 2 GPUI shell.

**Architecture:** Pure functional editor core (`crates/text`) over a ropey rope; CM6-style ChangeSet; single edit chokepoint (`Buffer::apply`); single conversion site shared by `Buffer`+`Snapshot`; governance enforced by `cargo xtask preflight` + a create-first hook.

**Tech Stack:** Rust 2021, ropey, unicode-segmentation, thiserror, proptest (the gate, 1024 cases on keystone suites), criterion; xtask governance engine.

---

## File Structure

| File | Tasks that touch it | Create / Modify |
|---|---|---|
| `crates/text/src/lib.rs` | 1 (new `TextError` variants), 12 (`TextSlice` re-export), 14 (drop `Section` re-export) | Modify |
| `crates/text/src/change.rs` | 2 (`replace`), 3 (`compose`), 4 (`invert`), 5 (`apply`/`apply_into`/oracle/counter), 14 (`is_well_formed`, checked ctor) | Modify |
| `crates/text/src/buffer.rs` | 5/6 (`apply` wiring), 7 (clamped conversions), 9 (delegate to `rope_ops`), 10 (chokepoint undo/redo), 12 (`TextSlice` reads) | Modify |
| `crates/text/src/selection.rs` | 8 (caret bias `map`), 15 (multi-range mapping proptest) | Modify |
| `crates/text/src/transaction.rs` | 2 (propagate `replace` `Result`) | Modify |
| `crates/text/src/history.rs` | 3/4 (propagate `compose`/`invert` `Result`) | Modify |
| `crates/text/src/rope_ops.rs` | 9 (new shared conversion module), 12 (`TextSlice` lives here) | **Create** |
| `crates/text/src/motion.rs` | 13 (`clip_to_grapheme`) | Modify |
| `crates/text/benches/edits.rs` | 17 (`apply_into_1mb`) | Modify |
| `crates/text/Cargo.toml` | 5/17 (`perf-probe` feature) | Modify |
| `crates/text/AGENTS.md` | 1–14 (Public API / Invariants / Anti-patterns, same commit per task) | Modify |
| `crates/core/src/lib.rs` | 16 (`pub mod latency`) | Modify |
| `crates/core/src/latency.rs` | 16 (`DurationNanos`, `LatencyHistogram`) | **Create** |
| `crates/core/AGENTS.md` | 16 (Purpose / Public API, same commit) | Modify |
| `xtask/src/preflight.rs` | 18 (adjacency), 19 (dep extraction), 21 (drift) | Modify |
| `xtask/src/main.rs` | 17 (`perf` subcommand) | Modify |
| `xtask/src/perf.rs` | 17 (new perf harness driver) | **Create** |
| `.claude/hooks/create-first.sh` | 20 (realpath + Bash tool) | Modify |
| `xtask/tests/hook.rs` | 20 (`Crates/` + Bash cases) | Modify |
| `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md` | 22 (§5.8/§10, dep-drift self-contradiction) | Modify |
| `docs/book/src/architecture.md` | 22 (latency lands in 1.5) | Modify |
| `README.md` | 22 (status) | Modify |
| `AGENTS.md` (root) | 22 (stale index comment, vacuous-coverage aside, `Anchor` annotation) | Modify |

---

## Task 1 — `TextError` variants

**Files:** `crates/text/src/lib.rs`, `crates/text/AGENTS.md`.
Adds the four new error variants (spec §5.2) used verbatim by tasks 2–7. Keeps `LengthMismatch`.

### Steps

- [ ] **1.1 Write the failing test.** Append to `crates/text/src/lib.rs` (after the `mod motion;` line, line 31):

```rust
#[cfg(test)]
mod error_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::TextError;

    #[test]
    fn variants_render_human_messages() {
        let cases = [
            (
                TextError::MismatchedChangeSets { left_new: 3, right_old: 5 },
                "compose",
            ),
            (
                TextError::InvertLengthMismatch { rope: 4, change_old: 7 },
                "invert",
            ),
            (TextError::NotCharBoundary { offset: 2 }, "char boundary"),
            (
                TextError::InvalidRange { start: 5, end: 2, old_len: 9 },
                "range",
            ),
        ];
        for (err, needle) in cases {
            assert!(
                err.to_string().contains(needle),
                "`{err:?}` message {:?} lacks {needle:?}",
                err.to_string()
            );
        }
    }
}
```

- [ ] **1.2 Run, expect FAIL (does not compile — variants do not exist).**

```
cargo test -p lini-text variants_render_human_messages
```

Expected: `error[E0599]: no variant or associated item named `MismatchedChangeSets` found for enum `TextError``.

- [ ] **1.3 Implement.** Replace the `TextError` enum body in `crates/text/src/lib.rs` (lines 4–15) with:

```rust
/// Errors from the text core.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TextError {
    /// A change-set's old length does not match the buffer's byte length.
    #[error("change spans {got} bytes but the buffer is {expected}")]
    LengthMismatch {
        /// The buffer's actual byte length.
        expected: usize,
        /// The change-set's declared old length.
        got: usize,
    },
    /// `compose(a, b)` requires `a.new_len() == b.old_len()`; otherwise composition would
    /// silently drop or duplicate sections, corrupting the document. Returned instead of the
    /// old `debug_assert!` so the invariant holds in release builds too.
    #[error("compose: left.new_len ({left_new}) != right.old_len ({right_old})")]
    MismatchedChangeSets {
        /// The new-document length the left change produces.
        left_new: usize,
        /// The old-document length the right change expects.
        right_old: usize,
    },
    /// `invert` requires the supplied `old` rope to match the change-set's declared old length,
    /// since it slices removed runs out of that rope to reconstruct the inverse.
    #[error("invert: old rope is {rope} bytes but the change spans {change_old}")]
    InvertLengthMismatch {
        /// The supplied old rope's byte length.
        rope: usize,
        /// The change-set's declared old length.
        change_old: usize,
    },
    /// An edit boundary fell mid-multibyte. Snapping is the caller's job (it has the document);
    /// the chokepoint refuses to corrupt UTF-8 rather than panic deep inside ropey.
    #[error("edit boundary at byte {offset} is not on a char boundary")]
    NotCharBoundary {
        /// The offending byte offset.
        offset: usize,
    },
    /// A replacement range was malformed (`start > end`, or `end` past the document).
    #[error("invalid range {start}..{end} over a {old_len}-byte document")]
    InvalidRange {
        /// Range start (bytes).
        start: usize,
        /// Range end (bytes).
        end: usize,
        /// The document's byte length.
        old_len: usize,
    },
}
```

- [ ] **1.4 Run, expect PASS.**

```
cargo test -p lini-text variants_render_human_messages
```

Expected: `test error_tests::variants_render_human_messages ... ok`.

- [ ] **1.5 Update charter.** In `crates/text/AGENTS.md` "Public API contract" paragraph (lines 11–14), append to the `TextError` clause:

> `TextError` carries `LengthMismatch`, `MismatchedChangeSets`, `InvertLengthMismatch`, `NotCharBoundary`, and `InvalidRange` (the change-set algebra and edit chokepoint fail loud and recoverable).

- [ ] **1.6 Commit.**

```
git add crates/text/src/lib.rs crates/text/AGENTS.md
git commit -m "$(cat <<'EOF'
fix(text): add fail-loud TextError variants for change-set algebra

Adds MismatchedChangeSets, InvertLengthMismatch, NotCharBoundary, and
InvalidRange (review C2/H3, spec §5.2) so the change-set algebra and edit
chokepoint can return recoverable errors instead of debug-only asserts or
panics. Charter Public API updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 2 — `ChangeSet::replace` → `Result<ChangeSet, TextError>`

**Files:** `crates/text/src/change.rs`, `crates/text/src/transaction.rs`, `crates/text/AGENTS.md`.
Validates `start <= end <= old_len` (spec §5.2), updating every call site (`transaction.rs`, tests). Char-boundary alignment is checked at apply time (task 5), not here.

Current signature (`change.rs:26`): `pub fn replace(old_len: usize, range: std::ops::Range<usize>, text: &str) -> Self`.
Call sites: `transaction.rs:39` (`ChangeSet::replace(old_len, range, text)`) and the `change.rs`/`selection.rs`/`buffer.rs` tests.

### Steps

- [ ] **2.1 Write the failing test.** Add inside `change.rs`'s `mod tests` (before the closing brace, after line 366):

```rust
#[test]
fn replace_rejects_malformed_range() {
    // end past the document
    assert_eq!(
        ChangeSet::replace(5, 0..6, "x"),
        Err(TextError::InvalidRange { start: 0, end: 6, old_len: 5 })
    );
    // start after end
    assert_eq!(
        ChangeSet::replace(5, 3..1, "x"),
        Err(TextError::InvalidRange { start: 3, end: 1, old_len: 5 })
    );
}

#[test]
fn replace_accepts_valid_range() {
    assert!(ChangeSet::replace(11, 6..11, "there").is_ok());
}
```

- [ ] **2.2 Run, expect FAIL.**

```
cargo test -p lini-text replace_rejects_malformed_range
```

Expected: compile error — `replace` returns `ChangeSet`, not `Result`, so `assert_eq!(..., Err(..))` is a type mismatch (`expected `ChangeSet`, found `Result`).

- [ ] **2.3 Implement.** Add `use crate::TextError;` to the top of `change.rs` (under `use ropey::Rope;`, line 5). Replace `replace` (lines 25–41) with:

```rust
    /// Build a change that replaces `old[range]` with `text` over a document of `old_len` bytes.
    ///
    /// Validates `range.start <= range.end <= old_len`; char-boundary alignment is checked later,
    /// at apply time, where the rope is available (see [`ChangeSet::apply_into`]).
    pub fn replace(
        old_len: usize,
        range: std::ops::Range<usize>,
        text: &str,
    ) -> Result<Self, TextError> {
        if range.start > range.end || range.end > old_len {
            return Err(TextError::InvalidRange {
                start: range.start,
                end: range.end,
                old_len,
            });
        }
        let mut sections = Vec::new();
        if range.start > 0 {
            sections.push(Section::Keep(range.start));
        }
        if !text.is_empty() {
            sections.push(Section::Insert(text.to_string()));
        }
        if range.end > range.start {
            sections.push(Section::Remove(range.end - range.start));
        }
        if range.end < old_len {
            sections.push(Section::Keep(old_len - range.end));
        }
        Ok(Self { sections })
    }
```

- [ ] **2.4 Update the production call site.** In `transaction.rs::edit` (lines 37–44), `replace` is now fallible but `Transaction::edit` is infallible-by-contract (callers pass `Buffer::len_bytes()`-derived ranges). Keep the panic-free discipline by returning the `InvalidRange` error to the caller. Change `edit` to:

```rust
    /// A user edit that replaces `range` with `text` over a document of `old_len` bytes.
    ///
    /// Returns [`TextError::InvalidRange`] if `range` is malformed; callers that build a range
    /// from a live buffer's byte length never hit this, but the type keeps the boundary honest.
    pub fn edit(
        old_len: usize,
        range: std::ops::Range<usize>,
        text: &str,
        origin: Origin,
    ) -> Result<Self, crate::TextError> {
        Ok(Self {
            changes: ChangeSet::replace(old_len, range, text)?,
            selection: None,
            origin,
            add_to_history: true,
        })
    }
```

Add `use crate::ChangeSet;` already present (line 3 imports `ChangeSet`); no extra import needed.

- [ ] **2.5 Update test call sites.** Every `Transaction::edit(...)` / `ChangeSet::replace(...)` in tests now yields a `Result`; append `?`-free `.unwrap()` (tests permit it via the module's `#![allow(clippy::unwrap_used)]`). Update in `change.rs` tests (lines 279, 284, 289, 298, 305→323, 326, etc.), `buffer.rs` tests (243, 255, 263–266, 281–283, 296, 311, 335, 366), and `selection.rs` tests (115). Mechanical: `ChangeSet::replace(a, b, c)` → `ChangeSet::replace(a, b, c).unwrap()`; `Transaction::edit(a, b, c, d)` → `Transaction::edit(a, b, c, d).unwrap()`. The bench (`benches/edits.rs:16`) becomes `b.apply(Transaction::edit(len, len..len, "x", Origin::Type).expect("valid edit"))` — but the bench is updated wholesale in task 17, so for now wrap with `.expect("bench edit is valid")` to keep it compiling (it is lint-gated, not `#[cfg(test)]`).

- [ ] **2.6 Run, expect PASS.**

```
cargo test -p lini-text
```

Expected: `replace_rejects_malformed_range ... ok`, `replace_accepts_valid_range ... ok`, and all previously-passing tests still `ok`.

- [ ] **2.7 Update charter.** In `crates/text/AGENTS.md` "Public API contract", note `ChangeSet::replace` is fallible (`-> Result<_, TextError>`, `InvalidRange`). Add to "Invariants": "`ChangeSet::replace` rejects malformed ranges (`start>end` or `end>old_len`); char-boundary validation happens at apply time."

- [ ] **2.8 Commit.**

```
git commit -am "$(cat <<'EOF'
fix(text): make ChangeSet::replace validate its range

replace now returns Result<ChangeSet, TextError>, rejecting start>end or
end>old_len with InvalidRange (review: replace never validated its range).
Transaction::edit propagates the Result; all call sites updated. Charter
updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 3 — `ChangeSet::compose` → `Result<ChangeSet, TextError>`

**Files:** `crates/text/src/change.rs`, `crates/text/src/history.rs`, `crates/text/AGENTS.md`.
Replaces the `debug_assert_eq!` (review C2) with a real `MismatchedChangeSets` error. Updates `history.rs` coalescing call sites.

Current: `change.rs:150` `pub fn compose(self, other: ChangeSet) -> ChangeSet` with `debug_assert_eq!` at 151.
Call sites: `history.rs:42` (`inverse.compose(prev.inverse)`), `history.rs:43` (`prev.forward.compose(forward)`), and the `compose_equals_sequential_apply` proptest (`change.rs:328`).

### Steps

- [ ] **3.1 Write the failing test.** Add to `change.rs` `mod tests`:

```rust
#[test]
fn compose_mismatch_errors_not_silent_ok() {
    // left produces 3 new bytes; right expects 5 old bytes -> mismatch.
    let left = ChangeSet::replace(0, 0..0, "abc").unwrap(); // new_len 3
    let right = ChangeSet::replace(5, 0..0, "z").unwrap(); // old_len 5
    assert_eq!(
        left.compose(right),
        Err(TextError::MismatchedChangeSets { left_new: 3, right_old: 5 })
    );
}

proptest! {
    #[test]
    fn compose_never_silently_drops(doc in "[a-z]{0,20}", extra in 1usize..6) {
        // A right change whose old_len deliberately exceeds left.new_len must Err, never Ok.
        let left = ChangeSet::replace(doc.len(), 0..0, &doc).unwrap();
        let bad_old = left.new_len() + extra;
        let right = ChangeSet::replace(bad_old, 0..0, "q").unwrap();
        prop_assert!(left.compose(right).is_err());
    }
}
```

- [ ] **3.2 Run, expect FAIL.**

```
cargo test -p lini-text compose_mismatch_errors_not_silent_ok
```

Expected (release-like): compile error first — `compose` returns `ChangeSet`, so `assert_eq!(..., Err(..))` is a type mismatch. (In `--release` the old `debug_assert` was stripped and the call returned a silent `Ok`-shaped garbage value; the new test pins the loud contract.)

- [ ] **3.3 Implement.** Replace `compose` (lines 149–173) — change the signature, swap the assert for an early return, and wrap the result in `Ok`:

```rust
    /// Combine `self` (old→mid) then `other` (mid→new) into a single change (old→new).
    ///
    /// Returns [`TextError::MismatchedChangeSets`] when `self.new_len() != other.old_len()`
    /// instead of the old debug-only assert, so a length mismatch can never silently drop a
    /// section in release builds (review C2).
    pub fn compose(self, other: ChangeSet) -> Result<ChangeSet, TextError> {
        if self.new_len() != other.old_len() {
            return Err(TextError::MismatchedChangeSets {
                left_new: self.new_len(),
                right_old: other.old_len(),
            });
        }
        let a = self.sections;
        let mut out: Vec<Section> = Vec::new();
        let mut ai = 0usize;
        let mut a_pos = 0usize; // bytes consumed within a[ai]

        for b in other.sections {
            match b {
                Section::Insert(s) => {
                    advance_over_removes(&a, &mut ai, &mut a_pos, &mut out);
                    push_section(&mut out, Section::Insert(s));
                }
                Section::Keep(n) => consume_a(&a, &mut ai, &mut a_pos, n, true, &mut out),
                Section::Remove(n) => consume_a(&a, &mut ai, &mut a_pos, n, false, &mut out),
            }
        }
        advance_over_removes(&a, &mut ai, &mut a_pos, &mut out);
        Ok(ChangeSet { sections: out })
    }
```

- [ ] **3.4 Update `history.rs` call sites.** `record` (lines 39–50) composes two pairs. The inputs always line up on well-formed history, so the `?` paths are unreachable, but corruption must be impossible, not merely unlikely. The cleanest fix that keeps `record` infallible: on a (theoretically impossible) mismatch, decline to coalesce and push the new entry standalone. Replace the `if coalesce { ... }` block (lines 39–50) with:

```rust
        if coalesce {
            if let Some(prev) = self.undo.pop() {
                // On well-formed history these always compose; if they ever didn't, declining to
                // coalesce keeps undo correct rather than corrupting it. (?-unreachable in practice.)
                match (
                    inverse.clone().compose(prev.inverse.clone()),
                    prev.forward.clone().compose(forward.clone()),
                ) {
                    (Ok(new_inverse), Ok(new_forward)) => {
                        self.undo.push(Entry {
                            inverse: new_inverse,
                            forward: new_forward,
                            selection_before: prev.selection_before,
                            selection_after,
                            origin,
                        });
                        return;
                    }
                    _ => {
                        // Restore the popped entry and fall through to push standalone.
                        self.undo.push(prev);
                    }
                }
            }
        }
```

- [ ] **3.5 Update the proptest call site.** In `compose_equals_sequential_apply` (`change.rs:328`), change `a.clone().compose(b.clone()).apply(&r0)` to `a.clone().compose(b.clone()).unwrap().apply(&r0)` (the proptest builds aligned change-sets, so `unwrap` is sound under the module's test-only allow).

- [ ] **3.6 Run, expect PASS.**

```
cargo test -p lini-text compose
```

Expected: `compose_mismatch_errors_not_silent_ok ... ok`, `compose_never_silently_drops ... ok`, `compose_equals_sequential_apply ... ok`.

- [ ] **3.7 Update charter.** `crates/text/AGENTS.md` "Public API contract": `ChangeSet::compose` is now `-> Result<_, TextError>`. "Invariants": "`compose` errors (`MismatchedChangeSets`) on misaligned change-sets in all builds — never silently drops a section."

- [ ] **3.8 Commit.**

```
git commit -am "$(cat <<'EOF'
fix(text): make ChangeSet::compose fail loud on mismatched change-sets

compose returns Result and returns MismatchedChangeSets instead of a
debug-only assert (review C2: a release-mode mismatch silently dropped an
insertion and returned Ok-shaped garbage). History coalescing declines to
coalesce on the (unreachable) mismatch rather than corrupt undo. Charter
updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 4 — `ChangeSet::invert` → `Result<ChangeSet, TextError>` + sliced removed-runs

**Files:** `crates/text/src/change.rs`, `crates/text/src/buffer.rs`, `crates/text/src/history.rs`, `crates/text/AGENTS.md`.
Replaces the `debug_assert_eq!` (review C2) with `InvertLengthMismatch`, and slices **only** removed runs via `old.byte_slice(pos..pos+n)` instead of materializing the whole document (review C1 / perf A2).

Current: `change.rs:124` `pub fn invert(&self, old: &ropey::Rope) -> ChangeSet`; line 130 does `let src: String = old.chunks().collect();` then `src[pos..pos+n]`. Call sites: `buffer.rs:178` (`tx.changes.invert(&old_rope)`) and the `invert_round_trips` / `multibyte_invert_round_trips` proptests (`change.rs:338,351`).

### Steps

- [ ] **4.1 Write the failing test.** Add to `change.rs` `mod tests`:

```rust
#[test]
fn invert_rejects_wrong_old_len() {
    let c = ChangeSet::replace(5, 0..2, "x").unwrap(); // old_len 5
    let wrong = ropey::Rope::from_str("abc"); // 3 bytes
    assert_eq!(
        c.invert(&wrong),
        Err(TextError::InvertLengthMismatch { rope: 3, change_old: 5 })
    );
}
```

- [ ] **4.2 Run, expect FAIL.**

```
cargo test -p lini-text invert_rejects_wrong_old_len
```

Expected: compile error — `invert` returns `ChangeSet`, so the `Err(...)` comparison is a type mismatch.

- [ ] **4.3 Implement.** Replace `invert` (lines 122–147):

```rust
    /// The inverse change: applying `self` to `old` then this inverse restores `old`.
    /// `old` is the document `self` applies to (needed to recover removed text).
    ///
    /// Returns [`TextError::InvertLengthMismatch`] if `old`'s length doesn't match this change's
    /// declared old length. Removed runs are sliced directly out of `old` via `byte_slice`
    /// (review C1/perf A2) — the whole document is never materialized.
    pub fn invert(&self, old: &ropey::Rope) -> Result<ChangeSet, TextError> {
        if old.len_bytes() != self.old_len() {
            return Err(TextError::InvertLengthMismatch {
                rope: old.len_bytes(),
                change_old: self.old_len(),
            });
        }
        let mut sections = Vec::new();
        let mut pos = 0usize;
        for sec in &self.sections {
            match sec {
                Section::Keep(n) => {
                    sections.push(Section::Keep(*n));
                    pos += n;
                }
                Section::Insert(t) => sections.push(Section::Remove(t.len())),
                Section::Remove(n) => {
                    // Slice only the removed run, not the whole document.
                    let run: String = old.byte_slice(pos..pos + n).chunks().collect();
                    sections.push(Section::Insert(run));
                    pos += n;
                }
            }
        }
        Ok(ChangeSet { sections })
    }
```

- [ ] **4.4 Update `buffer.rs` call site.** In `Buffer::apply` (line 178), `let inverse = tx.changes.invert(&old_rope);` becomes fallible. `old_rope` is `self.rope` cloned at line 169 before the edit; its length always equals `tx.changes.old_len()` because the length precondition was checked at lines 162–168. So the `?` is unreachable, but propagate it for safety:

```rust
        if tx.add_to_history {
            let inverse = tx.changes.invert(&old_rope)?;
            self.history.record(
                tx.changes.clone(),
                inverse,
                selection_before,
                self.selection.clone(),
                tx.origin,
            );
        }
```

(`Buffer::apply` already returns `Result<ChangeSet, TextError>`, so `?` is in scope.)

- [ ] **4.5 Update proptest call sites.** In `invert_round_trips` (`change.rs:338`) and `multibyte_invert_round_trips` (`change.rs:351`), change `c.invert(&r0).apply(&r1)` to `c.invert(&r0).unwrap().apply(&r1)`. (After task 5, `apply` is also fallible; those proptests gain a second `.unwrap()` then — sequenced in task 5.5.)

- [ ] **4.6 Run, expect PASS.**

```
cargo test -p lini-text invert
```

Expected: `invert_rejects_wrong_old_len ... ok`, `invert_round_trips ... ok`, `multibyte_invert_round_trips ... ok`.

- [ ] **4.7 Update charter.** `crates/text/AGENTS.md`: `ChangeSet::invert` is `-> Result<_, TextError>`. "Invariants": "`invert` slices only the removed runs out of the old rope (never the whole document) and errors (`InvertLengthMismatch`) on a length mismatch."

- [ ] **4.8 Commit.**

```
git commit -am "$(cat <<'EOF'
fix(text): make ChangeSet::invert fallible and slice only removed runs

invert returns Result (InvertLengthMismatch instead of a debug-only assert,
review C2) and reconstructs the inverse by slicing each removed run with
byte_slice rather than materializing the whole old document (review C1/A2:
invert slurped the entire rope on every history-recorded edit). Charter
updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 5 — Incremental `apply` / `apply_into` (keystone, review C1)

**Files:** `crates/text/src/change.rs`, `crates/text/Cargo.toml`, `crates/text/AGENTS.md`.
Replaces whole-document materialization with in-place ropey `insert`/`remove` under one left-to-right byte cursor (spec §5.1). Validates each Keep/Remove boundary via `is_char_boundary` → `NotCharBoundary` (review H3). Keeps the old impl as a `#[cfg(test)]` oracle (`apply_materialized`). Adds a `#[cfg(any(test, feature = "perf-probe"))]` thread-local bytes-moved counter (spec §6).

Current: `change.rs:66` `pub fn apply(&self, rope: &Rope) -> Rope` materializes (`src: String = rope.chunks().collect()` ... `Rope::from_str(&out)`).

### Steps

- [ ] **5.1 Add the `perf-probe` feature.** In `crates/text/Cargo.toml`, add (under `[features]`, creating the table if absent):

```toml
[features]
# Compiles in the deterministic "bytes moved" probe used by the perf scaling gate.
# Off in release; the counter and its reads vanish entirely without it.
perf-probe = []
```

- [ ] **5.2 Write the failing test.** Add to `change.rs` `mod tests` (note: `apply` is still infallible at this point; the test below assumes the new fallible shape and the oracle, so it fails to compile first):

```rust
/// The thread-local bytes-moved probe (test build): reset, then read.
fn probe_reset() {
    super::bytes_moved_reset();
}
fn probe_read() -> usize {
    super::bytes_moved()
}

proptest! {
    #[test]
    fn incremental_apply_equals_materialized_oracle(
        doc in "[a-zé€😀\r\n]{0,60}", a in 0usize..240, b in 0usize..240, ins in "[a-zé€\r\n]{0,8}"
    ) {
        let len = doc.len();
        let mut s = snap(&doc, a.min(b).min(len));
        let mut e = snap(&doc, a.max(b).min(len));
        if s > e { std::mem::swap(&mut s, &mut e); }
        let c = ChangeSet::replace(len, s..e, &ins).unwrap();
        let r0 = ropey::Rope::from_str(&doc);
        let incremental: String = c.apply(&r0).unwrap().chunks().collect();
        let oracle: String = c.apply_materialized(&r0).chunks().collect();
        prop_assert_eq!(incremental, oracle);
    }
}

#[test]
fn apply_rejects_mid_char_boundary() {
    let r = ropey::Rope::from_str("é"); // 2 bytes, boundary only at 0 and 2
    // Hand-build a Keep(1) that lands mid-char (replace can't, by design).
    let c = ChangeSet { sections: vec![Section::Keep(1), Section::Keep(1)] };
    assert_eq!(c.apply(&r), Err(TextError::NotCharBoundary { offset: 1 }));
}

#[test]
fn apply_into_counts_only_moved_bytes() {
    let r = ropey::Rope::from_str(&"x".repeat(1000));
    let c = ChangeSet::replace(1000, 500..500, "ab").unwrap(); // insert 2 bytes mid-doc
    let mut out = r.clone();
    probe_reset();
    c.apply_into(&mut out).unwrap();
    // Only the 2 inserted bytes are "moved"; Keep spans never count.
    assert_eq!(probe_read(), 2);
}
```

(`apply_rejects_mid_char_boundary` references the private `Section` and `ChangeSet { sections }` — valid because the test module is `super`'s child.)

- [ ] **5.3 Run, expect FAIL.**

```
cargo test -p lini-text incremental_apply_equals_materialized_oracle
```

Expected: compile errors — `apply` returns `Rope` not `Result`; `apply_materialized`, `apply_into`, `bytes_moved`, `bytes_moved_reset` do not exist.

- [ ] **5.4 Implement.** In `change.rs`, add the probe (top-level, after the imports near line 5):

```rust
#[cfg(any(test, feature = "perf-probe"))]
thread_local! {
    /// Deterministic "bytes moved" counter: bytes actually inserted/removed by `apply_into`,
    /// never `Keep` spans. The perf scaling gate asserts this is independent of document size,
    /// proving `apply` is O(edit) and copies no full document (spec §6). Compiled out of release.
    static BYTES_MOVED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Reset the bytes-moved probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub(crate) fn bytes_moved_reset() {
    BYTES_MOVED.with(|c| c.set(0));
}

/// Read the bytes-moved probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub(crate) fn bytes_moved() -> usize {
    BYTES_MOVED.with(std::cell::Cell::get)
}

/// Add `n` to the bytes-moved probe. No-op when the probe is compiled out.
#[cfg(any(test, feature = "perf-probe"))]
#[inline]
fn note_bytes_moved(n: usize) {
    BYTES_MOVED.with(|c| c.set(c.get() + n));
}
#[cfg(not(any(test, feature = "perf-probe")))]
#[inline]
fn note_bytes_moved(_n: usize) {}
```

Replace `apply` (lines 66–82) with the fallible delegating wrapper, the new `apply_into`, and rename the old body to the `#[cfg(test)]` oracle:

```rust
    /// Apply this change to a rope, producing the new rope. Clones the (O(1) structure-shared)
    /// rope and mutates the clone in place via [`ChangeSet::apply_into`], so a validation error
    /// leaves the input untouched.
    pub fn apply(&self, rope: &Rope) -> Result<Rope, TextError> {
        let mut out = rope.clone();
        self.apply_into(&mut out)?;
        Ok(out)
    }

    /// Mutate the (already-cloned) rope in place: O(Σ edit bytes + sections·log n), no full copy.
    /// A single byte cursor walks the *evolving* rope; each `Keep`/`Remove` boundary is validated
    /// with `is_char_boundary` (review H3) before ropey is touched, so a mid-multibyte boundary
    /// returns [`TextError::NotCharBoundary`] instead of panicking inside ropey.
    pub fn apply_into(&self, rope: &mut Rope) -> Result<(), TextError> {
        let mut cursor = 0usize;
        for sec in &self.sections {
            match sec {
                Section::Keep(n) => {
                    if !rope.is_char_boundary_at(cursor) {
                        return Err(TextError::NotCharBoundary { offset: cursor });
                    }
                    cursor += n;
                }
                Section::Insert(t) => {
                    if !rope.is_char_boundary_at(cursor) {
                        return Err(TextError::NotCharBoundary { offset: cursor });
                    }
                    let c = rope.byte_to_char(cursor);
                    rope.insert(c, t);
                    cursor += t.len();
                    note_bytes_moved(t.len());
                }
                Section::Remove(n) => {
                    if !rope.is_char_boundary_at(cursor) || !rope.is_char_boundary_at(cursor + n) {
                        let bad = if rope.is_char_boundary_at(cursor) { cursor + n } else { cursor };
                        return Err(TextError::NotCharBoundary { offset: bad });
                    }
                    let a = rope.byte_to_char(cursor);
                    let b = rope.byte_to_char(cursor + n);
                    rope.remove(a..b);
                    note_bytes_moved(*n);
                }
            }
        }
        Ok(())
    }
```

ropey's `Rope` has no `is_char_boundary` inherent method, so add a tiny private extension trait at the bottom of `change.rs` (above `mod tests`) that wraps `try_byte_to_char` (ropey returns `Err` for non-boundaries / out-of-range):

```rust
/// Internal helper: char-boundary test for a ropey `Rope` at a byte offset, fail-closed for
/// out-of-range offsets (they are not valid boundaries either).
trait RopeBoundary {
    fn is_char_boundary_at(&self, byte: usize) -> bool;
}
impl RopeBoundary for Rope {
    fn is_char_boundary_at(&self, byte: usize) -> bool {
        byte <= self.len_bytes() && self.try_byte_to_char(byte).is_ok()
    }
}
```

(`apply_into` above already calls `is_char_boundary_at`; Rust resolves the trait method within the
module regardless of definition order.)

Add the oracle (the original materializing body), `#[cfg(test)]`:

```rust
    /// The pre-incremental materializing apply, retained only as the equivalence-proptest oracle.
    #[cfg(test)]
    pub(crate) fn apply_materialized(&self, rope: &Rope) -> Rope {
        let src: String = rope.chunks().collect();
        let mut out = String::with_capacity(self.new_len());
        let mut old = 0usize;
        for sec in &self.sections {
            match sec {
                Section::Keep(n) => {
                    out.push_str(&src[old..old + n]);
                    old += n;
                }
                Section::Insert(t) => out.push_str(t),
                Section::Remove(n) => old += n,
            }
        }
        Rope::from_str(&out)
    }
```

- [ ] **5.5 Update remaining `apply` call sites.** `apply` is now fallible everywhere:
  - `buffer.rs:171` `self.rope = tx.changes.apply(&self.rope);` → handled in task 6.
  - `buffer.rs:193` / `:208` (undo/redo `inverse.apply` / `forward.apply`) → handled in task 6/10.
  - `change.rs` proptests: `apply_insert_delete_replace` (277–293), `compose_equals_sequential_apply` (320–330), `invert_round_trips` (332–340), `multibyte_invert_round_trips` (342–353), `map_pos_keep_region_preserves_byte` (355–366): add `.unwrap()` after each `.apply(...)`.
  - `selection.rs`/`buffer.rs` test `apply`s where present.

- [ ] **5.6 Run, expect PASS.**

```
cargo test -p lini-text incremental_apply_equals_materialized_oracle apply_rejects_mid_char_boundary apply_into_counts_only_moved_bytes
```

Expected: all three `... ok`. Then full `cargo test -p lini-text` green.

- [ ] **5.7 Update charter.** `crates/text/AGENTS.md`:
  - "Public API contract": `ChangeSet::apply` is `-> Result<Rope, TextError>`; add `apply_into(&mut Rope) -> Result<(), TextError>`.
  - "Invariants": "`apply`/`apply_into` mutate incrementally (O(edit), ropey `insert`/`remove`) and validate every Keep/Remove boundary with `is_char_boundary` (`NotCharBoundary` on a mid-multibyte boundary, in all builds)."
  - "Anti-patterns": add "Do NOT materialize the whole rope to apply an edit — mutate the clone in place."

- [ ] **5.8 Commit.**

```
git commit -am "$(cat <<'EOF'
perf(text): make ChangeSet::apply incremental and char-boundary safe

apply clones the O(1)-shared rope and mutates it in place via the new
apply_into, walking one byte cursor and calling ropey insert/remove per
section (review C1: every edit rebuilt the whole rope, O(n)/keystroke).
Each Keep/Remove boundary is validated with is_char_boundary -> NotCharBoundary
in all builds (review H3). The old materializing impl is kept as a
#[cfg(test)] oracle; a perf-probe-gated thread-local bytes-moved counter backs
the scaling gate. Charter updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 6 — `Buffer::apply` wiring (atomic apply-into-clone)

**Files:** `crates/text/src/buffer.rs`, `crates/text/AGENTS.md`.
Wire `Buffer::apply` to apply into a clone then swap, so a validation error leaves the buffer untouched (spec §5.1 atomicity). Confirm undo/redo still pass.

Current `buffer.rs:171`: `self.rope = tx.changes.apply(&self.rope);` (now fallible after task 5).

### Steps

- [ ] **6.1 Write the failing test.** Add to `buffer.rs` `mod tests`:

```rust
#[test]
fn apply_is_atomic_on_validation_error() {
    use crate::{ChangeSet, Origin, Transaction};
    let mut b = Buffer::new("é"); // 2 bytes
    let before = b.text();
    let before_version = b.version();
    // Hand-build a mid-char Keep that apply_into rejects; length still matches (2 bytes).
    let tx = Transaction {
        changes: ChangeSet::replace(2, 1..1, "x").unwrap(), // start=1 is mid-é -> NotCharBoundary at apply
        selection: None,
        origin: Origin::Command,
        add_to_history: true,
    };
    assert!(b.apply(tx).is_err());
    assert_eq!(b.text(), before); // untouched
    assert_eq!(b.version(), before_version); // version not bumped
}
```

- [ ] **6.2 Run, expect FAIL.**

```
cargo test -p lini-text apply_is_atomic_on_validation_error
```

Expected: FAIL — with the line-171 form `self.rope = tx.changes.apply(&self.rope)?;`, the buffer is left untouched only if `apply` is evaluated before any mutation; but `self.version += 1` and `self.selection = ...` execute *before* the fallible `invert`. The naive `?` ordering bumps version/selection before erroring. The assertion `version() == before_version` fails.

- [ ] **6.3 Implement.** Replace `Buffer::apply` body (lines 161–188). Apply into a clone, and do all mutation only after every fallible step succeeds:

```rust
    /// Apply a transaction — the single edit chokepoint. Records an undo step when
    /// `tx.add_to_history`. Returns the applied change so external owners can remap. On any
    /// validation error the buffer is left completely untouched (atomic).
    pub fn apply(&mut self, tx: crate::Transaction) -> Result<crate::ChangeSet, crate::TextError> {
        let expected = self.rope.len_bytes();
        if tx.changes.old_len() != expected {
            return Err(crate::TextError::LengthMismatch {
                expected,
                got: tx.changes.old_len(),
            });
        }
        // Apply into a clone first: a NotCharBoundary error here leaves `self` untouched.
        let mut new_rope = self.rope.clone();
        tx.changes.apply_into(&mut new_rope)?;
        // The inverse is also fallible; compute it before committing any state.
        let inverse = if tx.add_to_history {
            Some(tx.changes.invert(&self.rope)?)
        } else {
            None
        };

        // All fallible work done — commit.
        let selection_before = self.selection.clone();
        self.rope = new_rope;
        self.selection = match &tx.selection {
            Some(s) => s.clone(),
            None => selection_before.map(&tx.changes),
        };
        self.version += 1;
        if let Some(inverse) = inverse {
            self.history.record(
                tx.changes.clone(),
                inverse,
                selection_before,
                self.selection.clone(),
                tx.origin,
            );
        }
        Ok(tx.changes)
    }
```

(This supersedes the task-4 edit to `Buffer::apply`'s `invert` call — the `invert?` now lives before the commit. The task-4 commit still stands; this is the further atomicity refinement.)

- [ ] **6.4 Run, expect PASS.**

```
cargo test -p lini-text apply_is_atomic_on_validation_error
cargo test -p lini-text
```

Expected: the atomicity test `... ok`; all undo/redo tests (`typing_coalesces_into_one_undo_step`, `distinct_origin_splits_undo_steps`, `undo_restores_selection`, `full_undo_restores_original`) still `ok`.

- [ ] **6.5 Update charter.** `crates/text/AGENTS.md` "Invariants": "`Buffer::apply` is atomic — it applies into a rope clone and computes the inverse before committing, so a validation error leaves the buffer (rope, selection, version, history) untouched."

- [ ] **6.6 Commit.**

```
git commit -am "$(cat <<'EOF'
fix(text): make Buffer::apply atomic under validation errors

apply now applies into a rope clone and computes the (fallible) inverse
before committing any state, so a NotCharBoundary/InvertLengthMismatch leaves
the buffer's rope, selection, version, and history untouched. Charter
Invariants updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 7 — Total (clamping) conversion site (review H2)

**Files:** `crates/text/src/buffer.rs`, `crates/text/AGENTS.md`.
The six conversions clamp inputs before delegating to ropey (spec §5.3), becoming total — no panics, no garbage. `point_to_byte` clamps `row` then clamps `col` to the line's byte length.

Current `buffer.rs:74–107`: `byte_to_char`, `char_to_byte`, `byte_to_utf16`, `utf16_to_byte`, `byte_to_point`, `point_to_byte`, all delegating directly to ropey (panic on out-of-range; `point_to_byte` ignores line length).

> Note: task 9 then extracts these into `rope_ops`. Implement the clamping logic here first (TDD), then move it wholesale in task 9. Keeping the order means task 9 is a pure refactor with the behavior already proven.

### Steps

- [ ] **7.1 Write the failing test.** Add to `buffer.rs` `mod tests`:

```rust
proptest::proptest! {
    #[test]
    fn conversions_are_total_no_panic(doc in "[a-zé€😀\n]{0,40}", probe in 0usize..200) {
        let b = Buffer::new(&doc);
        // None of these may panic for any probe, in-range or far past the end.
        let _ = b.byte_to_char(probe);
        let _ = b.char_to_byte(probe);
        let _ = b.byte_to_utf16(probe);
        let _ = b.utf16_to_byte(probe);
        let _ = b.byte_to_point(probe);
        let p = lini_core::Point { row: probe, col: probe };
        let off = b.point_to_byte(p);
        // point_to_byte never points past the document.
        proptest::prop_assert!(off <= b.len_bytes());
    }
}

#[test]
fn out_of_range_conversions_clamp_to_boundary() {
    let b = Buffer::new("héllo"); // 6 bytes, 5 chars
    assert_eq!(b.byte_to_char(999), b.len_chars()); // clamp byte -> len_chars
    assert_eq!(b.char_to_byte(999), b.len_bytes()); // clamp char -> len_bytes
    // col past the line clamps to line end (line 0 is the whole doc, 6 bytes).
    let off = b.point_to_byte(lini_core::Point { row: 0, col: 999 });
    assert_eq!(off, b.len_bytes());
}
```

- [ ] **7.2 Run, expect FAIL.**

```
cargo test -p lini-text conversions_are_total_no_panic out_of_range_conversions_clamp_to_boundary
```

Expected: a panic from ropey — e.g. `byte_to_char(999)` panics `byte index ... out of bounds` (proptest reports the panicking input); `out_of_range_conversions_clamp_to_boundary` panics on the first conversion.

- [ ] **7.3 Implement.** Replace the six conversion methods (lines 74–107):

```rust
    /// Byte offset → char index. Clamps `byte` to `[0, len_bytes]` (total; never panics).
    pub fn byte_to_char(&self, byte: usize) -> usize {
        let byte = byte.min(self.rope.len_bytes());
        self.rope.byte_to_char(byte)
    }

    /// Char index → byte offset. Clamps `ch` to `[0, len_chars]` (total; never panics).
    pub fn char_to_byte(&self, ch: usize) -> usize {
        let ch = ch.min(self.rope.len_chars());
        self.rope.char_to_byte(ch)
    }

    /// Byte offset → UTF-16 code-unit index. Clamps `byte` to `[0, len_bytes]`.
    pub fn byte_to_utf16(&self, byte: usize) -> usize {
        let byte = byte.min(self.rope.len_bytes());
        self.rope.char_to_utf16_cu(self.rope.byte_to_char(byte))
    }

    /// UTF-16 code-unit index → byte offset. Clamps `cu` to `[0, len_utf16]`.
    pub fn utf16_to_byte(&self, cu: usize) -> usize {
        let cu = cu.min(self.rope.len_utf16_cu());
        self.rope.char_to_byte(self.rope.utf16_cu_to_char(cu))
    }

    /// Byte offset → row/col `Point` (`col` is the byte offset within the line). Clamps `byte`.
    pub fn byte_to_point(&self, byte: usize) -> lini_core::Point {
        let byte = byte.min(self.rope.len_bytes());
        let row = self.rope.byte_to_line(byte);
        let line_start = self.rope.line_to_byte(row);
        lini_core::Point {
            row,
            col: byte - line_start,
        }
    }

    /// `Point` → byte offset. Clamps `row` to a real line and `col` to that line's byte length,
    /// so the result is always a valid in-document byte offset (review H2; a fuzzy UI/IME point
    /// snaps to a boundary rather than overrunning the line).
    pub fn point_to_byte(&self, p: lini_core::Point) -> usize {
        let last_line = self.rope.len_lines().saturating_sub(1);
        let row = p.row.min(last_line);
        let line_start = self.rope.line_to_byte(row);
        let line_len = self.rope.line(row).len_bytes();
        line_start + p.col.min(line_len)
    }
```

- [ ] **7.4 Run, expect PASS.**

```
cargo test -p lini-text conversions_are_total_no_panic out_of_range_conversions_clamp_to_boundary byte_char_utf16_point_round_trip
```

Expected: all `... ok` (the existing in-range round-trip `byte_char_utf16_point_round_trip` still holds — clamping is a no-op for in-range inputs).

- [ ] **7.5 Update charter.** `crates/text/AGENTS.md` "Invariants": "The six conversions are total — out-of-range inputs clamp to the nearest valid boundary (`point_to_byte` clamps `row` to a real line and `col` to that line's byte length); they never panic."

- [ ] **7.6 Commit.**

```
git commit -am "$(cat <<'EOF'
fix(text): make the six unit conversions total (clamp, never panic)

byte/char/utf16/point conversions clamp out-of-range inputs to the nearest
boundary instead of panicking inside ropey; point_to_byte clamps row to a real
line and col to that line's byte length so a fuzzy UI/IME point can never
overrun the line (review H2). Charter Invariants updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 8 — Caret bias (review H1)

**Files:** `crates/text/src/selection.rs`, `crates/text/AGENTS.md`.
Rewrite `SelectionRange::map` position-based per spec §5.4: collapsed → `Right`; forward selection → anchor `Left` / head `Right`; reverse mirrored. Proptests: caret advances by inserted len; forward-selection head grows; the `Bias::Left` `map_pos` branch is asserted directly (closes review T2).

Current `selection.rs:34–40`: both endpoints map with `Bias::Left` — an insert at the caret leaves it *before* the text (the bug).

### Steps

- [ ] **8.1 Write the failing test.** Add to `selection.rs` `mod tests`:

```rust
use proptest::prelude::*;

proptest! {
    #[test]
    fn caret_follows_typed_text(doc in "[a-z]{0,20}", at in 0usize..20, ins in "[a-z]{1,6}") {
        let len = doc.len();
        let pos = at.min(len);
        let sel = Selection::cursor(pos);
        let c = ChangeSet::replace(len, pos..pos, &ins).unwrap();
        let mapped = sel.map(&c);
        // A collapsed caret advances past the inserted text by exactly its byte length.
        prop_assert_eq!(mapped.primary().head, pos + ins.len());
        prop_assert_eq!(mapped.primary().anchor, pos + ins.len());
    }

    #[test]
    fn forward_selection_head_grows_with_insert(doc in "[a-z]{2,20}", ins in "[a-z]{1,6}") {
        let len = doc.len();
        // Forward selection [1, len): insert AT the head (len) -> head includes the new text.
        let sel = Selection::new(vec![SelectionRange { anchor: 1, head: len }], 0);
        let c = ChangeSet::replace(len, len..len, &ins).unwrap();
        let mapped = sel.map(&c);
        prop_assert_eq!(mapped.primary().anchor, 1);          // low end stays (Left)
        prop_assert_eq!(mapped.primary().head, len + ins.len()); // high end grows (Right)
    }
}

#[test]
fn map_pos_left_branch_is_exercised() {
    // Directly assert the Bias::Left branch selection mapping uses: an insert exactly at an
    // anchor that is the LOW end keeps the anchor BEFORE the inserted text.
    let c = ChangeSet::replace(4, 2..2, "XY").unwrap();
    let sel = Selection::new(vec![SelectionRange { anchor: 2, head: 4 }], 0);
    let mapped = sel.map(&c);
    assert_eq!(mapped.primary().anchor, 2); // Left: stays before "XY"
    assert_eq!(mapped.primary().head, 6); // Right: 4 + 2
}
```

- [ ] **8.2 Run, expect FAIL.**

```
cargo test -p lini-text caret_follows_typed_text
```

Expected: FAIL — with both endpoints `Bias::Left`, `map_pos(pos, Left)` at the insertion returns `new` (before the text), so `mapped.primary().head == pos`, not `pos + ins.len()`. Assertion: `left == 3, right == 5` (or similar) mismatch.

- [ ] **8.3 Implement.** Replace `SelectionRange::map` (lines 34–40):

```rust
    /// Map this range through a change with CodeMirror-6-style position bias: the lower offset
    /// uses [`Bias::Left`] (stays before inserted text), the higher uses [`Bias::Right`] (grows
    /// with it), and a collapsed caret uses [`Bias::Right`] so typing advances the caret (review
    /// H1: caret used to be left behind by inserted text).
    fn map(&self, c: &ChangeSet) -> Self {
        if self.head == self.anchor {
            let p = c.map_pos(self.head, Bias::Right);
            Self { anchor: p, head: p }
        } else if self.head > self.anchor {
            Self {
                anchor: c.map_pos(self.anchor, Bias::Left),
                head: c.map_pos(self.head, Bias::Right),
            }
        } else {
            Self {
                anchor: c.map_pos(self.anchor, Bias::Right),
                head: c.map_pos(self.head, Bias::Left),
            }
        }
    }
```

- [ ] **8.4 Run, expect PASS.**

```
cargo test -p lini-text caret_follows_typed_text forward_selection_head_grows_with_insert map_pos_left_branch_is_exercised cursor_maps_through_insert
```

Expected: all `... ok`. The pre-existing `cursor_maps_through_insert` (head 5 → 8 on a 3-byte insert at start) still holds (insert at 0, caret at 5, `Right` maps 5 past the insert to 8).

- [ ] **8.5 Update charter.** `crates/text/AGENTS.md` "Invariants": "Selection mapping is position-biased: the lower offset uses `Bias::Left`, the higher uses `Bias::Right`, a collapsed caret uses `Bias::Right` (typing advances the caret)."

- [ ] **8.6 Commit.**

```
git commit -am "$(cat <<'EOF'
fix(text): make the caret follow typed text (CM6 position bias)

SelectionRange::map now biases the low offset Left and the high offset Right,
and a collapsed caret Right, so an insert at the caret advances it instead of
leaving it before the text (review H1). Adds proptests for caret advance and
forward-selection head growth, and asserts the Bias::Left map_pos branch
directly (review T2). Charter Invariants updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 9 — `rope_ops` shared module + `Snapshot` conversions (review H4)

**Files:** `crates/text/src/rope_ops.rs` (new), `crates/text/src/lib.rs`, `crates/text/src/buffer.rs`, `crates/text/AGENTS.md`.
Extract the six conversions (and the read helpers) into a private module over `&Rope`, so `Buffer` and `Snapshot` both delegate — one implementation, two call sites (spec §5.5). Proptest: `Snapshot` conversions == `Buffer`.

### Steps

- [ ] **9.1 Write the failing test.** Add to `buffer.rs` `mod tests`:

```rust
proptest::proptest! {
    #[test]
    fn snapshot_conversions_match_buffer(doc in "[a-zé€😀\n]{0,40}", probe in 0usize..120) {
        let b = Buffer::new(&doc);
        let s = b.snapshot();
        proptest::prop_assert_eq!(b.byte_to_char(probe), s.byte_to_char(probe));
        proptest::prop_assert_eq!(b.char_to_byte(probe), s.char_to_byte(probe));
        proptest::prop_assert_eq!(b.byte_to_utf16(probe), s.byte_to_utf16(probe));
        proptest::prop_assert_eq!(b.utf16_to_byte(probe), s.utf16_to_byte(probe));
        proptest::prop_assert_eq!(b.byte_to_point(probe), s.byte_to_point(probe));
        let p = lini_core::Point { row: probe, col: probe };
        proptest::prop_assert_eq!(b.point_to_byte(p), s.point_to_byte(p));
    }
}
```

- [ ] **9.2 Run, expect FAIL.**

```
cargo test -p lini-text snapshot_conversions_match_buffer
```

Expected: compile error — `Snapshot` has no `byte_to_char` / `char_to_byte` / etc. (`no method named `byte_to_char` found for struct `Snapshot``).

- [ ] **9.3 Implement.** Create `crates/text/src/rope_ops.rs` (the single conversion implementation, free functions over `&Rope`):

```rust
//! The single unit-conversion site, factored over `&Rope` so `Buffer` and `Snapshot` share one
//! implementation (review H4). All conversions are total: out-of-range inputs clamp to the
//! nearest valid boundary and never panic.

use ropey::Rope;

/// Byte offset → char index, clamped to `[0, len_bytes]`.
pub(crate) fn byte_to_char(rope: &Rope, byte: usize) -> usize {
    rope.byte_to_char(byte.min(rope.len_bytes()))
}

/// Char index → byte offset, clamped to `[0, len_chars]`.
pub(crate) fn char_to_byte(rope: &Rope, ch: usize) -> usize {
    rope.char_to_byte(ch.min(rope.len_chars()))
}

/// Byte offset → UTF-16 code-unit index, clamped to `[0, len_bytes]`.
pub(crate) fn byte_to_utf16(rope: &Rope, byte: usize) -> usize {
    rope.char_to_utf16_cu(rope.byte_to_char(byte.min(rope.len_bytes())))
}

/// UTF-16 code-unit index → byte offset, clamped to `[0, len_utf16]`.
pub(crate) fn utf16_to_byte(rope: &Rope, cu: usize) -> usize {
    rope.char_to_byte(rope.utf16_cu_to_char(cu.min(rope.len_utf16_cu())))
}

/// Byte offset → row/col `Point` (`col` = byte offset within the line), clamped.
pub(crate) fn byte_to_point(rope: &Rope, byte: usize) -> lini_core::Point {
    let byte = byte.min(rope.len_bytes());
    let row = rope.byte_to_line(byte);
    lini_core::Point {
        row,
        col: byte - rope.line_to_byte(row),
    }
}

/// `Point` → byte offset, clamping `row` to a real line and `col` to that line's byte length.
pub(crate) fn point_to_byte(rope: &Rope, p: lini_core::Point) -> usize {
    let row = p.row.min(rope.len_lines().saturating_sub(1));
    let line_len = rope.line(row).len_bytes();
    rope.line_to_byte(row) + p.col.min(line_len)
}
```

Register the module in `lib.rs` (after `mod buffer;`, line 17–18):

```rust
mod rope_ops;
```

Replace the six methods in `buffer.rs` `impl Buffer` (now lines from task 7) with thin delegators:

```rust
    /// Byte offset → char index (total; clamps).
    pub fn byte_to_char(&self, byte: usize) -> usize {
        crate::rope_ops::byte_to_char(&self.rope, byte)
    }
    /// Char index → byte offset (total; clamps).
    pub fn char_to_byte(&self, ch: usize) -> usize {
        crate::rope_ops::char_to_byte(&self.rope, ch)
    }
    /// Byte offset → UTF-16 code-unit index (total; clamps).
    pub fn byte_to_utf16(&self, byte: usize) -> usize {
        crate::rope_ops::byte_to_utf16(&self.rope, byte)
    }
    /// UTF-16 code-unit index → byte offset (total; clamps).
    pub fn utf16_to_byte(&self, cu: usize) -> usize {
        crate::rope_ops::utf16_to_byte(&self.rope, cu)
    }
    /// Byte offset → row/col `Point` (total; clamps).
    pub fn byte_to_point(&self, byte: usize) -> lini_core::Point {
        crate::rope_ops::byte_to_point(&self.rope, byte)
    }
    /// `Point` → byte offset (total; clamps).
    pub fn point_to_byte(&self, p: lini_core::Point) -> usize {
        crate::rope_ops::point_to_byte(&self.rope, p)
    }
```

Add the same six to `impl Snapshot` (after `byte_slice`, line 43):

```rust
    /// Byte offset → char index (total; clamps). See [`crate::Buffer::byte_to_char`].
    pub fn byte_to_char(&self, byte: usize) -> usize {
        crate::rope_ops::byte_to_char(&self.rope, byte)
    }
    /// Char index → byte offset (total; clamps).
    pub fn char_to_byte(&self, ch: usize) -> usize {
        crate::rope_ops::char_to_byte(&self.rope, ch)
    }
    /// Byte offset → UTF-16 code-unit index (total; clamps).
    pub fn byte_to_utf16(&self, byte: usize) -> usize {
        crate::rope_ops::byte_to_utf16(&self.rope, byte)
    }
    /// UTF-16 code-unit index → byte offset (total; clamps).
    pub fn utf16_to_byte(&self, cu: usize) -> usize {
        crate::rope_ops::utf16_to_byte(&self.rope, cu)
    }
    /// Byte offset → row/col `Point` (total; clamps).
    pub fn byte_to_point(&self, byte: usize) -> lini_core::Point {
        crate::rope_ops::byte_to_point(&self.rope, byte)
    }
    /// `Point` → byte offset (total; clamps).
    pub fn point_to_byte(&self, p: lini_core::Point) -> usize {
        crate::rope_ops::point_to_byte(&self.rope, p)
    }

    /// Number of Unicode-scalar (char) indices.
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }
```

- [ ] **9.4 Run, expect PASS.**

```
cargo test -p lini-text snapshot_conversions_match_buffer conversions_are_total_no_panic byte_char_utf16_point_round_trip
```

Expected: all `... ok` (the `Buffer` conversions still behave identically — pure refactor; `Snapshot` now matches).

- [ ] **9.5 Update charter.** `crates/text/AGENTS.md`:
  - "Public API contract": "The six conversions live on **both** `Buffer` and `Snapshot` (an off-thread snapshot can read *and* convert)."
  - "Invariants": replace "All unit conversions live in `buffer.rs`" with "All unit conversions live in one private module (`rope_ops`) over `&Rope`; `Buffer` and `Snapshot` both delegate — exactly one implementation."
  - "Anti-patterns": the "single conversion site" rule now points at `rope_ops`, not `buffer.rs`.

- [ ] **9.6 Commit.**

```
git commit -am "$(cat <<'EOF'
refactor(text): share the conversion site between Buffer and Snapshot

Extracts the six total conversions into a private rope_ops module over &Rope;
Buffer and Snapshot both delegate, so an off-thread Snapshot can convert as
well as read (review H4) while the single-conversion-site invariant holds by
construction. Charter updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 10 — Undo/redo through the chokepoint (review medium A4)

**Files:** `crates/text/src/buffer.rs`, `crates/text/AGENTS.md`.
Route `undo()`/`redo()` rope mutation through one private mutator that uses `apply_into`, so "all rope mutation flows through one path" holds literally (spec §5.6). Behavior unchanged.

Current `buffer.rs:193` (`undo`) and `:208` (`redo`): `self.rope = inverse.apply(&self.rope);` / `forward.apply(...)` directly (now fallible after task 5).

### Steps

- [ ] **10.1 Write the failing test.** Add to `buffer.rs` `mod tests`:

```rust
#[test]
fn undo_redo_route_through_apply_into() {
    use crate::{Origin, Transaction};
    // Behavioral pin: undo/redo via the private mutator yield the same results as before.
    let mut b = Buffer::new("hello");
    b.apply(Transaction::edit(5, 5..5, " world", Origin::Command).unwrap())
        .unwrap();
    assert_eq!(b.text(), "hello world");
    assert!(b.undo());
    assert_eq!(b.text(), "hello");
    assert!(b.redo());
    assert_eq!(b.text(), "hello world");
}
```

(This passes structurally once the refactor compiles; its purpose is to lock behavior across the chokepoint change. The "failing" step is the compile error introduced by the fallible `apply` from task 5 if undo/redo were left calling `.apply(...)` without handling the `Result`.)

- [ ] **10.2 Run, expect FAIL.**

```
cargo test -p lini-text undo_redo_route_through_apply_into
```

Expected: compile error after task 5 — `self.rope = inverse.apply(&self.rope);` is `Result<Rope, _> = ...`, type mismatch (`expected `Rope`, found `Result`).

- [ ] **10.3 Implement.** Add a private mutator and route both through it. Replace `undo` (lines 191–200) and `redo` (lines 203–212):

```rust
    /// The single rope-mutation path shared by `apply`, `undo`, and `redo`. Applies a change-set
    /// in place via `apply_into` (so the chokepoint invariant holds literally) and bumps the
    /// version. The change-sets stored in history are always well-formed, so this never errors in
    /// practice; on the impossible error it leaves the rope untouched and reports failure.
    fn set_rope_via(&mut self, change: &crate::ChangeSet, sel: crate::Selection) -> bool {
        let mut new_rope = self.rope.clone();
        if change.apply_into(&mut new_rope).is_err() {
            return false;
        }
        self.rope = new_rope;
        self.selection = sel;
        self.version += 1;
        true
    }

    /// Undo the most recent (coalesced) edit step. Returns `true` if something was undone.
    pub fn undo(&mut self) -> bool {
        match self.history.undo() {
            Some((inverse, sel)) => self.set_rope_via(&inverse, sel),
            None => false,
        }
    }

    /// Redo the most recently undone edit step. Returns `true` if something was redone.
    pub fn redo(&mut self) -> bool {
        match self.history.redo() {
            Some((forward, sel)) => self.set_rope_via(&forward, sel),
            None => false,
        }
    }
```

- [ ] **10.4 Run, expect PASS.**

```
cargo test -p lini-text undo_redo_route_through_apply_into typing_coalesces_into_one_undo_step full_undo_restores_original
```

Expected: all `... ok`.

- [ ] **10.5 Update charter.** `crates/text/AGENTS.md` "Invariants": tighten "All buffer mutation goes through `Buffer::apply`" to "All rope mutation flows through one private mutator (`set_rope_via` → `apply_into`); `apply`, `undo`, and `redo` all use it."

- [ ] **10.6 Commit.**

```
git commit -am "$(cat <<'EOF'
refactor(text): route undo/redo through the apply chokepoint

undo and redo now mutate the rope via a single private set_rope_via mutator
that calls apply_into, so the "all rope mutation flows through one path"
invariant holds literally rather than morally (review A4). Behavior unchanged;
charter Invariants updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 11 — CRLF-never-split test (review medium A5)

**Files:** `crates/text/src/buffer.rs` (or `change.rs` test module), `crates/text/AGENTS.md`.
Add the proptest the charter already claims (spec §5.7): edits over CRLF-laden docs never strip a `\r\n` incorrectly, and ropey never exposes a split CRLF.

### Steps

- [ ] **11.1 Write the failing test.** Add to `change.rs` `mod tests` (it depends only on `ChangeSet`/`Rope`):

```rust
proptest! {
    #[test]
    fn crlf_never_split_by_edits(
        doc in proptest::collection::vec(prop_oneof!["a", "\r\n", "\n", "b"], 0..20),
        a in 0usize..120, b in 0usize..120, ins in prop_oneof!["", "x", "\r\n", "\n"]
    ) {
        let doc: String = doc.concat();
        let len = doc.len();
        let mut s = snap(&doc, a.min(b).min(len));
        let mut e = snap(&doc, a.max(b).min(len));
        if s > e { std::mem::swap(&mut s, &mut e); }
        let c = ChangeSet::replace(len, s..e, ins).unwrap();
        let out = c.apply(&Rope::from_str(&doc)).unwrap();
        // Reconstruct via the oracle and assert agreement; both must be valid UTF-8 with no lone
        // \r introduced by mis-slicing a \r\n on a char boundary the change-set chose.
        let oracle: String = c.apply_materialized(&Rope::from_str(&doc)).chunks().collect();
        let got: String = out.chunks().collect();
        prop_assert_eq!(&got, &oracle);
        // ropey never exposes a chunk boundary that splits a \r\n: round-tripping is lossless.
        prop_assert_eq!(out.len_bytes(), got.len());
    }
}
```

- [ ] **11.2 Run, expect FAIL** (before this task's code exists, it is the first time the case is covered; if a latent boundary bug existed it surfaces here). On the hardened `apply` from task 5 it should pass — so to make it a genuine TDD red step, first run it against a deliberately broken `snap` boundary or assert the *absence* of the test is the gap. Practically:

```
cargo test -p lini-text crlf_never_split_by_edits
```

Expected initially: this test does not exist → `0 tests run` for that name (the "missing test" is the red). After adding it, it must pass on the task-5 implementation; if it fails, that is a real defect to fix in `apply_into` before proceeding.

- [ ] **11.3 Implement.** No production change expected (task 5's `apply_into` already validates char boundaries and ropey preserves CRLF). If the proptest surfaces a defect, fix `apply_into` minimally and note it. The deliverable is the guarding test.

- [ ] **11.4 Run, expect PASS.**

```
cargo test -p lini-text crlf_never_split_by_edits
```

Expected: `... ok`.

- [ ] **11.5 Update charter.** `crates/text/AGENTS.md` "Invariants": the "Never split a CRLF pair … pinned by tests" line is now true — add a back-reference: "(`crlf_never_split_by_edits` proptest)".

- [ ] **11.6 Commit.**

```
git commit -am "$(cat <<'EOF'
test(text): pin the CRLF-never-split invariant with a proptest

Adds crlf_never_split_by_edits over random CRLF/LF-laden documents and edits,
asserting incremental apply matches the oracle and never introduces a lone \r
(review A5: the charter claimed this was pinned but no such test existed).
Charter Invariants back-reference added in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 12 — Zero-copy windowed reads `TextSlice` (review medium A6)

**Files:** `crates/text/src/rope_ops.rs`, `crates/text/src/lib.rs`, `crates/text/src/buffer.rs`, `crates/text/AGENTS.md`.
A thin borrowed wrapper keeping ropey private; `byte_slice`/`line` return it on both `Buffer` and `Snapshot` (spec §5.8). `text()` may keep returning `String`.

Current: `buffer.rs:120` `line(&self, row) -> String`, `:126` `byte_slice(&self, range) -> String`, and `Snapshot::line`/`byte_slice` (lines 35, 40) all `collect()` to `String`.

### Steps

- [ ] **12.1 Write the failing test.** Add to `buffer.rs` `mod tests`:

```rust
#[test]
fn textslice_is_zero_copy_and_displays() {
    let b = Buffer::new("ab\ncd\nef");
    let line = b.line(1);
    assert_eq!(line.to_string(), "cd\n");
    assert_eq!(line.len_bytes(), 3);
    let slice = b.byte_slice(3..5);
    assert_eq!(slice.to_string(), "cd");
    // chunks() yields borrowed &str without allocating a String.
    let joined: String = slice.chunks().collect();
    assert_eq!(joined, "cd");
    // Same surface on Snapshot.
    let s = b.snapshot();
    assert_eq!(s.line(2).to_string(), "ef");
    assert_eq!(s.byte_slice(0..2).to_string(), "ab");
}
```

- [ ] **12.2 Run, expect FAIL.**

```
cargo test -p lini-text textslice_is_zero_copy_and_displays
```

Expected: compile error — `line(1)` returns `String`, which has no `len_bytes()` / `chunks()` (`no method named `len_bytes` found for struct `String``).

- [ ] **12.3 Implement.** Add `TextSlice` to `rope_ops.rs` (keeps `RopeSlice` private):

```rust
use ropey::RopeSlice;

/// A borrowed, zero-copy view into buffer text (a windowed read for rendering/search). Wraps a
/// ropey `RopeSlice` without exposing it, so callers get `chunks()`/`Display`/`len_bytes` without
/// allocating a `String` per read (review A6).
pub struct TextSlice<'a>(RopeSlice<'a>);

impl<'a> TextSlice<'a> {
    /// Construct from a rope slice (crate-internal).
    pub(crate) fn new(inner: RopeSlice<'a>) -> Self {
        Self(inner)
    }
    /// The borrowed `&str` chunks of this slice, in order (no allocation).
    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        self.0.chunks()
    }
    /// Length in bytes.
    pub fn len_bytes(&self) -> usize {
        self.0.len_bytes()
    }
}

impl std::fmt::Display for TextSlice<'_> {
    /// Render the slice by streaming its chunks (still no intermediate `String`).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for chunk in self.0.chunks() {
            f.write_str(chunk)?;
        }
        Ok(())
    }
}

/// The text of `range` as a zero-copy slice.
pub(crate) fn byte_slice(rope: &Rope, range: std::ops::Range<usize>) -> TextSlice<'_> {
    TextSlice::new(rope.byte_slice(range))
}

/// The text of line `row` (including its trailing break) as a zero-copy slice.
pub(crate) fn line(rope: &Rope, row: usize) -> TextSlice<'_> {
    TextSlice::new(rope.line(row))
}
```

Re-export from `lib.rs` (the type is `pub`):

```rust
mod rope_ops;
pub use rope_ops::TextSlice;
```

Replace `Buffer::line`/`byte_slice` (lines 119–128):

```rust
    /// The text of line `row` (including its trailing line break, per ropey), zero-copy.
    pub fn line(&self, row: usize) -> crate::TextSlice<'_> {
        crate::rope_ops::line(&self.rope, row)
    }

    /// The text of a byte range (a windowed read for rendering/search), zero-copy. `range` ends
    /// must be on char boundaries.
    pub fn byte_slice(&self, range: std::ops::Range<usize>) -> crate::TextSlice<'_> {
        crate::rope_ops::byte_slice(&self.rope, range)
    }
```

Replace `Snapshot::line`/`byte_slice` (lines 34–42) the same way:

```rust
    /// The text of line `row` (including its trailing line break), zero-copy.
    pub fn line(&self, row: usize) -> crate::TextSlice<'_> {
        crate::rope_ops::line(&self.rope, row)
    }

    /// The text of a byte range, zero-copy. `range` ends must be on char boundaries.
    pub fn byte_slice(&self, range: std::ops::Range<usize>) -> crate::TextSlice<'_> {
        crate::rope_ops::byte_slice(&self.rope, range)
    }
```

Update the existing `line_and_byte_slice_reads` test (lines 320–329) and `motion.rs`'s internal `byte_slice` consumers: `motion.rs` calls `rope.byte_slice(...).chunks().collect()` directly on the *rope* (not `Buffer::byte_slice`), so it is unaffected. Update `line_and_byte_slice_reads` assertions to `.to_string()`:

```rust
        assert_eq!(b.line(1).to_string(), "cd\n");
        assert_eq!(b.byte_slice(3..5).to_string(), "cd");
        ...
        assert_eq!(snap.line(2).to_string(), "ef");
        assert_eq!(snap.byte_slice(0..2).to_string(), "ab");
```

- [ ] **12.4 Run, expect PASS.**

```
cargo test -p lini-text textslice_is_zero_copy_and_displays line_and_byte_slice_reads
```

Expected: both `... ok`.

- [ ] **12.5 Update charter.** `crates/text/AGENTS.md` "Public API contract": "`line`/`byte_slice` return a zero-copy `TextSlice<'_>` (`chunks()`/`Display`/`len_bytes`) on both `Buffer` and `Snapshot`; `text()` still returns an owned `String`."

- [ ] **12.6 Commit.**

```
git commit -am "$(cat <<'EOF'
perf(text): zero-copy windowed reads via TextSlice

line/byte_slice return a borrowed TextSlice<'_> (chunks/Display/len_bytes)
instead of allocating a String per call, on both Buffer and Snapshot — the
per-frame read path Phase 2 will hammer (review A6). text() still returns an
owned String. Charter Public API updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 13 — `motion::clip_to_grapheme` (review medium, spec A3)

**Files:** `crates/text/src/motion.rs`, `crates/text/AGENTS.md`.
Implement the missing fifth motion primitive (Phase-1 design §4.3 / spec §5.9): snap an arbitrary byte offset to the nearest grapheme-cluster boundary at or before it. Oracle proptest vs `unicode-segmentation`.

### Steps

- [ ] **13.1 Write the failing test.** Add to `motion.rs` `mod tests`:

```rust
proptest! {
    #[test]
    fn clip_to_grapheme_matches_oracle(doc in "[a-zé€😀\u{0301}\u{200d}]{0,40}", probe in 0usize..200) {
        let b = Buffer::new(&doc);
        // Oracle: the largest grapheme-boundary <= probe (clamped to doc len).
        let p = probe.min(doc.len());
        let bounds: Vec<usize> = std::iter::once(0)
            .chain(doc.grapheme_indices(true).map(|(i, g)| i + g.len()))
            .collect();
        let oracle = *bounds.iter().filter(|&&x| x <= p).last().unwrap_or(&0);
        prop_assert_eq!(b.clip_to_grapheme(probe), oracle);
    }
}

#[test]
fn clip_to_grapheme_basics() {
    let b = Buffer::new("a😀b"); // 'a'(1) + 😀(4) + 'b'(1) = 6 bytes; boundaries 0,1,5,6
    assert_eq!(b.clip_to_grapheme(0), 0);
    assert_eq!(b.clip_to_grapheme(3), 1); // mid-emoji -> snaps left to 1
    assert_eq!(b.clip_to_grapheme(5), 5);
    assert_eq!(b.clip_to_grapheme(99), 6); // clamped to doc end (a boundary)
}
```

- [ ] **13.2 Run, expect FAIL.**

```
cargo test -p lini-text clip_to_grapheme_basics
```

Expected: compile error — `no method named `clip_to_grapheme` found for struct `Buffer``.

- [ ] **13.3 Implement.** Add to `impl Buffer` in `motion.rs` (after `prev_grapheme_boundary`, near line 59):

```rust
    /// Snap `byte` down to the nearest grapheme-cluster boundary at or before it (clamped to the
    /// document end). The fifth motion primitive (Phase-1 design §4.3): used to align a fuzzy
    /// offset (UI click, search hit) onto a grapheme boundary before a caret lands there.
    pub fn clip_to_grapheme(&self, byte: usize) -> usize {
        let len = self.rope().len_bytes();
        let byte = byte.min(len);
        // A grapheme boundary is a superset-aligned char boundary; `prev_grapheme_boundary`
        // returns the boundary strictly before `byte`, so if `byte` is itself a boundary we keep
        // it, else we step back one grapheme.
        if byte == len || self.is_grapheme_boundary(byte) {
            byte
        } else {
            self.prev_grapheme_boundary(byte)
        }
    }

    /// Whether `byte` sits exactly on a grapheme-cluster boundary.
    fn is_grapheme_boundary(&self, byte: usize) -> bool {
        if byte == 0 {
            return true;
        }
        // `next_grapheme_boundary(prev_boundary) == byte` iff `byte` is a boundary.
        self.next_grapheme_boundary(self.prev_grapheme_boundary(byte)) == byte
    }
```

(Reuses the existing `next_grapheme_boundary`/`prev_grapheme_boundary` — no new windowing logic, honoring DRY.)

- [ ] **13.4 Run, expect PASS.**

```
cargo test -p lini-text clip_to_grapheme_basics clip_to_grapheme_matches_oracle
```

Expected: both `... ok`.

- [ ] **13.5 Update charter.** `crates/text/AGENTS.md` "Public API contract": add `clip_to_grapheme` to the listed motion primitives.

- [ ] **13.6 Commit.**

```
git commit -am "$(cat <<'EOF'
feat(text): implement motion::clip_to_grapheme

Snaps an arbitrary byte offset down to the nearest grapheme-cluster boundary
(the fifth motion primitive from the Phase-1 design, silently missing per the
review). Oracle proptest against unicode-segmentation. Charter Public API
updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 14 — `Section` encapsulation (review medium K3)

**Files:** `crates/text/src/lib.rs`, `crates/text/src/change.rs`, `crates/text/AGENTS.md`.
Stop re-exporting `Section` (it is an internal encoding per the charter); add a checked constructor and an `is_well_formed()` invariant + proptest (spec §5.10).

Current `lib.rs:23`: `pub use change::{ChangeSet, Section};`. `Section` is `pub enum`.

### Steps

- [ ] **14.1 Write the failing test.** Add to `change.rs` `mod tests`:

```rust
proptest! {
    #[test]
    fn replace_output_is_well_formed(doc in "[a-z]{0,30}", a in 0usize..30, b in 0usize..30, ins in "[a-z]{0,6}") {
        let len = doc.len();
        let (s, e) = (a.min(b).min(len), a.max(b).min(len));
        let c = ChangeSet::replace(len, s..e, &ins).unwrap();
        prop_assert!(c.is_well_formed(), "replace produced an ill-formed change-set: {:?}", c);
    }
}

#[test]
fn ill_formed_change_set_is_detected() {
    // Two consecutive Inserts at the same old offset violate "at most one Insert per old offset".
    let bad = ChangeSet { sections: vec![Section::Insert("a".into()), Section::Insert("b".into())] };
    assert!(!bad.is_well_formed());
}
```

And add a compile-time guard that `Section` is no longer re-exported — in `lib.rs` tests is awkward; instead verify in this task that `lini_text::Section` does not resolve. Document it in the commit; the proptest above is the behavioral gate.

- [ ] **14.2 Run, expect FAIL.**

```
cargo test -p lini-text replace_output_is_well_formed ill_formed_change_set_is_detected
```

Expected: compile error — `no method named `is_well_formed` found for struct `ChangeSet``.

- [ ] **14.3 Implement.** Add `is_well_formed` to `impl ChangeSet` in `change.rs` (after `compose`):

```rust
    /// Whether these sections satisfy the well-formedness invariant `replace`/`compose` maintain:
    /// no two consecutive sections of the same kind (they would have been merged), and at most one
    /// `Insert` per old offset (an `Insert` is never directly followed by another `Insert`). Used
    /// to assert the algebra's output and to gate any future checked builder.
    pub(crate) fn is_well_formed(&self) -> bool {
        let mut prev: Option<&Section> = None;
        for sec in &self.sections {
            // Empty sections are never well-formed (the constructors drop them).
            match sec {
                Section::Keep(0) | Section::Remove(0) => return false,
                Section::Insert(t) if t.is_empty() => return false,
                _ => {}
            }
            if let Some(p) = prev {
                let same_kind = matches!(
                    (p, sec),
                    (Section::Keep(_), Section::Keep(_))
                        | (Section::Remove(_), Section::Remove(_))
                        | (Section::Insert(_), Section::Insert(_))
                );
                if same_kind {
                    return false;
                }
            }
            prev = Some(sec);
        }
        true
    }
```

Drop the `Section` re-export in `lib.rs` (line 23):

```rust
mod change;
pub use change::ChangeSet;
```

`Section` stays `pub enum` *within* `change.rs` for the module's own tests, but is no longer reachable from outside the crate. (No external crate consumes it yet — Phase 1.5 is pre-Phase-2 — so this is non-breaking.)

- [ ] **14.4 Run, expect PASS.**

```
cargo test -p lini-text replace_output_is_well_formed ill_formed_change_set_is_detected
cargo build -p lini-text
```

Expected: tests `... ok`; `lini_text::Section` is no longer part of the public API (verify with `cargo doc -p lini-text` showing no `Section` re-export at crate root).

- [ ] **14.5 Update charter.** `crates/text/AGENTS.md`:
  - "Public API contract": change `ChangeSet`/`Section` to just `ChangeSet` (note: "the `Section` encoding is crate-private; `ChangeSet` exposes only safe constructors").
  - "Invariants": "`ChangeSet` sections are always well-formed (no empty or adjacent same-kind sections; at most one `Insert` per old offset), maintained by `replace`/`compose` and asserted by `is_well_formed`."

- [ ] **14.6 Commit.**

```
git commit -am "$(cat <<'EOF'
refactor(text): make Section crate-private and assert well-formedness

Section is no longer re-exported from the crate root (it is an internal
encoding per the charter; a downstream crate could otherwise hand-build a
malformed ChangeSet — review K3). Adds ChangeSet::is_well_formed and a proptest
that replace's output always satisfies it. Charter Public API and Invariants
updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 15 — Test-gap closures (review T3/T4/T5) + 1024-case keystone gate

**Files:** `crates/text/src/buffer.rs`, `crates/text/src/selection.rs`, `crates/text/src/change.rs`, `crates/text/AGENTS.md`.
Closes the remaining test gaps the earlier tasks didn't already cover: a `redo` round-trip proptest incl. multibyte (T4); a multi-range `Selection` mapping + merge-after-map proptest (T5); and raises the keystone suites to **1024 cases** (T3, spec §10).

### Steps

- [ ] **15.1 Write the failing tests.**

In `buffer.rs` `mod tests` — redo round-trip with multibyte:

```rust
proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(1024))]
    #[test]
    fn redo_round_trips_multibyte(doc in "[a-zé€😀]{0,20}", inserts in proptest::collection::vec(("[a-zé€]{0,3}", 0usize..200), 0..6)) {
        use crate::{Origin, Transaction};
        let mut b = Buffer::new(&doc);
        let mut snaps = vec![b.text()];
        for (ins, at) in &inserts {
            let len = b.len_bytes();
            // snap `at` to a char boundary in the current buffer text.
            let txt = b.text();
            let mut pos = (*at).min(len);
            while !txt.is_char_boundary(pos) { pos -= 1; }
            b.apply(Transaction::edit(len, pos..pos, ins, Origin::Command).unwrap()).unwrap();
            snaps.push(b.text());
        }
        // Undo all the way, then redo all the way; each redo restores the recorded snapshot.
        while b.undo() {}
        proptest::prop_assert_eq!(b.text(), &snaps[0]);
        let mut i = 1;
        while b.redo() {
            proptest::prop_assert_eq!(b.text(), &snaps[i]);
            i += 1;
        }
    }
}
```

In `selection.rs` `mod tests` — multi-range mapping + merge-after-map:

```rust
proptest! {
    #![proptest_config(ProptestConfig::with_cases(1024))]
    #[test]
    fn multi_range_mapping_stays_sorted_and_merged(
        starts in proptest::collection::vec(0usize..30, 1..5), at in 0usize..30, ins in "[a-z]{0,6}"
    ) {
        let ranges: Vec<SelectionRange> = starts.iter().map(|&s| SelectionRange { anchor: s, head: s + 1 }).collect();
        let sel = Selection::new(ranges, 0);
        let max_len = 40;
        let pos = at.min(max_len);
        let c = ChangeSet::replace(max_len, pos..pos, &ins).unwrap();
        let mapped = sel.map(&c);
        // After mapping, ranges remain sorted by start and non-overlapping (Selection::new invariant).
        let r = mapped.ranges();
        for w in r.windows(2) {
            prop_assert!(w[0].min() <= w[1].min(), "not sorted: {:?}", r);
            prop_assert!(w[0].max() <= w[1].min(), "overlap after map: {:?}", r);
        }
    }
}
```

- [ ] **15.2 Run, expect FAIL.**

```
cargo test -p lini-text redo_round_trips_multibyte multi_range_mapping_stays_sorted_and_merged
```

Expected initially: these test names do not exist → the gap is the red. Add them; if `redo_round_trips_multibyte` fails it reveals a redo/multibyte defect to fix (it should pass on the hardened core). `multi_range_mapping_stays_sorted_and_merged` must pass given `Selection::new`'s merge.

- [ ] **15.3 Implement.** No production change expected — these are gap-closing tests. Additionally, raise the keystone suites (`incremental_apply_equals_materialized_oracle`, `compose_equals_sequential_apply`, `multibyte_invert_round_trips`, `caret_follows_typed_text`) to 1024 cases by adding `#![proptest_config(ProptestConfig::with_cases(1024))]` at the top of each `proptest! { … }` block that wraps a keystone property (or set `PROPTEST_CASES=1024` in the suite). Keep cheaper suites at the default to bound CI time.

- [ ] **15.4 Run, expect PASS.**

```
cargo test -p lini-text
```

Expected: full suite green; keystone suites visibly run 1024 cases (no regression).

- [ ] **15.5 Update charter.** `crates/text/AGENTS.md` "Tests": "Keystone proptest suites (apply-equivalence, compose, invert, caret, redo) run at 1024 cases."

- [ ] **15.6 Commit.**

```
git commit -am "$(cat <<'EOF'
test(text): close redo/selection test gaps and raise keystone suites to 1024

Adds a multibyte redo round-trip proptest (review T4) and a multi-range
selection mapping/merge-after-map proptest (review T5), and raises the keystone
proptest suites to 1024 cases (review T3: they ran at the default 256). Charter
Tests section updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 16 — `core::latency` value types (spec §6, D5)

**Files:** `crates/core/src/latency.rs` (new), `crates/core/src/lib.rs`, `crates/core/AGENTS.md`.
Pure `DurationNanos` newtype + `LatencyHistogram` (log-bucketed: `record`, `percentile`, `merge`), deterministic (no clock). Unit + proptests. Updates `crates/core/AGENTS.md` Public API in the **same** commit.

### Steps

- [ ] **16.1 Write the failing test.** Create `crates/core/src/latency.rs` test scaffold by writing the tests first (they reference the not-yet-written types). Put at the bottom of the new file:

```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn percentile_of_uniform_samples() {
        let mut h = LatencyHistogram::new();
        for ns in 0..1000u64 {
            h.record(DurationNanos(ns * 1000)); // 0..1ms in 1µs steps
        }
        // p100 is at least the max bucket's lower bound; p0 is the min.
        assert!(h.percentile(100.0) >= DurationNanos(0));
        assert!(h.percentile(50.0) <= h.percentile(100.0));
        assert!(h.percentile(0.0) <= h.percentile(50.0));
    }

    #[test]
    fn merge_sums_counts() {
        let mut a = LatencyHistogram::new();
        let mut b = LatencyHistogram::new();
        a.record(DurationNanos(1_000));
        b.record(DurationNanos(1_000));
        b.record(DurationNanos(8_000_000)); // ~8ms
        a.merge(&b);
        assert_eq!(a.count(), 3);
    }

    proptest! {
        #[test]
        fn percentile_is_monotonic(samples in proptest::collection::vec(0u64..20_000_000, 1..200)) {
            let mut h = LatencyHistogram::new();
            for s in &samples { h.record(DurationNanos(*s)); }
            let (p50, p90, p99) = (h.percentile(50.0), h.percentile(90.0), h.percentile(99.0));
            prop_assert!(p50 <= p90);
            prop_assert!(p90 <= p99);
        }

        #[test]
        fn merge_is_commutative_in_count(xs in proptest::collection::vec(0u64..20_000_000, 0..50), ys in proptest::collection::vec(0u64..20_000_000, 0..50)) {
            let build = |v: &[u64]| { let mut h = LatencyHistogram::new(); for s in v { h.record(DurationNanos(*s)); } h };
            let mut ab = build(&xs); ab.merge(&build(&ys));
            let mut ba = build(&ys); ba.merge(&build(&xs));
            prop_assert_eq!(ab.count(), ba.count());
        }
    }
}
```

- [ ] **16.2 Run, expect FAIL.**

```
cargo test -p lini-core percentile_of_uniform_samples
```

Expected: `error[E0432]: unresolved import` / module `latency` not declared, and the types don't exist.

- [ ] **16.3 Implement.** Add the production types to the top of `crates/core/src/latency.rs`:

```rust
//! Pure latency value types: a nanosecond duration newtype and a deterministic, clock-free
//! log-bucketed histogram. Wall-clock *sampling* lives in the perf harness / GPUI frame loop —
//! `core` stays pure (a caller injects already-measured durations).

/// A duration in nanoseconds. The unit of the 8.33 ms/frame (120 Hz) latency budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DurationNanos(pub u64);

/// The number of log-spaced buckets. Bucket `i` covers `[2^i, 2^(i+1))` nanoseconds; bucket 0
/// also captures 0. 64 buckets span 1 ns … ~584 years, covering any realistic frame time.
const BUCKET_COUNT: usize = 64;

/// A deterministic, allocation-light latency histogram with log-spaced buckets. No clock: callers
/// `record` already-measured [`DurationNanos`]. Supports `percentile` and `merge` for aggregating
/// per-thread histograms (spec §6).
#[derive(Debug, Clone)]
pub struct LatencyHistogram {
    buckets: [u64; BUCKET_COUNT],
    total: u64,
}

impl Default for LatencyHistogram {
    fn default() -> Self {
        Self::new()
    }
}

impl LatencyHistogram {
    /// A new, empty histogram.
    pub fn new() -> Self {
        Self {
            buckets: [0; BUCKET_COUNT],
            total: 0,
        }
    }

    /// The bucket index for a duration: `floor(log2(ns))`, clamped to the last bucket. 0 → bucket 0.
    fn bucket_of(d: DurationNanos) -> usize {
        if d.0 == 0 {
            0
        } else {
            // 63 - leading_zeros == floor(log2). u64::leading_zeros is exact and clock-free.
            ((u64::BITS - 1 - d.0.leading_zeros()) as usize).min(BUCKET_COUNT - 1)
        }
    }

    /// The inclusive lower bound (in ns) of bucket `i` — the value `percentile` reports.
    fn bucket_lower_bound(i: usize) -> DurationNanos {
        if i == 0 {
            DurationNanos(0)
        } else {
            DurationNanos(1u64 << i)
        }
    }

    /// Record a measured duration.
    pub fn record(&mut self, d: DurationNanos) {
        self.buckets[Self::bucket_of(d)] += 1;
        self.total += 1;
    }

    /// Total number of recorded samples.
    pub fn count(&self) -> u64 {
        self.total
    }

    /// The `p`-th percentile (`0.0..=100.0`) as the lower bound of the bucket it falls in. Returns
    /// `DurationNanos(0)` for an empty histogram. Clock-free and deterministic.
    pub fn percentile(&self, p: f64) -> DurationNanos {
        if self.total == 0 {
            return DurationNanos(0);
        }
        let p = p.clamp(0.0, 100.0);
        // The rank of the target sample (1-based), rounded up.
        let target = ((p / 100.0) * self.total as f64).ceil().max(1.0) as u64;
        let mut cumulative = 0u64;
        for (i, &c) in self.buckets.iter().enumerate() {
            cumulative += c;
            if cumulative >= target {
                return Self::bucket_lower_bound(i);
            }
        }
        // Unreachable on a non-empty histogram, but stay total.
        Self::bucket_lower_bound(BUCKET_COUNT - 1)
    }

    /// Merge another histogram into this one (sums per-bucket counts). Used to aggregate
    /// per-thread samples into a global view.
    pub fn merge(&mut self, other: &LatencyHistogram) {
        for (slot, &c) in self.buckets.iter_mut().zip(other.buckets.iter()) {
            *slot += c;
        }
        self.total += other.total;
    }
}
```

Register in `crates/core/src/lib.rs`:

```rust
//! `lini-core` — the dependency-free vocabulary (positions, bias, offsets) shared across Lini.
//! See `AGENTS.md` for this crate's charter.

pub mod position;
pub use position::{Bias, ByteOffset, CharOffset, Point, Utf16Offset};

pub mod latency;
pub use latency::{DurationNanos, LatencyHistogram};
```

Add `proptest` as a dev-dependency to `crates/core/Cargo.toml` if not present:

```toml
[dev-dependencies]
proptest = "1"
```

- [ ] **16.4 Run, expect PASS.**

```
cargo test -p lini-core
```

Expected: `percentile_of_uniform_samples ... ok`, `merge_sums_counts ... ok`, `percentile_is_monotonic ... ok`, `merge_is_commutative_in_count ... ok`. Coverage stays ≥90%.

- [ ] **16.5 Update charter.** `crates/core/AGENTS.md` in the **same commit**:
  - "Purpose": append "Plus pure latency value types (`DurationNanos`, `LatencyHistogram`) — deterministic aggregation only; the clock is injected by callers, so `core` stays pure."
  - "Public API contract": add "`DurationNanos(u64)` and `LatencyHistogram` (`new`, `record`, `percentile`, `merge`, `count`) — log-bucketed, clock-free."
  - "Invariants": clarify the no-clock rule allows these because they take already-measured durations.

- [ ] **16.6 Commit.**

```
git commit -am "$(cat <<'EOF'
feat(core): add pure latency value types (DurationNanos, LatencyHistogram)

A nanosecond duration newtype and a deterministic, clock-free log-bucketed
histogram (record/percentile/merge) — the pure half of the 8.33 ms latency
budget instrumentation (spec §6, D5). No clock: callers inject already-measured
durations, keeping core pure. Charter Purpose/Public API updated in the same
change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 17 — Perf harness: bench + scaling gate + `cargo xtask perf` (spec §6, gate §11.1)

**Files:** `crates/text/benches/edits.rs`, `crates/text/src/change.rs` (scaling-gate test), `xtask/src/perf.rs` (new), `xtask/src/main.rs`.
Adds the `apply_into_1mb` criterion bench; the deterministic scaling-gate test (bytes-moved counter identical for N vs 100·N); and a `cargo xtask perf` subcommand.

### Steps

- [ ] **17.1 Write the failing tests.**

Scaling gate — add to `change.rs` `mod tests` (uses the task-5 probe):

```rust
#[test]
fn apply_into_is_o_edit_independent_of_size() {
    // The same one-char insert into buffers of size N and 100*N must move the SAME byte count.
    let measure = |n: usize| -> usize {
        let rope = ropey::Rope::from_str(&"x".repeat(n));
        let c = ChangeSet::replace(n, n / 2..n / 2, "y").unwrap();
        let mut out = rope.clone();
        probe_reset();
        c.apply_into(&mut out).unwrap();
        probe_read()
    };
    let small = measure(1_000);
    let big = measure(100_000);
    assert_eq!(small, big, "apply_into bytes-moved scales with document size");
    assert_eq!(small, 1, "a one-byte insert moves exactly one byte");
}
```

Criterion bench — rewrite `crates/text/benches/edits.rs`:

```rust
//! Edit-throughput micro-bench for the buffer (the editor's hottest path).
#![allow(missing_docs)]

use criterion::{criterion_group, criterion_main, Criterion};
use lini_text::{Buffer, Origin, Transaction};

/// The original "grow from empty" bench (kept for continuity).
fn bench_inserts(c: &mut Criterion) {
    c.bench_function("insert_1000_chars", |bencher| {
        bencher.iter(|| {
            let mut b = Buffer::new("");
            for _ in 0..1000usize {
                let len = b.len_bytes();
                if let Ok(tx) = Transaction::edit(len, len..len, "x", Origin::Type) {
                    let _ = b.apply(tx);
                }
            }
            std::hint::black_box(b.len_bytes())
        });
    });
}

/// The case the old bench hid (review C1): insert ONE char into a pre-loaded ~1 MB buffer. With the
/// incremental apply this is O(edit); the criterion wall-time is tracked against the 8.33 ms budget.
fn bench_apply_into_1mb(c: &mut Criterion) {
    let mb = "lorem ipsum dolor sit amet\n".repeat(40_000); // ~1.08 MB
    c.bench_function("apply_into_1mb", |bencher| {
        let base = Buffer::new(&mb);
        bencher.iter(|| {
            let mut b = Buffer::new(&base.text());
            let len = b.len_bytes();
            let mid = len / 2;
            if let Ok(tx) = Transaction::edit(len, mid..mid, "z", Origin::Type) {
                let _ = b.apply(tx);
            }
            std::hint::black_box(b.len_bytes())
        });
    });
}

criterion_group!(benches, bench_inserts, bench_apply_into_1mb);
criterion_main!(benches);
```

`xtask perf` subcommand — add to `xtask/tests/` a thin test is optional; the unit of work is the dispatch. Add a smoke test in `xtask/src/perf.rs` (below) that the command string is well-formed.

- [ ] **17.2 Run, expect FAIL.**

```
cargo test -p lini-text apply_into_is_o_edit_independent_of_size
cargo bench -p lini-text --no-run
```

Expected: the scaling test fails to compile only if `probe_reset`/`probe_read` helpers aren't in scope (they are, from task 5). If run *before* task 5's incremental apply existed, `small != big` (the materializing apply moves ~N bytes). On the hardened apply it must pass — so the genuine red is that the test does not yet exist / the bench target `apply_into_1mb` is unknown.

- [ ] **17.3 Implement.** Create `xtask/src/perf.rs`:

```rust
//! `cargo xtask perf`: run the criterion edit benches and print a budget reminder. Informational,
//! not a hard gate — the hard CI assertion is the deterministic scaling test in `lini-text`.

use std::process::{Command, ExitCode};

/// The 8.33 ms/frame (120 Hz) budget, in milliseconds, reported alongside the bench run.
const FRAME_BUDGET_MS: f64 = 8.33;

/// Run `cargo bench -p lini-text` and print the budget context.
pub fn run() -> ExitCode {
    eprintln!("perf: frame budget is {FRAME_BUDGET_MS} ms/frame (120 Hz); see criterion output below");
    let status = Command::new("cargo")
        .args(["bench", "-p", "lini-text"])
        .status();
    match status {
        Ok(s) if s.success() => {
            eprintln!("perf: benches complete (compare apply_into_1mb against the {FRAME_BUDGET_MS} ms budget)");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("perf: `cargo bench -p lini-text` failed");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    #[test]
    fn frame_budget_is_120hz() {
        // 1000ms / 120Hz == 8.33ms (to 2dp).
        assert!((super::FRAME_BUDGET_MS - (1000.0 / 120.0)).abs() < 0.01);
    }
}
```

Register in `xtask/src/main.rs`: add `mod perf;` (after `mod new_crate;`, line 6) and a dispatch arm (after the `Some("bench") => bench::run(),` arm, line 57):

```rust
        Some("perf") => perf::run(),
```

Update the two usage strings (lines 64 and the `None` arm) to include `perf`:

```rust
            eprintln!(
                "usage: cargo xtask <preflight|check|new-crate|book|commit-lint|coverage|bench|perf>"
            );
```

- [ ] **17.4 Run, expect PASS.**

```
cargo test -p lini-text apply_into_is_o_edit_independent_of_size
cargo test -p xtask frame_budget_is_120hz
cargo bench -p lini-text --no-run
cargo run -p xtask -- perf   # runs the benches; informational
```

Expected: scaling test `... ok` (`small == big == 1`); xtask budget test `... ok`; both bench targets compile; `xtask perf` exits 0.

- [ ] **17.5 Update charter.** `crates/text/AGENTS.md` "Tests": "A deterministic scaling gate (`apply_into_is_o_edit_independent_of_size`) proves `apply` is O(edit); the `apply_into_1mb` criterion bench tracks wall-time against the 8.33 ms budget." (`core`'s charter was handled in task 16.) No new public API in `lini-text`, so no Public API edit.

- [ ] **17.6 Commit.**

```
git commit -am "$(cat <<'EOF'
perf(text): add the 1MB bench, O(edit) scaling gate, and xtask perf

Adds apply_into_1mb (insert one char into a pre-loaded ~1MB buffer — the case
the old bench hid, review C1), a deterministic scaling-gate test asserting the
bytes-moved probe is identical for N and 100*N (proving O(edit), spec §6/§11.1),
and a `cargo xtask perf` subcommand that runs the benches with the 8.33 ms
budget context. Charter Tests updated in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 18 — Governance: per-crate adjacency allow-list (review H5)

**Files:** `xtask/src/preflight.rs`.
Replace the coarse numeric `LAYERS` rule with an explicit per-crate adjacency allow-list mirroring the AGENTS.md arrows (spec §7 H5). Keep the numeric `layer_of` as a redundant sanity check. Tests: `editor→fs` and `search→text` are flagged; `text→core` passes.

Current `preflight.rs:257–347`: `LAYERS`, `layer_of`, `check_layering` (uses `to_layer < from_layer`).

### Steps

- [ ] **18.1 Write the failing test.** Add to `preflight.rs` `mod tests` (reuses the `crate_with_dep` helper at line 577):

```rust
#[test]
fn forbidden_per_crate_edge_editor_to_fs_is_flagged() {
    let d = TempDir::new().unwrap();
    let root = d.path();
    crate_with_dep(root, "core", &[]);
    crate_with_dep(root, "fs", &["core"]);
    // editor is allowed core/text/syntax/commands, NOT fs — even though fs is a lower layer.
    crate_with_dep(root, "editor", &["core", "fs"]);
    let vs = check_layering_only(root);
    assert!(
        vs.iter().any(|v| v.0.contains("editor") && v.0.contains("fs") && v.0.contains("not allowed")),
        "got {vs:?}"
    );
}

#[test]
fn forbidden_per_crate_edge_search_to_text_is_flagged() {
    let d = TempDir::new().unwrap();
    let root = d.path();
    crate_with_dep(root, "core", &[]);
    crate_with_dep(root, "text", &["core"]);
    // search is allowed core/fs, NOT text.
    crate_with_dep(root, "search", &["core", "text"]);
    let vs = check_layering_only(root);
    assert!(
        vs.iter().any(|v| v.0.contains("search") && v.0.contains("text") && v.0.contains("not allowed")),
        "got {vs:?}"
    );
}

#[test]
fn allowed_per_crate_edge_text_to_core_passes() {
    let d = TempDir::new().unwrap();
    let root = d.path();
    crate_with_dep(root, "core", &[]);
    crate_with_dep(root, "text", &["core"]);
    let vs = check_layering_only(root);
    assert!(!vs.iter().any(|v| v.0.contains("text") && v.0.contains("core")), "got {vs:?}");
}
```

- [ ] **18.2 Run, expect FAIL.**

```
cargo test -p xtask forbidden_per_crate_edge_editor_to_fs_is_flagged
```

Expected: FAIL — the current numeric rule allows `editor`(L4)→`fs`(L1) because `1 < 4`; no "not allowed" violation is produced. Assertion fails (`got []`).

- [ ] **18.3 Implement.** Add the adjacency table above `LAYERS` (line 257) and route `check_layering` through it. Add:

```rust
/// The explicit per-crate internal-dependency allow-list, mirroring the AGENTS.md layering arrows.
/// An internal dep NOT in the source crate's allowed set is a violation — even if it points to a
/// lower numeric layer (review H5: the coarse numeric rule let `editor→fs`, `search→text` pass).
/// AGENTS.md §"The layering law" is the source of truth; this table is reconciled against it.
const CRATE_DEPS: &[(&str, &[&str])] = &[
    ("core", &[]),
    ("text", &["core"]),
    ("fs", &["core"]),
    ("config", &["core"]),
    ("syntax", &["core", "text"]),
    ("search", &["core", "fs"]),
    ("commands", &["core", "config"]),
    ("extension", &["core", "config", "commands"]),
    ("editor", &["core", "text", "syntax", "commands"]),
    (
        "workbench",
        &["core", "text", "fs", "config", "search", "commands", "editor", "extension"],
    ),
    ("lini", &["workbench", "editor", "config"]),
];

/// The allowed internal deps for `crate_name`, if it is a known crate.
fn allowed_deps_of(crate_name: &str) -> Option<&'static [&'static str]> {
    CRATE_DEPS
        .iter()
        .find(|(n, _)| *n == crate_name)
        .map(|(_, deps)| *deps)
}
```

Replace the per-dep loop in `check_layering` (lines 318–345) so the adjacency check is primary and the numeric check is a redundant sanity assertion:

```rust
        // The adjacency allow-list is the primary rule.
        let Some(allowed) = allowed_deps_of(&name) else {
            out.push(Violation(format!(
                "crate `{name}` has internal deps but no entry in CRATE_DEPS (add it)"
            )));
            continue;
        };
        let charter = std::fs::read_to_string(dir.join("AGENTS.md")).unwrap_or_default();
        for internal in &internal_deps {
            let internal = internal.as_str();
            if !allowed.contains(&internal) {
                out.push(Violation(format!(
                    "layering violation: crate `{name}` depends on `{internal}`, which is not allowed (allowed: {allowed:?})"
                )));
            }
            // Redundant numeric sanity check: a strictly-lower layer must still hold for any
            // allowed edge. This can only ever AGREE with the allow-list; a disagreement is a bug
            // in one of the two tables and is surfaced loudly.
            if let (Some(from), Some(to)) = (layer_of(&name), layer_of(internal)) {
                if to >= from {
                    out.push(Violation(format!(
                        "layering sanity: crate `{name}` (L{from}) -> `{internal}` (L{to}) is not strictly downward (CRATE_DEPS and LAYERS disagree)"
                    )));
                }
            }
            // Drift check (tightened in task 21).
            if !charter.contains(&format!("lini-{internal}")) && !charter.contains(internal) {
                out.push(Violation(format!(
                    "crate `{name}` depends on `{internal}` but its charter 'Allowed dependencies' does not mention it"
                )));
            }
        }
```

Add the missing crates to `LAYERS` so the redundant check covers them (line 259):

```rust
const LAYERS: &[(&str, u8)] = &[
    ("core", 0),
    ("text", 1),
    ("fs", 1),
    ("config", 1),
    ("syntax", 2),
    ("search", 2),
    ("commands", 2),
    ("extension", 3),
    ("editor", 4),
    ("workbench", 5),
    ("lini", 6),
];
```

Update the existing `forbidden_sideways_layer_edge_is_flagged` test (line 603): `config→text` is now caught by the adjacency rule (config allows only core), so the assertion still holds (the message now contains "not allowed"); adjust the substring check from generic to tolerant of either message, or update to assert `"config"` and `"text"` co-occur (kept). The `unregistered_crate_with_internal_dep_is_flagged` test (line 677) now expects "no entry in CRATE_DEPS" — update its needle from `"no declared layer"` to `"CRATE_DEPS"`.

- [ ] **18.4 Run, expect PASS.**

```
cargo test -p xtask forbidden_per_crate_edge_editor_to_fs_is_flagged forbidden_per_crate_edge_search_to_text_is_flagged allowed_per_crate_edge_text_to_core_passes
cargo test -p xtask
```

Expected: the new tests `... ok`; the updated legacy tests `... ok`. Real `cargo xtask preflight` against the live repo (only `core`+`text` exist) still `preflight: ok` (`text→core` is allowed).

- [ ] **18.5 Commit.**

```
git commit -am "$(cat <<'EOF'
refactor(xtask): enforce per-crate layering adjacency, not coarse layers

Replaces the numeric "strictly lower layer" rule with an explicit per-crate
CRATE_DEPS allow-list mirroring the AGENTS.md arrows, so edges like editor->fs
and search->text are flagged despite pointing to a lower layer (review H5). The
numeric layer_of check is retained as a redundant sanity assertion. Tests pin
the editor->fs and search->text rejections and the text->core pass.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 19 — Governance: complete dependency extraction (review H6)

**Files:** `xtask/src/preflight.rs`.
Recurse `[target.'cfg(..)'.{dependencies,dev-dependencies,build-dependencies}]` and resolve each dep by **package name** (`package = "lini-…"` when present, else the table key) before the `lini-` test (spec §7 H6). Fixtures for both evasions.

Current `preflight.rs:297–308`: reads only the three top-level dep tables, keyed by the raw `lini-` table-key prefix.

### Steps

- [ ] **19.1 Write the failing tests.** Add to `preflight.rs` `mod tests`:

```rust
#[test]
fn target_specific_internal_dep_is_governed() {
    let d = TempDir::new().unwrap();
    let root = d.path();
    crate_with_dep(root, "text", &[]); // L1
    // core (L0) hides an upward dep on text under a [target.*] table.
    let cdir = root.join("crates/core");
    std::fs::create_dir_all(cdir.join("src")).unwrap();
    std::fs::write(
        cdir.join("Cargo.toml"),
        "[package]\nname=\"lini-core\"\nversion=\"0.0.0\"\n\n[target.'cfg(unix)'.dependencies]\nlini-text = { path = \"../text\" }\n",
    ).unwrap();
    let mut charter = String::new();
    for s in REQUIRED_CHARTER_SECTIONS {
        charter.push_str(&format!("## {s}\n\n"));
        if *s == "Allowed dependencies" { charter.push_str("- lini-text\n\n"); } else { charter.push_str("body\n\n"); }
    }
    std::fs::write(cdir.join("AGENTS.md"), charter).unwrap();
    let vs = check_layering_only(root);
    assert!(
        vs.iter().any(|v| v.0.contains("core") && v.0.contains("text")),
        "target-table evasion missed: {vs:?}"
    );
}

#[test]
fn renamed_internal_dep_is_governed() {
    let d = TempDir::new().unwrap();
    let root = d.path();
    crate_with_dep(root, "text", &[]); // L1
    // core depends on text but renames the table key to hide the lini- prefix.
    let cdir = root.join("crates/core");
    std::fs::create_dir_all(cdir.join("src")).unwrap();
    std::fs::write(
        cdir.join("Cargo.toml"),
        "[package]\nname=\"lini-core\"\nversion=\"0.0.0\"\n\n[dependencies]\nrenamed = { package = \"lini-text\", path = \"../text\" }\n",
    ).unwrap();
    let mut charter = String::new();
    for s in REQUIRED_CHARTER_SECTIONS {
        charter.push_str(&format!("## {s}\n\n"));
        if *s == "Allowed dependencies" { charter.push_str("- lini-text\n\n"); } else { charter.push_str("body\n\n"); }
    }
    std::fs::write(cdir.join("AGENTS.md"), charter).unwrap();
    let vs = check_layering_only(root);
    assert!(
        vs.iter().any(|v| v.0.contains("core") && v.0.contains("text")),
        "rename evasion missed: {vs:?}"
    );
}
```

- [ ] **19.2 Run, expect FAIL.**

```
cargo test -p xtask target_specific_internal_dep_is_governed renamed_internal_dep_is_governed
```

Expected: both FAIL — the current extraction reads neither `[target.*]` tables nor `package =` renames, so no violation is produced (`got []`).

- [ ] **19.3 Implement.** Replace the dep-collection block in `check_layering` (lines 297–308) with a helper call, and add the helper. The collection block becomes:

```rust
        let mut internal_deps: std::collections::BTreeSet<String> =
            std::collections::BTreeSet::new();
        collect_internal_deps(&manifest, &mut internal_deps);
```

Add (near `layer_of`):

```rust
/// Collect every internal (`lini-*`) dependency of a manifest by its *package name*, recursing into
/// `[target.'cfg(..)'.{dependencies,dev-dependencies,build-dependencies}]` as well as the three
/// top-level tables. Each dep resolves to its package name: `package = "lini-…"` when present, else
/// the table key (review H6: `[target.*]` tables and renamed deps both evaded the old scan).
fn collect_internal_deps(
    manifest: &toml::Table,
    out: &mut std::collections::BTreeSet<String>,
) {
    /// Scan one `[*dependencies]` table, resolving each entry to its package name.
    fn scan_table(t: &toml::Table, out: &mut std::collections::BTreeSet<String>) {
        for (key, val) in t {
            // The effective package name is `package = "…"` if given, else the table key.
            let pkg = val
                .as_table()
                .and_then(|d| d.get("package"))
                .and_then(|p| p.as_str())
                .unwrap_or(key.as_str());
            if let Some(internal) = pkg.strip_prefix("lini-") {
                out.insert(internal.to_string());
            }
        }
    }
    for table_name in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(t) = manifest.get(table_name).and_then(|d| d.as_table()) {
            scan_table(t, out);
        }
    }
    // Recurse into [target.'cfg(..)'.{...}] tables.
    if let Some(target) = manifest.get("target").and_then(|t| t.as_table()) {
        for cfg in target.values() {
            if let Some(cfg_t) = cfg.as_table() {
                for table_name in ["dependencies", "dev-dependencies", "build-dependencies"] {
                    if let Some(t) = cfg_t.get(table_name).and_then(|d| d.as_table()) {
                        scan_table(t, out);
                    }
                }
            }
        }
    }
}
```

- [ ] **19.4 Run, expect PASS.**

```
cargo test -p xtask target_specific_internal_dep_is_governed renamed_internal_dep_is_governed
cargo test -p xtask
```

Expected: both new tests `... ok`; all pre-existing layering tests (top-level deps, dev-deps) still `ok`.

- [ ] **19.5 Commit.**

```
git commit -am "$(cat <<'EOF'
refactor(xtask): govern target-specific and renamed internal deps

The layering scan now recurses [target.'cfg(..)'.{dependencies,dev,build}]
tables and resolves each dep by its package name (`package =` else the table
key) before the lini- test, closing the two trivial evasions in review H6.
Fixtures pin both the target-table and the rename case.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 20 — Governance: hook hardening (review H7 + G4)

**Files:** `.claude/hooks/create-first.sh`, `xtask/tests/hook.rs`.
Realpath-canonicalize + case-correct prefix compare (spec §7 H7), add `Bash` to the matched tools (shell redirection into a charterless crate is gated), and add `Crates/`-variant + Bash-redirection tests.

Current `create-first.sh:24–30`: `crates = os.path.join(root, "crates") + os.sep`; `ap = ... normpath(...)`; `ap.startswith(crates)` — case-sensitive, no realpath; matcher reads only `file_path`/`notebook_path`/`edits`.

### Steps

- [ ] **20.1 Write the failing tests.** Add to `xtask/tests/hook.rs`:

```rust
#[test]
fn blocks_case_variant_crates_prefix() {
    // On the case-insensitive macOS FS, `Crates/...` resolves to the same dir as `crates/...`.
    assert_eq!(
        run_hook(r#"{"tool_input":{"file_path":"Crates/ghost/src/lib.rs"}}"#),
        2
    );
}

#[test]
fn blocks_bash_redirection_into_charterless_crate() {
    // A Bash tool call that writes a crate file via redirection must be gated.
    assert_eq!(
        run_hook(r#"{"tool_input":{"command":"echo x > crates/ghost/src/lib.rs"}}"#),
        2
    );
}

#[test]
fn allows_bash_command_outside_crates() {
    assert_eq!(
        run_hook(r#"{"tool_input":{"command":"cargo test --workspace"}}"#),
        0
    );
}
```

- [ ] **20.2 Run, expect FAIL.**

```
cargo test -p xtask --test hook blocks_case_variant_crates_prefix blocks_bash_redirection_into_charterless_crate
```

Expected: both FAIL (return 0, not 2). `Crates/...` doesn't start with the lowercase `crates/` prefix; the matcher never inspects `command`.

- [ ] **20.3 Implement.** Rewrite the Python body in `.claude/hooks/create-first.sh` to (a) canonicalize both the candidate path and the crates dir with `os.path.realpath` and compare case-correctly on macOS by normalizing case, and (b) extract crate-file paths from a Bash `command` via a conservative scan for `crates/<name>/…` tokens. Replace lines 15–40 with:

```bash
ti = d.get("tool_input", {}) or {}
paths = []
if isinstance(ti.get("file_path"), str):
    paths.append(ti["file_path"])
if isinstance(ti.get("notebook_path"), str):
    paths.append(ti["notebook_path"])
for e in ti.get("edits", []) or []:
    if isinstance(e, dict) and isinstance(e.get("file_path"), str):
        paths.append(e["file_path"])
# Bash tool: scan the command for crates/<name>/... path tokens (shell redirection or any write).
import re
cmd = ti.get("command")
if isinstance(cmd, str):
    for m in re.finditer(r"(?:^|[\s=<>\"'(])((?:\./)?[Cc]rates/[^\s\"'<>|;&)]+)", cmd):
        paths.append(m.group(1))

def realcase(p):
    # realpath resolves symlinks and "..", and on a case-insensitive FS returns the on-disk case.
    return os.path.realpath(p)

crates = realcase(os.path.join(root, "crates")) + os.sep
for p in paths:
    ap = realcase(p if os.path.isabs(p) else os.path.join(root, p))
    # Case-insensitive compare guards the macOS case-variant evasion (Crates/ == crates/).
    if not (ap + os.sep).lower().startswith(crates.lower()):
        continue
    crate = ap[len(crates):].split(os.sep, 1)[0]
    charter = os.path.join(root, "crates", crate, "AGENTS.md")
    if realcase(ap) == realcase(charter):
        continue  # authoring/repairing the charter is always allowed
    if not os.path.isfile(charter):
        sys.stderr.write(
            "BLOCKED (create-first): crates/%s/AGENTS.md is missing. Per the Prime Directive, "
            "author the crate charter first (docs/workflows/add-a-crate.md) before editing crate source.\n" % crate
        )
        sys.exit(2)
sys.exit(0)
```

(Note: `realpath` of a non-existent path still resolves the existing prefix and appends the rest, so `crates/ghost/src/lib.rs` resolves correctly even though `ghost` doesn't exist. The `+ os.sep` on `crates` keeps `cratesX/` from matching `crates/` — preserving the existing `allows_sibling_prefix_cratesx` test.)

Also update the hook's settings matcher (if a `matchers` allow-list gates which tools invoke the hook) to include `Bash` — confirm in `.claude/settings*.json`; the spec requires "add `Bash` to the matched tools". If the hook is registered with a `"matcher": "Write|Edit|MultiEdit|NotebookEdit"`, change it to `"Write|Edit|MultiEdit|NotebookEdit|Bash"`.

- [ ] **20.4 Run, expect PASS.**

```
cargo test -p xtask --test hook
```

Expected: the three new tests `... ok`; the existing path-confusion suite (`allows_sibling_prefix_cratesx`, `blocks_dotdot_traversal_into_charterless_crate`, `allows_authoring_the_charter_itself`, etc.) all still `ok`.

- [ ] **20.5 Commit.**

```
git commit -am "$(cat <<'EOF'
fix(xtask): harden create-first hook (realpath, case, Bash redirection)

The hook now realpath-canonicalizes paths and compares the crates/ prefix
case-insensitively, closing the macOS Crates/ case-variant evasion (review H7),
and scans Bash `command` strings for crates/<name>/... write targets so shell
redirection into a charterless crate is gated (review G4). Adds Crates/ and
Bash-redirection tests; the existing path-confusion suite still passes.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 21 — Governance: tighten the doc↔Cargo drift check (review G5)

**Files:** `xtask/src/preflight.rs`.
Tighten the drift check so short crate names can't satisfy it by bare substring (spec §7 G5).

Current `preflight.rs:340`: `if !charter.contains(&format!("lini-{internal}")) && !charter.contains(internal)` — the bare-`internal` fallback means a charter mentioning the name in unrelated prose passes.

### Steps

- [ ] **21.1 Write the failing test.** Add to `preflight.rs` `mod tests`:

```rust
#[test]
fn bare_substring_does_not_satisfy_drift_check() {
    let d = TempDir::new().unwrap();
    let root = d.path();
    crate_with_dep(root, "core", &[]);
    // `text` depends on `core`, but its charter mentions "core" only in unrelated prose
    // ("the core idea"), never as `lini-core`. The tightened check must still flag drift.
    let cdir = root.join("crates/text");
    std::fs::create_dir_all(cdir.join("src")).unwrap();
    std::fs::write(cdir.join("Cargo.toml"), "[package]\nname=\"lini-text\"\nversion=\"0.0.0\"\n\n[dependencies]\nlini-core = { path = \"../core\" }\n").unwrap();
    let mut charter = String::new();
    for s in REQUIRED_CHARTER_SECTIONS {
        charter.push_str(&format!("## {s}\n\n"));
        if *s == "Allowed dependencies" {
            charter.push_str("the core idea is purity\n\n"); // bare "core" in prose, NOT lini-core
        } else {
            charter.push_str("body\n\n");
        }
    }
    std::fs::write(cdir.join("AGENTS.md"), charter).unwrap();
    let vs = check_layering_only(root);
    assert!(
        vs.iter().any(|v| v.0.contains("text") && v.0.contains("charter")),
        "bare-substring drift evasion missed: {vs:?}"
    );
}
```

- [ ] **21.2 Run, expect FAIL.**

```
cargo test -p xtask bare_substring_does_not_satisfy_drift_check
```

Expected: FAIL — the bare `charter.contains("core")` matches "the core idea", so no drift violation is raised (`got []`).

- [ ] **21.3 Implement.** Replace the drift check line (now in the task-18 loop) so only the explicit `lini-<name>` form (the form charters use under "Allowed dependencies") satisfies it:

```rust
            // Drift check: the charter must name the dep in its canonical `lini-<name>` form.
            // (review G5: the old bare-substring fallback let an unrelated prose mention pass.)
            if !charter.contains(&format!("lini-{internal}")) {
                out.push(Violation(format!(
                    "crate `{name}` depends on `{internal}` but its charter 'Allowed dependencies' does not mention `lini-{internal}`"
                )));
            }
```

The existing `crate_with_dep` helper (line 586) already writes `- lini-{d}` under "Allowed dependencies", and the live `crates/text/AGENTS.md` lists `lini-core` (line 18), so both the test fixtures and the real repo still pass.

- [ ] **21.4 Run, expect PASS.**

```
cargo test -p xtask bare_substring_does_not_satisfy_drift_check dep_missing_from_charter_is_flagged
cargo test -p xtask
cargo run -p xtask -- preflight   # live repo: still `preflight: ok`
```

Expected: the new test `... ok`; `dep_missing_from_charter_is_flagged` still `ok`; live `preflight: ok` (text's charter says `lini-core`).

- [ ] **21.5 Commit.**

```
git commit -am "$(cat <<'EOF'
fix(xtask): tighten doc<->Cargo drift check to canonical lini- form

The drift check now requires the charter to name a dep as `lini-<name>`,
dropping the bare-substring fallback that let an unrelated prose mention of a
short crate name satisfy it (review G5). Live charters already use the canonical
form, so preflight stays green.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 22 — Docs/charter reconciliation (cross-cutting only)

**Files:** `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md`, `docs/book/src/architecture.md`, `README.md`, `AGENTS.md` (root).
The cross-cutting umbrella/book/README/root-Constitution edits ONLY (per-crate charter edits already landed in their own tasks). Covers spec §8.

> Per AGENTS.md "Docs follow code in the same change", the per-crate charters (`crates/text/AGENTS.md`, `crates/core/AGENTS.md`) were updated inside tasks 1–17. This task is exclusively the umbrella-level reconciliation that no single code task owns.

### Steps

- [ ] **22.1 Write the failing check.** This task has no unit test; its gate is `cargo xtask preflight` staying green AND a grep proving the stale claims are gone. Define the red as the presence of the stale strings:

```
grep -n "No crates exist yet (Phase 0)" AGENTS.md
grep -n "vacuous until Phase 1" AGENTS.md
grep -n "Status:\*\* Phase 0" README.md
grep -n "remain Phase 1+" docs/superpowers/specs/2026-06-20-lini-core-ide-design.md
```

Expected (red): each grep currently MATCHES (the stale text is present — `AGENTS.md:79`, `AGENTS.md:68`, `README.md:6`, umbrella `:366`).

- [ ] **22.2 Edit `README.md`.** Line 6 `> **Status:** Phase 0 (foundation + governance scaffold).` → reflect shipped phases:

```
> **Status:** Phases 0, 0.5, 1 shipped (governance scaffold + `core`/`text` editor core); Phase 1.5
> (core & governance hardening) in progress.
```

- [ ] **22.3 Edit root `AGENTS.md`.**
  - Line 79 comment `<!-- preflight keeps this list in exact sync with crates/*. No crates exist yet (Phase 0). -->` → `<!-- preflight keeps this list in exact sync with crates/*. -->`.
  - Line 68 `the >=90% coverage gate (vacuous until Phase 1 crates land).` → `the >=90% coverage gate (active: `core` and `text` are covered).`
  - Add an `Anchor`-deferred annotation where the layering/text law is described or in the Crate index note: append to the `text` index entry context a one-line aside, e.g. after the layering law block, "(Anchoring is offset-based, remapped through `ChangeSet`; a distinct `Anchor` type is deferred.)" — matching `crates/text/AGENTS.md` so spec and charter agree.

- [ ] **22.4 Edit the umbrella spec (`…lini-core-ide-design.md`).**
  - §5.8 / §10 latency attribution: at the Phase 1 roadmap bullet (line 430) and the "core latency module" mention (line 212, §line "Instrumentation"), annotate that the latency instrumentation lands in **Phase 1.5** as pure `core` value types (`DurationNanos`, `LatencyHistogram`) plus a perf harness — not Phase 1 buffer work. Concretely, change the Phase 1 bullet's "latency instrumentation" clause to "(latency *value types* land in Phase 1.5)" and the §line 212 Instrumentation note to reference Phase 1.5.
  - Dep-drift self-contradiction: line 357 says preflight *checks* docs↔Cargo dep drift (true/implemented), but line 366 says "`preflight` dep-drift … remain Phase 1+". Resolve by editing the line-366 parenthetical to drop dep-drift from the "remain Phase 1+" list (it is implemented): change to "`preflight` API-drift (`cargo public-api`) and the `docs-reviewed:` stale-doc gate remain Phase 1+; the dep-drift check, layering guard, workspace lints, `commit-lint`, and coverage gate land in Phase 0.5/1."

- [ ] **22.5 Edit `docs/book/src/architecture.md`.** Line 5 `**core** — base types, errors, position units, latency instrumentation.` is now accurate but ambiguous on timing; append a clause so the book matches reality: "latency instrumentation (pure value types — `DurationNanos`/`LatencyHistogram`; landed in Phase 1.5)."

- [ ] **22.6 Run, expect PASS.**

```
grep -n "No crates exist yet (Phase 0)" AGENTS.md || echo "GONE: stale crate-index comment"
grep -n "vacuous until Phase 1" AGENTS.md || echo "GONE: vacuous-coverage aside"
grep -n "remain Phase 1+" docs/superpowers/specs/2026-06-20-lini-core-ide-design.md
cargo run -p xtask -- preflight
cargo run -p xtask -- book   # if mdbook is installed; book builds clean
```

Expected: the first two greps print `GONE: …` (no match); the umbrella grep, if it still matches, matches only the tightened API-drift/`docs-reviewed:` line (dep-drift removed); `preflight: ok`; book builds.

- [ ] **22.7 Commit.**

```
git commit -am "$(cat <<'EOF'
docs: reconcile umbrella spec, book, README, and Constitution with reality

Updates the cross-cutting docs no single code task owns: README status (Phases
0/0.5/1 shipped, 1.5 in progress); root AGENTS.md drops the stale "no crates
yet (Phase 0)" index comment and the "vacuous until Phase 1" coverage aside, and
annotates Anchor as offset-based/deferred; the umbrella spec attributes latency
value types to Phase 1.5 and removes its dep-drift self-contradiction; the
architecture book notes latency landed in Phase 1.5. Per-crate charters were
reconciled in their own commits (docs-follow-code).

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Final verification (after all tasks)

- [ ] **Full gate.**

```
cargo xtask check
```

Expected: `fmt` clean, `clippy` 0 warnings (no `unwrap`/`expect` in non-test code; `missing_docs` clean), `cargo test --workspace` all green, `preflight: ok`.

- [ ] **Perf gate (§11.1).** `cargo test -p lini-text apply_into_is_o_edit_independent_of_size` passes; `cargo xtask perf` reports `apply_into_1mb` under the 8.33 ms budget.

- [ ] **Coverage (§10).** `cargo xtask coverage` keeps `core`/`text` ≥90%.

- [ ] **Definition-of-done self-check (spec §11):**
  1. §6 scaling test (task 17) + 1 MB bench (task 17) — ✔.
  2. Every confirmed finding has a guarding red→green test: C1 (tasks 5/17), C2 (tasks 3/4), H1 (task 8), H2 (task 7), H3 (task 5), H4 (task 9), H5 (task 18), H6 (task 19), H7 (task 20), A4 (task 10), A5 (task 11), A6 (task 12), `clip_to_grapheme` (task 13), `Section` (task 14), T2 (task 8), T3 (task 15), T4 (task 15), T5 (task 15) — ✔.
  3. preflight rejects per-crate (task 18), target-table + rename (task 19) evasions; hook blocks `Crates/` + Bash (task 20) — ✔.
  4. Charters + docs reconciled (per-crate in tasks 1–17, cross-cutting in task 22) — ✔.
  5. `cargo xtask check` green; CI superset green — ✔ (final gate).
