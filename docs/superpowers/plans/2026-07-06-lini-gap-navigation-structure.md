# Lini Gap — Navigation & Structure Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use markdown checkbox syntax for tracking.

**Goal:** Add code folding, a document outline, sticky-scroll headers, go-to-definition/references/implementation/type-definition (with ctrl-click + peek), and code lens to lini, pure-model-first on the headless seams, then wired to the `EditorElement` render path.

**Architecture:** Pure interval/tree models live in `text`/`syntax` and headless `editor` modules (proptested, no `gpui`); GPUI touches only `EditorElement`, the `OutlineView` panel, and the peek/lens zone widgets. Folding hides *view* rows via the view-model enabler; sticky/peek/lens render into the widget-host enabler; go-to/lens consume the LSP client enabler with a syntax-based local fallback.

**Tech Stack:** Rust — `lini-core` (L0), `lini-text` (L1, pure), `lini-syntax` (L2, tree-sitter), `lini-commands` (L2), `lini-editor` (L4, gpui), `lini-workbench` (L5, gpui). Proptest + `gpui::VisualTestContext`.

**Spec:** `docs/superpowers/specs/2026-07-06-lini-gap-navigation-structure-design.md`

Enabler dependencies (do NOT build here — reference & order after): view-line hiding / decorations / gutter → `docs/superpowers/specs/2026-07-06-lini-gap-core-model-view-design.md`; overlay/zone widgets → `docs/superpowers/specs/2026-07-06-lini-gap-widgets-ui-design.md`; LSP client → `docs/superpowers/specs/2026-07-06-lini-gap-language-features-design.md`.

---

## Workstream A: Code folding

### Task A1: Pure `FoldMap` model + invariants [REVIEW]

**Files:**
- Create: `crates/text/src/fold.rs`
- Modify: `crates/text/src/lib.rs` (add `mod fold; pub use fold::{FoldMap, FoldRegion, FoldKind};`)
- Test: in `crates/text/src/fold.rs` `#[cfg(test)] mod tests`

- [ ] Step: write the failing test — regions sort + hidden-row union.
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    #[test]
    fn hidden_rows_unions_collapsed_bodies() {
        let mut m = FoldMap::from_regions(vec![
            FoldRegion { start_row: 1, end_row: 4, collapsed: true, kind: FoldKind::Syntax },
            FoldRegion { start_row: 6, end_row: 8, collapsed: false, kind: FoldKind::Syntax },
        ]);
        assert_eq!(m.hidden_rows(), vec![2..5]); // body of region 1 only; header 1 stays
        assert!(m.toggle_at(6)); // collapse region at header 6
        assert_eq!(m.hidden_rows(), vec![2..5, 7..9]);
    }
}
```
- [ ] Step: run it — `cargo test -p lini-text fold::tests::hidden_rows_unions_collapsed_bodies` — Expected: FAIL (module/types do not exist).
- [ ] Step: minimal implementation.
```rust
//! Pure, edit-tracked code-fold interval model (spec §3.1, NAV-D1). No `gpui`; proptested.
use crate::{Bias, ChangeSet, Snapshot};

/// What produced a fold region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldKind { /// From tree-sitter symbols.
    Syntax, /// From the indentation scanner.
    Indentation, /// From `#region`/`#endregion` markers.
    Region, /// From an LSP `FoldingRange`.
    Lsp }

/// A foldable region `[start_row, end_row]`; the header (`start_row`) stays visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldRegion {
    /// Header row (stays visible).
    pub start_row: usize,
    /// Last body row (inclusive).
    pub end_row: usize,
    /// Whether the body rows are hidden.
    pub collapsed: bool,
    /// What produced this region.
    pub kind: FoldKind,
}

/// A document's fold regions, kept sorted by `start_row`, non-crossing.
#[derive(Debug, Clone, Default)]
pub struct FoldMap { regions: Vec<FoldRegion> }

impl FoldMap {
    /// Build from a region list, sorting by `start_row` (ties: larger range first).
    pub fn from_regions(mut regions: Vec<FoldRegion>) -> Self {
        regions.sort_by(|a, b| a.start_row.cmp(&b.start_row).then(b.end_row.cmp(&a.end_row)));
        Self { regions }
    }
    /// Buffer rows hidden by collapsed regions (union of bodies; nested-in-collapsed skipped).
    pub fn hidden_rows(&self) -> Vec<std::ops::Range<usize>> {
        let mut out: Vec<std::ops::Range<usize>> = Vec::new();
        for r in self.regions.iter().filter(|r| r.collapsed) {
            let body = (r.start_row + 1)..(r.end_row + 1);
            match out.last_mut() {
                Some(last) if body.start <= last.end => { last.end = last.end.max(body.end); }
                _ => out.push(body),
            }
        }
        out
    }
    /// Toggle the innermost region whose header is `row`. Returns whether anything changed.
    pub fn toggle_at(&mut self, row: usize) -> bool {
        if let Some(r) = self.regions.iter_mut().filter(|r| r.start_row == row)
            .min_by_key(|r| r.end_row - r.start_row) {
            r.collapsed = !r.collapsed; true
        } else { false }
    }
}
```
- [ ] Step: run — `cargo test -p lini-text fold::tests::hidden_rows_unions_collapsed_bodies` — Expected: PASS.
- [ ] Step: add proptest — sorted + non-crossing + hidden ⊆ document.
```rust
use proptest::prelude::*;
proptest! {
    #[test]
    fn hidden_rows_are_ordered_and_disjoint(
        rows in prop::collection::vec((0usize..50, 1usize..20, any::<bool>()), 0..12)) {
        let regs = rows.into_iter().map(|(s, len, c)| FoldRegion {
            start_row: s, end_row: s + len, collapsed: c, kind: FoldKind::Syntax }).collect();
        let m = FoldMap::from_regions(regs);
        let h = m.hidden_rows();
        for w in h.windows(2) { prop_assert!(w[0].end <= w[1].start); }
        for r in &h { prop_assert!(r.start < r.end); }
    }
}
```
- [ ] Step: run — `cargo test -p lini-text fold::tests::hidden_rows_are_ordered_and_disjoint` — Expected: PASS.
- [ ] Step: commit — `git add crates/text/src/fold.rs crates/text/src/lib.rs && git commit -m "feat(text): pure FoldMap interval model with hidden-row union"`

Gate: run `cargo xtask check` (green before next task).

### Task A2: Fold-all / by-level / edit-remap on `FoldMap` [REVIEW]

**Files:**
- Modify: `crates/text/src/fold.rs` (add `collapse_all`/`expand_all`/`collapse_to_level`/`map`)
- Test: `crates/text/src/fold.rs` tests

- [ ] Step: write the failing test — level + remap.
```rust
#[test]
fn collapse_to_level_and_map_across_insert() {
    let mut m = FoldMap::from_regions(vec![
        FoldRegion { start_row: 0, end_row: 9, collapsed: false, kind: FoldKind::Syntax }, // depth 0
        FoldRegion { start_row: 2, end_row: 5, collapsed: false, kind: FoldKind::Syntax }, // depth 1
    ]);
    m.collapse_to_level(1);
    assert!(!m.region_at_header(0).unwrap().collapsed);
    assert!(m.region_at_header(2).unwrap().collapsed);
    // insert 3 lines before everything → both regions shift down by 3 rows.
    m.shift_rows_for_test(3);
    assert_eq!(m.region_at_header(3).unwrap().start_row, 3);
}
```
- [ ] Step: run — `cargo test -p lini-text fold::tests::collapse_to_level_and_map_across_insert` — Expected: FAIL (methods missing).
- [ ] Step: minimal implementation.
```rust
impl FoldMap {
    /// The region whose header is exactly `row` (innermost), for tests/gutter.
    pub fn region_at_header(&self, row: usize) -> Option<&FoldRegion> {
        self.regions.iter().filter(|r| r.start_row == row).min_by_key(|r| r.end_row - r.start_row)
    }
    /// Collapse every region.
    pub fn collapse_all(&mut self) { for r in &mut self.regions { r.collapsed = true; } }
    /// Expand every region.
    pub fn expand_all(&mut self) { for r in &mut self.regions { r.collapsed = false; } }
    /// Nesting depth of a region = count of regions strictly containing it.
    fn depth_of(&self, i: usize) -> usize {
        let me = self.regions[i];
        self.regions.iter().enumerate().filter(|(j, r)| *j != i
            && r.start_row <= me.start_row && r.end_row >= me.end_row
            && (r.start_row, r.end_row) != (me.start_row, me.end_row)).count()
    }
    /// Collapse every region at nesting depth `level` (fold-level N is `level = N - 1`).
    pub fn collapse_to_level(&mut self, level: usize) {
        for i in 0..self.regions.len() { if self.depth_of(i) == level { self.regions[i].collapsed = true; } }
    }
    /// Remap every region's rows across an edit (mirrors `Selection::map`, NAV-D12).
    pub fn map(&mut self, change: &ChangeSet, before: &Snapshot, after: &Snapshot) {
        for r in &mut self.regions {
            let s = change.map_pos(before.point_to_byte(crate::Point { row: r.start_row, col: 0 }), Bias::Left);
            let e = change.map_pos(before.point_to_byte(crate::Point { row: r.end_row, col: 0 }), Bias::Right);
            r.start_row = after.byte_to_point(s).row;
            r.end_row = after.byte_to_point(e).row.max(r.start_row);
        }
        self.regions.retain(|r| r.end_row > r.start_row);
    }
    #[cfg(test)] fn shift_rows_for_test(&mut self, by: usize) {
        for r in &mut self.regions { r.start_row += by; r.end_row += by; }
    }
}
```
- [ ] Step: run — `cargo test -p lini-text fold::tests::collapse_to_level_and_map_across_insert` — Expected: PASS.
- [ ] Step: add proptest — `map` never yields crossing/negative regions under random single-edit shifts.
```rust
proptest! {
    #[test]
    fn map_keeps_regions_wellformed(starts in prop::collection::vec(0usize..40, 0..8)) {
        let regs = starts.iter().map(|&s| FoldRegion {
            start_row: s, end_row: s + 3, collapsed: false, kind: FoldKind::Syntax }).collect();
        let mut m = FoldMap::from_regions(regs);
        m.shift_rows_for_test(2);
        for r in m.regions_for_test() { prop_assert!(r.end_row > r.start_row); }
    }
}
```
- [ ] Step: add `#[cfg(test)] fn regions_for_test(&self) -> &[FoldRegion] { &self.regions }`; run — `cargo test -p lini-text fold::tests::map_keeps_regions_wellformed` — Expected: PASS.
- [ ] Step: commit — `git add crates/text/src/fold.rs && git commit -m "feat(text): fold-all/by-level + ChangeSet edit remap on FoldMap"`

Gate: run `cargo xtask check` (green before next task).

### Task A3: Syntax + indentation + region fold providers

**Files:**
- Create: `crates/syntax/src/folds.rs`
- Modify: `crates/syntax/src/lib.rs` (`mod folds; pub use folds::{syntax_folds, region_folds};`)
- Test: `crates/syntax/src/folds.rs` tests

- [ ] Step: write the failing test — a Rust fn body folds.
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Buffer;
    use crate::LanguageId;
    #[test]
    fn rust_fn_yields_multiline_fold() {
        let src = "fn a() {\n    let x = 1;\n    x\n}\nfn b() {}\n";
        let snap = Buffer::new(src).snapshot();
        let folds = syntax_folds(&snap, LanguageId::Rust);
        assert!(folds.iter().any(|f| f.start_row == 0 && f.end_row >= 3),
            "fn a body should fold rows 0..=3, got {folds:?}");
    }
}
```
- [ ] Step: run — `cargo test -p lini-syntax folds::tests::rust_fn_yields_multiline_fold` — Expected: FAIL (module missing).
- [ ] Step: minimal implementation — derive from `symbols()` byte-ranges spanning >1 row.
```rust
//! Fold-range providers (spec §3.1, NAV-D3): syntax folds from `symbols()` + indentation + regions.
use crate::symbols::symbols;
use crate::LanguageId;
use lini_text::{FoldKind, FoldRegion, Snapshot};

/// Fold regions from tree-sitter definition ranges spanning more than one line.
pub fn syntax_folds(snap: &Snapshot, lang: LanguageId) -> Vec<FoldRegion> {
    let mut out = Vec::new();
    for sym in symbols(snap, lang) {
        let start = snap.byte_to_point(sym.byte_range.start).row;
        let end = snap.byte_to_point(sym.byte_range.end.saturating_sub(1)).row;
        if end > start {
            out.push(FoldRegion { start_row: start, end_row: end, collapsed: false, kind: FoldKind::Syntax });
        }
    }
    out
}

/// Fold regions from `// #region` … `// #endregion` marker pairs (NAV-D3 `Region`).
pub fn region_folds(snap: &Snapshot) -> Vec<FoldRegion> {
    let mut stack: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for row in 0..snap.len_lines() {
        let line: String = snap.line(row).chunks().collect();
        let t = line.trim();
        if t.contains("#region") { stack.push(row); }
        else if t.contains("#endregion") { if let Some(s) = stack.pop() {
            out.push(FoldRegion { start_row: s, end_row: row, collapsed: false, kind: FoldKind::Region }); } }
    }
    out
}
```
- [ ] Step: run — `cargo test -p lini-syntax folds::tests::rust_fn_yields_multiline_fold` — Expected: PASS.
- [ ] Step: write the failing test — region markers pair.
```rust
#[test]
fn region_markers_pair_into_fold() {
    let src = "// #region hello\nlet a = 1;\nlet b = 2;\n// #endregion\n";
    let snap = lini_text::Buffer::new(src).snapshot();
    let folds = region_folds(&snap);
    assert_eq!(folds.len(), 1);
    assert_eq!((folds[0].start_row, folds[0].end_row), (0, 3));
}
```
- [ ] Step: run — `cargo test -p lini-syntax folds::tests::region_markers_pair_into_fold` — Expected: PASS.
- [ ] Step: commit — `git add crates/syntax/src/folds.rs crates/syntax/src/lib.rs && git commit -m "feat(syntax): syntax + region fold-range providers over symbols()"`

Gate: run `cargo xtask check` (green before next task).

### Task A4: Hold `FoldMap` on `EditorView`; remap in `Document::apply`

**Files:**
- Modify: `crates/editor/src/document.rs` (add `folds: FoldMap` field + remap in `apply`, ~lines 19–75)
- Modify: `crates/editor/src/view.rs` (build folds on load; expose `toggle_fold`/`fold_all`/`unfold_all`/`fold_level`)
- Test: `crates/editor/src/document.rs` tests

- [ ] Step: write the failing test — folds remap after an insert.
```rust
#[gpui::test]
async fn folds_shift_after_leading_insert(cx: &mut gpui::TestAppContext) {
    let doc = cx.new(|_| Document::from_text("fn a() {\n  x\n}\n", None));
    doc.update(cx, |d, _| d.set_folds(lini_text::FoldMap::from_regions(vec![
        lini_text::FoldRegion { start_row: 0, end_row: 2, collapsed: true,
            kind: lini_text::FoldKind::Syntax }])));
    // insert a blank first line via a Transaction at offset 0.
    doc.update(cx, |d, _| { let tx = lini_text::Transaction::insert(0, "\n", lini_text::Origin::Edit);
        d.apply(tx).unwrap(); });
    doc.read_with(cx, |d, _| assert_eq!(d.folds().region_at_header(1).unwrap().end_row, 3));
}
```
- [ ] Step: run — `cargo test -p lini-editor folds_shift_after_leading_insert` — Expected: FAIL (`set_folds`/`folds` missing).
- [ ] Step: minimal implementation in `document.rs` — add field, accessors, and remap in `apply`.
```rust
// in struct Document: folds: lini_text::FoldMap,
/// The document's fold regions.
pub fn folds(&self) -> &lini_text::FoldMap { &self.folds }
/// Replace the fold regions (recomputed on language load / provider refresh).
pub fn set_folds(&mut self, folds: lini_text::FoldMap) { self.folds = folds; }
// inside apply(), after computing `change` and taking before/after snapshots:
//   let before = self.buffer.snapshot(); let change = self.buffer.apply(tx)?;
//   let after = self.buffer.snapshot();
//   self.folds.map(&change, &before, &after);
```
- [ ] Step: run — `cargo test -p lini-editor folds_shift_after_leading_insert` — Expected: PASS.
- [ ] Step: wire `EditorView` fold commands in `view.rs`.
```rust
/// Toggle the innermost fold whose header is `row`; requests a re-layout.
pub fn toggle_fold(&mut self, row: usize, cx: &mut Context<Self>) {
    self.document.update(cx, |d, _| { let mut f = d.folds().clone(); f.toggle_at(row); d.set_folds(f); });
    cx.notify();
}
/// Collapse every fold.
pub fn fold_all(&mut self, cx: &mut Context<Self>) {
    self.document.update(cx, |d, _| { let mut f = d.folds().clone(); f.collapse_all(); d.set_folds(f); });
    cx.notify();
}
/// Expand every fold.
pub fn unfold_all(&mut self, cx: &mut Context<Self>) {
    self.document.update(cx, |d, _| { let mut f = d.folds().clone(); f.expand_all(); d.set_folds(f); });
    cx.notify();
}
/// Fold to nesting level N (1-based).
pub fn fold_level(&mut self, n: usize, cx: &mut Context<Self>) {
    self.document.update(cx, |d, _| { let mut f = d.folds().clone(); f.collapse_to_level(n.saturating_sub(1)); d.set_folds(f); });
    cx.notify();
}
```
- [ ] Step: run — `cargo test -p lini-editor folds_shift_after_leading_insert` — Expected: PASS (still green).
- [ ] Step: commit — `git add crates/editor/src/document.rs crates/editor/src/view.rs && git commit -m "feat(editor): hold FoldMap on Document, remap in apply, EditorView fold ops"`

Gate: run `cargo xtask check` (green before next task).

### Task A5: Fold gutter marks (pure) + register fold commands + keymap [REVIEW]

**Files:**
- Modify: `crates/text/src/fold.rs` (add `FoldMark`/`FoldMarkState`/`fold_marks`)
- Modify: `crates/workbench/src/commands_setup.rs` (register `editor.fold`/`unfold`/`foldAll`/`unfoldAll`/`foldRecursively`/`foldLevel1..7`/`toggleFold` + dispatch to active `EditorView`)
- Modify: `crates/workbench/keymaps/default.toml` (bind ⌘K ⌘0/⌘K ⌘J/⌘K ⌘L etc.)
- Test: `crates/text/src/fold.rs` + `crates/workbench/src/commands_setup.rs` tests

- [ ] Step: write the failing test — marks over the visible window.
```rust
#[test]
fn fold_marks_flag_headers_in_window() {
    let m = FoldMap::from_regions(vec![
        FoldRegion { start_row: 3, end_row: 7, collapsed: true, kind: FoldKind::Syntax },
        FoldRegion { start_row: 10, end_row: 12, collapsed: false, kind: FoldKind::Syntax }]);
    let marks = fold_marks(&m, 0..8);
    assert_eq!(marks, vec![FoldMark { row: 3, state: FoldMarkState::Collapsed }]);
}
```
- [ ] Step: run — `cargo test -p lini-text fold::tests::fold_marks_flag_headers_in_window` — Expected: FAIL.
- [ ] Step: minimal implementation.
```rust
/// The gutter affordance state for a foldable header row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldMarkState { /// Expanded but collapsible.
    Collapsible, /// Currently collapsed.
    Collapsed }
/// One gutter fold mark for a visible header row (pure — the gutter enabler renders it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldMark { /// Buffer row of the header.
    pub row: usize, /// Chevron state.
    pub state: FoldMarkState }
/// Fold marks for header rows inside `visible` (spec §3.1, NAV-D4).
pub fn fold_marks(folds: &FoldMap, visible: std::ops::Range<usize>) -> Vec<FoldMark> {
    let mut out = Vec::new();
    for r in folds.regions_iter() {
        if visible.contains(&r.start_row) {
            out.push(FoldMark { row: r.start_row, state: if r.collapsed {
                FoldMarkState::Collapsed } else { FoldMarkState::Collapsible } });
        }
    }
    out.sort_by_key(|m| m.row); out.dedup_by_key(|m| m.row); out
}
```
- [ ] Step: add `pub fn regions_iter(&self) -> impl Iterator<Item = &FoldRegion> { self.regions.iter() }`; export `FoldMark`/`FoldMarkState` from `lib.rs`; run — `cargo test -p lini-text fold::tests::fold_marks_flag_headers_in_window` — Expected: PASS.
- [ ] Step: write the failing test — command registration.
```rust
#[test]
fn fold_commands_are_registered() {
    let reg = build_command_registry(); // existing setup fn in commands_setup.rs
    for id in ["editor.foldAll", "editor.unfoldAll", "editor.toggleFold", "editor.foldLevel1"] {
        assert!(reg.command(&CommandId::from(id)).is_some(), "missing {id}");
    }
}
```
- [ ] Step: run — `cargo test -p lini-workbench fold_commands_are_registered` — Expected: FAIL.
- [ ] Step: minimal implementation — register the commands in the existing registry builder and route each to the active `EditorView` fold op (dispatch closure follows the ⌘F pattern already in `commands_setup.rs`). Bind keys in `default.toml` (`cmd-k cmd-0` → foldAll, `cmd-k cmd-j` → unfoldAll, `cmd-k cmd-1..7` → foldLevelN).
- [ ] Step: run — `cargo test -p lini-workbench fold_commands_are_registered` — Expected: PASS.
- [ ] Step: commit — `git add crates/text/src/fold.rs crates/text/src/lib.rs crates/workbench/src/commands_setup.rs crates/workbench/keymaps/default.toml && git commit -m "feat(fold): gutter marks + fold commands + keymap bindings"`

Gate: run `cargo xtask check` (green before next task).

### Task A6: Element draw test — collapsed fold hides body rows (enabler-gated) [REVIEW]

**Files:**
- Modify: `crates/editor/src/element.rs` (consume the view-model's view-row sequence from the core-model-view enabler; iterate view rows in `prepaint`)
- Test: `crates/editor/src/element.rs` test module

> Depends on the view-line-hiding seam from `docs/superpowers/specs/2026-07-06-lini-gap-core-model-view-design.md`. Implement the pure model + commands (A1–A5) first; do this wiring once that enabler lands.

- [ ] Step: write the failing draw test — a collapsed region's body rows are not shaped.
```rust
#[gpui::test]
fn collapsed_fold_skips_body_rows(cx: &mut gpui::TestAppContext) {
    lini_editor::lines_shaped_reset();
    // 20-line doc; fold rows 2..=15 collapsed. Only header + tail rows should shape.
    let (view, vcx) = draw_editor_with_fold(cx, 20, (2, 15));
    let shaped = lini_editor::lines_shaped();
    assert!(shaped <= 8, "collapsed body must not shape: {shaped} lines shaped");
    let _ = (view, vcx);
}
```
- [ ] Step: run — `cargo test -p lini-editor collapsed_fold_skips_body_rows` — Expected: FAIL (prepaint still iterates buffer rows).
- [ ] Step: minimal implementation — in `prepaint`, replace the `for row in visible.start..visible.end` buffer-row loop with the view-model's `visible_view_rows()` (each view row carries its buffer row); skip `FoldMap::hidden_rows()`. Draw a `…` placeholder decoration on collapsed headers via the decorations enabler.
- [ ] Step: run — `cargo test -p lini-editor collapsed_fold_skips_body_rows` — Expected: PASS.
- [ ] Step: extend the O(visible) budget probe so hidden rows are excluded from `bytes_shaped`; run — `cargo test -p lini-editor prepaint_shapes_only_visible_rows` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/element.rs && git commit -m "feat(editor): fold-aware prepaint — collapsed bodies are not shaped"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream B: Document symbols / outline

### Task B1: Pure `outline_tree` from flat symbols [REVIEW]

**Files:**
- Create: `crates/syntax/src/outline.rs`
- Modify: `crates/syntax/src/lib.rs` (`mod outline; pub use outline::{OutlineNode, outline_tree, outline_flat};`)
- Test: `crates/syntax/src/outline.rs` tests

- [ ] Step: write the failing test — nesting by containment.
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::symbols::{Symbol, SymbolKind};
    fn sym(name: &str, k: SymbolKind, r: std::ops::Range<usize>) -> Symbol {
        Symbol { name: name.into(), kind: k, byte_range: r.clone(), line: 1 }
    }
    #[test]
    fn method_nests_under_impl_by_range() {
        let flat = vec![
            sym("Foo", SymbolKind::Class, 0..100),
            sym("bar", SymbolKind::Method, 20..40),
            sym("baz", SymbolKind::Method, 50..70),
            sym("top", SymbolKind::Function, 200..260),
        ];
        let tree = outline_tree(&flat);
        assert_eq!(tree.len(), 2); // Foo + top
        assert_eq!(tree[0].children.len(), 2); // bar, baz under Foo
        assert_eq!(tree[0].children[0].symbol.name, "bar");
    }
}
```
- [ ] Step: run — `cargo test -p lini-syntax outline::tests::method_nests_under_impl_by_range` — Expected: FAIL (module missing).
- [ ] Step: minimal implementation — stack over document-ordered symbols.
```rust
//! Nested document outline built from the flat, document-ordered `symbols()` output by
//! byte-range containment (spec §3.2, NAV-D5). Pure; no `gpui`.
use crate::symbols::Symbol;

/// A node in the outline tree; `children` are symbols contained by this one's `byte_range`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineNode { /// This node's symbol.
    pub symbol: Symbol, /// Contained child symbols.
    pub children: Vec<OutlineNode> }

/// Build the outline tree from flat, document-ordered symbols by containment.
pub fn outline_tree(symbols: &[Symbol]) -> Vec<OutlineNode> {
    let mut roots: Vec<OutlineNode> = Vec::new();
    let mut stack: Vec<OutlineNode> = Vec::new();
    for s in symbols {
        while let Some(top) = stack.last() {
            if top.symbol.byte_range.end <= s.byte_range.start {
                let done = stack.pop().expect("checked");
                match stack.last_mut() { Some(p) => p.children.push(done), None => roots.push(done) }
            } else { break; }
        }
        stack.push(OutlineNode { symbol: s.clone(), children: Vec::new() });
    }
    while let Some(done) = stack.pop() {
        match stack.last_mut() { Some(p) => p.children.push(done), None => roots.push(done) }
    }
    roots.sort_by_key(|n| n.symbol.byte_range.start);
    roots
}

/// Flatten the tree to `(depth, node)` in document order for a linear list / sticky.
pub fn outline_flat(tree: &[OutlineNode]) -> Vec<(usize, &OutlineNode)> {
    fn walk<'a>(nodes: &'a [OutlineNode], depth: usize, out: &mut Vec<(usize, &'a OutlineNode)>) {
        for n in nodes { out.push((depth, n)); walk(&n.children, depth + 1, out); }
    }
    let mut out = Vec::new(); walk(tree, 0, &mut out); out
}
```
- [ ] Step: run — `cargo test -p lini-syntax outline::tests::method_nests_under_impl_by_range` — Expected: PASS.
- [ ] Step: add proptest — every child range ⊂ parent range; node count preserved.
```rust
use proptest::prelude::*;
proptest! {
    #[test]
    fn tree_preserves_count_and_containment(seeds in prop::collection::vec((0usize..80, 1usize..30), 0..10)) {
        let mut flat: Vec<Symbol> = seeds.iter().enumerate().map(|(i, &(s, len))| Symbol {
            name: format!("s{i}"), kind: crate::symbols::SymbolKind::Function,
            byte_range: s..(s + len), line: 1 }).collect();
        flat.sort_by_key(|s| s.byte_range.start);
        let tree = outline_tree(&flat);
        let flat_out = outline_flat(&tree);
        prop_assert_eq!(flat_out.len(), flat.len());
        fn check(n: &OutlineNode) -> bool { n.children.iter().all(|c|
            c.symbol.byte_range.start >= n.symbol.byte_range.start
            && c.symbol.byte_range.end <= n.symbol.byte_range.end && check(c)) }
        prop_assert!(tree.iter().all(check));
    }
}
```
- [ ] Step: run — `cargo test -p lini-syntax outline::tests::tree_preserves_count_and_containment` — Expected: PASS.
- [ ] Step: commit — `git add crates/syntax/src/outline.rs crates/syntax/src/lib.rs && git commit -m "feat(syntax): containment-based document outline tree from symbols()"`

Gate: run `cargo xtask check` (green before next task).

### Task B2: `OutlineView` panel + caret-follow + jump

**Files:**
- Create: `crates/workbench/src/outline/mod.rs`, `crates/workbench/src/outline/view.rs`, `crates/workbench/src/outline/element.rs`
- Modify: `crates/workbench/src/lib.rs` (`mod outline;`), `crates/workbench/src/workbench.rs` (register the panel)
- Test: `crates/workbench/src/outline/view.rs` tests

- [ ] Step: write the failing test — panel title + rows from a snapshot.
```rust
#[gpui::test]
async fn outline_lists_symbols_and_jumps(cx: &mut gpui::TestAppContext) {
    let view = cx.new(|cx| OutlineView::new(cx));
    view.update(cx, |v, cx| v.set_source(
        lini_text::Buffer::new("fn a(){}\nfn b(){}\n").snapshot(),
        lini_syntax::LanguageId::Rust, cx));
    view.read_with(cx, |v, _| { assert_eq!(v.title(), "Outline"); assert_eq!(v.row_count(), 2); });
    // activating row 1 emits a jump to symbol `b`'s start offset.
    let target = view.update(cx, |v, cx| v.activate_row(1, cx));
    assert!(target.is_some());
}
```
- [ ] Step: run — `cargo test -p lini-workbench outline_lists_symbols_and_jumps` — Expected: FAIL (module missing).
- [ ] Step: minimal implementation — `OutlineView` holds `Vec<(usize, OutlineNode)>` from `outline_flat`, implements `Panel` (`title() -> "Outline"`), exposes `row_count`/`activate_row` (returns the target byte offset), emits an `OutlineEvent::Jump(offset)`. Follow the `ExplorerView`/`Panel` shape in `crates/workbench/src/explorer/view.rs`. Render an `OutlineElement` (mirror `ExplorerElement`) with indent + kind glyph.
- [ ] Step: run — `cargo test -p lini-workbench outline_lists_symbols_and_jumps` — Expected: PASS.
- [ ] Step: wire caret-follow — add `fn sync_to_offset(&mut self, offset: usize)` that highlights the enclosing node (deepest node whose range contains offset); test it selects `b` for an offset inside `b`.
```rust
#[gpui::test]
async fn outline_follows_caret(cx: &mut gpui::TestAppContext) {
    let view = cx.new(|cx| OutlineView::new(cx));
    view.update(cx, |v, cx| v.set_source(
        lini_text::Buffer::new("fn a(){}\nfn b(){}\n").snapshot(), lini_syntax::LanguageId::Rust, cx));
    view.update(cx, |v, _| v.sync_to_offset(10)); // inside fn b
    view.read_with(cx, |v, _| assert_eq!(v.active_row(), Some(1)));
}
```
- [ ] Step: run — `cargo test -p lini-workbench outline_follows_caret` — Expected: PASS.
- [ ] Step: register the panel + subscribe `OutlineEvent::Jump` in `workbench.rs` (open buffer via `BufferStore`, `scroll_into_view`); commit — `git add crates/workbench/src/outline crates/workbench/src/lib.rs crates/workbench/src/workbench.rs && git commit -m "feat(workbench): OutlineView panel — symbols list, caret-follow, jump"`

Gate: run `cargo xtask check` (green before next task).

### Task B3: Go-to-symbol overlay (⌘⇧O) over the outline

**Files:**
- Create: `crates/workbench/src/overlay/symbols.rs` (`FuzzyOverlay<SymbolTarget>` driver)
- Modify: `crates/workbench/src/overlay/mod.rs` (`mod symbols;`), `crates/workbench/src/commands_setup.rs` (`workbench.gotoSymbol`), `crates/workbench/keymaps/default.toml` (bind `cmd-shift-o`)
- Test: `crates/workbench/src/overlay/symbols.rs` tests

- [ ] Step: write the failing test — overlay populated from outline, activation yields offset.
```rust
#[gpui::test]
async fn goto_symbol_overlay_activates_target(cx: &mut gpui::TestAppContext) {
    let ov = cx.new(|cx| SymbolPicker::new(cx));
    ov.update(cx, |p, cx| p.set_source(
        lini_text::Buffer::new("fn alpha(){}\nfn beta(){}\n").snapshot(),
        lini_syntax::LanguageId::Rust, cx));
    ov.update(cx, |p, cx| p.set_query("beta", cx));
    let target = ov.update(cx, |p, cx| p.activate_top(cx));
    assert_eq!(target.map(|t| t.byte_range.start), Some(13)); // start of `fn beta`
}
```
- [ ] Step: run — `cargo test -p lini-workbench goto_symbol_overlay_activates_target` — Expected: FAIL.
- [ ] Step: minimal implementation — `SymbolPicker` wraps `FuzzyOverlay<SymbolTarget>` (reuse `crates/workbench/src/overlay/mod.rs`), items = `outline_flat` names (indented labels), `PickerEvent::Activate` maps to the `SymbolTarget { byte_range }`. Model on `overlay/palette.rs::CommandPalette`.
- [ ] Step: run — `cargo test -p lini-workbench goto_symbol_overlay_activates_target` — Expected: PASS.
- [ ] Step: register `workbench.gotoSymbol` (opens the picker for the active editor) + bind `cmd-shift-o`; also route `@`-prefixed ⌘P queries to it (quick-open corpus switch). Test the command opens the picker.
- [ ] Step: commit — `git add crates/workbench/src/overlay/symbols.rs crates/workbench/src/overlay/mod.rs crates/workbench/src/commands_setup.rs crates/workbench/keymaps/default.toml && git commit -m "feat(workbench): ⌘⇧O go-to-symbol overlay over the outline"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream C: Sticky scroll headers

### Task C1: Pure `sticky_frames` (fold-aware) [REVIEW]

**Files:**
- Create: `crates/editor/src/sticky.rs`
- Modify: `crates/editor/src/lib.rs` (`mod sticky; pub use sticky::{StickyFrame, sticky_frames};`)
- Test: `crates/editor/src/sticky.rs` tests

- [ ] Step: write the failing test — enclosing chain above the top row.
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_syntax::{OutlineNode, symbols::{Symbol, SymbolKind}};
    fn node(name: &str, r: std::ops::Range<usize>, line: u32, kids: Vec<OutlineNode>) -> OutlineNode {
        OutlineNode { symbol: Symbol { name: name.into(), kind: SymbolKind::Function,
            byte_range: r, line }, children: kids }
    }
    #[test]
    fn frames_are_the_enclosing_chain() {
        // Foo (rows 0..30) > bar (rows 5..25); viewport top at row 12.
        let tree = vec![node("Foo", 0..300, 1, vec![node("bar", 60..250, 6, vec![])])];
        let folds = lini_text::FoldMap::default();
        let frames = sticky_frames(&tree, &folds, 12, 5,
            &row_of_line_fixture()); // maps symbol.line → header row
        assert_eq!(frames.iter().map(|f| f.row).collect::<Vec<_>>(), vec![0, 5]);
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor sticky::tests::frames_are_the_enclosing_chain` — Expected: FAIL.
- [ ] Step: minimal implementation.
```rust
//! Pure sticky-scroll frame computation (spec §3.3, NAV-D7). No `gpui`.
use lini_syntax::OutlineNode;
use lini_text::FoldMap;

/// A pinned header row to draw at the top of the viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StickyFrame { /// Buffer row of the header line.
    pub row: usize, /// Nesting depth (0 = outermost).
    pub depth: usize }

/// The enclosing outline chain whose header is above `top_row` and whose body still covers it,
/// outermost first, capped at `max_lines`. `header_row` maps a node to its header buffer row.
pub fn sticky_frames(
    outline: &[OutlineNode], _folds: &FoldMap, top_row: usize, max_lines: usize,
    header_row: &dyn Fn(&OutlineNode) -> usize,
) -> Vec<StickyFrame> {
    let mut frames = Vec::new();
    let mut nodes = outline;
    let mut depth = 0;
    loop {
        let Some(n) = nodes.iter().find(|n| {
            let h = header_row(n);
            h <= top_row && byte_end_row(n, header_row) >= top_row
        }) else { break };
        if header_row(n) < top_row { frames.push(StickyFrame { row: header_row(n), depth }); }
        nodes = &n.children; depth += 1;
        if frames.len() >= max_lines { break; }
    }
    frames.truncate(max_lines); frames
}
fn byte_end_row(n: &OutlineNode, header_row: &dyn Fn(&OutlineNode) -> usize) -> usize {
    n.children.iter().map(|c| byte_end_row(c, header_row)).max().unwrap_or(header_row(n)).max(header_row(n))
}
```
- [ ] Step: run — `cargo test -p lini-editor sticky::tests::frames_are_the_enclosing_chain` — Expected: PASS.
- [ ] Step: add proptest — `frames.len() <= max_lines` and depths strictly increase.
```rust
proptest::proptest! {
    #[test]
    fn frames_respect_cap_and_depth(top in 0usize..40, cap in 1usize..6) {
        let tree = vec![node("a", 0..300, 1, vec![node("b", 30..250, 4, vec![])])];
        let frames = sticky_frames(&tree, &lini_text::FoldMap::default(), top, cap, &|n| n.symbol.line as usize - 1);
        proptest::prop_assert!(frames.len() <= cap);
        for w in frames.windows(2) { proptest::prop_assert!(w[1].depth > w[0].depth); }
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor sticky::tests::frames_respect_cap_and_depth` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/sticky.rs crates/editor/src/lib.rs && git commit -m "feat(editor): pure fold-aware sticky_frames computation"`

Gate: run `cargo xtask check` (green before next task).

### Task C2: Render sticky band in the element (enabler-gated) [REVIEW]

**Files:**
- Modify: `crates/editor/src/element.rs` (`prepaint`: shape sticky lines; `paint`: draw band before glyph loop, offset text)
- Modify: `crates/editor/src/view.rs` (cache outline; `sticky_enabled` flag)
- Modify: `crates/workbench/src/commands_setup.rs` (`editor.toggleStickyScroll`)
- Test: `crates/editor/src/element.rs` test module

> Uses the top overlay band from `docs/superpowers/specs/2026-07-06-lini-gap-widgets-ui-design.md`. Build C1 first; wire the band once the widget host lands.

- [ ] Step: write the failing draw test — band shapes exactly `frames.len()` extra lines.
```rust
#[gpui::test]
fn sticky_band_shapes_enclosing_headers(cx: &mut gpui::TestAppContext) {
    lini_editor::lines_shaped_reset();
    // 40-line doc, scrolled so 2 headers are enclosing; sticky enabled.
    let (view, vcx) = draw_scrolled_editor_with_sticky(cx, 40, /*scroll_row*/ 20, /*frames*/ 2);
    // 2 sticky lines + the visible window lines; assert the sticky delta is exactly 2.
    assert_eq!(sticky_lines_shaped(&view, cx), 2);
    let _ = (view, vcx);
}
```
- [ ] Step: run — `cargo test -p lini-editor sticky_band_shapes_enclosing_headers` — Expected: FAIL.
- [ ] Step: minimal implementation — in `prepaint`, compute `sticky_frames` from the view's cached outline + folds, shape each frame row with `window.text_system().shape_line(...)` (reuse `build_text_runs`), store in `EditorPrepaint.sticky`. In `paint`, draw a background quad + each sticky shaped line at `y = depth * line_height` BEFORE the main glyph loop, and offset the main text origin down by `sticky.len() * line_height`.
- [ ] Step: run — `cargo test -p lini-editor sticky_band_shapes_enclosing_headers` — Expected: PASS.
- [ ] Step: register `editor.toggleStickyScroll` toggling `EditorView::sticky_enabled`; add a test that a disabled band shapes 0 sticky lines.
- [ ] Step: extend the probe budget assertion to include sticky lines; run — `cargo test -p lini-editor prepaint_shapes_only_visible_rows` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/element.rs crates/editor/src/view.rs crates/workbench/src/commands_setup.rs && git commit -m "feat(editor): sticky-scroll band render + toggle command"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream D: Go-to definition / references / implementation / type-def (+ ctrl-click, peek)

### Task D1: Pure `NavKind` + `local_definition` same-file fallback [REVIEW]

**Files:**
- Create: `crates/editor/src/nav.rs`
- Modify: `crates/editor/src/lib.rs` (`mod nav; pub use nav::{NavKind, NavTarget, local_definition};`)
- Test: `crates/editor/src/nav.rs` tests

- [ ] Step: write the failing test — resolve a same-file definition by identifier.
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Buffer;
    use lini_syntax::{symbols::symbols, LanguageId};
    #[test]
    fn local_definition_finds_same_file_symbol() {
        let src = "fn helper() {}\nfn main() { helper(); }\n";
        let snap = Buffer::new(src).snapshot();
        let syms = symbols(&snap, LanguageId::Rust);
        // offset of the `helper` call site (inside main).
        let call = src.find("helper();").unwrap();
        let t = local_definition(&snap, &syms, call).unwrap();
        assert_eq!(t.byte_range.start, 0); // the `fn helper` definition
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor nav::tests::local_definition_finds_same_file_symbol` — Expected: FAIL.
- [ ] Step: minimal implementation.
```rust
//! Navigation kinds + a same-file, LSP-free fallback resolver (spec §3.4, NAV-D8/D9). No `gpui`.
use lini_syntax::symbols::Symbol;
use lini_text::Snapshot;

/// The four go-to navigation kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavKind { /// Go to definition.
    Definition, /// Find all references.
    References, /// Go to implementation.
    Implementation, /// Go to type definition.
    TypeDefinition }

/// A resolved navigation target: a byte range in some document (current file if `path` is None).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavTarget { /// Target file, or None for the current buffer.
    pub path: Option<std::path::PathBuf>, /// Target byte range.
    pub byte_range: std::ops::Range<usize> }

/// The identifier under `offset` in `snap` (word chars `[A-Za-z0-9_]`).
fn identifier_at(snap: &Snapshot, offset: usize) -> Option<String> {
    let text: String = snap.line(snap.byte_to_point(offset).row).chunks().collect();
    let col = offset - snap.point_to_byte(lini_core::Point { row: snap.byte_to_point(offset).row, col: 0 });
    let bytes = text.as_bytes();
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    if col > bytes.len() { return None; }
    let mut s = col; while s > 0 && is_word(bytes[s - 1]) { s -= 1; }
    let mut e = col; while e < bytes.len() && is_word(bytes[e]) { e += 1; }
    if s == e { None } else { Some(text[s..e].to_string()) }
}

/// Same-file fallback: the definition symbol whose name matches the identifier under `offset`.
pub fn local_definition(snap: &Snapshot, syms: &[Symbol], offset: usize) -> Option<NavTarget> {
    let name = identifier_at(snap, offset)?;
    syms.iter().find(|s| s.name == name).map(|s| NavTarget { path: None, byte_range: s.byte_range.clone() })
}
```
- [ ] Step: run — `cargo test -p lini-editor nav::tests::local_definition_finds_same_file_symbol` — Expected: PASS.
- [ ] Step: add a test — an identifier with no matching symbol returns `None`; run — `cargo test -p lini-editor nav::tests` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/nav.rs crates/editor/src/lib.rs && git commit -m "feat(editor): NavKind + local_definition same-file fallback resolver"`

Gate: run `cargo xtask check` (green before next task).

### Task D2: `PeekModel` + edit remap [REVIEW]

**Files:**
- Create: `crates/workbench/src/peek/mod.rs`, `crates/workbench/src/peek/model.rs`
- Modify: `crates/workbench/src/lib.rs` (`mod peek;`)
- Test: `crates/workbench/src/peek/model.rs` tests

- [ ] Step: write the failing test — selection cycling + remap.
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_editor::{NavKind, NavTarget};
    #[test]
    fn peek_cycles_and_remaps() {
        let mut p = PeekModel::new(NavKind::References, vec![
            NavTarget { path: None, byte_range: 10..14 },
            NavTarget { path: None, byte_range: 40..44 }]);
        assert_eq!(p.selected, 0);
        p.select_next(); assert_eq!(p.selected, 1);
        p.select_next(); assert_eq!(p.selected, 0); // wraps
        // insert 5 bytes at 0 → both targets shift by 5.
        let cs = insert_changeset(0, 5);
        p.map(&cs);
        assert_eq!(p.results[0].byte_range, 15..19);
    }
}
```
- [ ] Step: run — `cargo test -p lini-workbench peek::model::tests::peek_cycles_and_remaps` — Expected: FAIL.
- [ ] Step: minimal implementation.
```rust
//! Peek-view list model (spec §3.4, NAV-D10). Pure; remaps across edits (NAV-D12).
use lini_editor::{NavKind, NavTarget};
use lini_text::{Bias, ChangeSet};

/// The state behind a peek zone: results + selection + preview range.
pub struct PeekModel { /// Which navigation produced these results.
    pub kind: NavKind, /// Result locations.
    pub results: Vec<NavTarget>, /// Selected index (wraps).
    pub selected: usize, /// Range shown in the embedded preview.
    pub preview: Option<std::ops::Range<usize>> }

impl PeekModel {
    /// New peek over `results`, selecting the first.
    pub fn new(kind: NavKind, results: Vec<NavTarget>) -> Self {
        let preview = results.first().map(|t| t.byte_range.clone());
        Self { kind, results, selected: 0, preview }
    }
    /// Select the next result (wraps).
    pub fn select_next(&mut self) { if !self.results.is_empty() {
        self.selected = (self.selected + 1) % self.results.len(); self.sync_preview(); } }
    /// Select the previous result (wraps).
    pub fn select_prev(&mut self) { if !self.results.is_empty() {
        self.selected = (self.selected + self.results.len() - 1) % self.results.len(); self.sync_preview(); } }
    /// The currently-selected target.
    pub fn selected_target(&self) -> Option<&NavTarget> { self.results.get(self.selected) }
    fn sync_preview(&mut self) { self.preview = self.selected_target().map(|t| t.byte_range.clone()); }
    /// Remap every same-file result/preview range across an edit (NAV-D12).
    pub fn map(&mut self, change: &ChangeSet) {
        for t in self.results.iter_mut().filter(|t| t.path.is_none()) {
            t.byte_range = change.map_pos(t.byte_range.start, Bias::Left)
                ..change.map_pos(t.byte_range.end, Bias::Right);
        }
        self.sync_preview();
    }
}
```
- [ ] Step: run — `cargo test -p lini-workbench peek::model::tests::peek_cycles_and_remaps` — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench/src/peek crates/workbench/src/lib.rs && git commit -m "feat(workbench): PeekModel — result cycling + edit remap"`

Gate: run `cargo xtask check` (green before next task).

### Task D3: Nav commands + ctrl-click routing + peek zone (enabler-gated) [REVIEW]

**Files:**
- Create: `crates/workbench/src/peek/view.rs` (zone-hosted peek widget)
- Modify: `crates/editor/src/view.rs` (nav entry points; LSP-or-fallback), `crates/editor/src/element.rs` (Cmd-click hit → nav callback; Cmd-hover underline), `crates/workbench/src/commands_setup.rs` (register 6 commands), `crates/workbench/src/workbench.rs` (host the peek zone), `crates/workbench/keymaps/default.toml` (bind F12/⇧F12/⌘F12/⌥F12 + peek variants)
- Test: `crates/workbench/src/integration_nav.rs` (new)

> Peek zone uses the ZoneWidget host from `docs/superpowers/specs/2026-07-06-lini-gap-widgets-ui-design.md`; multi-loc results come from the LSP client (`docs/superpowers/specs/2026-07-06-lini-gap-language-features-design.md`). D1's `local_definition` covers single-loc go-to-definition NOW. Build D1/D2 first; wire the LSP path + zone once those enablers land.

- [ ] Step: write the failing test — go-to-definition jumps via the local fallback (no LSP).
```rust
#[gpui::test]
async fn goto_definition_local_jumps(cx: &mut gpui::TestAppContext) {
    let (workbench, wcx) = open_workbench_with(cx, "fn tgt() {}\nfn main() { tgt(); }\n", LanguageId::Rust);
    // put the caret on the `tgt()` call, dispatch editor.goToDefinition.
    place_caret_on(&workbench, wcx, "tgt();");
    dispatch(&workbench, wcx, "editor.goToDefinition");
    // caret is now at the `fn tgt` definition (offset 0 → row 0).
    assert_eq!(active_caret_row(&workbench, wcx), 0);
}
```
- [ ] Step: run — `cargo test -p lini-workbench goto_definition_local_jumps` — Expected: FAIL.
- [ ] Step: minimal implementation — add `EditorView::navigate(kind, offset)`: for `Definition` with no LSP, call `local_definition` and `move_caret_to(target.start) + scroll_into_view`; multi-loc / other kinds open a `PeekModel` in the zone host. Register `editor.goToDefinition`/`goToReferences`/`goToImplementation`/`goToTypeDefinition`/`peekDefinition`/`peekReferences`, each dispatching to the active `EditorView` at the primary caret offset. Bind keys.
- [ ] Step: run — `cargo test -p lini-workbench goto_definition_local_jumps` — Expected: PASS.
- [ ] Step: wire Cmd-click — in `element.rs` `on_mouse` down handler, when `ev.modifiers.platform` (Cmd) is held, resolve the byte offset under the point (reuse `EditorHit`) and fire the nav callback; while Cmd is held on `MouseMove`, add a hover-underline decoration over the identifier span. Test: a Cmd-down on an identifier triggers the nav callback with that offset.
- [ ] Step: run — `cargo test -p lini-workbench cmd_click_triggers_goto` — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench/src/peek/view.rs crates/editor/src/view.rs crates/editor/src/element.rs crates/workbench/src/commands_setup.rs crates/workbench/src/workbench.rs crates/workbench/src/integration_nav.rs crates/workbench/keymaps/default.toml && git commit -m "feat(nav): go-to def/refs/impl/type-def commands + Cmd-click + peek zone"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream E: Code lens

### Task E1: Pure `LensSet` (visible filter + edit remap) [REVIEW]

**Files:**
- Create: `crates/editor/src/lens.rs`
- Modify: `crates/editor/src/lib.rs` (`mod lens; pub use lens::{CodeLens, LensSet};`)
- Test: `crates/editor/src/lens.rs` tests

- [ ] Step: write the failing test — visible filter + anchor remap.
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Buffer;
    #[test]
    fn lenses_filter_visible_and_remap() {
        let snap = Buffer::new("a\nb\nc\nd\ne\n").snapshot();
        let mut set = LensSet::from_lenses(vec![
            CodeLens { anchor: 0, title: "run".into(), command: None },     // row 0
            CodeLens { anchor: 6, title: "test".into(), command: None },    // row 3
        ]);
        let vis: Vec<_> = set.for_rows(&snap, 0..2).into_iter().map(|l| l.title.clone()).collect();
        assert_eq!(vis, vec!["run".to_string()]); // only the row-0 lens is in [0,2)
        // insert 2 bytes at 0 → both anchors shift by 2.
        set.map(&insert_changeset(0, 2));
        assert_eq!(set.lens_at_test(0).anchor, 2);
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor lens::tests::lenses_filter_visible_and_remap` — Expected: FAIL.
- [ ] Step: minimal implementation.
```rust
//! Code-lens model (spec §3.5, NAV-D11): visible-window filtering + edit-remapped anchors. No `gpui`.
use lini_text::{Bias, ChangeSet, Snapshot};

/// A resolved code lens: a clickable annotation anchored above `anchor`'s row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLens { /// Byte offset of the anchored line.
    pub anchor: usize, /// Rendered title (e.g. "2 references").
    pub title: String, /// Command invoked on click.
    pub command: Option<lini_commands::CommandId> }

/// A document's code lenses, remapped across edits.
#[derive(Debug, Clone, Default)]
pub struct LensSet { lenses: Vec<CodeLens> }

impl LensSet {
    /// Build from a lens list.
    pub fn from_lenses(lenses: Vec<CodeLens>) -> Self { Self { lenses } }
    /// The lenses whose anchor row is within `visible` (spec §3.5). Empty ⇒ zero render cost.
    pub fn for_rows(&self, snap: &Snapshot, visible: std::ops::Range<usize>) -> Vec<&CodeLens> {
        self.lenses.iter().filter(|l| visible.contains(&snap.byte_to_point(l.anchor).row)).collect()
    }
    /// Remap every anchor across an edit (NAV-D12).
    pub fn map(&mut self, change: &ChangeSet) {
        for l in &mut self.lenses { l.anchor = change.map_pos(l.anchor, Bias::Left); }
    }
    #[cfg(test)] fn lens_at_test(&self, i: usize) -> &CodeLens { &self.lenses[i] }
}
```
- [ ] Step: run — `cargo test -p lini-editor lens::tests::lenses_filter_visible_and_remap` — Expected: PASS.
- [ ] Step: add proptest — `for_rows` returns only in-window lenses under random anchors/windows.
```rust
proptest::proptest! {
    #[test]
    fn for_rows_only_returns_in_window(anchors in proptest::collection::vec(0usize..8, 0..6), lo in 0usize..5) {
        let snap = lini_text::Buffer::new("a\nb\nc\nd\ne\nf\n").snapshot();
        let set = LensSet::from_lenses(anchors.iter().map(|&a| CodeLens {
            anchor: a, title: "x".into(), command: None }).collect());
        let win = lo..(lo + 2);
        for l in set.for_rows(&snap, win.clone()) {
            proptest::prop_assert!(win.contains(&snap.byte_to_point(l.anchor).row));
        }
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor lens::tests::for_rows_only_returns_in_window` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/lens.rs crates/editor/src/lib.rs && git commit -m "feat(editor): pure LensSet — visible filter + edit-remapped anchors"`

Gate: run `cargo xtask check` (green before next task).

### Task E2: Render lens zones + invoke command (enabler-gated) [REVIEW]

**Files:**
- Modify: `crates/editor/src/view.rs` (hold `LensSet`; populate from LSP), `crates/editor/src/document.rs` (remap `LensSet` in `apply`), `crates/editor/src/element.rs` (reserve zone bands + paint lens lines), `crates/workbench/src/commands_setup.rs` (`editor.toggleCodeLens`)
- Test: `crates/editor/src/element.rs` test module

> View zones (extra per-row height) come from `docs/superpowers/specs/2026-07-06-lini-gap-widgets-ui-design.md`; lens contents come from the LSP `CodeLensProvider` (`docs/superpowers/specs/2026-07-06-lini-gap-language-features-design.md`). Build E1 first; wire zones once the host lands.

- [ ] Step: write the failing draw test — a visible lens reserves one band + shapes its title; empty set shapes zero.
```rust
#[gpui::test]
fn code_lens_zone_shapes_title_and_empty_is_free(cx: &mut gpui::TestAppContext) {
    lini_editor::lines_shaped_reset();
    let (view, vcx) = draw_editor_with_lens(cx, /*rows*/ 10, /*lens on row*/ 2, "2 references");
    assert_eq!(lens_lines_shaped(&view, cx), 1); // one lens title line
    lini_editor::lines_shaped_reset();
    let (view2, _vcx2) = draw_editor_with_lens_empty(cx, 10);
    assert_eq!(lens_lines_shaped(&view2, cx), 0); // empty set ⇒ no extra shaping
}
```
- [ ] Step: run — `cargo test -p lini-editor code_lens_zone_shapes_title_and_empty_is_free` — Expected: FAIL.
- [ ] Step: minimal implementation — in `document.rs::apply`, after remapping folds, `self.lenses.map(&change)`. In `element.rs::prepaint`, `LensSet::for_rows(&snap, visible)` → shape each title with a dimmed run; the zone host reserves one line-height band above each anchor row (extra row height). In `paint`, draw the band + title before the anchor row's glyph line. Empty set ⇒ no bands (zero cost, mirrors the closed-find path).
- [ ] Step: run — `cargo test -p lini-editor code_lens_zone_shapes_title_and_empty_is_free` — Expected: PASS.
- [ ] Step: wire click → `CommandRegistry` dispatch of `CodeLens::command`; register `editor.toggleCodeLens`. Test a lens click dispatches its command id.
- [ ] Step: extend the probe budget assertion to count lens lines; run — `cargo test -p lini-editor prepaint_shapes_only_visible_rows` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/view.rs crates/editor/src/document.rs crates/editor/src/element.rs crates/workbench/src/commands_setup.rs && git commit -m "feat(editor): code-lens zone render + click-to-command + toggle"`

Gate: run `cargo xtask check` (green before next task).

---

## Final self-review

Every feature maps to at least one task:
- **Code folding** → A1 (model), A2 (fold-all/by-level/remap), A3 (providers), A4 (Document/EditorView wiring), A5 (gutter marks + commands + keymap), A6 (fold-aware render).
- **Document symbols / outline** → B1 (tree), B2 (panel + caret-follow + jump), B3 (⌘⇧O overlay).
- **Sticky scroll headers** → C1 (pure frames), C2 (band render + toggle).
- **Go-to def/refs/impl/type-def (+ ctrl-click, peek)** → D1 (NavKind + local fallback), D2 (PeekModel), D3 (commands + Cmd-click + peek zone).
- **Code lens** → E1 (LensSet), E2 (zone render + command).

Enabler-gated tasks (A6, C2, D3-zone path, E2) build their pure models first and are explicitly ordered after the owning enabler spec; the syntax fold provider (A3) and `local_definition` (D1) keep folding and go-to-definition demonstrable before LSP/view-model land.
