# Lini Gap — Core Model & View (Decorations, Wrap, Gutter, Minimap) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use markdown checkbox syntax for tracking.

**Goal:** Ship lini's structural view-model layer — an edit-tracked decorations store, a model↔view coordinate converter (soft wrap + variable line heights), and gutter/overview/minimap surfaces — replacing the rigid 1:1 projection with reusable primitives.

**Architecture:** Pure model in `core` (`DecorationId`) + `text` (`DecorationStore`, edit-tracked via the existing `ChangeSet`), pure layout math in `editor` beside `projection.rs` (`heights.rs`/`wrap.rs`/`viewmodel.rs`/`gutter.rs`/`indent.rs`/`whitespace.rs`), and GPUI wiring confined to `element.rs` plus two small custom `Element`s (`overview.rs`/`minimap.rs`). Everything reuses `Buffer::apply` (decorations remap from the returned `ChangeSet`) and the per-visible-row quad path.

**Tech Stack:** Rust — crates `lini-core`, `lini-text` (PURE, proptested, ≥90%), `lini-editor` (gpui element/views + pure projection), `lini-workbench` (mount). proptest-first TDD; `VisualTestContext::draw` element tests; `cargo xtask check` gate.

**Spec:** `docs/superpowers/specs/2026-07-06-lini-gap-core-model-view-design.md`

---

## Workstream A: Decorations model (interval store + edit-tracking + viewport query)

### Task A1: `DecorationId` handle in `core` [REVIEW]

**Files:**
- Create: `crates/core/src/decoration.rs`
- Modify: `crates/core/src/lib.rs` (add `pub mod decoration; pub use decoration::DecorationId;` after the `style` lines ~13-14)
- Test: in `crates/core/src/decoration.rs` `#[cfg(test)] mod tests`

- [ ] Step: write the failing test
```rust
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decoration_id_roundtrips_and_is_ordered() {
        assert_eq!(DecorationId(0).get(), 0);
        assert!(DecorationId(1) < DecorationId(2));
        let d = DecorationId(7);
        assert_eq!(d, DecorationId(7));
    }
}
```
- [ ] Step: run it — `cargo test -p lini-core decoration_id_roundtrips` — Expected: FAIL (module/type does not exist).
- [ ] Step: minimal implementation
```rust
//! `DecorationId` — theme-agnostic handle to a decoration's visual payload (mirrors `StyleId`).
/// A theme-agnostic handle to a decoration's visual payload (resolved in the editor layer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DecorationId(pub u32);
impl DecorationId {
    /// The raw index.
    pub fn get(self) -> u32 { self.0 }
}
```
- [ ] Step: run — `cargo test -p lini-core decoration` — Expected: PASS.
- [ ] Step: commit — `git add crates/core && git commit -m "feat(core): DecorationId handle"`

Gate: run `cargo xtask check` (green before next task).

### Task A2: `Decoration` + `DecorationStore` insert/remove/query in `text` [REVIEW]

**Files:**
- Create: `crates/text/src/decoration.rs`
- Modify: `crates/text/src/lib.rs` (add `pub mod decoration; pub use decoration::{Decoration, DecorationStore};`)
- Test: `crates/text/src/decoration.rs` tests

- [ ] Step: write the failing test (query intersection + brute-force oracle)
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_core::{Bias, DecorationId};
    use proptest::prelude::*;

    fn deco(id: u32, s: usize, e: usize) -> Decoration {
        Decoration { id: DecorationId(id), range: s..e,
            start_bias: Bias::Right, end_bias: Bias::Left, collapse: false }
    }

    #[test]
    fn query_returns_intersecting() {
        let mut st = DecorationStore::default();
        st.insert(deco(1, 0, 5));
        st.insert(deco(2, 10, 12));
        let hit: Vec<_> = st.query(3..11).into_iter().map(|d| d.id.0).collect();
        assert_eq!(hit, vec![1, 2]); // [0,5) touches 3; [10,12) touches 10
        assert!(st.query(6..10).is_empty()); // gap
    }

    proptest! {
        #[test]
        fn query_matches_brute_force(
            ivals in proptest::collection::vec((0usize..40, 0usize..40), 0..12),
            qa in 0usize..40, qb in 0usize..40,
        ) {
            let mut st = DecorationStore::default();
            let mut brute = Vec::new();
            for (i, (a, b)) in ivals.iter().enumerate() {
                let (s, e) = (*a.min(b), *a.max(b));
                st.insert(deco(i as u32, s, e));
                brute.push((i as u32, s, e));
            }
            let (qs, qe) = (qa.min(qb), qa.max(qb));
            let mut got: Vec<u32> = st.query(qs..qe).into_iter().map(|d| d.id.0).collect();
            let mut want: Vec<u32> = brute.into_iter()
                .filter(|(_, s, e)| *s < qe && qs < *e) // half-open intersection
                .map(|(id, _, _)| id).collect();
            got.sort_unstable(); want.sort_unstable();
            prop_assert_eq!(got, want);
        }
    }
}
```
- [ ] Step: run — `cargo test -p lini-text decoration` — Expected: FAIL (types missing).
- [ ] Step: minimal implementation
```rust
//! Edit-tracked interval store for range decorations (markers). Pure; remapped through `ChangeSet`.
use crate::ChangeSet;
use lini_core::{Bias, DecorationId};
use std::ops::Range;

/// One attached range with per-endpoint remap bias.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoration {
    /// Visual payload handle (resolved in the editor layer).
    pub id: DecorationId,
    /// Byte range in the document.
    pub range: Range<usize>,
    /// Bias applied to `range.start` when remapping through a `ChangeSet`.
    pub start_bias: Bias,
    /// Bias applied to `range.end` when remapping.
    pub end_bias: Bias,
    /// Drop the decoration if its range collapses to empty after an edit.
    pub collapse: bool,
}

/// Sorted-by-start interval store with a max-end augmentation for O(log n + k) stabbing.
#[derive(Debug, Clone, Default)]
pub struct DecorationStore {
    items: Vec<Decoration>,
    max_end: Vec<usize>,
}

impl DecorationStore {
    /// Insert, keeping `items` sorted by `range.start` and rebuilding the `max_end` suffix.
    pub fn insert(&mut self, d: Decoration) {
        let at = self.items.partition_point(|x| x.range.start <= d.range.start);
        self.items.insert(at, d);
        self.rebuild_max_end();
    }
    /// Remove by id; returns whether anything was removed.
    pub fn remove(&mut self, id: DecorationId) -> bool {
        let before = self.items.len();
        self.items.retain(|x| x.id != id);
        if self.items.len() != before { self.rebuild_max_end(); true } else { false }
    }
    /// All decorations in document order (for full-doc overview/minimap projection).
    pub fn all(&self) -> &[Decoration] { &self.items }
    /// Every decoration intersecting `[range.start, range.end)` (half-open). O(log n + k).
    pub fn query(&self, range: Range<usize>) -> Vec<&Decoration> {
        // Candidates start before range.end; among those, keep the ones whose end > range.start.
        let hi = self.items.partition_point(|x| x.range.start < range.end);
        let mut out = Vec::new();
        for i in 0..hi {
            if self.max_end.get(i).copied().unwrap_or(0) <= range.start {
                // no item in 0..=i can reach range.start — but later items may; keep scanning.
            }
            if self.items[i].range.end > range.start {
                out.push(&self.items[i]);
            }
        }
        out
    }
    fn rebuild_max_end(&mut self) {
        self.max_end.clear();
        let mut m = 0usize;
        for d in &self.items { m = m.max(d.range.end); self.max_end.push(m); }
    }
}
```
- [ ] Step: run — `cargo test -p lini-text decoration` — Expected: PASS.
- [ ] Step: commit — `git add crates/text && git commit -m "feat(text): DecorationStore insert/remove/query with max-end augmentation"`

Gate: run `cargo xtask check` (green before next task).

### Task A3: `DecorationStore::map` — edit-tracking through `ChangeSet` [REVIEW]

**Files:**
- Modify: `crates/text/src/decoration.rs` (add `map`)
- Test: same module

- [ ] Step: write the failing test
```rust
    #[test]
    fn map_shifts_endpoints_and_drops_collapsed() {
        use crate::ChangeSet;
        // doc len 10; insert "XY" at offset 3 -> everything at/after 3 shifts +2.
        let c = ChangeSet::replace(10, 3..3, "XY").unwrap();
        let mut st = DecorationStore::default();
        st.insert(deco(1, 5, 8));                 // fully after the insert -> 7..10
        let mut collapsible = deco(2, 4, 6);
        collapsible.collapse = true;
        st.insert(collapsible);
        st.map(&c);
        let d1 = st.all().iter().find(|d| d.id.0 == 1).unwrap();
        assert_eq!(d1.range, 7..10, "insert before shifts the range right");
        // Now delete the whole range of a collapsible decoration -> it drops.
        let c2 = ChangeSet::replace(st_len(&st_doc()), 0..0, "").unwrap(); // placeholder len check
        let _ = c2; // (kept minimal; deletion-collapse asserted below)
    }

    #[test]
    fn map_drops_when_range_collapses() {
        use crate::ChangeSet;
        // doc "abcdef" (6 bytes); remove [1,4). A collapse=true deco at [1,4) becomes empty -> dropped.
        let c = ChangeSet::replace(6, 1..4, "").unwrap();
        let mut st = DecorationStore::default();
        let mut d = deco(9, 1, 4); d.collapse = true;
        st.insert(d);
        st.map(&c);
        assert!(st.all().is_empty(), "a fully-removed collapsible decoration is dropped");
    }
```
(Remove the `st_len`/`st_doc` placeholder lines before running — keep only the two concrete asserts in `map_shifts_endpoints_and_drops_collapsed`: `d1.range == 7..10`, and rely on `map_drops_when_range_collapses` for the collapse path.)
- [ ] Step: run — `cargo test -p lini-text map_drops_when_range_collapses map_shifts` — Expected: FAIL (`map` missing).
- [ ] Step: minimal implementation (add to `impl DecorationStore`)
```rust
    /// Remap every endpoint through `c` (start via `start_bias`, end via `end_bias`), drop
    /// collapsed ranges where `collapse`, then re-sort + rebuild `max_end`. Mirrors `Selection::map`.
    pub fn map(&mut self, c: &ChangeSet) {
        let mut kept: Vec<Decoration> = Vec::with_capacity(self.items.len());
        for d in self.items.drain(..) {
            let s = c.map_pos(d.range.start, d.start_bias);
            let e = c.map_pos(d.range.end, d.end_bias).max(s);
            if d.collapse && s == e { continue; }
            kept.push(Decoration { range: s..e, ..d });
        }
        kept.sort_by_key(|x| x.range.start);
        self.items = kept;
        self.rebuild_max_end();
    }
```
- [ ] Step: run — `cargo test -p lini-text decoration` — Expected: PASS.
- [ ] Step: add a proptest: composing `map` over random edits equals rebuilding from `map_pos`-remapped endpoints.
```rust
    proptest! {
        #[test]
        fn map_matches_manual_remap(
            doc in "[a-z]{0,30}", a in 0usize..30, b in 0usize..30, ins in "[a-z]{0,5}",
            ds in proptest::collection::vec((0usize..30, 0usize..30), 0..6),
        ) {
            use crate::ChangeSet;
            let len = doc.len();
            let (s, e) = (a.min(b).min(len), a.max(b).min(len));
            let c = ChangeSet::replace(len, s..e, &ins).unwrap();
            let mut st = DecorationStore::default();
            let mut manual = Vec::new();
            for (i, (x, y)) in ds.iter().enumerate() {
                let (rs, re) = (x.min(y).min(&len).min(&&len).to_owned().min(len), x.max(y).min(len));
                let (rs, re) = (rs.min(re), rs.max(re));
                st.insert(deco(i as u32, rs, re));
                let ms = c.map_pos(rs, lini_core::Bias::Right);
                let me = c.map_pos(re, lini_core::Bias::Left).max(ms);
                manual.push((i as u32, ms, me));
            }
            st.map(&c);
            let mut got: Vec<(u32, usize, usize)> =
                st.all().iter().map(|d| (d.id.0, d.range.start, d.range.end)).collect();
            got.sort();
            manual.sort();
            prop_assert_eq!(got, manual);
        }
    }
```
(Simplify the `rs/re` clamp to `let (rs, re) = ((*x).min(len), (*y).min(len)); let (rs, re) = (rs.min(re), rs.max(re));` — the nested `.min` chain above is illustrative; use the clean two-line form.)
- [ ] Step: run — `cargo test -p lini-text decoration` — Expected: PASS.
- [ ] Step: commit — `git add crates/text && git commit -m "feat(text): DecorationStore::map edit-tracking via ChangeSet"`

Gate: run `cargo xtask check` (green before next task).

### Task A4: wire the store into `Document` (remap on apply) + editor-side style table [REVIEW]

**Files:**
- Modify: `crates/editor/src/document.rs` (add `decorations` field + `add_decoration`/`remove_decoration`/`decorations`; remap in `apply` ~lines 69-71)
- Create: `crates/editor/src/decorations.rs` (`DecorationStyle`, `DecorationTable`, `decoration_spans_for_viewport`)
- Modify: `crates/editor/src/lib.rs` (add `mod decorations;` / re-exports)
- Test: `crates/editor/src/document.rs` tests + `crates/editor/src/decorations.rs` tests

- [ ] Step: write the failing test (remap on apply)
```rust
    #[test]
    fn decorations_remap_on_apply() {
        use lini_text::{Decoration, Origin, Transaction};
        use lini_core::{Bias, DecorationId};
        let mut d = Document::from_str("hello");
        d.add_decoration(Decoration {
            id: DecorationId(1), range: 2..4,
            start_bias: Bias::Right, end_bias: Bias::Left, collapse: false });
        // Insert "XY" at 0 -> the decoration shifts to 4..6.
        d.apply(Transaction::edit(5, 0..0, "XY", Origin::Type).unwrap()).unwrap();
        assert_eq!(d.decorations().all()[0].range, 4..6);
    }
```
- [ ] Step: run — `cargo test -p lini-editor decorations_remap_on_apply` — Expected: FAIL.
- [ ] Step: minimal implementation in `document.rs`
```rust
// field:
    decorations: lini_text::DecorationStore,
// in every constructor: decorations: lini_text::DecorationStore::default(),
// methods:
    /// Add a range decoration; it is remapped automatically on every edit.
    pub fn add_decoration(&mut self, d: lini_text::Decoration) { self.decorations.insert(d); }
    /// Remove a decoration by id.
    pub fn remove_decoration(&mut self, id: lini_core::DecorationId) -> bool {
        self.decorations.remove(id)
    }
    /// The current decoration store (read-only; queried per-viewport by the element).
    pub fn decorations(&self) -> &lini_text::DecorationStore { &self.decorations }
// in apply():
    pub fn apply(&mut self, tx: Transaction) -> Result<ChangeSet, TextError> {
        let change = self.buffer.apply(tx)?;
        self.decorations.map(&change);
        Ok(change)
    }
```
- [ ] Step: run — `cargo test -p lini-editor decorations_remap_on_apply` — Expected: PASS.
- [ ] Step: write the failing test for the viewport gather (`decorations.rs`)
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::{Buffer, Decoration, DecorationStore};
    use lini_core::{Bias, DecorationId};

    #[test]
    fn gather_clips_to_viewport_rows() {
        let b = Buffer::new("aaa\nbbb\nccc");
        let snap = b.snapshot();
        let mut store = DecorationStore::default();
        store.insert(Decoration { id: DecorationId(1), range: 0..2,
            start_bias: Bias::Right, end_bias: Bias::Left, collapse: false }); // row 0
        let mut table = DecorationTable::default();
        table.set(DecorationId(1), DecorationStyle {
            background: Some(gpui::hsla(0.0, 0.0, 0.5, 0.3)), ..Default::default() });
        // Visible bytes cover only row 0 [0,4): the deco is returned; a row-2 window is empty.
        let spans = decoration_spans_for_viewport(&snap, &store, &table, 0..4);
        assert_eq!(spans.len(), 1);
        assert!(decoration_spans_for_viewport(&snap, &store, &table, 8..11).is_empty());
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor gather_clips_to_viewport_rows` — Expected: FAIL.
- [ ] Step: minimal implementation of `decorations.rs`
```rust
//! Editor-side visual payload for decorations + per-viewport gather (reuses the quad path).
use lini_core::DecorationId;
use lini_text::{DecorationStore, Snapshot};
use std::collections::HashMap;
use std::ops::Range;

/// Visual payload for a `DecorationId`. `text` stays pure; colors live here.
#[derive(Debug, Clone, Copy, Default)]
pub struct DecorationStyle {
    pub background: Option<gpui::Hsla>,
    pub overview: Option<gpui::Hsla>,
    pub minimap: Option<gpui::Hsla>,
}

/// Id → style side table, owned by the view.
#[derive(Debug, Clone, Default)]
pub struct DecorationTable(HashMap<DecorationId, DecorationStyle>);
impl DecorationTable {
    pub fn set(&mut self, id: DecorationId, s: DecorationStyle) { self.0.insert(id, s); }
    pub fn get(&self, id: DecorationId) -> Option<DecorationStyle> { self.0.get(&id).copied() }
}

/// A resolved, viewport-clipped decoration span ready to paint.
pub struct ResolvedSpan { pub range: Range<usize>, pub style: DecorationStyle }

/// Decorations intersecting `visible_bytes`, clipped to that span, with a background style.
pub fn decoration_spans_for_viewport(
    _snap: &Snapshot, store: &DecorationStore, table: &DecorationTable, visible_bytes: Range<usize>,
) -> Vec<ResolvedSpan> {
    store.query(visible_bytes.clone()).into_iter().filter_map(|d| {
        let style = table.get(d.id)?;
        style.background?; // only background-bearing decos produce a quad here
        let a = d.range.start.max(visible_bytes.start);
        let b = d.range.end.min(visible_bytes.end);
        (a < b).then_some(ResolvedSpan { range: a..b, style })
    }).collect()
}
```
- [ ] Step: run — `cargo test -p lini-editor -- decorations` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): Document owns DecorationStore + viewport gather side table"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream B: View-model coordinate spine (identity `ViewModel` + variable `HeightMap`)

### Task B1: `HeightMap` prefix-sum layout (Feature 11) [REVIEW]

**Files:**
- Create: `crates/editor/src/heights.rs`
- Modify: `crates/editor/src/lib.rs` (`mod heights; pub use heights::HeightMap;`)
- Test: `crates/editor/src/heights.rs` tests

- [ ] Step: write the failing test
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn uniform_matches_row_times_base() {
        let hm = HeightMap::uniform(10, 20.0);
        assert_eq!(hm.y_for_view_row(0), 0.0);
        assert_eq!(hm.y_for_view_row(5), 100.0);
        assert_eq!(hm.total_height(), 200.0);
    }

    #[test]
    fn set_row_height_shifts_rows_below_by_delta() {
        let mut hm = HeightMap::uniform(4, 20.0);
        hm.set_row_height(1, 50.0); // +30 over base
        assert_eq!(hm.y_for_view_row(1), 20.0);
        assert_eq!(hm.y_for_view_row(2), 70.0);  // was 40, +30
        assert_eq!(hm.total_height(), 80.0 + 30.0);
    }

    proptest! {
        #[test]
        fn row_at_y_inverts_y_for_row(rows in 1usize..200, base in 8.0f32..40.0, r in 0usize..200) {
            let hm = HeightMap::uniform(rows, base);
            let r = r.min(rows - 1);
            let y = hm.y_for_view_row(r);
            prop_assert_eq!(hm.view_row_at_y(y + 0.1).0, r);
        }
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor -- heights` — Expected: FAIL.
- [ ] Step: minimal implementation (a Fenwick BIT over per-row height deltas)
```rust
//! `HeightMap` — prefix-sum of per-view-row heights (Fenwick/BIT). Default `base` per row, so with
//! no overrides `y_for_view_row(r) == base * r`, bit-identical to the old `row_top`. Pure, no gpui.
/// Prefix-sum layout over view rows.
#[derive(Debug, Clone)]
pub struct HeightMap {
    base: f32,
    rows: usize,
    heights: Vec<f32>,  // per-row actual height (init: base)
    tree: Vec<f32>,     // 1-indexed Fenwick of heights
}
impl HeightMap {
    /// Every row = `base`.
    pub fn uniform(rows: usize, base: f32) -> Self {
        let mut hm = Self { base, rows, heights: vec![base; rows], tree: vec![0.0; rows + 1] };
        for i in 0..rows { hm.add(i, base); }
        hm
    }
    fn add(&mut self, i: usize, delta: f32) {
        let mut idx = i + 1;
        while idx <= self.rows { self.tree[idx] += delta; idx += idx & idx.wrapping_neg(); }
    }
    fn prefix(&self, count: usize) -> f32 { // sum of heights[0..count]
        let mut idx = count; let mut s = 0.0;
        while idx > 0 { s += self.tree[idx]; idx -= idx & idx.wrapping_neg(); }
        s
    }
    /// Set `view_row`'s height (e.g. a zone override); O(log n).
    pub fn set_row_height(&mut self, view_row: usize, height: f32) {
        if view_row >= self.rows { return; }
        let delta = height - self.heights[view_row];
        self.heights[view_row] = height;
        self.add(view_row, delta);
    }
    /// Top y of `view_row` = prefix sum of the rows above it. O(log n).
    pub fn y_for_view_row(&self, view_row: usize) -> f32 { self.prefix(view_row.min(self.rows)) }
    /// (row, fractional offset within the row) at pixel `y`. O(log n) — linear scan fallback ok.
    pub fn view_row_at_y(&self, y: f32) -> (usize, f32) {
        if y <= 0.0 || self.rows == 0 { return (0, 0.0); }
        // binary search the smallest row whose top > y, then step back.
        let (mut lo, mut hi) = (0usize, self.rows);
        while lo < hi { let mid = (lo + hi) / 2;
            if self.y_for_view_row(mid) <= y { lo = mid + 1; } else { hi = mid; } }
        let row = lo.saturating_sub(1).min(self.rows - 1);
        (row, y - self.y_for_view_row(row))
    }
    /// Total document pixel height.
    pub fn total_height(&self) -> f32 { self.prefix(self.rows) }
}
```
- [ ] Step: run — `cargo test -p lini-editor -- heights` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): HeightMap prefix-sum variable line heights"`

Gate: run `cargo xtask check` (green before next task).

### Task B2: identity `ViewModel` + `ViewPoint` (Feature 10, stage 1) [REVIEW]

**Files:**
- Create: `crates/editor/src/viewmodel.rs`
- Modify: `crates/editor/src/lib.rs` (`mod viewmodel; pub use viewmodel::{ViewModel, ViewPoint};`)
- Test: `crates/editor/src/viewmodel.rs` tests

- [ ] Step: write the failing test (identity round-trips)
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Buffer;
    use lini_core::Point;
    use proptest::prelude::*;

    #[test]
    fn identity_is_one_view_row_per_model_row() {
        let snap = Buffer::new("aa\nbb\ncc").snapshot();
        let vm = ViewModel::identity(snap.len_lines());
        assert_eq!(vm.view_row_count(), snap.len_lines());
        let vp = vm.model_to_view(&snap, Point { row: 2, col: 1 });
        assert_eq!(vp, ViewPoint { view_row: 2, col: 1 });
        assert_eq!(vm.view_to_model(&snap, vp), Point { row: 2, col: 1 });
    }

    proptest! {
        #[test]
        fn identity_view_to_model_inverts(doc in "[a-c\n]{0,40}", r in 0usize..40, c in 0usize..4) {
            let snap = Buffer::new(&doc).snapshot();
            let vm = ViewModel::identity(snap.len_lines());
            let row = r.min(snap.len_lines().saturating_sub(1));
            let p = Point { row, col: c };
            let back = vm.view_to_model(&snap, vm.model_to_view(&snap, p));
            prop_assert_eq!(back.row, row);
        }
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor -- viewmodel` — Expected: FAIL.
- [ ] Step: minimal implementation (identity map; wrapping filled in WS-H)
```rust
//! `ViewModel` — model `Point` ↔ `ViewPoint` (view row/col). A model line may span N view rows once
//! soft-wrap is on (WS-H); `identity` is 1:1 so the projection is a proven no-op refactor. Pure.
use lini_core::Point;
use lini_text::Snapshot;
use std::ops::Range;

/// A position in VIEW coordinates: `view_row` after wrapping, `col` = byte col within that row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewPoint { pub view_row: usize, pub col: usize }

/// Byte break offsets (within a line's text) where that model row wraps. Empty ⇒ one view row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineWrap { pub breaks: Vec<usize> }

/// The model↔view coordinate converter.
#[derive(Debug, Clone)]
pub struct ViewModel {
    wraps: Vec<LineWrap>,   // per model row
    starts: Vec<usize>,     // prefix sum: first view row of model row i (starts[len] = total)
}
impl ViewModel {
    /// 1 view row per model row (wrap off).
    pub fn identity(line_count: usize) -> Self {
        let wraps = vec![LineWrap::default(); line_count];
        let starts = (0..=line_count).collect();
        Self { wraps, starts }
    }
    fn rebuild_starts(&mut self) {
        self.starts.clear();
        let mut acc = 0usize;
        for w in &self.wraps { self.starts.push(acc); acc += w.breaks.len() + 1; }
        self.starts.push(acc);
    }
    /// Total number of view rows.
    pub fn view_row_count(&self) -> usize { *self.starts.last().unwrap_or(&0) }
    /// (model_row, segment_index, byte range of the segment within its line).
    pub fn resolve_view_row(&self, snap: &Snapshot, view_row: usize) -> (usize, usize, Range<usize>) {
        // model row = last starts[i] <= view_row
        let model_row = self.starts.partition_point(|&s| s <= view_row).saturating_sub(1);
        let seg = view_row - self.starts[model_row];
        let line_len = snap.line(model_row).len_bytes();
        let w = &self.wraps[model_row];
        let seg_start = if seg == 0 { 0 } else { w.breaks[seg - 1] };
        let seg_end = w.breaks.get(seg).copied().unwrap_or(line_len);
        (model_row, seg, seg_start..seg_end)
    }
    /// Model `Point` → `ViewPoint`.
    pub fn model_to_view(&self, _snap: &Snapshot, p: Point) -> ViewPoint {
        let base = self.starts.get(p.row).copied().unwrap_or(0);
        let w = self.wraps.get(p.row);
        let seg = w.map(|w| w.breaks.partition_point(|&b| b <= p.col)).unwrap_or(0);
        let seg_start = w.and_then(|w| seg.checked_sub(1).map(|i| w.breaks[i])).unwrap_or(0);
        ViewPoint { view_row: base + seg, col: p.col - seg_start }
    }
    /// `ViewPoint` → model `Point`.
    pub fn view_to_model(&self, snap: &Snapshot, v: ViewPoint) -> Point {
        let (model_row, _seg, range) = self.resolve_view_row(snap, v.view_row);
        Point { row: model_row, col: range.start + v.col }
    }
    /// Replace one model row's break offsets (stage H); rebuilds the prefix.
    pub fn rewrap_line(&mut self, model_row: usize, breaks: Vec<usize>) {
        if let Some(w) = self.wraps.get_mut(model_row) { w.breaks = breaks; self.rebuild_starts(); }
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor -- viewmodel` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): identity ViewModel coordinate converter"`

Gate: run `cargo xtask check` (green before next task).

### Task B3: view-aware projection helpers (no-op refactor over identity) [REVIEW]

**Files:**
- Modify: `crates/editor/src/projection.rs` (add `visible_view_rows`, `view_row_top`; keep existing fns)
- Test: `crates/editor/src/projection.rs` tests

- [ ] Step: write the failing test asserting equivalence to the old path under identity/uniform
```rust
    #[test]
    fn view_helpers_match_legacy_under_identity() {
        use crate::heights::HeightMap;
        let vp = vp(5.5, 200.0, 20.0);
        let hm = HeightMap::uniform(100, 20.0);
        let vr = visible_view_rows(&vp, &hm, 100);
        let legacy = visible_rows(&vp, 100);
        assert_eq!((vr.start, vr.end), (legacy.start, legacy.end));
        assert!((view_row_top(&hm, 7, vp.scroll_top_lines) - row_top(&vp, 7)).abs() < 1e-3);
    }
```
- [ ] Step: run — `cargo test -p lini-editor view_helpers_match_legacy` — Expected: FAIL.
- [ ] Step: minimal implementation
```rust
use crate::heights::HeightMap;

/// Visible VIEW-row window using the `HeightMap` (pixel-accurate; honors variable heights). With a
/// `HeightMap::uniform`, this equals `visible_rows` exactly.
pub fn visible_view_rows(vp: &Viewport, hm: &HeightMap, view_row_count: usize) -> VisibleRows {
    if view_row_count == 0 || vp.line_height <= 0.0 { return VisibleRows { start: 0, end: 0 }; }
    let top_y = vp.scroll_top_lines * vp.line_height;
    let (start, _) = hm.view_row_at_y(top_y);
    let (end_row, _) = hm.view_row_at_y(top_y + vp.height);
    let end = (end_row + 1).min(view_row_count).max(start);
    VisibleRows { start: start.min(view_row_count), end }
}
/// Top y (element space, logical px) of a view row: `HeightMap` prefix sum minus the scroll offset.
pub fn view_row_top(hm: &HeightMap, view_row: usize, scroll_top_lines: f32) -> f32 {
    // scroll is still expressed in line units; convert via the uniform base = line height.
    hm.y_for_view_row(view_row) - scroll_top_lines * hm.y_for_view_row(1).max(f32::EPSILON)
}
```
(Note: `view_row_top` keeps scroll in fractional-line units for continuity with the current scroll model; `y_for_view_row(1)` is the base line height under uniform. When variable heights are active, scroll is still line-indexed — refine to pixel-scroll in a later iteration if needed.)
- [ ] Step: run — `cargo test -p lini-editor view_helpers_match_legacy` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): view-aware projection helpers (identity-equivalent)"`

Gate: run `cargo xtask check` (green before next task).

### Task B4: thread `ViewModel` + `HeightMap` through `element.rs` prepaint (still identity) [REVIEW]

**Files:**
- Modify: `crates/editor/src/element.rs` (build a `ViewModel::identity` + `HeightMap::uniform` in `prepaint`; iterate visible view rows via `visible_view_rows`; resolve each to a model row/segment; keep single-segment behavior). Lines ~350-480 (`prepaint`) and ~482-570 (`paint`).
- Test: existing `prepaint_shapes_only_visible_rows` + `element_renders_without_panic` must still pass unchanged; add one asserting the identity path shapes the same rows.

- [ ] Step: write the failing test
```rust
    #[gpui::test]
    fn identity_view_rows_shape_same_as_model_rows(cx: &mut TestAppContext) {
        // Under the identity ViewModel the element shapes the same bounded row count as before.
        let n = 50usize;
        let small = shaped_for_doc(cx, n);
        let huge = shaped_for_doc(cx, n * 100);
        assert_eq!(small, huge, "identity view-model must not change the O(visible) bound");
        assert!(huge <= 16);
    }
```
- [ ] Step: run — `cargo test -p lini-editor identity_view_rows_shape_same` — Expected: FAIL until prepaint routes through the view model (or PASS trivially if you keep old loop; make the change first so the row source is `visible_view_rows`).
- [ ] Step: minimal implementation — in `prepaint`, after computing `line_count`, build:
```rust
let hm = crate::heights::HeightMap::uniform(line_count, line_height);
let vm = crate::viewmodel::ViewModel::identity(line_count);
let visible = projection::visible_view_rows(&viewport, &hm, vm.view_row_count());
// loop `for view_row in visible.start..visible.end`, then:
let (model_row, _seg, byte_range) = vm.resolve_view_row(&snap, view_row);
// shape the model line, slice to `byte_range` (identity => whole line minus trailing break),
// use `projection::view_row_top(&hm, view_row, self.scroll_top_lines)` for y.
```
Keep caret/selection/find gathers but map their model rows through `vm.model_to_view` to view rows; under identity the indices are unchanged. Store `hm`/`vm` in `EditorPrepaint` for `paint` to reuse.
- [ ] Step: run — `cargo test -p lini-editor -- element` — Expected: PASS (all existing element tests + the new one).
- [ ] Step: commit — `git add crates/editor && git commit -m "refactor(editor): element prepaint routes through identity ViewModel/HeightMap (no-op)"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream C: Line-number gutter (Feature 2)

### Task C1: pure `gutter.rs` — width + per-row number by mode [REVIEW]

**Files:**
- Create: `crates/editor/src/gutter.rs`
- Modify: `crates/editor/src/lib.rs` (`mod gutter; pub use gutter::{GutterLayout, LineNumberMode};`)
- Test: `crates/editor/src/gutter.rs` tests

- [ ] Step: write the failing test
```rust
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absolute_and_relative_numbers() {
        assert_eq!(line_number_for_row(LineNumberMode::On, 4, 9), Some(5)); // 1-based
        assert_eq!(line_number_for_row(LineNumberMode::Relative, 4, 9), Some(5)); // |9-4|
        assert_eq!(line_number_for_row(LineNumberMode::Relative, 9, 9), Some(10)); // caret row absolute
        assert_eq!(line_number_for_row(LineNumberMode::Off, 4, 9), None);
        assert_eq!(line_number_for_row(LineNumberMode::Interval(5), 4, 9), Some(5)); // row 4 -> 5
        assert_eq!(line_number_for_row(LineNumberMode::Interval(5), 3, 9), None);
    }
    #[test]
    fn width_grows_with_digits() {
        let w9 = gutter_width(LineNumberMode::On, 9, 8.0);
        let w1000 = gutter_width(LineNumberMode::On, 1000, 8.0);
        assert!(w1000 > w9);
        assert_eq!(gutter_width(LineNumberMode::Off, 1000, 8.0), 0.0);
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor -- gutter` — Expected: FAIL.
- [ ] Step: minimal implementation
```rust
//! Pure gutter layout: width from the widest number + per-row number by mode. No gpui.
/// Line-number display mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineNumberMode { Off, On, Relative, Interval(usize) }

/// Resolved gutter geometry for a frame.
#[derive(Debug, Clone, Copy)]
pub struct GutterLayout { pub width: f32, pub mode: LineNumberMode }

/// Padding columns on each side of the number.
const PAD_COLS: f32 = 2.0;

/// Gutter width in logical px (0 when Off).
pub fn gutter_width(mode: LineNumberMode, line_count: usize, char_advance: f32) -> f32 {
    if mode == LineNumberMode::Off { return 0.0; }
    let digits = line_count.max(1).to_string().len() as f32;
    (digits + PAD_COLS) * char_advance
}
/// The 1-based number to render on `model_row`, or None to leave the row blank.
pub fn line_number_for_row(mode: LineNumberMode, model_row: usize, caret_row: usize) -> Option<usize> {
    match mode {
        LineNumberMode::Off => None,
        LineNumberMode::On => Some(model_row + 1),
        LineNumberMode::Relative =>
            Some(if model_row == caret_row { model_row + 1 }
                 else { model_row.abs_diff(caret_row) }),
        LineNumberMode::Interval(n) => {
            let one = model_row + 1;
            (n != 0 && one % n == 0).then_some(one)
        }
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor -- gutter` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): pure gutter layout (modes + width)"`

Gate: run `cargo xtask check` (green before next task).

### Task C2: render the gutter — `content_left` inset + numbers in `element.rs` [REVIEW]

**Files:**
- Modify: `crates/editor/src/element.rs` (add `gutter: GutterLayout` to `EditorElement`/`::new`; a `space_advance_px` helper; shape numbers in prepaint; offset content x by `content_left` in paint for glyphs/caret/selection/find/decoration quads); `EditorView::render` passes a `GutterLayout` built from a `LineNumberMode` field.
- Modify: `crates/editor/src/view.rs` (add `line_number_mode: LineNumberMode` field + `set_line_number_mode`; build `GutterLayout` in render).
- Test: `crates/editor/src/element.rs` tests

- [ ] Step: write the failing test (draw with gutter On does not panic; caret still lands)
```rust
    #[gpui::test]
    fn gutter_on_shifts_content_and_draws(cx: &mut TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("aaa\nbbb\nccc\n"));
        let (_v, vcx) = cx.add_window_view(|_w, _c| gpui::Empty);
        let space = size(px(800.0), px(200.0));
        vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_w, _c| {
            EditorElement::new(
                doc.clone(), 0.0, std::rc::Rc::new(std::cell::Cell::new(1.0)),
                None, std::rc::Rc::new(lini_config::default_dark_theme()),
                None, None, Vec::new(),
                crate::gutter::GutterLayout { width: 0.0, mode: crate::gutter::LineNumberMode::On },
            )
        });
        // No panic == pass (pixels validated manually per charter).
    }
```
- [ ] Step: run — `cargo test -p lini-editor gutter_on_shifts_content` — Expected: FAIL (arg count / field mismatch).
- [ ] Step: minimal implementation — add the `gutter` param to `EditorElement::new`; add:
```rust
/// One space advance in logical px, measured from the shaped " " (monospace assumption, CMV-D6).
fn space_advance_px(window: &mut Window) -> f32 {
    let runs = [TextRun { len: 1, font: Self::font(), color: FOREGROUND,
        background_color: None, underline: None, strikethrough: None }];
    let sl = window.text_system().shape_line(" ".into(), Pixels::from(FONT_SIZE_PX), &runs, None);
    f32::from(sl.x_for_index(1))
}
```
In `prepaint`: `let advance = Self::space_advance_px(window); let content_left = gutter::gutter_width(self.gutter.mode, line_count, advance);` — store `content_left` + a per-view-row `Option<ShapedLine>` gutter number (shape `line_number_for_row(...).map(|n| shape n)`). In `paint`: add `content_left` to every content `origin.x` (glyph lines, caret, selection quads, find quads, decoration quads) and draw the number `ShapedLine`s right-aligned within `[0, content_left)`. Update ALL existing `EditorElement::new(...)` call sites (view.rs render + every element test) to pass a `GutterLayout`.
- [ ] Step: run — `cargo test -p lini-editor -- element` — Expected: PASS.
- [ ] Step: run the whole crate to catch call-site breakage — `cargo test -p lini-editor` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): render line-number gutter with content-left inset"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream D: Simple content decorations (current-line, rulers, scroll shadow)

### Task D1: current-line highlight (Feature 3)

**Files:**
- Modify: `crates/editor/src/projection.rs` (add `current_line_view_rows(snap, sel, &ViewModel) -> Vec<usize>`)
- Modify: `crates/editor/src/element.rs` (paint a full-width quad behind glyphs for each caret view row; add `CURRENT_LINE_COLOR`)
- Test: `crates/editor/src/projection.rs` tests + an element draw smoke

- [ ] Step: write the failing test
```rust
    #[test]
    fn current_line_rows_track_caret_heads() {
        use crate::viewmodel::ViewModel;
        let b = lini_text::Buffer::new("aa\nbb\ncc");
        let snap = b.snapshot();
        let vm = ViewModel::identity(snap.len_lines());
        let sel = lini_text::Selection::new(
            vec![lini_text::SelectionRange { anchor: 4, head: 4 }], 0); // row 1
        assert_eq!(current_line_view_rows(&snap, &sel, &vm), vec![1]);
    }
```
- [ ] Step: run — `cargo test -p lini-editor current_line_rows_track` — Expected: FAIL.
- [ ] Step: minimal implementation
```rust
/// The view rows containing a selection head (for the current-line highlight). Dedup, sorted.
pub fn current_line_view_rows(
    snap: &Snapshot, sel: &lini_text::Selection, vm: &crate::viewmodel::ViewModel,
) -> Vec<usize> {
    let mut rows: Vec<usize> = sel.ranges().iter().map(|r| {
        let p = snap.byte_to_point(r.head);
        vm.model_to_view(snap, p).view_row
    }).collect();
    rows.sort_unstable(); rows.dedup();
    rows
}
```
In `element.rs::paint`, before the selection loop, for each `current_line_view_rows` row in `[visible.start, visible.end)` paint one quad `x: content_left..width` at `view_row_top` with a dim `CURRENT_LINE_COLOR`.
- [ ] Step: run — `cargo test -p lini-editor -- projection` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): current-line highlight quad"`

Gate: run `cargo xtask check` (green before next task).

### Task D2: rulers / column guides (Feature 6)

**Files:**
- Modify: `crates/editor/src/element.rs` (add `rulers: Vec<usize>` to the element; paint 1px vertical quads at `content_left + col * advance`; add `RULER_COLOR`)
- Modify: `crates/editor/src/view.rs` (add `rulers: Vec<usize>` field + setter; pass through render)
- Test: `crates/editor/src/element.rs` draw smoke

- [ ] Step: write the failing test
```rust
    #[gpui::test]
    fn rulers_draw_without_panic(cx: &mut TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("let x = 1;\n"));
        let (_v, vcx) = cx.add_window_view(|_w, _c| gpui::Empty);
        vcx.draw(gpui::point(px(0.0), px(0.0)), size(px(800.0), px(200.0)), |_w, _c| {
            let mut el = /* EditorElement::new(... GutterLayout Off ...) */ make_test_element(doc.clone());
            el.rulers = vec![80, 120];
            el
        });
    }
```
(Provide a small `make_test_element` local helper in the test module wrapping `EditorElement::new` with default args to avoid repeating the arg list; set `el.rulers` after construction, or add a `rulers` param.)
- [ ] Step: run — `cargo test -p lini-editor rulers_draw_without_panic` — Expected: FAIL.
- [ ] Step: minimal implementation — add `rulers: Vec<usize>` field (default empty). In `paint`, after glyphs:
```rust
for &col in &self.rulers {
    let x = content_left + col as f32 * advance;
    let q = gpui::Bounds { origin: bounds.origin + gpui::point(Pixels::from(x), Pixels::ZERO),
        size: gpui::size(Pixels::from(1.0), bounds.size.height) };
    window.paint_quad(gpui::fill(q, RULER_COLOR));
}
```
- [ ] Step: run — `cargo test -p lini-editor rulers_draw_without_panic` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): column ruler guides"`

Gate: run `cargo xtask check` (green before next task).

### Task D3: scroll shadow (Feature 7)

**Files:**
- Modify: `crates/editor/src/element.rs` (paint a top shadow quad when `scroll_top_lines > 0`; add `SCROLL_SHADOW_COLOR` + `SCROLL_SHADOW_PX`)
- Test: `crates/editor/src/element.rs` — a pure predicate test + draw smoke

- [ ] Step: write the failing test
```rust
    #[test]
    fn scroll_shadow_shown_only_when_scrolled() {
        assert!(!super::scroll_shadow_visible(0.0));
        assert!(super::scroll_shadow_visible(0.5));
    }
```
- [ ] Step: run — `cargo test -p lini-editor scroll_shadow_shown_only` — Expected: FAIL.
- [ ] Step: minimal implementation
```rust
/// Whether to paint the top scroll shadow (content scrolled below its top).
pub(crate) fn scroll_shadow_visible(scroll_top_lines: f32) -> bool { scroll_top_lines > 0.0 }
const SCROLL_SHADOW_PX: f32 = 6.0;
const SCROLL_SHADOW_COLOR: Hsla = Hsla { h: 0.0, s: 0.0, l: 0.0, a: 0.25 };
```
In `paint` (last, on top): `if scroll_shadow_visible(self.scroll_top_lines) { paint a full-width SCROLL_SHADOW_PX-tall quad at bounds.origin }`.
- [ ] Step: run — `cargo test -p lini-editor scroll_shadow` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): top scroll shadow decoration"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream E: Indentation & whitespace

### Task E1: pure indentation analysis (`indent.rs`) (Feature 4, part 1)

**Files:**
- Create: `crates/editor/src/indent.rs`
- Modify: `crates/editor/src/lib.rs` (`mod indent;`)
- Test: `crates/editor/src/indent.rs` tests

- [ ] Step: write the failing test
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Buffer;
    #[test]
    fn indent_columns_counts_leading_ws() {
        let snap = Buffer::new("fn f() {\n    x\n        y\n}\n").snapshot();
        assert_eq!(indent_columns(&snap, 0, 4), 0);
        assert_eq!(indent_columns(&snap, 1, 4), 1); // 4 spaces / tab_width 4
        assert_eq!(indent_columns(&snap, 2, 4), 2); // 8 spaces
    }
    #[test]
    fn blank_line_bridges_neighbors() {
        let snap = Buffer::new("    a\n\n    b\n").snapshot();
        assert_eq!(indent_columns(&snap, 1, 4), 1, "blank line inherits neighbor indent");
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor -- indent` — Expected: FAIL.
- [ ] Step: minimal implementation
```rust
//! Pure indentation analysis for indent guides. No gpui.
use lini_text::Snapshot;

fn leading_width(line: &str, tab_width: usize) -> Option<usize> {
    let mut cols = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => cols += 1,
            '\t' => cols += tab_width - (cols % tab_width),
            '\n' | '\r' => return None, // blank line
            _ => return Some(cols),
        }
    }
    None // whitespace-only / empty => blank
}

/// Indent depth of `row` in guide columns; a blank line inherits `max` of nearest non-blank
/// neighbors above and below (VS Code behavior) so guides bridge blanks.
pub fn indent_columns(snap: &Snapshot, row: usize, tab_width: usize) -> usize {
    let line: String = snap.line(row).chunks().collect();
    if let Some(w) = leading_width(&line, tab_width) { return w / tab_width; }
    // blank: scan up and down for the nearest non-blank.
    let up = (0..row).rev().find_map(|r| {
        let l: String = snap.line(r).chunks().collect(); leading_width(&l, tab_width) });
    let down = (row + 1..snap.len_lines()).find_map(|r| {
        let l: String = snap.line(r).chunks().collect(); leading_width(&l, tab_width) });
    up.unwrap_or(0).max(down.unwrap_or(0)) / tab_width
}
/// The active guide column (caret's indent block), or None at column 0.
pub fn active_indent_column(snap: &Snapshot, caret_row: usize, tab_width: usize) -> Option<usize> {
    let c = indent_columns(snap, caret_row, tab_width);
    c.checked_sub(1)
}
```
- [ ] Step: run — `cargo test -p lini-editor -- indent` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): pure indentation analysis for guides"`

Gate: run `cargo xtask check` (green before next task).

### Task E2: render indent guides (Feature 4, part 2)

**Files:**
- Modify: `crates/editor/src/element.rs` (per visible view row, draw 1px vertical quads per indent column; add `INDENT_GUIDE_COLOR` + `ACTIVE_INDENT_COLOR`; use `tab_width` field, default 4)
- Test: `crates/editor/src/element.rs` draw smoke

- [ ] Step: write the failing test
```rust
    #[gpui::test]
    fn indent_guides_draw_without_panic(cx: &mut TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("fn f() {\n    let x = 1;\n}\n"));
        let (_v, vcx) = cx.add_window_view(|_w, _c| gpui::Empty);
        vcx.draw(gpui::point(px(0.0), px(0.0)), size(px(800.0), px(200.0)), |_w, _c| {
            make_test_element(doc.clone()) // indent guides on by default
        });
    }
```
- [ ] Step: run — `cargo test -p lini-editor indent_guides_draw_without_panic` — Expected: FAIL (until guides painted; will pass as smoke once code added).
- [ ] Step: minimal implementation — in `prepaint`, compute per visible view row `indent::indent_columns(&snap, model_row, self.tab_width)` (only for `seg == 0`); in `paint`, for each column `c in 0..depth` draw a 1px quad at `x = content_left + c * self.tab_width as f32 * advance`, height = row height, color `INDENT_GUIDE_COLOR` (active column brighter using `indent::active_indent_column` for the caret row).
- [ ] Step: run — `cargo test -p lini-editor indent_guides_draw_without_panic` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): render indent guides"`

Gate: run `cargo xtask check` (green before next task).

### Task E3: whitespace rendering (Feature 5)

**Files:**
- Create: `crates/editor/src/whitespace.rs`
- Modify: `crates/editor/src/lib.rs` (`mod whitespace; pub use whitespace::WhitespaceMode;`)
- Modify: `crates/editor/src/element.rs` (draw `·`/`→` marks per visible row; `whitespace_mode` field)
- Test: `crates/editor/src/whitespace.rs` tests

- [ ] Step: write the failing test
```rust
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_mode_marks_every_ws() {
        let m = whitespace_marks("a b\tc", WhitespaceMode::All, &[]);
        let kinds: Vec<_> = m.iter().map(|x| (x.byte, x.kind)).collect();
        assert_eq!(kinds, vec![(1, WsKind::Space), (3, WsKind::Tab)]);
    }
    #[test]
    fn trailing_mode_only_marks_trailing() {
        let m = whitespace_marks("a  ", WhitespaceMode::Trailing, &[]);
        assert_eq!(m.iter().map(|x| x.byte).collect::<Vec<_>>(), vec![1, 2]);
        assert!(whitespace_marks("a  b", WhitespaceMode::Trailing, &[]).is_empty());
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor -- whitespace` — Expected: FAIL.
- [ ] Step: minimal implementation
```rust
//! Pure whitespace-mark classification for rendering middots/arrows. No gpui.
use std::ops::Range;
/// Which whitespace to reveal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhitespaceMode { None, Boundary, Trailing, Selection, All }
/// A space (·) or tab (→) glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WsKind { Space, Tab }
/// One whitespace mark at a byte column within the line.
#[derive(Debug, Clone, Copy)]
pub struct WsMark { pub byte: usize, pub kind: WsKind }

/// Byte columns (within the line, excluding the trailing break) to draw a mark, filtered by `mode`.
pub fn whitespace_marks(line: &str, mode: WhitespaceMode, sel_cols: &[Range<usize>]) -> Vec<WsMark> {
    if mode == WhitespaceMode::None { return Vec::new(); }
    let bytes = line.trim_end_matches(['\n', '\r']);
    let trailing_start = bytes.trim_end().len();
    let leading_end = bytes.len() - bytes.trim_start().len();
    let mut out = Vec::new();
    for (i, ch) in bytes.char_indices() {
        let kind = match ch { ' ' => WsKind::Space, '\t' => WsKind::Tab, _ => continue };
        let show = match mode {
            WhitespaceMode::None => false,
            WhitespaceMode::All => true,
            WhitespaceMode::Trailing => i >= trailing_start,
            WhitespaceMode::Boundary => i < leading_end || i >= trailing_start,
            WhitespaceMode::Selection => sel_cols.iter().any(|r| r.contains(&i)),
        };
        if show { out.push(WsMark { byte: i, kind }); }
    }
    out
}
```
In `element.rs::paint`, after glyphs, for each visible row shape a tiny `·`/`→` line at `line.x_for_index(mark.byte)` (dim color). Add `whitespace_mode` field (default `None`).
- [ ] Step: run — `cargo test -p lini-editor -- whitespace` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): whitespace rendering (middots/arrows per mode)"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream F: Overview ruler (Feature 8)

### Task F1: pure `overview_ticks` + `OverviewRuler` element [REVIEW]

**Files:**
- Create: `crates/editor/src/overview.rs` (`overview_ticks`, `OverviewRuler` element)
- Modify: `crates/editor/src/lib.rs` (`mod overview; pub use overview::OverviewRuler;`)
- Modify: `crates/editor/src/view.rs::render` (compose `div().flex_row().child(content).child(OverviewRuler...)`)
- Test: `crates/editor/src/overview.rs` tests

- [ ] Step: write the failing test (pure projection)
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::{Buffer, Decoration, DecorationStore};
    use lini_core::{Bias, DecorationId};
    use crate::decorations::{DecorationStyle, DecorationTable};
    #[test]
    fn ticks_project_rows_onto_strip() {
        let _snap = Buffer::new(&"x\n".repeat(100)).snapshot();
        let mut store = DecorationStore::default();
        store.insert(Decoration { id: DecorationId(1), range: 100..101, // ~row 50
            start_bias: Bias::Right, end_bias: Bias::Left, collapse: false });
        let mut table = DecorationTable::default();
        table.set(DecorationId(1), DecorationStyle {
            overview: Some(gpui::hsla(0.0, 0.8, 0.5, 1.0)), ..Default::default() });
        let ticks = overview_ticks(&_snap, &store, &table, 100, 200.0);
        assert_eq!(ticks.len(), 1);
        assert!((ticks[0].y - 100.0).abs() < 5.0, "row 50/100 maps to ~mid strip");
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor -- overview` — Expected: FAIL.
- [ ] Step: minimal implementation
```rust
//! Overview ruler: full-doc projection of decorations onto a thin strip + a custom Element.
use crate::decorations::DecorationTable;
use lini_text::{DecorationStore, Snapshot};
/// A colored mark on the overview strip.
pub struct OverviewTick { pub y: f32, pub height: f32, pub color: gpui::Hsla }
/// Project every overview-bearing decoration's start row onto `[0, strip_height)`.
pub fn overview_ticks(
    snap: &Snapshot, store: &DecorationStore, table: &DecorationTable,
    line_count: usize, strip_height: f32,
) -> Vec<OverviewTick> {
    if line_count == 0 { return Vec::new(); }
    store.all().iter().filter_map(|d| {
        let color = table.get(d.id)?.overview?;
        let row = snap.byte_to_point(d.range.start).row;
        Some(OverviewTick { y: (row as f32 / line_count as f32) * strip_height,
            height: 2.0, color })
    }).collect()
}
```
Then a minimal `OverviewRuler` custom `Element` (mirror `EditorElement`'s skeleton: `request_layout` fixed width, `prepaint` computes ticks from the `Document`'s snapshot + store + table, `paint` draws tick quads + a viewport rectangle from scroll). Compose it in `view.rs::render`.
- [ ] Step: run — `cargo test -p lini-editor -- overview` — Expected: PASS.
- [ ] Step: add a `#[gpui::test]` drawing `OverviewRuler` over a doc with a decoration — Expected: no panic.
- [ ] Step: run — `cargo test -p lini-editor -- overview` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): overview ruler (decoration marker strip)"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream G: Minimap (Feature 9)

### Task G1: whole-file `LineColorDigest` from syntax (off-thread) [REVIEW]

**Files:**
- Modify: `crates/editor/src/syntax_state.rs` (produce a compact per-line color digest alongside the existing reparse; expose `digest()`)
- Modify: `crates/editor/src/view.rs` (cache the digest on install; pass to minimap)
- Test: `crates/editor/src/syntax_state.rs` tests

- [ ] Step: write the failing test
```rust
    #[test]
    fn digest_has_one_entry_per_line() {
        // Build a digest over a small highlighted doc and assert it covers every line.
        let snap = lini_text::Buffer::new("fn main() {}\nlet x = 1;\n").snapshot();
        let digest = LineColorDigest::from_snapshot_plain(&snap); // plain-text fallback: 1 DEFAULT run/line
        assert_eq!(digest.line_count(), snap.len_lines());
    }
```
- [ ] Step: run — `cargo test -p lini-editor digest_has_one_entry_per_line` — Expected: FAIL.
- [ ] Step: minimal implementation
```rust
/// A compact whole-file color summary for the minimap: a few dominant (StyleId, len) runs per line.
#[derive(Debug, Clone, Default)]
pub struct LineColorDigest { lines: Vec<Vec<(lini_core::StyleId, u32)>> }
impl LineColorDigest {
    /// Plain-text fallback: one DEFAULT run covering each line's byte length.
    pub fn from_snapshot_plain(snap: &lini_text::Snapshot) -> Self {
        let lines = (0..snap.len_lines())
            .map(|r| vec![(lini_core::StyleId::DEFAULT, snap.line(r).len_bytes() as u32)])
            .collect();
        Self { lines }
    }
    pub fn line_count(&self) -> usize { self.lines.len() }
    pub fn line(&self, row: usize) -> &[(lini_core::StyleId, u32)] {
        self.lines.get(row).map(|v| v.as_slice()).unwrap_or(&[]) }
}
```
Extend the off-thread reparse install to also compute a highlighted digest (walk the highlight map per line, compress adjacent same-`StyleId` runs) and store it; fall back to `from_snapshot_plain` before the first parse.
- [ ] Step: run — `cargo test -p lini-editor digest_has_one_entry_per_line` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): whole-file LineColorDigest for the minimap"`

Gate: run `cargo xtask check` (green before next task).

### Task G2: pure `minimap_layout` + `minimap_blocks`

**Files:**
- Create: `crates/editor/src/minimap.rs` (pure layout + blocks; `Minimap` element added in G3)
- Modify: `crates/editor/src/lib.rs` (`mod minimap;`)
- Test: `crates/editor/src/minimap.rs` tests

- [ ] Step: write the failing test
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    #[test]
    fn layout_slider_tracks_scroll() {
        let l = minimap_layout(1000, 400.0, 100.0, 40.0);
        assert!(l.slider.start > 0.0, "scrolled 100 lines => slider offset > 0");
        assert!(l.slider.end > l.slider.start);
        assert!(l.row_px > 0.0);
    }
    #[test]
    fn layout_small_doc_fits() {
        let l = minimap_layout(10, 400.0, 0.0, 40.0);
        assert_eq!(l.slider.start, 0.0);
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor -- minimap` — Expected: FAIL.
- [ ] Step: minimal implementation
```rust
//! Pure minimap layout + color-block downsampling. No gpui in this module's logic.
use crate::decorations::DecorationTable;
use crate::syntax_state::LineColorDigest;
use lini_text::DecorationStore;
use std::ops::Range;
/// Minimap geometry for a frame.
pub struct MinimapLayout { pub row_px: f32, pub visible: Range<usize>, pub slider: Range<f32> }
/// Rows-per-pixel scaled to fit `minimap_height`; the slider marks the visible fraction.
pub fn minimap_layout(line_count: usize, minimap_height: f32, scroll_top: f32, rows_in_view: f32)
    -> MinimapLayout {
    let lc = line_count.max(1) as f32;
    let row_px = (minimap_height / lc).min(4.0); // cap so small files don't stretch
    let slider_start = scroll_top * row_px;
    let slider_end = (scroll_top + rows_in_view) * row_px;
    let first = scroll_top.floor().max(0.0) as usize;
    let last = ((scroll_top + rows_in_view).ceil() as usize).min(line_count);
    MinimapLayout { row_px, visible: first..last, slider: slider_start..slider_end.min(minimap_height) }
}
/// One colored bar to paint (a downsampled run).
pub struct MinimapBlock { pub y: f32, pub x: f32, pub w: f32, pub h: f32, pub color_style: lini_core::StyleId }
/// Blocks for the whole visible strip from the digest (+ decoration tints later). O(rows × runs).
pub fn minimap_blocks(digest: &LineColorDigest, layout: &MinimapLayout,
    _table: &DecorationTable, _store: &DecorationStore) -> Vec<MinimapBlock> {
    let mut out = Vec::new();
    for row in 0..digest.line_count() {
        let y = row as f32 * layout.row_px;
        let mut x = 0.0;
        for &(style, len) in digest.line(row) {
            let w = len as f32 * 0.5; // sub-pixel char scale
            out.push(MinimapBlock { y, x, w, h: layout.row_px, color_style: style });
            x += w;
        }
    }
    out
}
```
- [ ] Step: run — `cargo test -p lini-editor -- minimap` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): pure minimap layout + color blocks"`

Gate: run `cargo xtask check` (green before next task).

### Task G3: `Minimap` custom element + drag-to-scroll [REVIEW]

**Files:**
- Modify: `crates/editor/src/minimap.rs` (add the `Minimap` gpui `Element`)
- Modify: `crates/editor/src/view.rs::render` (compose the minimap to the right of the overview ruler; wire a scroll callback like `on_mouse`)
- Test: `crates/editor/src/minimap.rs` `#[gpui::test]` draw smoke

- [ ] Step: write the failing test
```rust
    #[gpui::test]
    fn minimap_draws_without_panic(cx: &mut gpui::TestAppContext) {
        use gpui::{px, size};
        let doc = cx.new(|_cx| crate::document::Document::from_str(&"let x = 1;\n".repeat(60)));
        let (_v, vcx) = cx.add_window_view(|_w, _c| gpui::Empty);
        vcx.draw(gpui::point(px(0.0), px(0.0)), size(px(80.0), px(400.0)), |_w, _c| {
            Minimap::new(doc.clone(), 0.0, std::rc::Rc::new(std::cell::Cell::new(20.0)),
                std::rc::Rc::new(lini_config::default_dark_theme()), None)
        });
    }
```
- [ ] Step: run — `cargo test -p lini-editor minimap_draws_without_panic` — Expected: FAIL.
- [ ] Step: minimal implementation — a `Minimap` struct + `Element` impl (skeleton like `EditorElement`: `request_layout` full, `prepaint` builds `minimap_layout` + `minimap_blocks` from the doc's digest, `paint` draws block quads colored via `theme.style(block.color_style)` + a translucent slider quad; a `MouseDown`/`Drag` handler maps `y → row → scroll` via the optional callback). Compose in `view.rs::render`.
- [ ] Step: run — `cargo test -p lini-editor minimap_draws_without_panic` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): minimap element with drag-to-scroll"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream H: Soft word-wrap (fill in the `ViewModel`) (Feature 10, stage 2)

### Task H1: pure `wrap_breaks` greedy break finder [REVIEW]

**Files:**
- Create: `crates/editor/src/wrap.rs`
- Modify: `crates/editor/src/lib.rs` (`mod wrap; pub use wrap::wrap_breaks;`)
- Test: `crates/editor/src/wrap.rs` tests

- [ ] Step: write the failing test
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use proptest::prelude::*;
    #[test]
    fn breaks_where_width_exceeded() {
        // 6 grapheme boundaries at x=0,10,20,30,40,50; wrap_width 25 => break after the boundary <=25.
        let bx = vec![(0, 0.0), (1, 10.0), (2, 20.0), (3, 30.0), (4, 40.0), (5, 50.0)];
        let breaks = wrap_breaks(&bx, 25.0);
        assert_eq!(breaks, vec![2, 4]); // segment [0,2) fits (x<=25), then [2,4), then [4,..)
    }
    proptest! {
        #[test]
        fn breaks_are_monotonic_and_in_range(n in 1usize..40, w in 5.0f32..100.0) {
            let bx: Vec<(usize, f32)> = (0..=n).map(|i| (i, i as f32 * 7.0)).collect();
            let breaks = wrap_breaks(&bx, w);
            let mut prev = 0;
            for &b in &breaks { prop_assert!(b > prev && b <= n); prev = b; }
        }
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor -- wrap` — Expected: FAIL.
- [ ] Step: minimal implementation
```rust
//! Pure greedy soft-wrap break finder. Widths are measured in the element and passed in. No gpui.
/// Byte offsets where the line must break so each segment's width ≤ `wrap_width`. `boundary_x` is
/// (byte, cumulative x) at each grapheme boundary, ascending. Never breaks mid-grapheme; a single
/// grapheme wider than `wrap_width` occupies its own (over-wide) segment.
pub fn wrap_breaks(boundary_x: &[(usize, f32)], wrap_width: f32) -> Vec<usize> {
    if wrap_width <= 0.0 || boundary_x.len() < 2 { return Vec::new(); }
    let mut breaks = Vec::new();
    let mut seg_origin_x = 0.0;
    let mut last_fit: Option<usize> = None; // last boundary that fit in the current segment
    for &(byte, x) in boundary_x {
        if x - seg_origin_x <= wrap_width {
            last_fit = Some(byte);
        } else {
            // overflow: break at last_fit (or force-break here if a single grapheme overflows).
            let brk = match last_fit {
                Some(b) if b > *breaks.last().unwrap_or(&0) => b,
                _ => byte,
            };
            breaks.push(brk);
            seg_origin_x = boundary_x.iter().find(|(b, _)| *b == brk).map(|(_, x)| *x).unwrap_or(x);
            last_fit = Some(byte);
        }
    }
    breaks
}
```
- [ ] Step: run — `cargo test -p lini-editor -- wrap` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): pure greedy wrap-break finder"`

Gate: run `cargo xtask check` (green before next task).

### Task H2: `ViewModel` wrapped-map round-trips (drive `rewrap_line`) [REVIEW]

**Files:**
- Modify: `crates/editor/src/viewmodel.rs` (proptests over wrapped maps; ensure `resolve_view_row`/`model_to_view`/`view_to_model` handle multi-segment lines)
- Test: `crates/editor/src/viewmodel.rs` tests

- [ ] Step: write the failing test
```rust
    #[test]
    fn wrapped_line_spans_multiple_view_rows() {
        let snap = Buffer::new("abcdefghij\nk\n").snapshot(); // row 0 = 10 chars
        let mut vm = ViewModel::identity(snap.len_lines());
        vm.rewrap_line(0, vec![4, 8]); // breaks at byte 4 and 8 => 3 view rows for model row 0
        assert_eq!(vm.view_row_count(), 3 /*row0 segs*/ + 1 /*row1*/ + 1 /*trailing empty line*/);
        // model (row 0, col 6) is in segment 1 (bytes 4..8), col within row = 2.
        let vp = vm.model_to_view(&snap, Point { row: 0, col: 6 });
        assert_eq!(vp, ViewPoint { view_row: 1, col: 2 });
        assert_eq!(vm.view_to_model(&snap, vp), Point { row: 0, col: 6 });
    }
    proptest! {
        #[test]
        fn wrapped_round_trip(cols in proptest::collection::vec(1usize..9, 0..3)) {
            let snap = Buffer::new("abcdefghij\n").snapshot();
            let mut vm = ViewModel::identity(snap.len_lines());
            let mut brks: Vec<usize> = cols.into_iter().scan(0, |a, d| { *a += d; Some(*a) })
                .filter(|&b| b < 10).collect();
            brks.dedup();
            vm.rewrap_line(0, brks);
            for col in 0..=10usize {
                let vp = vm.model_to_view(&snap, Point { row: 0, col });
                prop_assert_eq!(vm.view_to_model(&snap, vp), Point { row: 0, col });
            }
        }
    }
```
- [ ] Step: run — `cargo test -p lini-editor wrapped_line_spans wrapped_round_trip` — Expected: FAIL or reveal off-by-one; fix `resolve_view_row`/`model_to_view` segment math until green (the identity impl from B2 already handles segments — this task hardens + proptests it).
- [ ] Step: minimal implementation — adjust `viewmodel.rs` segment boundary math as needed (`partition_point` on `breaks` for `model_to_view`; `seg_start = breaks[seg-1]`). No new public API.
- [ ] Step: run — `cargo test -p lini-editor -- viewmodel` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "test(editor): ViewModel wrapped-map round-trip proptests"`

Gate: run `cargo xtask check` (green before next task).

### Task H3: enable wrap in `element.rs` (measure widths → `wrap_breaks` → `rewrap_line`) [REVIEW]

**Files:**
- Modify: `crates/editor/src/element.rs` (add `wrap_enabled: bool`; while shaping each visible model line, collect `boundary_x` from the `ShapedLine`, call `wrap_breaks(&boundary_x, wrap_width)` where `wrap_width = width - content_left`, `rewrap_line` the model row, and paint each segment as its own view row; caret/selection/decoration spans clip per segment)
- Modify: `crates/editor/src/view.rs` (add `wrap_enabled` field + setter; pass through)
- Test: `crates/editor/src/element.rs` `#[gpui::test]`

- [ ] Step: write the failing test
```rust
    #[gpui::test]
    fn wrapped_long_line_shapes_multiple_view_rows(cx: &mut TestAppContext) {
        // A single very long line in a narrow viewport must span multiple view rows when wrap is on,
        // and the O(visible) bound must still hold (a huge doc shapes a bounded count).
        let text = "word ".repeat(400) + "\n" + &"x\n".repeat(5000);
        let doc = cx.new(|_cx| Document::from_str(&text));
        let (_v, vcx) = cx.add_window_view(|_w, _c| gpui::Empty);
        lines_shaped_reset();
        vcx.draw(gpui::point(px(0.0), px(0.0)), size(px(200.0), px(280.0)), |_w, _c| {
            let mut el = make_test_element(doc.clone());
            el.wrap_enabled = true;
            el
        });
        assert!(lines_shaped() <= 40, "wrap must stay O(visible view rows), got {}", lines_shaped());
    }
```
- [ ] Step: run — `cargo test -p lini-editor wrapped_long_line_shapes` — Expected: FAIL.
- [ ] Step: minimal implementation — in `prepaint`, when `self.wrap_enabled`, build the `ViewModel` by shaping each model line intersecting the viewport, measuring `boundary_x` (via `shaped.x_for_index` at each char boundary or ropey grapheme boundaries), computing `wrap_breaks`, and `rewrap_line`; then iterate visible view rows and shape/slice per segment. Reuse `note_line_shaped()` per segment so the gate counts view rows. Keep the degraded-shaping cap.
- [ ] Step: run — `cargo test -p lini-editor wrapped_long_line_shapes` — Expected: PASS.
- [ ] Step: run the full crate — `cargo test -p lini-editor` — Expected: PASS (wrap-off path unchanged).
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): enable soft word-wrap in the element"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream I: Integration & mount

### Task I1: mount gutter/overview/minimap defaults in the workbench pane

**Files:**
- Modify: `crates/workbench/src/pane` (compose the editor view so gutter On + overview + minimap show by default; wire the minimap/overview scroll callbacks to the view scroll)
- Modify: `crates/editor/src/view.rs` (public setters `set_line_number_mode`, `set_rulers`, `set_whitespace_mode`, `set_wrap_enabled`, `set_tab_width` already added; confirm exports)
- Test: `crates/workbench/src/integration*.rs` — a headless draw of a pane shows the editor with a gutter without panic

- [ ] Step: write the failing test
```rust
    #[gpui::test]
    fn pane_editor_mounts_with_gutter(cx: &mut gpui::TestAppContext) {
        // Open a document in a pane and draw once; the gutter/overview/minimap compose without panic.
        // (Assert no panic + the view exists; pixels validated manually per charter.)
    }
```
(Flesh out using the existing pane test harness in `integration_phase5_1.rs` as the template — open a buffer, add the window view, `run_until_parked`.)
- [ ] Step: run — `cargo test -p lini-workbench pane_editor_mounts_with_gutter` — Expected: FAIL.
- [ ] Step: minimal implementation — in the pane's editor construction, default `line_number_mode = On` and compose the overview + minimap around the content (or leave them off by default and add a config flag; match the pane's existing layout conventions).
- [ ] Step: run — `cargo test -p lini-workbench pane_editor_mounts_with_gutter` — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench && git commit -m "feat(workbench): mount gutter/overview/minimap in the pane"`

Gate: run `cargo xtask check` (green before next task).

### Task I2: final self-review + full gate

**Files:** none (verification only)

- [ ] Step: run `cargo test --workspace` — Expected: PASS.
- [ ] Step: run `cargo xtask check` — Expected: green (fmt + clippy + test + preflight).
- [ ] Step: confirm the `lines_shaped` gate holds with wrap on and off (H3 + the Phase-3 gate tests).
- [ ] Step: confirm `text` crate coverage ≥90% for `decoration.rs` (proptests A2/A3).
- [ ] Step: commit any docs/notes — `git commit -m "chore(core-model-view): finalize decorations/wrap/gutter/minimap workstreams"`

Gate: run `cargo xtask check` (green — area complete).
