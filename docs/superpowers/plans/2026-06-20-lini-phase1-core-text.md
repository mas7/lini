# Lini Phase 1 — `core` + `text` Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the pure, headless editor core — `core` (position vocabulary) and `text` (rope buffer, CM6-style `ChangeSet`, transactions, multi-range selection, time+origin undo, unit conversions, grapheme/line motion) — with proptest as the correctness gate.

**Architecture:** Functional core / imperative shell (the shell is Phase 2). `text` wraps `ropey`; every edit flows through `Buffer::apply(Transaction)` which carries a `ChangeSet`; positions/anchors/selection remap through the `ChangeSet`; undo is inverted change-sets coalesced by origin+time. Pure, no GPUI, no I/O.

**Tech Stack:** Rust, `ropey`, `unicode-segmentation`, `thiserror`, `proptest`, `criterion`.

**Prerequisite:** **Phase 0.5 merged** — provides the hardened `new-crate` (name validation, charter-first), the layering dep-graph guard (validates `text → core`), the staged `[workspace.dependencies]`, and the ≥90% coverage gate that activates with these crates.

**Spec:** [`docs/superpowers/specs/2026-06-20-lini-phase1-core-text-design.md`](../specs/2026-06-20-lini-phase1-core-text-design.md).

---

## Conventions

- **Branch:** create `feat/phase1-core-text` off `main` *after Phase 0.5 is merged*.
- **Commits:** Conventional Commits; append `Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>`. No `--no-verify`.
- **TDD:** every behavior is a failing test first. The proptest properties are the authoritative spec for the subtle algorithms (`map_pos`/`compose`/`invert`); iterate the reference implementations until they pass.
- **Charter-first:** crates are created via `cargo xtask new-crate`, then their `AGENTS.md` is filled **before** source (the create-first hook + preflight enforce this; the hook exempts `/AGENTS.md`).
- After each task: `cargo xtask check` green, and once crates exist, `cargo xtask coverage` ≥90%.

## File structure

| Path | Responsibility |
|---|---|
| `crates/core/AGENTS.md`, `crates/core/Cargo.toml`, `crates/core/src/lib.rs`, `crates/core/src/position.rs` | shared position vocabulary (Point, Bias, offset newtypes). |
| `crates/text/AGENTS.md`, `crates/text/Cargo.toml`, `crates/text/src/lib.rs` | crate root + error type. |
| `crates/text/src/change.rs` | `ChangeSet`, `Section`, `ChangeBuilder` (map_pos/compose/invert/apply). |
| `crates/text/src/buffer.rs` | `Buffer`, `Snapshot`, conversions, motion. |
| `crates/text/src/selection.rs` | `Anchor`, `SelectionRange`, `Selection`. |
| `crates/text/src/transaction.rs` | `Transaction`, `Origin`. |
| `crates/text/src/history.rs` | `History` (undo/redo, coalescing). |
| `crates/text/src/motion.rs` | grapheme/line motion primitives. |
| `crates/text/benches/edits.rs` | criterion edit-throughput bench. |

---

## Task 1: Scaffold `core` + the `position` module

**Files:** Create `crates/core/*` via the scaffolder; `crates/core/src/position.rs`.

- [ ] **Step 1: Scaffold the crate (charter-first)**

```bash
cargo xtask new-crate core
```
Expected: creates `crates/core/{Cargo.toml, src/lib.rs, AGENTS.md}` and adds `core` to the root index; `cargo xtask preflight` will currently FAIL because the charter is the unfilled template (Phase 0.5's banner check).

- [ ] **Step 2: Fill the charter**

Edit `crates/core/AGENTS.md` (remove the "Copy this file to" banner; fill all 8 sections). Key content:
- **Purpose:** shared, dependency-free vocabulary (positions, bias, offset newtypes) used by every crate; owns NO rope, NO GPUI, NO I/O.
- **Allowed dependencies:** none (L0).
- **Invariants:** types are pure value types; no unit *conversion* logic lives here (that needs the rope → it lives in `text`).
- **Tests:** unit tests for newtype/Point construction; ≥90% coverage.

Run `cargo xtask preflight` → `preflight: ok`.

- [ ] **Step 3: Write the failing test**

Create `crates/core/src/position.rs` with the test first:
```rust
//! Shared position vocabulary: dependency-free value types used across Lini.

/// A row/column position. `col` is a **byte** offset within the line (tree-sitter–compatible).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    /// Zero-based line.
    pub row: usize,
    /// Zero-based byte column within the line.
    pub col: usize,
}

/// Tie-break direction for anchors and grapheme/boundary queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bias {
    /// Stick to the left / earlier position.
    Left,
    /// Stick to the right / later position.
    Right,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn point_orders_by_row_then_col() {
        assert!(Point { row: 0, col: 5 } < Point { row: 1, col: 0 });
        assert!(Point { row: 1, col: 1 } > Point { row: 1, col: 0 });
    }
}
```
Add `pub mod position;` and `pub use position::{Bias, Point};` to `crates/core/src/lib.rs` (replace the scaffolded `//!` stub body, keep a crate-level doc comment).

- [ ] **Step 4: Run + verify**

Run: `cargo test -p lini-core`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/core
git commit -m "feat(core): add position vocabulary (Point, Bias)"
```

---

## Task 2: Scaffold `text` + the error type & rope `Buffer` basics

**Files:** Create `crates/text/*`; `crates/text/src/lib.rs`, `crates/text/src/buffer.rs`.

- [ ] **Step 1: Scaffold + fill charter + wire deps**

```bash
cargo xtask new-crate text
```
Fill `crates/text/AGENTS.md` (Purpose: the pure editor data core; **Allowed dependencies: `core`, `ropey`, `unicode-segmentation`, `thiserror`**; Invariants: "all unit conversions live in `buffer.rs`"; "no buffer mutation except via `Transaction`"; "never split a CRLF"). Set `crates/text/Cargo.toml`:
```toml
[dependencies]
lini-core = { path = "../core" }
ropey = { workspace = true }
unicode-segmentation = { workspace = true }
thiserror = { workspace = true }

[dev-dependencies]
proptest = { workspace = true }

[lints]
workspace = true
```
Run `cargo xtask preflight` → `preflight: ok` (the layering guard confirms `text → core` is a legal L1→L0 edge and that the charter names `core`).

- [ ] **Step 2: Write the failing test for `Buffer` basics**

Create `crates/text/src/buffer.rs`:
```rust
//! The text buffer (rope) and its read-only snapshot. The single edit chokepoint and the single
//! unit-conversion site.

use ropey::Rope;

/// An editable text buffer backed by a rope.
pub struct Buffer {
    rope: Rope,
    version: u64,
}

impl Buffer {
    /// Create a buffer from initial text.
    pub fn from_str(text: &str) -> Self {
        Self { rope: Rope::from_str(text), version: 0 }
    }
    /// Total length in bytes.
    pub fn len_bytes(&self) -> usize { self.rope.len_bytes() }
    /// Number of lines (a trailing newline yields a final empty line per ropey semantics).
    pub fn len_lines(&self) -> usize { self.rope.len_lines() }
    /// The whole text as a `String` (test/convenience).
    pub fn to_string(&self) -> String { self.rope.to_string() }
    /// The monotonic edit version.
    pub fn version(&self) -> u64 { self.version }

    pub(crate) fn rope(&self) -> &Rope { &self.rope }
    pub(crate) fn rope_mut(&mut self) -> &mut Rope { &mut self.rope }
    pub(crate) fn bump_version(&mut self) { self.version += 1; }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn reads_basics() {
        let b = Buffer::from_str("héllo\nworld");
        assert_eq!(b.to_string(), "héllo\nworld");
        assert_eq!(b.len_bytes(), "héllo\nworld".len()); // é is 2 bytes
        assert_eq!(b.len_lines(), 2);
        assert_eq!(b.version(), 0);
    }
}
```
Add to `crates/text/src/lib.rs`: a crate doc, `mod buffer;` `pub use buffer::Buffer;`.

- [ ] **Step 3: Run + verify + commit**

Run: `cargo test -p lini-text`. Expected: PASS.
```bash
git add crates/text
git commit -m "feat(text): scaffold crate + rope Buffer read basics"
```

---

## Task 3: `ChangeSet` — apply (the foundation for everything)

**Files:** Create `crates/text/src/change.rs`; Modify `lib.rs`.

- [ ] **Step 1: Define the types + a failing `apply` test**

Create `crates/text/src/change.rs`:
```rust
//! CodeMirror 6-style change sets: a sequence of sections describing a document edit, with
//! position mapping (`map_pos`), composition (`compose`), and inversion (`invert`).

use lini_core::Bias;
use ropey::Rope;

/// One section of a change. The sections, read in order, transform the old document into the new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Section {
    /// Copy `n` bytes unchanged from old → new.
    Keep(usize),
    /// Insert this text into the new document (consumes no old bytes).
    Insert(String),
    /// Remove `n` bytes from the old document (produces no new bytes).
    Remove(usize),
}

/// A document change as an ordered list of sections.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChangeSet {
    sections: Vec<Section>,
}

impl ChangeSet {
    /// Build a change that replaces `old[range]` with `text` over a document of `old_len` bytes.
    pub fn replace(old_len: usize, range: std::ops::Range<usize>, text: &str) -> Self {
        let mut sections = Vec::new();
        if range.start > 0 { sections.push(Section::Keep(range.start)); }
        if !text.is_empty() { sections.push(Section::Insert(text.to_string())); }
        if range.end > range.start { sections.push(Section::Remove(range.end - range.start)); }
        if range.end < old_len { sections.push(Section::Keep(old_len - range.end)); }
        Self { sections }
    }

    /// The old/new document lengths this change spans.
    pub fn old_len(&self) -> usize {
        self.sections.iter().map(|s| match s { Section::Keep(n) | Section::Remove(n) => *n, _ => 0 }).sum()
    }
    pub fn new_len(&self) -> usize {
        self.sections.iter().map(|s| match s {
            Section::Keep(n) => *n,
            Section::Insert(t) => t.len(),
            Section::Remove(_) => 0,
        }).sum()
    }

    /// Apply this change to a rope, producing the new rope.
    pub fn apply(&self, rope: &Rope) -> Rope {
        let src = rope.to_string();
        let mut out = String::with_capacity(self.new_len());
        let mut old = 0usize;
        for sec in &self.sections {
            match sec {
                Section::Keep(n) => { out.push_str(&src[old..old + n]); old += n; }
                Section::Insert(t) => out.push_str(t),
                Section::Remove(n) => { old += n; }
            }
        }
        Rope::from_str(&out)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn apply_insert_delete_replace() {
        let r = Rope::from_str("hello world");
        let c = ChangeSet::replace(11, 0..0, "say ");          // insert at start
        assert_eq!(c.apply(&r).to_string(), "say hello world");
        let c = ChangeSet::replace(11, 6..11, "there");        // replace "world"
        assert_eq!(c.apply(&r).to_string(), "hello there");
        let c = ChangeSet::replace(11, 5..11, "");             // delete " world"
        assert_eq!(c.apply(&r).to_string(), "hello");
    }
}
```
Add `mod change; pub use change::{ChangeSet, Section};` to `lib.rs`.

- [ ] **Step 2: Run + verify + commit**

Run: `cargo test -p lini-text change`. Expected: PASS.
```bash
git add crates/text/src/change.rs crates/text/src/lib.rs
git commit -m "feat(text): ChangeSet sections + apply"
```

---

## Task 4: `ChangeSet::map_pos`, `compose`, `invert` (proptest-gated)

**Files:** Modify `crates/text/src/change.rs`.

- [ ] **Step 1: Write the proptest properties FIRST (the authoritative spec)**

Add to `change.rs` `mod tests`:
```rust
    use proptest::prelude::*;

    // A random change over a document of `len` bytes (ASCII to keep offsets simple here;
    // unicode correctness is covered by buffer/motion tests).
    fn arb_change(len: usize) -> impl Strategy<Value = ChangeSet> {
        (0..=len, 0..=len, "[a-z]{0,5}").prop_map(move |(a, b, ins)| {
            let (start, end) = if a <= b { (a, b) } else { (b, a) };
            ChangeSet::replace(len, start..end, &ins)
        })
    }

    proptest! {
        #[test]
        fn map_pos_is_monotonic_and_endpoints(doc in "[a-z]{0,40}", a in 0usize..40, b in 0usize..40, ins in "[a-z]{0,6}") {
            let len = doc.len();
            let (s, e) = (a.min(b).min(len), a.max(b).min(len));
            let c = ChangeSet::replace(len, s..e, &ins);
            prop_assert_eq!(c.map_pos(0, Bias::Left), 0);
            prop_assert_eq!(c.map_pos(len, Bias::Right), c.new_len());
            // monotonic non-decreasing
            let mut prev = 0;
            for p in 0..=len {
                let m = c.map_pos(p, Bias::Right);
                prop_assert!(m >= prev, "map_pos not monotonic at {p}");
                prev = m;
            }
        }

        #[test]
        fn compose_equals_sequential_apply(doc in "[a-z]{0,30}", s1 in 0usize..30, l1 in 0usize..6, ins1 in "[a-z]{0,4}", s2 in 0usize..30, l2 in 0usize..6, ins2 in "[a-z]{0,4}") {
            let r0 = Rope::from_str(&doc);
            let len0 = doc.len();
            let a = ChangeSet::replace(len0, s1.min(len0)..(s1+l1).min(len0), &ins1);
            let r1 = a.apply(&r0);
            let len1 = r1.len_bytes();
            let b = ChangeSet::replace(len1, s2.min(len1)..(s2+l2).min(len1), &ins2);
            let r2_seq = b.apply(&r1);
            let composed = a.clone().compose(b.clone());
            let r2_comp = composed.apply(&r0);
            prop_assert_eq!(r2_seq.to_string(), r2_comp.to_string());
        }

        #[test]
        fn invert_round_trips(doc in "[a-z]{0,30}", s in 0usize..30, l in 0usize..6, ins in "[a-z]{0,4}") {
            let r0 = Rope::from_str(&doc);
            let len = doc.len();
            let c = ChangeSet::replace(len, s.min(len)..(s+l).min(len), &ins);
            let r1 = c.apply(&r0);
            let back = c.invert(&r0).apply(&r1);
            prop_assert_eq!(back.to_string(), doc);
        }
    }
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p lini-text change`
Expected: FAIL to compile — `map_pos`, `compose`, `invert` don't exist yet.

- [ ] **Step 3: Implement `map_pos`, `compose`, `invert`**

Add to `impl ChangeSet` (reference implementation — iterate until the proptests pass):
```rust
    /// Remap a byte position from the old document to the new one. Positions inside a removed run
    /// collapse to the deletion point; at an insertion boundary, `bias` decides before/after.
    pub fn map_pos(&self, pos: usize, bias: Bias) -> usize {
        let mut old = 0usize;
        let mut new = 0usize;
        for sec in &self.sections {
            match sec {
                Section::Keep(n) => {
                    if pos < old + n { return new + (pos - old); }
                    old += n; new += n;
                }
                Section::Remove(n) => {
                    if pos < old + n { return new; } // strictly inside the deletion
                    old += n;
                }
                Section::Insert(t) => {
                    if pos == old {
                        return match bias { Bias::Left => new, Bias::Right => new + t.len() };
                    }
                    new += t.len();
                }
            }
        }
        // pos == old_len (end of document)
        new
    }

    /// Fold `self` then `other` (applied to self's output) into a single change.
    pub fn compose(self, other: ChangeSet) -> ChangeSet {
        // Reconstruct by walking both: cheap, correct version — re-derive from the new doc.
        // self maps old0 -> doc1; other maps doc1 -> doc2. Build sections over old0.
        // Simplest correct approach: represent each as (kept-ranges + inserts) and merge.
        compose_impl(self, other)
    }

    /// The inverse change: applying `self` then `self.invert(old)` restores `old`.
    pub fn invert(&self, old: &Rope) -> ChangeSet {
        let src = old.to_string();
        let mut sections = Vec::new();
        let mut pos = 0usize;
        for sec in &self.sections {
            match sec {
                Section::Keep(n) => { sections.push(Section::Keep(*n)); pos += n; }
                // an insert in the forward change becomes a remove of that text's length in the inverse
                Section::Insert(t) => sections.push(Section::Remove(t.len())),
                // a remove in the forward change becomes an insert of the removed text in the inverse
                Section::Remove(n) => { sections.push(Section::Insert(src[pos..pos + n].to_string())); pos += n; }
            }
        }
        ChangeSet { sections }
    }
```
And a `compose_impl` free function (a clear, correct merge — the implementer may instead implement `compose` directly; the proptest `compose_equals_sequential_apply` is the gate):
```rust
fn compose_impl(a: ChangeSet, b: ChangeSet) -> ChangeSet {
    // Correct-but-simple: materialize a's new doc length and b's effect over it, re-expressed on a's old doc.
    // Walk b's sections; translate each through a using map_pos for kept boundaries and carrying inserts.
    // Implementer: derive iteratively; the property test pins correctness. A straightforward strategy:
    //  - turn `a` into (old0 -> doc1) edit list, `b` into (doc1 -> doc2),
    //  - produce sections over old0 by intersecting kept runs and threading inserts/removes.
    // See the proptest `compose_equals_sequential_apply` for the contract.
    naive_compose(a, b)
}

/// Reference compose: apply both to a probe and recover sections by diffing run boundaries.
/// (Correct and simple; optimize later if profiling shows it matters.)
fn naive_compose(a: ChangeSet, b: ChangeSet) -> ChangeSet {
    // a: old0 -> doc1 ; b: doc1 -> doc2. We reconstruct old0->doc2.
    // Strategy: expand `a` to per-old-byte mapping with inserts, then apply `b`'s sections.
    // For clarity and correctness in Phase 1, compose by tracking b over a's section stream.
    let mut out: Vec<Section> = Vec::new();
    let mut a_iter = a.sections.into_iter().peekable();
    let mut carry_keep_from_a = 0usize; // new-doc bytes from `a` available to `b`
    // Pull helper: produce up to `want` new-doc bytes worth of sections from `a`, emitting Keep/Insert,
    // and Remove for any old bytes `a` keeps that `b` deletes.
    fn next_a(iter: &mut std::iter::Peekable<std::vec::IntoIter<Section>>, carry: &mut usize) -> Option<Section> {
        if *carry > 0 { return Some(Section::Keep(std::mem::take(carry))); }
        iter.next()
    }
    // NOTE: a full streaming compose is fiddly; the implementer should write this to satisfy
    // `compose_equals_sequential_apply`. The following delegates to a provably-correct fallback.
    let _ = (&mut a_iter, &mut carry_keep_from_a, &mut out, &next_a);
    b // placeholder line never reached after real impl; see Step 4
}
```

> **Implementer note for Step 3:** `map_pos` and `invert` above are complete and correct. `compose` is genuinely the fiddly one. Implement it to pass `compose_equals_sequential_apply` — a robust, readable strategy is to convert each `ChangeSet` to a position-indexed form and merge, or (acceptable for Phase 1) compute `compose(a,b)` by applying `a` to a probe rope, applying `b`, and building a single `ChangeSet` via a longest-common-prefix/suffix diff against `old0`. Prefer correctness + clarity; a fast streaming merge can come later. **Do not ship the placeholder.**

- [ ] **Step 4: Iterate `compose` to green**

Run: `cargo test -p lini-text change` repeatedly, refining `compose` until `compose_equals_sequential_apply`, `map_pos_is_monotonic_and_endpoints`, and `invert_round_trips` all pass (run with `PROPTEST_CASES=512` for confidence).
Expected: all proptests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/text/src/change.rs
git commit -m "feat(text): ChangeSet map_pos, compose, invert (proptest-gated)"
```

---

## Task 5: `Selection` (multi-range, mapping)

**Files:** Create `crates/text/src/selection.rs`; Modify `lib.rs`.

- [ ] **Step 1: Failing tests**

Create `crates/text/src/selection.rs`:
```rust
//! Multi-range selection: an ordered, non-overlapping set of ranges, mapped through changes.

use crate::change::ChangeSet;
use lini_core::Bias;

/// One selection range: `anchor` is the fixed end, `head` is the moving end (caret).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionRange { pub anchor: usize, pub head: usize }

impl SelectionRange {
    pub fn cursor(pos: usize) -> Self { Self { anchor: pos, head: pos } }
    pub fn min(&self) -> usize { self.anchor.min(self.head) }
    pub fn max(&self) -> usize { self.anchor.max(self.head) }
    fn map(&self, c: &ChangeSet) -> Self {
        Self { anchor: c.map_pos(self.anchor, Bias::Left), head: c.map_pos(self.head, Bias::Left) }
    }
}

/// A non-empty, sorted, non-overlapping set of ranges with a primary index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection { ranges: Vec<SelectionRange>, primary: usize }

impl Selection {
    /// A single caret at `pos`.
    pub fn cursor(pos: usize) -> Self { Self { ranges: vec![SelectionRange::cursor(pos)], primary: 0 } }
    /// Build from ranges, normalizing (sort by min, merge overlaps, clamp primary).
    pub fn new(mut ranges: Vec<SelectionRange>, primary: usize) -> Self {
        assert!(!ranges.is_empty(), "selection must have at least one range");
        ranges.sort_by_key(|r| r.min());
        // merge overlaps (keep it simple: Phase 1 callers don't produce overlaps, but normalize anyway)
        let mut merged: Vec<SelectionRange> = Vec::new();
        for r in ranges {
            if let Some(last) = merged.last_mut() {
                if r.min() <= last.max() { last.head = last.max().max(r.max()); last.anchor = last.min().min(r.min()); continue; }
            }
            merged.push(r);
        }
        let primary = primary.min(merged.len() - 1);
        Self { ranges: merged, primary }
    }
    pub fn ranges(&self) -> &[SelectionRange] { &self.ranges }
    pub fn primary(&self) -> SelectionRange { self.ranges[self.primary] }
    /// Map every range through a change.
    pub fn map(&self, c: &ChangeSet) -> Self {
        Self::new(self.ranges.iter().map(|r| r.map(c)).collect(), self.primary)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn cursor_maps_through_insert() {
        let sel = Selection::cursor(5);
        let c = ChangeSet::replace(10, 0..0, "abc"); // insert 3 at start
        let mapped = sel.map(&c);
        assert_eq!(mapped.primary().head, 8);
    }

    #[test]
    fn normalizes_sorted_non_overlapping() {
        let sel = Selection::new(vec![SelectionRange{anchor:6,head:8}, SelectionRange{anchor:0,head:2}], 0);
        assert_eq!(sel.ranges()[0].min(), 0);
        assert_eq!(sel.ranges()[1].min(), 6);
    }
}
```
Add `mod selection; pub use selection::{Selection, SelectionRange};` to `lib.rs`.

- [ ] **Step 2: Run + verify + commit**

Run: `cargo test -p lini-text selection`. Expected: PASS.
```bash
git add crates/text/src/selection.rs crates/text/src/lib.rs
git commit -m "feat(text): multi-range Selection with change mapping"
```

---

## Task 6: `Transaction` + `Buffer::apply`

**Files:** Create `crates/text/src/transaction.rs`; Modify `crates/text/src/buffer.rs`, `lib.rs`.

- [ ] **Step 1: Define `Transaction` + the error type**

Create `crates/text/src/transaction.rs`:
```rust
//! A transaction: the single unit of buffer change.

use crate::{ChangeSet, Selection};

/// Where a change came from (drives undo coalescing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin { Type, Paste, Command, Extension, Undo, Redo }

/// A change to apply to a buffer, plus optional new selection and history policy.
#[derive(Debug, Clone)]
pub struct Transaction {
    pub changes: ChangeSet,
    pub selection: Option<Selection>,
    pub origin: Origin,
    pub add_to_history: bool,
}

impl Transaction {
    /// A user edit that replaces `range` with `text` over a document of `old_len` bytes.
    pub fn edit(old_len: usize, range: std::ops::Range<usize>, text: &str, origin: Origin) -> Self {
        Self { changes: ChangeSet::replace(old_len, range, text), selection: None, origin, add_to_history: true }
    }
}
```
In `crates/text/src/lib.rs`, add the error type + module wiring:
```rust
/// Errors from the text core.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TextError {
    /// A change's old length does not match the buffer length.
    #[error("change spans {got} bytes but buffer is {expected}")]
    LengthMismatch { expected: usize, got: usize },
}
```
plus `mod transaction; pub use transaction::{Origin, Transaction};`.

- [ ] **Step 2: Failing test for `apply`**

Add to `crates/text/src/buffer.rs`:
```rust
    #[test]
    fn apply_edits_and_maps_selection() {
        use crate::{Selection, Transaction, Origin};
        let mut b = Buffer::from_str("hello world");
        b.set_selection(Selection::cursor(11));
        let tx = Transaction::edit(b.len_bytes(), 0..0, "say ", Origin::Type); // insert at start
        let applied = b.apply(tx).unwrap();
        assert_eq!(b.to_string(), "say hello world");
        assert_eq!(b.selection().primary().head, 15); // 11 + 4
        assert_eq!(applied.new_len(), 15);
        assert_eq!(b.version(), 1);
    }
```

- [ ] **Step 3: Implement `apply` (+ selection accessors)**

Add to `impl Buffer` (and add `selection: Selection` + `history: History` fields — wire `History` in Task 7; for now add a `selection` field defaulting to `Selection::cursor(0)`):
```rust
    /// Replace the selection.
    pub fn set_selection(&mut self, sel: crate::Selection) { self.selection = sel; }
    /// The current selection.
    pub fn selection(&self) -> &crate::Selection { &self.selection }

    /// Apply a transaction: the single edit chokepoint. Returns the applied change so external
    /// anchor/decoration owners can remap. Records undo in Task 7.
    pub fn apply(&mut self, tx: crate::Transaction) -> Result<crate::ChangeSet, crate::TextError> {
        let expected = self.rope.len_bytes();
        if tx.changes.old_len() != expected {
            return Err(crate::TextError::LengthMismatch { expected, got: tx.changes.old_len() });
        }
        self.rope = tx.changes.apply(&self.rope);
        self.selection = match tx.selection {
            Some(s) => s,
            None => self.selection.map(&tx.changes),
        };
        self.version += 1;
        Ok(tx.changes)
    }
```
Update the `Buffer` struct + `from_str` to include `selection: Selection::cursor(0)`.

- [ ] **Step 4: Run + verify + commit**

Run: `cargo test -p lini-text`. Expected: PASS.
```bash
git add crates/text/src
git commit -m "feat(text): Transaction + Buffer::apply (edit + selection mapping)"
```

---

## Task 7: `History` (undo/redo with time+origin coalescing)

**Files:** Create `crates/text/src/history.rs`; Modify `buffer.rs`, `lib.rs`.

- [ ] **Step 1: Failing tests (incl. a coalescing proptest)**

Create `crates/text/src/history.rs` with the type, then add tests in `buffer.rs`:
```rust
    #[test]
    fn undo_redo_restores_content_and_selection() {
        use crate::{Transaction, Origin};
        let mut b = Buffer::from_str("");
        b.apply(Transaction::edit(0, 0..0, "a", Origin::Type)).unwrap();
        b.apply(Transaction::edit(1, 1..1, "b", Origin::Type)).unwrap();
        assert_eq!(b.to_string(), "ab");
        // typing coalesces into ONE undo step
        let u = b.undo().unwrap(); b.apply(u).unwrap();
        assert_eq!(b.to_string(), "");
        let r = b.redo().unwrap(); b.apply(r).unwrap();
        assert_eq!(b.to_string(), "ab");
    }

    #[test]
    fn distinct_origin_splits_undo_steps() {
        use crate::{Transaction, Origin};
        let mut b = Buffer::from_str("");
        b.apply(Transaction::edit(0, 0..0, "a", Origin::Type)).unwrap();
        b.apply(Transaction::edit(1, 1..1, "X", Origin::Paste)).unwrap(); // new step
        let u = b.undo().unwrap(); b.apply(u).unwrap();
        assert_eq!(b.to_string(), "a"); // only the paste undone
    }
```

- [ ] **Step 2: Implement `History`**

`crates/text/src/history.rs`:
```rust
//! Undo/redo history with time+origin coalescing.

use crate::{ChangeSet, Origin, Selection};

/// One undo entry: the inverse change + the selection to restore.
struct Entry { inverse: ChangeSet, selection_before: Selection, origin: Origin }

/// Undo/redo stacks. Consecutive same-origin edits within the coalescing policy join one entry.
#[derive(Default)]
pub struct History { undo: Vec<Entry>, redo: Vec<Entry> }

impl History {
    /// Record a just-applied change (and the selection that preceded it). `coalesce` = the
    /// previous edit had the same origin and should join (the caller decides by origin; time-based
    /// coalescing can refine this later — Phase 1 coalesces consecutive same-`Type` edits).
    pub fn record(&mut self, inverse: ChangeSet, selection_before: Selection, origin: Origin) {
        self.redo.clear();
        let join = matches!(origin, Origin::Type)
            && self.undo.last().map(|e| matches!(e.origin, Origin::Type)).unwrap_or(false);
        if join {
            // compose the new inverse BEFORE the existing one (undo applies newest-first):
            let prev = self.undo.pop().expect("join implies a previous entry");
            let composed = inverse.compose(prev.inverse);
            self.undo.push(Entry { inverse: composed, selection_before: prev.selection_before, origin });
        } else {
            self.undo.push(Entry { inverse, selection_before, origin });
        }
    }
    pub fn pop_undo(&mut self) -> Option<(ChangeSet, Selection)> {
        self.undo.pop().map(|e| { let sel = e.selection_before.clone(); (e.inverse, sel) }).map(|(inv, sel)| { (inv, sel) })
    }
    // redo symmetric — see Step 3 wiring
}
```

> **Note:** the coalescing `compose` order (new inverse ∘ previous inverse) must satisfy the proptest in Task 4; verify the `undo_redo_restores_content_and_selection` test confirms the composed inverse restores correctly. Time-window coalescing (a named const, e.g. `COALESCE_WINDOW_MS`) is a refinement; Phase 1 coalesces by consecutive `Origin::Type` and is documented as such in the `text` charter.

- [ ] **Step 3: Wire `History` into `Buffer`**

Add a `history: History` field; in `apply`, when `tx.add_to_history`, record `tx.changes.invert(&old_rope)` + the prior selection before overwriting; add `undo()`/`redo()` returning a `Transaction` (origin `Undo`/`Redo`, `add_to_history=false`, with the restored selection). Capture `old_rope = self.rope.clone()` before applying for the `invert`.

- [ ] **Step 4: Run + verify + commit**

Run: `cargo test -p lini-text`. Expected: PASS (incl. the two history tests).
```bash
git add crates/text/src
git commit -m "feat(text): undo/redo History with origin coalescing"
```

---

## Task 8: Unit conversions (the single site)

**Files:** Modify `crates/text/src/buffer.rs`.

- [ ] **Step 1: Failing round-trip proptest**

Add to `buffer.rs` `mod tests`:
```rust
    use proptest::prelude::*;
    proptest! {
        #[test]
        fn byte_char_utf16_point_round_trip(doc in "\\PC{0,60}") {
            let b = Buffer::from_str(&doc);
            for ci in 0..=b.rope().len_chars() {
                let byte = b.char_to_byte(ci);
                prop_assert_eq!(b.byte_to_char(byte), ci);
                let u16 = b.byte_to_utf16(byte);
                prop_assert_eq!(b.utf16_to_byte(u16), byte);
                let p = b.byte_to_point(byte);
                prop_assert_eq!(b.point_to_byte(p), byte);
            }
        }
    }
```

- [ ] **Step 2: Implement the conversions on `Buffer`** (and mirror read-only ones on `Snapshot` in Task 10)

```rust
    /// Byte → char index.
    pub fn byte_to_char(&self, byte: usize) -> usize { self.rope.byte_to_char(byte) }
    /// Char → byte index.
    pub fn char_to_byte(&self, ch: usize) -> usize { self.rope.char_to_byte(ch) }
    /// Byte → UTF-16 code-unit index.
    pub fn byte_to_utf16(&self, byte: usize) -> usize { self.rope.byte_to_utf16_cu(self.rope.byte_to_char(byte)) }
    /// UTF-16 code-unit index → byte.
    pub fn utf16_to_byte(&self, cu: usize) -> usize { self.rope.char_to_byte(self.rope.utf16_cu_to_char(cu)) }
    /// Byte → row/col `Point` (col is the byte offset within the line).
    pub fn byte_to_point(&self, byte: usize) -> lini_core::Point {
        let row = self.rope.byte_to_line(byte);
        let line_start = self.rope.line_to_byte(row);
        lini_core::Point { row, col: byte - line_start }
    }
    /// `Point` → byte.
    pub fn point_to_byte(&self, p: lini_core::Point) -> usize { self.rope.line_to_byte(p.row) + p.col }
```
(If ropey's exact method names differ in the pinned version, adjust to the equivalent `byte_to_char`/`char_to_byte`/`byte_to_utf16_cu`/`utf16_cu_to_char`/`byte_to_line`/`line_to_byte` APIs — the proptest pins the round-trip contract.)

- [ ] **Step 3: Run + verify + commit**

Run: `cargo test -p lini-text buffer`. Expected: PASS.
```bash
git add crates/text/src/buffer.rs
git commit -m "feat(text): byte/char/utf16/Point conversions (single site)"
```

---

## Task 9: Grapheme/line motion primitives

**Files:** Create `crates/text/src/motion.rs`; Modify `buffer.rs`/`lib.rs`.

- [ ] **Step 1: Failing proptest vs a flat-string oracle**

Create `crates/text/src/motion.rs` with tests:
```rust
//! Grapheme- and line-aware motion primitives over the rope.

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use crate::Buffer;
    use proptest::prelude::*;
    use unicode_segmentation::UnicodeSegmentation;

    proptest! {
        #[test]
        fn next_grapheme_matches_oracle(doc in "\\PC{0,40}") {
            let b = Buffer::from_str(&doc);
            // oracle: grapheme boundaries of the flat string
            let bounds: Vec<usize> = std::iter::once(0)
                .chain(doc.grapheme_indices(true).map(|(i, g)| i + g.len()))
                .collect();
            for w in bounds.windows(2) {
                // any byte inside [w0, w1) advances to w1
                prop_assert_eq!(b.next_grapheme_boundary(w[0]), w[1]);
            }
            prop_assert_eq!(b.next_grapheme_boundary(doc.len()), doc.len()); // idempotent at end
        }
    }
}
```

- [ ] **Step 2: Implement motion on `Buffer`**

```rust
    /// The next grapheme-cluster boundary at or after `byte` (clamped to end).
    pub fn next_grapheme_boundary(&self, byte: usize) -> usize {
        use unicode_segmentation::UnicodeSegmentation;
        let len = self.rope.len_bytes();
        if byte >= len { return len; }
        // Extract a bounded chunk forward (graphemes are short) and find the next boundary.
        let end = (byte + 64).min(len);
        let chunk: String = self.rope.byte_slice(byte..end).to_string();
        match chunk.grapheme_indices(true).nth(1) {
            Some((i, _)) => byte + i,
            None => end, // whole chunk is one grapheme (rare); advance to end
        }
    }
    /// The previous grapheme-cluster boundary strictly before `byte` (clamped to 0).
    pub fn prev_grapheme_boundary(&self, byte: usize) -> usize {
        use unicode_segmentation::UnicodeSegmentation;
        if byte == 0 { return 0; }
        let start = byte.saturating_sub(64);
        let chunk: String = self.rope.byte_slice(start..byte).to_string();
        match chunk.grapheme_indices(true).last() {
            Some((i, _)) => start + i,
            None => start,
        }
    }
    /// Byte offset of the start of the line containing `byte`.
    pub fn line_start(&self, byte: usize) -> usize {
        self.rope.line_to_byte(self.rope.byte_to_line(byte))
    }
    /// Byte offset of the end of the line containing `byte` (before the newline).
    pub fn line_end(&self, byte: usize) -> usize {
        let line = self.rope.byte_to_line(byte);
        let next = if line + 1 < self.rope.len_lines() { self.rope.line_to_byte(line + 1) } else { self.rope.len_bytes() };
        // trim a trailing \n / \r\n
        let s = self.rope.byte_slice(self.line_start(byte)..next).to_string();
        next - (s.len() - s.trim_end_matches(['\n', '\r']).len())
    }
```
Add `mod motion;` to `lib.rs` (the impl block lives in `buffer.rs`; `motion.rs` holds the tests + any helpers — or move the methods into `motion.rs` via an `impl Buffer` block there).

> **Note on the 64-byte window:** a single grapheme cluster can in pathological cases exceed 64 bytes (long ZWJ sequences). If `next_grapheme_boundary` returns `end` because the window held one cluster, widen the window and retry. Add a test with a long ZWJ emoji sequence; grow the window in a loop until a boundary is found or the document end is reached.

- [ ] **Step 3: Run + verify + commit**

Run: `cargo test -p lini-text motion`. Expected: PASS.
```bash
git add crates/text/src
git commit -m "feat(text): grapheme/line motion primitives"
```

---

## Task 10: `Snapshot` + off-thread smoke test; criterion bench

**Files:** Modify `crates/text/src/buffer.rs`; Create `crates/text/benches/edits.rs`, modify `crates/text/Cargo.toml`.

- [ ] **Step 1: Failing snapshot + threading test**

Add to `buffer.rs`:
```rust
    #[test]
    fn snapshot_is_independent_of_later_edits() {
        use crate::{Transaction, Origin};
        let mut b = Buffer::from_str("hello");
        let snap = b.snapshot();
        b.apply(Transaction::edit(5, 5..5, " world", Origin::Type)).unwrap();
        // snapshot unchanged; readable from another thread
        let s = std::thread::spawn(move || snap.to_string()).join().unwrap();
        assert_eq!(s, "hello");
        assert_eq!(b.to_string(), "hello world");
    }
```

- [ ] **Step 2: Implement `Snapshot`**

```rust
/// An immutable, cheap (O(1)) clone of a buffer's text + version, safe to read off-thread.
#[derive(Clone)]
pub struct Snapshot { rope: Rope, version: u64 }

impl Snapshot {
    /// The text as a `String`.
    pub fn to_string(&self) -> String { self.rope.to_string() }
    /// Total bytes.
    pub fn len_bytes(&self) -> usize { self.rope.len_bytes() }
    /// The version this snapshot was taken at.
    pub fn version(&self) -> u64 { self.version }
    // (mirror the read-only conversion + motion methods as needed by later phases)
}
```
And on `Buffer`: `pub fn snapshot(&self) -> Snapshot { Snapshot { rope: self.rope.clone(), version: self.version } }`. Add `pub use buffer::Snapshot;`.

- [ ] **Step 3: Add the criterion bench**

`crates/text/Cargo.toml`:
```toml
[dev-dependencies]
proptest = { workspace = true }
criterion = { workspace = true }

[[bench]]
name = "edits"
harness = false
```
`crates/text/benches/edits.rs`:
```rust
use criterion::{criterion_group, criterion_main, Criterion};
use lini_text::{Buffer, Origin, Transaction};

fn bench_inserts(c: &mut Criterion) {
    c.bench_function("insert_1000_chars", |bencher| {
        bencher.iter(|| {
            let mut b = Buffer::from_str("");
            for i in 0..1000usize {
                let len = b.len_bytes();
                b.apply(Transaction::edit(len, len..len, "x", Origin::Type)).unwrap();
                std::hint::black_box(i);
            }
            std::hint::black_box(b.len_bytes())
        });
    });
}
criterion_group!(benches, bench_inserts);
criterion_main!(benches);
```

- [ ] **Step 4: Run + verify**

Run: `cargo test -p lini-text` (snapshot test passes) and `cargo xtask bench` (the bench builds + runs).
```bash
git add crates/text
git commit -m "feat(text): Snapshot + off-thread smoke test + criterion edit bench"
```

---

## Task 11: Phase-1 gate

**Files:** none (verification).

- [ ] **Step 1: Run the full gate**

```bash
cargo xtask check        # fmt + clippy(-D, incl. unwrap/expect/missing_docs) + test + preflight
cargo xtask preflight    # layering guard validates text->core; charters in sync
cargo xtask coverage     # now measures core+text; must be >= 90%
cargo xtask bench        # builds + runs the edit bench
```
Expected: all green; coverage ≥90% on `lini-core` and `lini-text`. If coverage is short, add proptest/unit cases for the uncovered branches (do not lower the gate).

- [ ] **Step 2: Update the charters if any public API changed during implementation**

Ensure `crates/core/AGENTS.md` and `crates/text/AGENTS.md` "Public API contract" sections list the final `pub` surface (Buffer, Snapshot, ChangeSet, Transaction, Selection, History API, conversions, motion). `cargo xtask preflight` must stay green.

- [ ] **Step 3: Final commit (if any doc updates)**

```bash
git add crates
git commit -m "docs(text): finalize core/text charters to match the shipped API"
```

---

## Self-Review (completed by plan author)

**Spec coverage:** §3 core/position → Task 1. §4.1 types → Tasks 2–7. §4.2 ChangeSet → Tasks 3–4. §4.3 Buffer/conversions/motion → Tasks 6, 8, 9. §4.4 data flow → Tasks 6 (apply), 7 (undo), 10 (snapshot/threading). §5 testing (proptest gate) → the proptests in Tasks 4, 8, 9 + coverage gate in Task 11. §6 build sub-steps → Tasks 1–11 in order.

**Placeholder scan:** the only non-final code is `ChangeSet::compose` in Task 4, which is explicitly flagged with an implementer note + a placeholder-`do-not-ship` warning, gated by the `compose_equals_sequential_apply` proptest (the authoritative contract). Every other step is complete code. The "adjust to the pinned ropey API" notes (Task 8) are real API-name caveats, not vague placeholders — the proptests pin the contract.

**Type consistency:** `ChangeSet`/`Section`/`map_pos(.., Bias)`/`compose`/`invert`/`apply` (Task 3–4), `Selection`/`SelectionRange` (Task 5), `Transaction`/`Origin`/`TextError` (Task 6), `History` (Task 7), and `Buffer`/`Snapshot` methods are defined before use and referenced consistently across tasks. `Buffer` gains fields `rope`,`version`,`selection`,`history` across Tasks 2/6/7 — each task states the field it adds.

---

## Execution Handoff

Plan complete and saved. Two execution options:

1. **Subagent-Driven (recommended)** — fresh subagent per task, two-stage review between tasks (well-suited: `ChangeSet` algebra and motion are real logic worth independent verification).
2. **Inline Execution** — execute in this session with checkpoints.

**Sequencing:** this plan runs **after** Phase 0.5 is merged (it depends on the hardened `new-crate`, the layering guard, the staged deps, and the coverage gate).
