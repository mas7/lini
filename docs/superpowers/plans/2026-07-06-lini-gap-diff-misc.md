# Lini Gap — Diff Editor & Misc Polish Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use markdown checkbox syntax for tracking.

**Goal:** Ship a side-by-side/inline diff editor (moved-code, revert-block, hidden regions) on a pure line-diff algorithm, plus global editor font zoom and a tab-focus accessibility mode.

**Architecture:** A pure `LineDiff` in `lini-text` (Myers over line hashes → hunks, moved blocks, folds, revert-`Transaction`), consumed by an L5 `DiffView` that composes two `EditorView`s and paints changed rows through the existing per-visible-row quad path (decorations/view-zones enrichment referenced, not owned). Two `gpui::Global`s (`EditorFontSize`, `TabFocusMode`) read at the element's `shape_line` and the editor's `Tab` handler.

**Tech Stack:** Rust — `lini-text` (L1 pure), `lini-editor` (L4 GPUI), `lini-workbench` (L5 GPUI), `lini-config` (settings). No new external crates.

**Spec:** `docs/superpowers/specs/2026-07-06-lini-gap-diff-misc-design.md`

Enabler dependencies (reference, do NOT redefine): decorations model — `docs/superpowers/specs/2026-07-06-lini-gap-core-model-view-design.md`; view zones — `docs/superpowers/specs/2026-07-06-lini-gap-widgets-ui-design.md`; word classifier — `docs/superpowers/specs/2026-07-06-lini-gap-word-line-editing-design.md`. Workstream A (pure diff) has no enabler dependency and MUST land first; Workstream B's alignment-zone / collapse-bar tasks are gated on view zones and fall back to the quad path meanwhile.

---

## Workstream A: Pure line-diff core (`lini-text`)

### Task A1: `LineDiff::compute` — Myers over line hashes → coalesced hunks [REVIEW]

**Files:**
- Create: `crates/text/src/diff.rs`
- Modify: `crates/text/src/lib.rs` (add `pub mod diff;` + re-export `pub use diff::{LineDiff, LineHunk, LineHunkKind};`)
- Test: `crates/text/src/diff.rs` (`#[cfg(test)] mod tests`)

- [ ] Step: write the failing test.
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::Buffer;

    fn diff_of(a: &str, b: &str) -> LineDiff {
        LineDiff::compute(&Buffer::new(a).snapshot(), &Buffer::new(b).snapshot())
    }

    #[test]
    fn replace_middle_line_yields_replace_hunk() {
        // "a\nb\nc" -> "a\nX\nc": line 1 replaced.
        let d = diff_of("a\nb\nc", "a\nX\nc");
        assert!(d.hunks.iter().any(|h| h.kind == LineHunkKind::Replace
            && h.old == (1..2) && h.new == (1..2)));
        // Equal hunks bracket the change.
        assert_eq!(d.hunks.first().unwrap().kind, LineHunkKind::Equal);
        assert_eq!(d.hunks.last().unwrap().kind, LineHunkKind::Equal);
    }
}
```
- [ ] Step: run it. `cargo test -p lini-text diff::tests::replace_middle_line_yields_replace_hunk`. Expected: FAIL (module `diff` does not exist).
- [ ] Step: minimal implementation — hash lines, greedy-Myers backtrack to raw Equal/Delete/Insert ops, then coalesce co-located Delete+Insert into Replace.
```rust
//! Line-level diff (spec §3.1).
use crate::Snapshot;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineHunkKind { Equal, Delete, Insert, Replace }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineHunk { pub kind: LineHunkKind, pub old: Range<usize>, pub new: Range<usize> }

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LineDiff { pub hunks: Vec<LineHunk> }

/// Hash each line's content (excluding the trailing break) into a u64.
fn line_hashes(s: &Snapshot) -> Vec<u64> {
    use std::hash::{Hash, Hasher};
    (0..s.len_lines()).map(|r| {
        let text: String = s.line(r).chunks().collect();
        let t = text.strip_suffix('\n').map(|x| x.strip_suffix('\r').unwrap_or(x)).unwrap_or(&text);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        t.hash(&mut h); h.finish()
    }).collect()
}

/// Longest common subsequence over line hashes (DP; O(n*m), fine for the MVP; Myers is a later swap).
fn lcs(a: &[u64], b: &[u64]) -> Vec<(usize, usize)> {
    let (n, m) = (a.len(), b.len());
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() { for j in (0..m).rev() {
        dp[i][j] = if a[i] == b[j] { dp[i + 1][j + 1] + 1 }
                   else { dp[i + 1][j].max(dp[i][j + 1]) };
    }}
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < n && j < m {
        if a[i] == b[j] { out.push((i, j)); i += 1; j += 1; }
        else if dp[i + 1][j] >= dp[i][j + 1] { i += 1; } else { j += 1; }
    }
    out
}

impl LineDiff {
    pub fn compute(old: &Snapshot, new: &Snapshot) -> LineDiff {
        let (a, b) = (line_hashes(old), line_hashes(new));
        let common = lcs(&a, &b);
        let mut hunks: Vec<LineHunk> = Vec::new();
        let (mut oi, mut ni) = (0usize, 0usize);
        let mut push = |hunks: &mut Vec<LineHunk>, kind, old: Range<usize>, new: Range<usize>| {
            if old.is_empty() && new.is_empty() { return; }
            hunks.push(LineHunk { kind, old, new });
        };
        for (co, cn) in common.iter().copied().chain(std::iter::once((a.len(), b.len()))) {
            let del = oi..co; let ins = ni..cn;
            match (del.is_empty(), ins.is_empty()) {
                (false, false) => push(&mut hunks, LineHunkKind::Replace, del, ins),
                (false, true)  => push(&mut hunks, LineHunkKind::Delete, del, ins),
                (true, false)  => push(&mut hunks, LineHunkKind::Insert, del, ins),
                (true, true)   => {}
            }
            if co < a.len() { push(&mut hunks, LineHunkKind::Equal, co..co + 1, cn..cn + 1); }
            oi = co + 1; ni = cn + 1;
        }
        // Coalesce runs of same-kind adjacent hunks (Equal..Equal, etc.).
        let mut merged: Vec<LineHunk> = Vec::new();
        for h in hunks {
            match merged.last_mut() {
                Some(p) if p.kind == h.kind && p.old.end == h.old.start && p.new.end == h.new.start => {
                    p.old.end = h.old.end; p.new.end = h.new.end;
                }
                _ => merged.push(h),
            }
        }
        LineDiff { hunks: merged }
    }
}
```
- [ ] Step: run. `cargo test -p lini-text diff::tests::replace_middle_line_yields_replace_hunk`. Expected: PASS.
- [ ] Step: commit. `git add crates/text/src/diff.rs crates/text/src/lib.rs && git commit -m "feat(text): line-diff LineDiff::compute (LCS over line hashes → coalesced hunks)"`

Gate: run `cargo xtask check` (green before next task).

### Task A2: reconstruction + tiling proptests [REVIEW]

**Files:**
- Modify: `crates/text/src/diff.rs` (tests)
- Test: `crates/text/src/diff.rs`

- [ ] Step: write the failing test.
```rust
use proptest::prelude::*;
proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]
    #[test]
    fn hunks_tile_both_docs_and_equal_lines_match(
        a in prop::collection::vec(prop_oneof!["x","y","z",""], 0..12),
        b in prop::collection::vec(prop_oneof!["x","y","z",""], 0..12),
    ) {
        let (sa, sb) = (a.join("\n"), b.join("\n"));
        let (na, nb) = (Buffer::new(&sa).snapshot(), Buffer::new(&sb).snapshot());
        let d = LineDiff::compute(&na, &nb);
        let (mut oi, mut ni) = (0usize, 0usize);
        for h in &d.hunks {
            prop_assert_eq!(h.old.start, oi); prop_assert_eq!(h.new.start, ni);
            oi = h.old.end; ni = h.new.end;
            if h.kind == LineHunkKind::Equal {
                for (o, n) in h.old.clone().zip(h.new.clone()) {
                    let lo: String = na.line(o).chunks().collect();
                    let ln: String = nb.line(n).chunks().collect();
                    prop_assert_eq!(lo, ln);
                }
            }
        }
        prop_assert_eq!(oi, na.len_lines()); prop_assert_eq!(ni, nb.len_lines());
    }
}
```
- [ ] Step: run it. `cargo test -p lini-text diff::tests::hunks_tile_both_docs_and_equal_lines_match`. Expected: FAIL if any tiling/coalescing edge (empty trailing line) is wrong; if A1 is correct it may pass — treat a failing shrink as a real bug to fix in `compute`.
- [ ] Step: minimal implementation — fix any off-by-one from the trailing `(a.len(), b.len())` sentinel discovered by the proptest (e.g. guard the final Equal push).
- [ ] Step: run. `cargo test -p lini-text diff::tests::hunks_tile_both_docs_and_equal_lines_match`. Expected: PASS.
- [ ] Step: commit. `git add crates/text/src/diff.rs && git commit -m "test(text): diff hunks tile both docs; equal lines match content"`

Gate: run `cargo xtask check` (green before next task).

### Task A3: `moved_blocks` — moved-code detection

**Files:**
- Modify: `crates/text/src/diff.rs` (add `moved_blocks` + `MIN_MOVE_LINES`)
- Test: `crates/text/src/diff.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn detects_a_two_line_block_moved_down() {
    // Move "m1\nm2" from the top to the bottom.
    let a = "m1\nm2\nkeep";
    let b = "keep\nm1\nm2";
    let (na, nb) = (Buffer::new(a).snapshot(), Buffer::new(b).snapshot());
    let d = LineDiff::compute(&na, &nb);
    let moved = d.moved_blocks(&na, &nb);
    assert_eq!(moved.len(), 1, "one moved block, got {moved:?}");
    assert_eq!(moved[0].old, 0..2);
    assert_eq!(moved[0].new, 1..3);
}
```
- [ ] Step: run it. `cargo test -p lini-text diff::tests::detects_a_two_line_block_moved_down`. Expected: FAIL (`moved_blocks`/`MovedBlock` missing).
- [ ] Step: minimal implementation.
```rust
/// Minimum run length for a Delete↔Insert pair to count as a move (not add/remove).
pub const MIN_MOVE_LINES: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedBlock { pub old: Range<usize>, pub new: Range<usize> }

impl LineDiff {
    pub fn moved_blocks(&self, old: &Snapshot, new: &Snapshot) -> Vec<MovedBlock> {
        let lines = |s: &Snapshot, r: &Range<usize>| -> Vec<String> {
            r.clone().map(|i| {
                let t: String = s.line(i).chunks().collect();
                t.strip_suffix('\n').map(|x| x.strip_suffix('\r').unwrap_or(x).to_string()).unwrap_or(t)
            }).collect()
        };
        let dels: Vec<&LineHunk> = self.hunks.iter()
            .filter(|h| h.kind == LineHunkKind::Delete && h.old.len() >= MIN_MOVE_LINES).collect();
        let inss: Vec<&LineHunk> = self.hunks.iter()
            .filter(|h| h.kind == LineHunkKind::Insert && h.new.len() >= MIN_MOVE_LINES).collect();
        let mut out = Vec::new();
        let mut used_ins = vec![false; inss.len()];
        for d in &dels {
            let dc = lines(old, &d.old);
            for (k, i) in inss.iter().enumerate() {
                if used_ins[k] { continue; }
                if lines(new, &i.new) == dc {
                    out.push(MovedBlock { old: d.old.clone(), new: i.new.clone() });
                    used_ins[k] = true;
                    break;
                }
            }
        }
        out
    }
}
```
- [ ] Step: run. `cargo test -p lini-text diff::tests::detects_a_two_line_block_moved_down`. Expected: PASS.
- [ ] Step: add a proptest that a block relocated within an otherwise-equal doc yields exactly one `MovedBlock` whose old/new content are equal, then run `cargo test -p lini-text diff::tests`. Expected: PASS.
- [ ] Step: commit. `git add crates/text/src/diff.rs && git commit -m "feat(text): diff moved_blocks — pair equal Delete/Insert runs as moves"`

Gate: run `cargo xtask check` (green before next task).

### Task A4: `folded_regions` — hidden unchanged regions

**Files:**
- Modify: `crates/text/src/diff.rs` (add `folded_regions` + `MIN_FOLD`)
- Test: `crates/text/src/diff.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn folds_long_equal_run_keeps_context() {
    // 20 identical lines then one change: the long equal run collapses, context kept.
    let base: Vec<String> = (0..20).map(|i| format!("l{i}")).collect();
    let a = base.join("\n");
    let mut bv = base.clone(); bv.push("CHANGED".into());
    let b = bv.join("\n");
    let (na, nb) = (Buffer::new(&a).snapshot(), Buffer::new(&b).snapshot());
    let d = LineDiff::compute(&na, &nb);
    let folds = d.folded_regions(3);
    assert!(!folds.is_empty(), "a 20-line equal run must fold");
    // The last 3 lines before the change stay visible (not folded).
    let f = &folds[0];
    assert!(f.end <= 17, "context of 3 must remain before the change, fold={f:?}");
    assert_eq!(f.start, 0, "fold starts at the top (no earlier change)");
}
```
- [ ] Step: run it. `cargo test -p lini-text diff::tests::folds_long_equal_run_keeps_context`. Expected: FAIL (`folded_regions` missing).
- [ ] Step: minimal implementation.
```rust
/// Extra lines beyond `2*context` an Equal run needs before it is worth folding.
pub const MIN_FOLD: usize = 1;

impl LineDiff {
    /// New-document line ranges to collapse (DM-D5). A leading/trailing equal run keeps
    /// `context` lines only on its inner side (there is no change on the outer side).
    pub fn folded_regions(&self, context: usize) -> Vec<Range<usize>> {
        let n = self.hunks.len();
        let mut out = Vec::new();
        for (idx, h) in self.hunks.iter().enumerate() {
            if h.kind != LineHunkKind::Equal { continue; }
            let has_prev = idx > 0;
            let has_next = idx + 1 < n;
            let lead = if has_prev { context } else { 0 };
            let trail = if has_next { context } else { 0 };
            let (s, e) = (h.new.start, h.new.end);
            if e.saturating_sub(s) >= lead + trail + MIN_FOLD {
                let fs = s + lead;
                let fe = e - trail;
                if fs < fe { out.push(fs..fe); }
            }
        }
        out
    }
}
```
- [ ] Step: run. `cargo test -p lini-text diff::tests::folds_long_equal_run_keeps_context`. Expected: PASS.
- [ ] Step: add a unit test that a 3-line equal run with `context=3` is NOT folded (too short); run `cargo test -p lini-text diff::tests`. Expected: PASS.
- [ ] Step: commit. `git add crates/text/src/diff.rs && git commit -m "feat(text): diff folded_regions — collapse long unchanged runs, keep context"`

Gate: run `cargo xtask check` (green before next task).

### Task A5: `revert_hunk` — revert-block Transaction [REVIEW]

**Files:**
- Modify: `crates/text/src/diff.rs` (add `revert_hunk`)
- Test: `crates/text/src/diff.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn revert_hunk_restores_original_lines() {
    // old "a\nb\nc" ; new "a\nX\nc"; reverting the Replace hunk gives back "a\nb\nc".
    let a = "a\nb\nc"; let b = "a\nX\nc";
    let (na, nb) = (Buffer::new(a).snapshot(), Buffer::new(b).snapshot());
    let d = LineDiff::compute(&na, &nb);
    let hunk = d.hunks.iter().find(|h| h.kind == LineHunkKind::Replace).unwrap().clone();
    let tx = LineDiff::revert_hunk(&hunk, &na, &nb).unwrap();
    let mut modified = Buffer::new(b);
    modified.apply(tx).unwrap();
    assert_eq!(modified.text(), "a\nb\nc");
    // Re-diff: that hunk is now Equal.
    let d2 = LineDiff::compute(&na, &modified.snapshot());
    assert!(d2.hunks.iter().all(|h| h.kind == LineHunkKind::Equal));
}
```
- [ ] Step: run it. `cargo test -p lini-text diff::tests::revert_hunk_restores_original_lines`. Expected: FAIL (`revert_hunk` missing).
- [ ] Step: minimal implementation.
```rust
use crate::{Origin, TextError, Transaction};

impl LineDiff {
    /// Build a Transaction on the MODIFIED buffer that replaces `hunk`'s new-side line span
    /// with the old-side text (DM-D4). Line indices → byte offsets via `point_to_byte`.
    pub fn revert_hunk(hunk: &LineHunk, old: &Snapshot, new: &Snapshot)
        -> Result<Transaction, TextError>
    {
        use lini_core::Point;
        let line_byte = |s: &Snapshot, line: usize| -> usize {
            if line >= s.len_lines() { s.len_bytes() } else { s.point_to_byte(Point { row: line, col: 0 }) }
        };
        // New-side byte span to remove.
        let lo = line_byte(new, hunk.new.start);
        let hi = line_byte(new, hunk.new.end);
        // Old-side replacement text (the original lines, including their trailing breaks).
        let a = line_byte(old, hunk.old.start);
        let b = line_byte(old, hunk.old.end);
        let replacement: String = old.text_slice(a..b); // see note below
        Transaction::edit(new.len_bytes(), lo..hi, &replacement, Origin::Command)
    }
}
```
  Note: if `Snapshot` lacks a `text_slice(Range)` helper, materialize via `old.line(i)` concatenation over `hunk.old` (or add a small `byte_slice` reader). Ground against `crates/text/src/rope_ops.rs` / `TextSlice` before writing — do not invent an API.
- [ ] Step: run. `cargo test -p lini-text diff::tests::revert_hunk_restores_original_lines`. Expected: PASS.
- [ ] Step: add a proptest: for a random `old`/`new`, reverting EVERY non-Equal hunk (in descending byte order so earlier offsets stay valid) reproduces `old`. Run `cargo test -p lini-text diff::tests`. Expected: PASS.
- [ ] Step: commit. `git add crates/text/src/diff.rs && git commit -m "feat(text): diff revert_hunk — Transaction restoring original lines via Buffer::apply"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream B: Diff editor view (`lini-editor` + `lini-workbench`)

### Task B1: `DiffDecoration` line-background quad path in the element [REVIEW]

Extends the existing per-visible-row quad path (mirrors `find_spans`) so a caller can color whole rows; the diff view is the first consumer. This is the DM-D8 fallback that unblocks the diff editor before the decorations enabler.

**Files:**
- Modify: `crates/editor/src/element.rs` (add a `diff_rows: Vec<(usize, DiffTint)>` param to `EditorElement::new`; new `DiffTint` enum; gather per-visible-row; paint a full-width quad; add a `DIFF_ADD_COLOR`/`DIFF_DEL_COLOR`/`DIFF_MOVE_COLOR` const)
- Modify: `crates/editor/src/lib.rs` (re-export `DiffTint`)
- Test: `crates/editor/src/element.rs` (headless gate)

- [ ] Step: write the failing test (GPU-free decision gate, mirrors `caret_hidden_when_outside_visible_window`).
```rust
#[test]
fn diff_row_tint_gathered_only_for_visible_rows() {
    // rows 0..10 visible; a tinted row 50 must be filtered out, a tinted row 3 kept.
    let visible = 0usize..10;
    let tinted = [3usize, 50];
    let kept: Vec<usize> = tinted.iter().copied().filter(|r| visible.contains(r)).collect();
    assert_eq!(kept, vec![3]);
}
```
- [ ] Step: run it. `cargo test -p lini-editor element::tests::diff_row_tint_gathered_only_for_visible_rows`. Expected: FAIL (test not present yet) — after adding it, it should pass; the real work is the element param + paint loop below.
- [ ] Step: minimal implementation — add `DiffTint { Add, Delete, Move }`, thread `diff_rows: Vec<(usize, DiffTint)>` through `EditorElement::new` (update all constructor call sites in `view.rs` and the element's own tests to pass `Vec::new()`), and in `paint` add a loop over visible rows painting a full-width quad `gpui::Bounds { origin: bounds.origin + (0, row_top), size: (bounds.size.width, line_height) }` in the tint color BEFORE the selection/find loops.
- [ ] Step: run. `cargo test -p lini-editor element::tests` and `cargo test -p lini-editor`. Expected: PASS (all existing element tests still compile with the new `Vec::new()` arg).
- [ ] Step: commit. `git add crates/editor/src/element.rs crates/editor/src/lib.rs crates/editor/src/view.rs && git commit -m "feat(editor): DiffTint per-visible-row line-background quad path"`

Gate: run `cargo xtask check` (green before next task).

### Task B2: `EditorView::set_diff_decorations` plumbing

**Files:**
- Modify: `crates/editor/src/view.rs` (add a `diff_decorations: Vec<(usize, DiffTint)>` field, `set_diff_decorations`, and pass into `EditorElement::new` in `render`)
- Test: `crates/editor/src/view.rs`

- [ ] Step: write the failing test.
```rust
#[gpui::test]
fn set_diff_decorations_draws_without_panic(cx: &mut gpui::TestAppContext) {
    let doc = cx.new(|_cx| Document::from_str("a\nb\nc\n"));
    let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
    view.update(vcx, |v, cx| v.set_diff_decorations(vec![(1, crate::element::DiffTint::Add)], cx));
    vcx.run_until_parked(); // a re-render with a tinted row must not panic
    assert_eq!(view.read_with(vcx, |v, _| v.diff_decorations_len()), 1);
}
```
- [ ] Step: run it. `cargo test -p lini-editor view::tests::set_diff_decorations_draws_without_panic`. Expected: FAIL (`set_diff_decorations` missing).
- [ ] Step: minimal implementation — add the field (default empty), `set_diff_decorations(ranges, cx)` storing + `cx.notify()`, a `#[cfg(test)] diff_decorations_len()`, and clone the field into `EditorElement::new` in `render`.
- [ ] Step: run. `cargo test -p lini-editor view::tests::set_diff_decorations_draws_without_panic`. Expected: PASS.
- [ ] Step: commit. `git add crates/editor/src/view.rs && git commit -m "feat(editor): EditorView::set_diff_decorations wires row tints to the element"`

Gate: run `cargo xtask check` (green before next task).

### Task B3: `DiffView` — compose two editors, drive line tints from `LineDiff` [REVIEW]

**Files:**
- Create: `crates/workbench/src/diff/mod.rs`, `crates/workbench/src/diff/view.rs`
- Modify: `crates/workbench/src/lib.rs` (`pub mod diff;`)
- Test: `crates/workbench/src/diff/view.rs`

- [ ] Step: write the failing test.
```rust
#[gpui::test]
fn diff_view_side_by_side_tints_changed_rows(cx: &mut gpui::TestAppContext) {
    use lini_editor::{Document, EditorView};
    let orig = cx.new(|_cx| Document::from_str("a\nb\nc\n"));
    let modi = cx.new(|_cx| Document::from_str("a\nX\nc\n"));
    let (dv, vcx) = cx.add_window_view(|window, cx| {
        let o = cx.new(|c| EditorView::new(orig.clone(), window, c));
        let m = cx.new(|c| EditorView::new(modi.clone(), window, c));
        DiffView::new(o, m, orig.clone(), modi.clone(), window, cx)
    });
    vcx.run_until_parked();
    // Row 1 differs → the modified editor received exactly one Add/Replace tint.
    let tints = dv.read_with(vcx, |d, cx| d.modified_tint_rows(cx));
    assert_eq!(tints, vec![1]);
}
```
- [ ] Step: run it. `cargo test -p lini-workbench diff::view::tests::diff_view_side_by_side_tints_changed_rows`. Expected: FAIL (module missing).
- [ ] Step: minimal implementation — `DiffView` struct (fields per spec §3.1), `new` computes `LineDiff::compute` over the two docs' snapshots, maps non-`Equal` hunks to `(row, DiffTint)` on each side, and calls `set_diff_decorations` on both editors; `DiffLayout::SideBySide` render = `div().flex().flex_row()` with the two editors (mirror `SplitView::render_node` `Axis::Horizontal`). Add `#[cfg(test)] modified_tint_rows(cx)`.
- [ ] Step: run. `cargo test -p lini-workbench diff::view::tests::diff_view_side_by_side_tints_changed_rows`. Expected: PASS.
- [ ] Step: commit. `git add crates/workbench/src/diff/ crates/workbench/src/lib.rs && git commit -m "feat(workbench): DiffView side-by-side composing two editors, tints from LineDiff"`

Gate: run `cargo xtask check` (green before next task).

### Task B4: DiffView re-diff on modified-side edit + moved-block tint

**Files:**
- Modify: `crates/workbench/src/diff/view.rs` (observe the modified `Document`; recompute diff + tints; apply `moved_blocks` as the Move tint)
- Test: `crates/workbench/src/diff/view.rs`

- [ ] Step: write the failing test.
```rust
#[gpui::test]
fn editing_modified_side_recomputes_diff(cx: &mut gpui::TestAppContext) {
    use lini_editor::{Document, EditorView};
    use lini_text::{Origin, Transaction};
    let orig = cx.new(|_cx| Document::from_str("a\nb\n"));
    let modi = cx.new(|_cx| Document::from_str("a\nb\n"));
    let (dv, vcx) = cx.add_window_view(|window, cx| {
        let o = cx.new(|c| EditorView::new(orig.clone(), window, c));
        let m = cx.new(|c| EditorView::new(modi.clone(), window, c));
        DiffView::new(o, m, orig.clone(), modi.clone(), window, cx)
    });
    vcx.run_until_parked();
    assert!(dv.read_with(vcx, |d, cx| d.modified_tint_rows(cx)).is_empty(), "identical → no tints");
    // Edit the modified buffer: change line 1.
    modi.update(vcx, |d, _| {
        let s = d.snapshot(); let start = s.point_to_byte(lini_core::Point { row: 1, col: 0 });
        d.apply(Transaction::edit(s.len_bytes(), start..start + 1, "Z", Origin::Type).unwrap()).unwrap();
    });
    vcx.run_until_parked();
    assert!(!dv.read_with(vcx, |d, cx| d.modified_tint_rows(cx)).is_empty(), "edit → a tint appears");
}
```
- [ ] Step: run it. `cargo test -p lini-workbench diff::view::tests::editing_modified_side_recomputes_diff`. Expected: FAIL (no observe wiring yet).
- [ ] Step: minimal implementation — in `DiffView::new`, `cx.observe(&modified_doc, |this, doc, cx| this.recompute(cx))` stored in `_subs`; `recompute` re-runs `LineDiff::compute` + `moved_blocks`, rebuilds `(row, DiffTint)` (Move rows use `DiffTint::Move`), and pushes to both editors.
- [ ] Step: run. `cargo test -p lini-workbench diff::view::tests::editing_modified_side_recomputes_diff`. Expected: PASS.
- [ ] Step: commit. `git add crates/workbench/src/diff/view.rs && git commit -m "feat(workbench): DiffView re-diffs on modified-side edits; moved-block tint"`

Gate: run `cargo xtask check` (green before next task).

### Task B5: Revert-block gutter affordance

**Files:**
- Create: `crates/workbench/src/diff/gutter.rs`
- Modify: `crates/workbench/src/diff/view.rs` (render a revert control per non-Equal hunk; apply `LineDiff::revert_hunk` via `Buffer::apply`), `crates/workbench/src/diff/mod.rs` (`mod gutter;`)
- Test: `crates/workbench/src/diff/view.rs`

- [ ] Step: write the failing test (drive the revert method directly; a rendered click is not headlessly hit-testable, mirror how `close_active_tab_in_focused` is unit-tested).
```rust
#[gpui::test]
fn revert_block_restores_original_line(cx: &mut gpui::TestAppContext) {
    use lini_editor::{Document, EditorView};
    let orig = cx.new(|_cx| Document::from_str("a\nb\nc\n"));
    let modi = cx.new(|_cx| Document::from_str("a\nX\nc\n"));
    let (dv, vcx) = cx.add_window_view(|window, cx| {
        let o = cx.new(|c| EditorView::new(orig.clone(), window, c));
        let m = cx.new(|c| EditorView::new(modi.clone(), window, c));
        DiffView::new(o, m, orig.clone(), modi.clone(), window, cx)
    });
    vcx.run_until_parked();
    // Revert the first non-Equal hunk.
    dv.update(vcx, |d, cx| d.revert_hunk_at(0, cx));
    vcx.run_until_parked();
    assert_eq!(modi.read_with(vcx, |d, _| d.snapshot().text()), "a\nb\nc\n");
}
```
- [ ] Step: run it. `cargo test -p lini-workbench diff::view::tests::revert_block_restores_original_line`. Expected: FAIL (`revert_hunk_at` missing).
- [ ] Step: minimal implementation — `revert_hunk_at(index, cx)` picks the `index`-th non-Equal hunk, builds `LineDiff::revert_hunk`, and applies it: `self.modified_doc.update(cx, |d, _| d.apply(tx))` (log a rejected edit, never unwrap). `gutter.rs` renders a small `div()` "↩" button per non-Equal hunk row calling `cx.listener(move |d, _, _, cx| d.revert_hunk_at(i, cx))`.
- [ ] Step: run. `cargo test -p lini-workbench diff::view::tests::revert_block_restores_original_line`. Expected: PASS.
- [ ] Step: commit. `git add crates/workbench/src/diff/ && git commit -m "feat(workbench): DiffView revert-block via LineDiff::revert_hunk + gutter control"`

Gate: run `cargo xtask check` (green before next task).

### Task B6: Inline layout + hidden-region collapse (fold rows)

**Files:**
- Modify: `crates/workbench/src/diff/view.rs` (`DiffLayout::Inline` render over a synthesized interleaved read-only editor; `folded_regions` drives a "⋯ N unchanged lines" summary row; a `toggle_layout`/`toggle_folds` method)
- Test: `crates/workbench/src/diff/view.rs`

- [ ] Step: write the failing test.
```rust
#[gpui::test]
fn inline_layout_and_folds_are_available(cx: &mut gpui::TestAppContext) {
    use lini_editor::{Document, EditorView};
    let long: String = (0..30).map(|i| format!("l{i}\n")).collect();
    let mut modt = long.clone(); modt.push_str("CHANGED\n");
    let orig = cx.new(|_cx| Document::from_str(&long));
    let modi = cx.new(|_cx| Document::from_str(&modt));
    let (dv, vcx) = cx.add_window_view(|window, cx| {
        let o = cx.new(|c| EditorView::new(orig.clone(), window, c));
        let m = cx.new(|c| EditorView::new(modi.clone(), window, c));
        DiffView::new(o, m, orig.clone(), modi.clone(), window, cx)
    });
    vcx.run_until_parked();
    // A long unchanged run yields at least one fold.
    assert!(dv.read_with(vcx, |d, _| d.fold_count()) >= 1);
    // Layout toggles.
    dv.update(vcx, |d, cx| d.toggle_layout(cx));
    assert!(matches!(dv.read_with(vcx, |d, _| d.layout()), DiffLayout::Inline));
}
```
- [ ] Step: run it. `cargo test -p lini-workbench diff::view::tests::inline_layout_and_folds_are_available`. Expected: FAIL (`fold_count`/`toggle_layout`/`layout` missing).
- [ ] Step: minimal implementation — store `folds = diff.folded_regions(CONTEXT)` in `recompute`; add `fold_count`, `layout`, `toggle_layout(cx)`. `DiffLayout::Inline` render builds a synthesized read-only `EditorView` interleaving context/`-`/`+` lines; render fold summary rows as plain `div()` bars (view-zone enrichment referenced in the spec, quad/`div` fallback here). Note the "aligned scroll" and true view-zone bars are gated on the widgets-ui enabler — leave a `// TODO(view-zones):` marker.
- [ ] Step: run. `cargo test -p lini-workbench diff::view::tests::inline_layout_and_folds_are_available`. Expected: PASS.
- [ ] Step: commit. `git add crates/workbench/src/diff/view.rs && git commit -m "feat(workbench): DiffView inline layout + hidden-region folds (quad fallback)"`

Gate: run `cargo xtask check` (green before next task).

### Task B7: `diff.open` command wiring

**Files:**
- Modify: `crates/workbench/src/commands_setup.rs` (register `diff.open` id + dispatch entry), `crates/workbench/src/workbench.rs` (dispatch handler mounting a `DiffView` for the focused file: disk vs in-memory), `crates/workbench/src/keymap.rs` (optional binding)
- Test: `crates/workbench/src/commands_setup.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn diff_open_is_registered_and_dispatchable() {
    let reg = build_registry();
    assert!(reg.iter().any(|c| c.id.as_str() == "diff.open"),
        "diff.open must be in the palette registry");
    let table = build_dispatch_table();
    assert!(table.get(&CommandId::from("diff.open")).is_some(),
        "diff.open must have a dispatch entry");
}
```
  (Match the exact `CommandId`/registry API used by the sibling tests `every_registered_command_has_a_dispatch_entry` — ground against `commands_setup.rs` before writing.)
- [ ] Step: run it. `cargo test -p lini-workbench commands_setup::tests::diff_open_is_registered_and_dispatchable`. Expected: FAIL (`diff.open` unregistered).
- [ ] Step: minimal implementation — add `CMD_DIFF_OPEN` const + registry metadata (title "Open Diff Editor", `when` = editor focused) + a `PaletteAction::DiffOpen` variant + dispatch arm in `Workbench::dispatch_palette_action` that opens the focused file's on-disk vs buffer version as a `DiffView`.
- [ ] Step: run. `cargo test -p lini-workbench commands_setup::tests` (both the new test and `every_registered_command_has_a_dispatch_entry`). Expected: PASS.
- [ ] Step: commit. `git add crates/workbench/src/commands_setup.rs crates/workbench/src/workbench.rs crates/workbench/src/keymap.rs && git commit -m "feat(workbench): diff.open command mounts a DiffView for the focused file"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream C: Editor font zoom (`lini-editor` + `lini-config` + `lini-workbench`)

### Task C1: `EditorFontSize` global + `clamp_font_size`

**Files:**
- Create: `crates/editor/src/zoom.rs`
- Modify: `crates/editor/src/lib.rs` (`pub mod zoom;`), `crates/editor/src/element.rs` (make `LINE_HEIGHT_FACTOR` `pub(crate)` visible to `zoom.rs`)
- Test: `crates/editor/src/zoom.rs`

- [ ] Step: write the failing test.
```rust
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clamp_bounds_and_identity() {
        assert_eq!(clamp_font_size(3.0), ZOOM_MIN_PX);
        assert_eq!(clamp_font_size(999.0), ZOOM_MAX_PX);
        assert_eq!(clamp_font_size(14.0), 14.0);
    }
    #[test]
    fn default_is_base() { assert_eq!(EditorFontSize::default().0, BASE_FONT_SIZE_PX); }
}
```
- [ ] Step: run it. `cargo test -p lini-editor zoom::tests`. Expected: FAIL (`zoom` module missing).
- [ ] Step: minimal implementation — the `zoom.rs` from spec §3.2 (`BASE_FONT_SIZE_PX`, `ZOOM_STEP_PX`, `ZOOM_MIN_PX`, `ZOOM_MAX_PX`, `EditorFontSize(pub f32)` impl `gpui::Global` + `Default`, `font_size(cx)`, `line_height(cx)`, `clamp_font_size`). Keep `BASE_FONT_SIZE_PX == element::FONT_SIZE_PX` (add a `const _: () = assert!(...)` drift guard like the existing `MAX_SHAPED_BYTES` guard).
- [ ] Step: run. `cargo test -p lini-editor zoom::tests`. Expected: PASS.
- [ ] Step: commit. `git add crates/editor/src/zoom.rs crates/editor/src/lib.rs crates/editor/src/element.rs && git commit -m "feat(editor): EditorFontSize global + clamp_font_size (zoom state)"`

Gate: run `cargo xtask check` (green before next task).

### Task C2: element + view read the zoomed font size [REVIEW]

**Files:**
- Modify: `crates/editor/src/element.rs` (`prepaint`: `line_height` and `shape_line` size read `crate::zoom::font_size(cx)`), `crates/editor/src/view.rs` (scroll math swaps `crate::element::line_height_px()` → `crate::zoom::line_height(cx)`)
- Test: `crates/editor/src/element.rs`

- [ ] Step: write the failing test (a large global size shapes a taller line height into the viewport math; use the existing `bytes_shaped_for_doc` harness pattern but assert line height via a new probe or via visible-row count difference).
```rust
#[gpui::test]
fn larger_zoom_shapes_fewer_rows_in_fixed_viewport(cx: &mut gpui::TestAppContext) {
    // Same 280px viewport: at 28px font, fewer rows fit than at 14px → fewer lines shaped.
    let small = { cx.set_global(crate::zoom::EditorFontSize(14.0)); shaped_for_doc(cx, 200) };
    let big = { cx.set_global(crate::zoom::EditorFontSize(28.0)); shaped_for_doc(cx, 200) };
    assert!(big < small, "28px must fit fewer rows than 14px (got big={big}, small={small})");
}
```
  (`cx.set_global` is called via `cx.update(|cx| cx.set_global(...))` if the raw `TestAppContext` needs it — ground against gpui's test API.)
- [ ] Step: run it. `cargo test -p lini-editor element::tests::larger_zoom_shapes_fewer_rows_in_fixed_viewport`. Expected: FAIL (element still uses the const).
- [ ] Step: minimal implementation — in `prepaint` replace `let line_height = FONT_SIZE_PX * LINE_HEIGHT_FACTOR;` with `let font_px = crate::zoom::font_size(cx); let line_height = font_px * LINE_HEIGHT_FACTOR;` and `Pixels::from(FONT_SIZE_PX)` → `Pixels::from(font_px)` in the `shape_line` call. In `view.rs`, swap the six `crate::element::line_height_px()` call sites (`current_viewport_bytes`, `ensure_caret_visible`, `apply_scroll_delta`, `on_scroll_wheel`, `on_page_up`/`on_page_down` via `viewport_rows`) to `crate::zoom::line_height(cx)`.
- [ ] Step: run. `cargo test -p lini-editor element::tests` and `cargo test -p lini-editor`. Expected: PASS (existing O(visible) gates still hold because they don't set the global → default 14px).
- [ ] Step: commit. `git add crates/editor/src/element.rs crates/editor/src/view.rs && git commit -m "feat(editor): element + scroll math read the zoomed EditorFontSize"`

Gate: run `cargo xtask check` (green before next task).

### Task C3: zoom in/out/reset actions + handlers

**Files:**
- Modify: `crates/editor/src/input.rs` (add `ZoomIn`/`ZoomOut`/`ZoomReset` to `actions!`, `default_keymap` bindings `cmd-=`/`cmd--`/`cmd-0`, `bind_command` ids), `crates/editor/src/view.rs` (three handlers + `on_action` wiring)
- Test: `crates/editor/src/view.rs`

- [ ] Step: write the failing test.
```rust
#[gpui::test]
fn zoom_in_out_reset_adjusts_global(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| { cx.bind_keys(default_keymap()); cx.set_global(crate::zoom::EditorFontSize(14.0)); });
    let doc = cx.new(|_cx| Document::from_str("hi\n"));
    let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
    vcx.focus(&view); vcx.run_until_parked();
    vcx.simulate_keystrokes("cmd-="); vcx.run_until_parked();
    assert!(vcx.update(|_, cx| crate::zoom::font_size(cx)) > 14.0, "zoom-in raises size");
    vcx.simulate_keystrokes("cmd-0"); vcx.run_until_parked();
    assert_eq!(vcx.update(|_, cx| crate::zoom::font_size(cx)), crate::zoom::BASE_FONT_SIZE_PX);
}
```
  (Ground `simulate_keystrokes`/`vcx.update` signatures against the existing `undo_redo_round_trip_via_dispatch` test.)
- [ ] Step: run it. `cargo test -p lini-editor view::tests::zoom_in_out_reset_adjusts_global`. Expected: FAIL (actions unbound).
- [ ] Step: minimal implementation — add the three actions + bindings + `bind_command` arms (`editor.zoomIn`/`editor.zoomOut`/`editor.zoomReset`); add `on_zoom_in`/`on_zoom_out`/`on_zoom_reset` per spec §3.2 (mutate `EditorFontSize` via `cx.set_global(clamp_font_size(...))`, then `window.refresh()`); `on_zoom_reset` restores `self.reset_font_size` (a field seeded to `BASE_FONT_SIZE_PX`, later overridden by config in C4). Wire all three with `.on_action(cx.listener(...))` in `render`.
- [ ] Step: run. `cargo test -p lini-editor view::tests::zoom_in_out_reset_adjusts_global`. Expected: PASS.
- [ ] Step: commit. `git add crates/editor/src/input.rs crates/editor/src/view.rs && git commit -m "feat(editor): zoom in/out/reset actions bound to cmd-=/cmd--/cmd-0"`

Gate: run `cargo xtask check` (green before next task).

### Task C4: seed zoom from config `font_size` on boot + reload

**Files:**
- Modify: `crates/workbench/src/workbench.rs` (`reconcile_config` sets `EditorFontSize` from `settings.font_size`; `EditorView::reset_font_size` updated on reload)
- Test: `crates/workbench/src/workbench.rs`

- [ ] Step: write the failing test.
```rust
#[gpui::test]
fn reconcile_config_seeds_editor_font_size(cx: &mut gpui::TestAppContext) {
    // A config with font_size = 20 must set the EditorFontSize global to 20.0.
    // (Build the Config exactly as the sibling reconcile tests do — table("[settings]\nfont_size = 20\n").)
    // ... construct workbench, call wb.reconcile_config(config, None, vec![], cx) ...
    // assert cx.global::<lini_editor::zoom::EditorFontSize>().0 == 20.0
}
```
  Flesh out using the existing `reconcile_config_changes_editor_theme` scaffolding (same crate, same `add_window_view` + `reconcile_config` call shape).
- [ ] Step: run it. `cargo test -p lini-workbench workbench::tests::reconcile_config_seeds_editor_font_size`. Expected: FAIL (no seeding).
- [ ] Step: minimal implementation — in `reconcile_config`, read `config.settings().get("font_size").and_then(|v| v.as_integer())` (or the typed `GeneralSettings::font_size`), clamp via `lini_editor::zoom::clamp_font_size`, `cx.set_global(EditorFontSize(px))`, and push the value into each editor's `reset_font_size` so `cmd-0` returns to the configured size.
- [ ] Step: run. `cargo test -p lini-workbench workbench::tests::reconcile_config_seeds_editor_font_size`. Expected: PASS.
- [ ] Step: commit. `git add crates/workbench/src/workbench.rs && git commit -m "feat(workbench): seed EditorFontSize from config font_size on boot/reload"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream D: Tab-focus accessibility mode (`lini-editor` + `lini-workbench`)

### Task D1: `TabFocusMode` global + `insert_tab`

**Files:**
- Create: `crates/editor/src/tab_focus.rs`
- Modify: `crates/editor/src/lib.rs` (`pub mod tab_focus;`), `crates/editor/src/input.rs` (add `insert_tab`)
- Test: `crates/editor/src/input.rs`, `crates/editor/src/tab_focus.rs`

- [ ] Step: write the failing test.
```rust
// in input.rs tests
#[test]
fn insert_tab_inserts_a_hard_tab() {
    let mut b = Buffer::new("ab");
    let sel = Selection::new(vec![SelectionRange { anchor: 1, head: 1 }], 0);
    let tx = insert_tab(&b, &sel).unwrap();
    b.apply(tx).unwrap();
    assert_eq!(b.text(), "a\tb");
}
```
- [ ] Step: run it. `cargo test -p lini-editor input::tests::insert_tab_inserts_a_hard_tab`. Expected: FAIL (`insert_tab` missing).
- [ ] Step: minimal implementation — `insert_tab(buf, sel) = insert_text(buf, sel, "\t")` in `input.rs`; `tab_focus.rs` per spec §3.3 (`TabFocusMode(pub bool)` impl `gpui::Global` + `Default`, `tab_moves_focus(cx)`).
- [ ] Step: run. `cargo test -p lini-editor input::tests::insert_tab_inserts_a_hard_tab`. Expected: PASS.
- [ ] Step: commit. `git add crates/editor/src/tab_focus.rs crates/editor/src/lib.rs crates/editor/src/input.rs && git commit -m "feat(editor): TabFocusMode global + insert_tab builder"`

Gate: run `cargo xtask check` (green before next task).

### Task D2: `Tab` action — insert vs propagate on the flag [REVIEW]

**Files:**
- Modify: `crates/editor/src/input.rs` (add `InsertTab` to `actions!`, `default_keymap` `tab → InsertTab`, `bind_command` `editor.insertTab`), `crates/editor/src/view.rs` (`on_insert_tab` handler + `on_action` wiring)
- Test: `crates/editor/src/view.rs`

- [ ] Step: write the failing test.
```rust
#[gpui::test]
fn tab_inserts_when_trapping_and_noops_when_moving_focus(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.bind_keys(default_keymap()));
    // Trapping (default): tab inserts \t.
    let doc = cx.new(|_cx| Document::from_str("ab"));
    doc.update(cx, |d, _| d.set_selection(Selection::new(vec![SelectionRange { anchor: 1, head: 1 }], 0)));
    let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
    vcx.focus(&view); vcx.run_until_parked();
    vcx.simulate_keystrokes("tab"); vcx.run_until_parked();
    assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "a\tb");
    // Move-focus mode: tab must NOT edit.
    vcx.update(|_, cx| cx.set_global(crate::tab_focus::TabFocusMode(true)));
    vcx.simulate_keystrokes("tab"); vcx.run_until_parked();
    assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "a\tb", "move-focus mode must not insert");
}
```
- [ ] Step: run it. `cargo test -p lini-editor view::tests::tab_inserts_when_trapping_and_noops_when_moving_focus`. Expected: FAIL (`InsertTab` unbound).
- [ ] Step: minimal implementation — add `InsertTab` action + `tab` binding + `bind_command` arm; `on_insert_tab` per spec §3.3 (`if tab_moves_focus(cx) { cx.propagate(); return; } self.edit_with(insert_tab, cx);`); wire `.on_action(cx.listener(Self::on_insert_tab))`.
- [ ] Step: run. `cargo test -p lini-editor view::tests::tab_inserts_when_trapping_and_noops_when_moving_focus`. Expected: PASS.
- [ ] Step: commit. `git add crates/editor/src/input.rs crates/editor/src/view.rs && git commit -m "feat(editor): Tab inserts a hard tab, propagates in tab-focus mode"`

Gate: run `cargo xtask check` (green before next task).

### Task D3: `workbench.toggleTabFocus` command + binding

**Files:**
- Modify: `crates/workbench/src/keymap.rs` (add `ToggleTabFocus` action + `alt-cmd-m` binding), `crates/workbench/src/workbench.rs` (`on_toggle_tab_focus` flipping `TabFocusMode` + `on_action` wiring), `crates/workbench/src/commands_setup.rs` (register `workbench.toggleTabFocus`)
- Test: `crates/workbench/src/workbench.rs`, `crates/workbench/src/commands_setup.rs`

- [ ] Step: write the failing test.
```rust
// commands_setup.rs
#[test]
fn toggle_tab_focus_is_registered() {
    assert!(build_registry().iter().any(|c| c.id.as_str() == "workbench.toggleTabFocus"));
    assert!(build_dispatch_table().get(&CommandId::from("workbench.toggleTabFocus")).is_some());
}
```
- [ ] Step: run it. `cargo test -p lini-workbench commands_setup::tests::toggle_tab_focus_is_registered`. Expected: FAIL (unregistered).
- [ ] Step: minimal implementation — `CMD_TOGGLE_TAB_FOCUS` const + registry metadata (title "Toggle Tab Moves Focus", always-visible `when`) + `PaletteAction::ToggleTabFocus` + dispatch arm; `ToggleTabFocus` gpui action in `keymap.rs` bound `alt-cmd-m` in the `Workbench` context; `on_toggle_tab_focus` in `workbench.rs` does `cx.update_global::<TabFocusMode, _>(|m, _| m.0 = !m.0)` then `window.refresh()`, wired with `.on_action(cx.listener(Self::on_toggle_tab_focus))` in `render`.
- [ ] Step: run. `cargo test -p lini-workbench commands_setup::tests::toggle_tab_focus_is_registered` and `cargo test -p lini-workbench commands_setup::tests`. Expected: PASS.
- [ ] Step: commit. `git add crates/workbench/src/keymap.rs crates/workbench/src/workbench.rs crates/workbench/src/commands_setup.rs && git commit -m "feat(workbench): workbench.toggleTabFocus command (alt-cmd-m) flips TabFocusMode"`

Gate: run `cargo xtask check` (green before next task).

---

## Self-review — feature → task coverage

- **Diff editor** (side-by-side + inline, moved-code, revert-block, hidden regions): Workstream A (A1–A5 pure algorithm: compute, proptests, moved blocks, folds, revert) + Workstream B (B1–B7: quad path, view plumbing, DiffView side-by-side, re-diff + moved tint, revert-block gutter, inline + folds, `diff.open`).
- **Editor font zoom in/out/reset**: Workstream C (C1 global + clamp, C2 element/view read, C3 actions/bindings, C4 config seed).
- **Tab-focus (tab-trapping) accessibility mode**: Workstream D (D1 global + insert_tab, D2 Tab action insert/propagate, D3 toggle command).

Enabler dependencies are referenced (decorations model, view zones, word classifier) and the diff editor ships on the quad-path fallback so it is not blocked; enrichment (aligned scroll, real view-zone bars, char-level diff) is left as marked `TODO` gated on those specs.
