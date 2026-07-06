# Lini Gap — Cursor & Multi-Selection Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use markdown checkbox syntax for tracking.

**Goal:** Make lini's already-multi-range `text::Selection` usable — every edit/motion drives all ranges through one atomic `Transaction`, plus add-cursor, column-select, goal-column memory, and smart-select.

**Architecture:** Pure primitives first (`ChangeSet::replace_many`, `Selection` mutators, per-range planners in `editor::input`, a `syntax` node-range walker), all proptested headless; then thin `EditorView` dispatch through the existing `edit_with`/`move_selection`/`on_mouse` seams; the `EditorElement` reuses its per-visible-row quad path (already loops `sel.ranges()`) — only caret paint becomes multi-range.

**Tech Stack:** Rust — `lini-text` (`change`, `transaction`, `selection`, new `search_in_buffer`), `lini-editor` (`input`, `view`, `element`, `syntax_state`), `lini-syntax` (new `select`), `lini-commands`/`lini-workbench` keymap TOML.

**Spec:** `docs/superpowers/specs/2026-07-06-lini-gap-cursor-selection-design.md`

---

## Workstream A: Multi-cursor pure core

### Task A1: `ChangeSet::replace_many` — one change from N disjoint replaces [REVIEW]

**Files:**
- Modify: `crates/text/src/change.rs` (add `replace_many` near `replace`, ~line 64; reuses `push_section`, `Section`)
- Test: `crates/text/src/change.rs` (`#[cfg(test)] mod tests`)

- [ ] Step: write the failing test.
```rust
#[test]
fn replace_many_matches_single_replace_fold() {
    // "abcdef": replace 1..2 -> "X", 4..5 -> "YY"  =>  "aXcdYYf"
    let cs = ChangeSet::replace_many(6, &[(1..2, "X".into()), (4..5, "YY".into())]).unwrap();
    let out = cs.apply(&ropey::Rope::from_str("abcdef")).unwrap();
    assert_eq!(out.to_string(), "aXcdYYf");
    assert!(cs.is_well_formed());
}
#[test]
fn replace_many_rejects_overlap() {
    assert!(ChangeSet::replace_many(6, &[(1..3, "X".into()), (2..4, "Y".into())]).is_err());
}
```
- [ ] Step: run `cargo test -p lini-text replace_many` — Expected: FAIL (no `replace_many`).
- [ ] Step: minimal implementation — add the method from spec §3.1 to `impl ChangeSet`:
```rust
pub fn replace_many(
    old_len: usize,
    edits: &[(std::ops::Range<usize>, String)],
) -> Result<Self, TextError> {
    let mut sections = Vec::new();
    let mut cursor = 0usize;
    for (range, text) in edits {
        if range.start < cursor || range.end < range.start || range.end > old_len {
            return Err(TextError::InvalidRange { start: range.start, end: range.end, old_len });
        }
        if range.start > cursor { push_section(&mut sections, Section::Keep(range.start - cursor)); }
        if !text.is_empty() { push_section(&mut sections, Section::Insert(text.clone())); }
        if range.end > range.start { push_section(&mut sections, Section::Remove(range.end - range.start)); }
        cursor = range.end;
    }
    if old_len > cursor { push_section(&mut sections, Section::Keep(old_len - cursor)); }
    Ok(Self { sections })
}
```
- [ ] Step: run `cargo test -p lini-text replace_many` — Expected: PASS.
- [ ] Step: add a proptest oracle (fold of single-range applies over sorted disjoint edits):
```rust
proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]
    #[test]
    fn replace_many_equals_sequential(doc in "[a-f]{0,20}", cuts in proptest::collection::vec(0usize..20, 0..4)) {
        let len = doc.len();
        let mut points: Vec<usize> = cuts.into_iter().map(|c| c.min(len)).collect();
        points.sort_unstable(); points.dedup();
        let edits: Vec<(std::ops::Range<usize>, String)> =
            points.windows(2).filter(|w| w[0] < w[1]).map(|w| (w[0]..w[1], "Z".to_string())).collect();
        // non-overlapping by construction (windows of sorted distinct points, step 2 not needed since we filter)
        let edits: Vec<_> = edits.into_iter().step_by(2).collect();
        if let Ok(cs) = ChangeSet::replace_many(len, &edits) {
            let got = cs.apply(&ropey::Rope::from_str(&doc)).unwrap().to_string();
            // Oracle: apply right-to-left so earlier offsets stay valid.
            let mut oracle = doc.clone();
            for (r, t) in edits.iter().rev() { oracle.replace_range(r.clone(), t); }
            prop_assert_eq!(got, oracle);
        }
    }
}
```
- [ ] Step: run `cargo test -p lini-text replace_many_equals_sequential` — Expected: PASS.
- [ ] Step: commit — `git add crates/text/src/change.rs && git commit -m "feat(text): ChangeSet::replace_many — one change from N disjoint replaces"`

Gate: run `cargo xtask check` (green before next task).

### Task A2: `Transaction::edit_many` + `Selection` mutators

**Files:**
- Modify: `crates/text/src/transaction.rs` (add `edit_many` after `edit`, ~line 40)
- Modify: `crates/text/src/selection.rs` (add `add_range`, `with_ranges`, `cycle_primary`, `len`, `is_empty`, `primary_index` to `impl Selection`)
- Test: both files' `mod tests`

- [ ] Step: write the failing test (selection mutators).
```rust
#[test]
fn add_range_makes_new_primary_and_normalizes() {
    let sel = Selection::cursor(2);
    let sel = sel.add_range(SelectionRange::cursor(8));
    assert_eq!(sel.len(), 2);
    assert_eq!(sel.primary().head, 8);        // added range is primary
    assert_eq!(sel.ranges()[0].head, 2);      // still sorted
}
#[test]
fn with_ranges_merges_coincident() {
    let sel = Selection::with_ranges(vec![SelectionRange::cursor(3), SelectionRange::cursor(3)], 1);
    assert_eq!(sel.len(), 1);
}
```
- [ ] Step: run `cargo test -p lini-text add_range_makes_new_primary` — Expected: FAIL (no `add_range`).
- [ ] Step: minimal implementation in `selection.rs`:
```rust
/// Index of the primary range.
pub fn primary_index(&self) -> usize { self.primary }
/// Number of ranges.
pub fn len(&self) -> usize { self.ranges.len() }
/// Always ≥ 1, so never empty; provided for clippy::len_without_is_empty.
pub fn is_empty(&self) -> bool { false }
/// Replace all ranges, normalizing (sort + merge), clamping `primary`.
pub fn with_ranges(ranges: Vec<SelectionRange>, primary: usize) -> Self { Self::new(ranges, primary) }
/// Add `r`, re-normalize, and make it primary.
pub fn add_range(&self, r: SelectionRange) -> Self {
    let mut ranges = self.ranges.clone();
    ranges.push(r);
    let key = r.min();
    let mut s = Self::new(ranges, 0);
    if let Some(i) = s.ranges.iter().position(|x| x.min() <= key && key <= x.max()) { s.primary = i; }
    s
}
/// Move the primary index forward/back, wrapping.
pub fn cycle_primary(&self, forward: bool) -> Self {
    let n = self.ranges.len();
    let p = if forward { (self.primary + 1) % n } else { (self.primary + n - 1) % n };
    Self { ranges: self.ranges.clone(), primary: p }
}
```
- [ ] Step: run `cargo test -p lini-text add_range_makes_new_primary with_ranges_merges` — Expected: PASS.
- [ ] Step: write the failing test (`edit_many` undo round-trip).
```rust
#[test]
fn edit_many_applies_and_inverts() {
    let mut b = Buffer::new("abcdef");
    let sel = Selection::with_ranges(vec![SelectionRange::cursor(1), SelectionRange::cursor(4)], 0);
    let tx = Transaction::edit_many(6, &[(1..1, "X".into()), (4..4, "Y".into())], sel, Origin::Type).unwrap();
    b.apply(tx).unwrap();
    assert_eq!(b.text(), "aXbcYdef");
}
```
(place in `transaction.rs` tests; import `Buffer`, `SelectionRange`, `Origin`.)
- [ ] Step: run `cargo test -p lini-text edit_many_applies_and_inverts` — Expected: FAIL (no `edit_many`).
- [ ] Step: minimal implementation in `transaction.rs`:
```rust
pub fn edit_many(
    old_len: usize,
    edits: &[(std::ops::Range<usize>, String)],
    selection: Selection,
    origin: Origin,
) -> Result<Self, crate::TextError> {
    Ok(Self {
        changes: crate::ChangeSet::replace_many(old_len, edits)?,
        selection: Some(selection),
        origin,
        add_to_history: true,
    })
}
```
- [ ] Step: run `cargo test -p lini-text edit_many_applies_and_inverts` — Expected: PASS.
- [ ] Step: commit — `git add crates/text/src/transaction.rs crates/text/src/selection.rs && git commit -m "feat(text): Transaction::edit_many + Selection add_range/with_ranges/cycle_primary"`

Gate: run `cargo xtask check` (green before next task).

### Task A3: Per-range edit planners — insert/backspace/delete over ALL ranges [REVIEW]

**Files:**
- Modify: `crates/editor/src/input.rs` (rewrite `insert_text` ~L?, `backspace`, `delete_forward` to loop)
- Test: `crates/editor/src/input.rs` `mod tests`

- [ ] Step: write the failing test.
```rust
#[test]
fn insert_text_types_at_all_carets() {
    let mut b = Buffer::new("ab cd");
    let sel = Selection::with_ranges(vec![SelectionRange::cursor(0), SelectionRange::cursor(3)], 0);
    let tx = insert_text(&b, &sel, "X").unwrap();
    let new_sel = tx.selection.clone().unwrap();
    b.apply(tx).unwrap();
    assert_eq!(b.text(), "Xab Xcd");
    assert_eq!(new_sel.ranges()[0].head, 1);
    assert_eq!(new_sel.ranges()[1].head, 5); // 3 + 1 (prior insert) + 1
}
#[test]
fn backspace_deletes_at_all_carets() {
    let mut b = Buffer::new("ab cd");
    let sel = Selection::with_ranges(vec![SelectionRange::cursor(2), SelectionRange::cursor(5)], 0);
    let tx = backspace(&b, &sel).unwrap();
    b.apply(tx).unwrap();
    assert_eq!(b.text(), "a c"); // deleted 'b' (@1) and 'd' (@4)
}
```
- [ ] Step: run `cargo test -p lini-editor insert_text_types_at_all_carets backspace_deletes_at_all` — Expected: FAIL (primary-only today).
- [ ] Step: minimal implementation — rewrite `insert_text` per spec §3.1; rewrite `backspace`/`delete_forward` to loop building `(Range,String)` per range and carets, skipping doc-edge no-ops, returning `Transaction::edit_many`:
```rust
pub fn backspace(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let mut edits = Vec::new();
    let mut carets = Vec::new();
    let mut delta: isize = 0;
    for r in sel.ranges() {
        let (lo, hi) = (r.min(), r.max());
        let (start, end) = if lo != hi { (lo, hi) } else { (buf.prev_grapheme_boundary(lo), lo) };
        edits.push((start..end, String::new()));
        carets.push(SelectionRange::cursor((start as isize + delta) as usize));
        delta -= (end - start) as isize;
    }
    Transaction::edit_many(buf.len_bytes(), &edits, Selection::with_ranges(carets, sel.primary_index()), Origin::Command)
}
```
(`delete_forward` mirrors with `next_grapheme_boundary(hi)` and caret at the edit start.)
- [ ] Step: run `cargo test -p lini-editor insert_text backspace delete_forward` — Expected: PASS (existing single-caret tests still pass — one range is the N=1 case).
- [ ] Step: commit — `git add crates/editor/src/input.rs && git commit -m "feat(editor): edit planners drive every Selection range through one Transaction"`

Gate: run `cargo xtask check` (green before next task).

### Task A4: Per-range motion planners — move/select over ALL ranges

**Files:**
- Modify: `crates/editor/src/input.rs` (`move_left`/`move_right`/`line_start`/`line_end`/`select_left`/`select_right`, `move_vertical`)
- Test: `crates/editor/src/input.rs` `mod tests`

- [ ] Step: write the failing test.
```rust
#[test]
fn move_left_moves_every_caret() {
    let b = Buffer::new("abcdef");
    let sel = Selection::with_ranges(vec![SelectionRange::cursor(2), SelectionRange::cursor(5)], 0);
    let next = move_left(&b, &sel);
    assert_eq!(next.len(), 2);
    assert_eq!(next.ranges()[0].head, 1);
    assert_eq!(next.ranges()[1].head, 4);
}
```
- [ ] Step: run `cargo test -p lini-editor move_left_moves_every_caret` — Expected: FAIL (collapses to primary).
- [ ] Step: minimal implementation — map every range:
```rust
pub fn move_left(buf: &Buffer, sel: &Selection) -> Selection {
    let ranges = sel.ranges().iter().map(|r| {
        let (lo, hi) = (r.min(), r.max());
        let pos = if lo != hi { lo } else { buf.prev_grapheme_boundary(lo) };
        SelectionRange::cursor(pos)
    }).collect();
    Selection::with_ranges(ranges, sel.primary_index())
}
```
(apply the same `iter().map` shape to `move_right`, `line_start`, `line_end`, `select_left`, `select_right`; extend `move_vertical` to map every range with the existing per-range column logic factored into a helper `vertical_one(buf, r, delta, extend) -> SelectionRange`.)
- [ ] Step: run `cargo test -p lini-editor move_ select_ move_vertical` — Expected: PASS (single-caret tests unchanged).
- [ ] Step: commit — `git add crates/editor/src/input.rs && git commit -m "feat(editor): motion planners move every Selection range"`

Gate: run `cargo xtask check` (green before next task).

## Workstream B: Add-cursor commands & occurrence search

### Task B1: `Buffer::find_next` / `find_all` occurrence scan

**Files:**
- Create: `crates/text/src/search_in_buffer.rs`
- Modify: `crates/text/src/lib.rs` (add `mod search_in_buffer;`)
- Test: `crates/text/src/search_in_buffer.rs` `mod tests`

- [ ] Step: write the failing test.
```rust
#[test]
fn find_all_finds_every_literal_occurrence() {
    let b = Buffer::new("foo bar foo baz foo");
    let all = b.find_all("foo", false);
    assert_eq!(all, vec![0..3, 8..11, 16..19]);
}
#[test]
fn find_next_wraps() {
    let b = Buffer::new("foo bar foo");
    assert_eq!(b.find_next("foo", 4, false), Some(8..11));
    assert_eq!(b.find_next("foo", 9, false), Some(0..3)); // wrap
}
#[test]
fn whole_word_rejects_substring() {
    let b = Buffer::new("foobar foo");
    assert_eq!(b.find_all("foo", true), vec![7..10]);
}
```
- [ ] Step: run `cargo test -p lini-text find_all_finds find_next_wraps whole_word` — Expected: FAIL (module absent).
- [ ] Step: minimal implementation:
```rust
//! Literal, case-sensitive in-buffer occurrence search (spec §3.2, CURSOR-D7).
use crate::Buffer;
use std::ops::Range;
impl Buffer {
    /// All non-overlapping literal occurrences of `needle` in document order.
    pub fn find_all(&self, needle: &str, whole_word: bool) -> Vec<Range<usize>> {
        if needle.is_empty() { return Vec::new(); }
        let hay = self.text();
        hay.match_indices(needle)
            .map(|(i, _)| i..i + needle.len())
            .filter(|r| !whole_word || is_word_bounded(&hay, r))
            .collect()
    }
    /// The next occurrence at or after `from`, wrapping to the start.
    pub fn find_next(&self, needle: &str, from: usize, whole_word: bool) -> Option<Range<usize>> {
        let all = self.find_all(needle, whole_word);
        all.iter().find(|r| r.start >= from).or_else(|| all.first()).cloned()
    }
}
fn is_word_bounded(hay: &str, r: &Range<usize>) -> bool {
    let before = hay[..r.start].chars().next_back();
    let after = hay[r.end..].chars().next();
    let w = |c: char| c.is_alphanumeric() || c == '_';
    before.map_or(true, |c| !w(c)) && after.map_or(true, |c| !w(c))
}
```
- [ ] Step: run `cargo test -p lini-text find_all find_next whole_word` — Expected: PASS.
- [ ] Step: add a proptest oracle vs `match_indices`:
```rust
proptest! {
    #[test]
    fn find_all_matches_str_oracle(doc in "[ab]{0,30}", needle in "[ab]{1,3}") {
        let b = Buffer::new(&doc);
        let oracle: Vec<_> = doc.match_indices(&needle).map(|(i,_)| i..i+needle.len()).collect();
        prop_assert_eq!(b.find_all(&needle, false), oracle);
    }
}
```
- [ ] Step: run `cargo test -p lini-text find_all_matches_str_oracle` — Expected: PASS.
- [ ] Step: commit — `git add crates/text/src/search_in_buffer.rs crates/text/src/lib.rs && git commit -m "feat(text): Buffer::find_next/find_all literal in-buffer occurrence search"`

Gate: run `cargo xtask check` (green before next task).

### Task B2: Add-cursor-above/below planner + actions

**Files:**
- Modify: `crates/editor/src/input.rs` (add `add_cursor_vertical`, `add_cursor_at`; `actions!` += `AddCursorAbove`, `AddCursorBelow`; `bind_command` arms)
- Modify: `crates/editor/src/view.rs` (handlers `on_add_cursor_above/below`, register with `.on_action`)
- Test: `crates/editor/src/input.rs` `mod tests`

- [ ] Step: write the failing test.
```rust
#[test]
fn add_cursor_below_adds_caret_same_column() {
    let b = Buffer::new("abc\ndef\nghi");
    let sel = Selection::cursor(1); // row 0, col 1
    let next = add_cursor_vertical(&b, &sel, 1);
    assert_eq!(next.len(), 2);
    assert_eq!(next.ranges()[1].head, 5); // row 1, col 1 = byte 5
    assert_eq!(next.primary().head, 5);   // new caret primary
}
```
- [ ] Step: run `cargo test -p lini-editor add_cursor_below_adds_caret` — Expected: FAIL.
- [ ] Step: minimal implementation:
```rust
pub fn add_cursor_vertical(buf: &Buffer, sel: &Selection, delta: isize) -> Selection {
    let head = sel.primary().head;
    let p = buf.byte_to_point(head);
    let n = delta.unsigned_abs();
    let target_row = if delta < 0 { p.row.saturating_sub(n) } else { p.row + n };
    if target_row == p.row { return sel.clone(); }
    let ls = buf.point_to_byte(lini_core::Point { row: p.row, col: 0 });
    let goal = grapheme_col(buf, ls, head);
    let tls = buf.point_to_byte(lini_core::Point { row: target_row, col: 0 });
    let end = buf.line_end(tls);
    let pos = buf.clip_to_grapheme(byte_at_grapheme_col(buf, tls, end, goal));
    sel.add_range(SelectionRange::cursor(pos))
}
pub fn add_cursor_at(buf: &Buffer, sel: &Selection, byte: usize) -> Selection {
    sel.add_range(SelectionRange::cursor(buf.clip_to_grapheme(byte)))
}
```
Add `AddCursorAbove, AddCursorBelow` to `actions!`, and `bind_command` arms `"editor.addCursorAbove" => KeyBinding::new(keystroke, AddCursorAbove, context)` etc. Add view handlers:
```rust
fn on_add_cursor_above(&mut self, _: &AddCursorAbove, _w: &mut Window, cx: &mut Context<Self>) {
    self.move_selection(|b, s| crate::input::add_cursor_vertical(b, s, -1), cx);
}
```
Wire `.on_action(cx.listener(Self::on_add_cursor_above))` in `render` alongside the existing actions.
- [ ] Step: run `cargo test -p lini-editor add_cursor_below_adds_caret` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/input.rs crates/editor/src/view.rs && git commit -m "feat(editor): add-cursor-above/below planner + actions"`

Gate: run `cargo xtask check` (green before next task).

### Task B3: Cmd-D add-next-occurrence + select-all-occurrences

**Files:**
- Modify: `crates/editor/src/input.rs` (add `add_next_occurrence`, `select_all_occurrences`; `actions!` += `AddSelectionToNextMatch`, `SelectAllMatches`; `bind_command`)
- Modify: `crates/editor/src/view.rs` (handlers; move `word_range` from view-private to reusable — call `input::word_at` OR pass `word_range` in)
- Test: `crates/editor/src/input.rs` `mod tests`

- [ ] Step: write the failing test.
```rust
#[test]
fn add_next_occurrence_selects_following_match() {
    let b = Buffer::new("foo foo foo");
    let sel = Selection::with_ranges(vec![SelectionRange { anchor: 0, head: 3 }], 0); // "foo" @0
    let next = add_next_occurrence(&b, &sel);
    assert_eq!(next.len(), 2);
    assert_eq!((next.primary().min(), next.primary().max()), (4, 7)); // next "foo"
}
#[test]
fn select_all_occurrences_selects_every_match() {
    let b = Buffer::new("foo foo foo");
    let sel = Selection::with_ranges(vec![SelectionRange { anchor: 0, head: 3 }], 0);
    let next = select_all_occurrences(&b, &sel);
    assert_eq!(next.len(), 3);
}
```
- [ ] Step: run `cargo test -p lini-editor add_next_occurrence select_all_occurrences` — Expected: FAIL.
- [ ] Step: minimal implementation (seed = primary text, or the word under a collapsed caret):
```rust
fn seed(buf: &Buffer, sel: &Selection) -> Option<(String, bool)> {
    let r = sel.primary();
    if r.min() != r.max() {
        Some((buf.byte_slice(r.min()..r.max()).to_string(), false))
    } else {
        let (s, e) = word_bounds(buf, r.head);
        if s == e { None } else { Some((buf.byte_slice(s..e).to_string(), true)) }
    }
}
pub fn add_next_occurrence(buf: &Buffer, sel: &Selection) -> Selection {
    let Some((needle, ww)) = seed(buf, sel) else { return sel.clone() };
    let from = sel.ranges().iter().map(|r| r.max()).max().unwrap_or(0);
    match buf.find_next(&needle, from, ww) {
        Some(r) => sel.add_range(SelectionRange { anchor: r.start, head: r.end }),
        None => sel.clone(),
    }
}
pub fn select_all_occurrences(buf: &Buffer, sel: &Selection) -> Selection {
    let Some((needle, ww)) = seed(buf, sel) else { return sel.clone() };
    let ranges: Vec<_> = buf.find_all(&needle, ww).into_iter()
        .map(|r| SelectionRange { anchor: r.start, head: r.end }).collect();
    if ranges.is_empty() { sel.clone() } else { Selection::with_ranges(ranges, 0) }
}
```
(`word_bounds` = a small grapheme/word helper reusing `is_word_bounded` logic, or import `word_range` from view by moving it to `input.rs`.) Add `AddSelectionToNextMatch`, `SelectAllMatches` to `actions!` + `bind_command` + view handlers (via `move_selection`).
- [ ] Step: run `cargo test -p lini-editor add_next_occurrence select_all_occurrences` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/input.rs crates/editor/src/view.rs && git commit -m "feat(editor): Cmd-D add-next-occurrence + select-all-occurrences"`

Gate: run `cargo xtask check` (green before next task).

### Task B4: Alt-click adds a caret (mouse modifiers)

**Files:**
- Modify: `crates/editor/src/element.rs` (`EditorMouse::Down`/`Drag` += `alt: bool`; thread `ev.modifiers.alt` from the paint mouse listeners ~L571+)
- Modify: `crates/editor/src/view.rs` (`on_mouse` closure: `alt` branch → `add_cursor_at`)
- Test: `crates/editor/src/view.rs` `mod tests` (VisualTestContext)

- [ ] Step: write the failing test.
```rust
#[test]
fn alt_click_adds_a_caret(cx: &mut gpui::TestAppContext) {
    use gpui::{point, px, Modifiers, MouseButton, MouseDownEvent};
    // open a doc "abc\ndef", place caret at 0, alt-click at row1 col1
    // ... build view + VisualTestContext (reuse double_click harness) ...
    let mut alt = Modifiers::default(); alt.alt = true;
    vcx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: point(px(8.), px(20.)),
        modifiers: alt, click_count: 1, first_mouse: false });
    view.read_with(cx, |v, cx| assert_eq!(v.document.read(cx).selection().len(), 2));
}
```
- [ ] Step: run `cargo test -p lini-editor alt_click_adds_a_caret` — Expected: FAIL (`Down` has no `alt`).
- [ ] Step: minimal implementation — add `alt: bool` to `EditorMouse::Down { byte, click_count, alt }`; in the paint listener set `alt: e.modifiers.alt`; in `view.rs` `on_mouse`:
```rust
EditorMouse::Down { byte, click_count, alt } => {
    document.update(app, |doc, _| {
        let b = doc.buffer_ref().clip_to_grapheme(byte);
        if alt {
            let sel = doc.selection().clone();
            doc.set_selection(crate::input::add_cursor_at(doc.buffer_ref(), &sel, b));
            drag_anchor.set(None);
        } else if click_count >= 2 { /* existing word-select */ }
        else { doc.set_selection(Selection::cursor(b)); drag_anchor.set(Some(b)); }
    });
}
```
- [ ] Step: run `cargo test -p lini-editor alt_click_adds_a_caret` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/element.rs crates/editor/src/view.rs && git commit -m "feat(editor): alt-click adds a caret"`

Gate: run `cargo xtask check` (green before next task).

## Workstream C: Column / box selection

### Task C1: `column_selection` planner

**Files:**
- Modify: `crates/editor/src/input.rs` (add `column_selection`)
- Test: `crates/editor/src/input.rs` `mod tests`

- [ ] Step: write the failing test.
```rust
#[test]
fn column_selection_one_range_per_row_clamped() {
    // rows: "abcd"(0..4) "\n" "ab"(5..7) "\n" "abcdef"(8..14)
    let b = Buffer::new("abcd\nab\nabcdef");
    let anchor = b.byte_to_point(1);  // row0 col1
    let head = b.byte_to_point(11);   // row2 col3
    let sel = column_selection(&b, anchor, head);
    assert_eq!(sel.len(), 3);
    assert_eq!((sel.ranges()[0].min(), sel.ranges()[0].max()), (1, 3)); // row0 col1..3
    assert_eq!((sel.ranges()[1].min(), sel.ranges()[1].max()), (6, 7)); // row1 clamped to end
    assert_eq!((sel.ranges()[2].min(), sel.ranges()[2].max()), (9, 11));// row2 col1..3
}
```
- [ ] Step: run `cargo test -p lini-editor column_selection_one_range_per_row` — Expected: FAIL.
- [ ] Step: minimal implementation (spec §3.3):
```rust
pub fn column_selection(buf: &Buffer, anchor_pt: lini_core::Point, head_pt: lini_core::Point) -> Selection {
    let (r_lo, r_hi) = (anchor_pt.row.min(head_pt.row), anchor_pt.row.max(head_pt.row));
    let col_of = |pt: lini_core::Point| {
        let ls = buf.point_to_byte(lini_core::Point { row: pt.row, col: 0 });
        grapheme_col(buf, ls, buf.point_to_byte(pt))
    };
    let (a_col, h_col) = (col_of(anchor_pt), col_of(head_pt));
    let (c_lo, c_hi) = (a_col.min(h_col), a_col.max(h_col));
    let mut ranges = Vec::new();
    let mut primary = 0;
    for (i, row) in (r_lo..=r_hi).enumerate() {
        let ls = buf.point_to_byte(lini_core::Point { row, col: 0 });
        let end = buf.line_end(ls);
        let a = byte_at_grapheme_col(buf, ls, end, c_lo);
        let h = byte_at_grapheme_col(buf, ls, end, c_hi);
        ranges.push(SelectionRange { anchor: a, head: h });
        if row == head_pt.row { primary = i; }
    }
    Selection::with_ranges(ranges, primary)
}
```
- [ ] Step: run `cargo test -p lini-editor column_selection_one_range_per_row` — Expected: PASS.
- [ ] Step: add reversed-drag test (head above anchor) → same ranges, primary on head row; run — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/input.rs && git commit -m "feat(editor): column_selection — one range per row between two visual points"`

Gate: run `cargo xtask check` (green before next task).

### Task C2: Alt-drag paints the box

**Files:**
- Modify: `crates/editor/src/view.rs` (add `box_anchor: Rc<Cell<Option<lini_core::Point>>>`; `on_mouse` alt-Down sets it, Drag with it set calls `column_selection`, Up clears)
- Modify: `crates/editor/src/element.rs` (`EditorMouse::Drag { byte, alt }` if needed for the box; reuse `alt` from Down)
- Test: `crates/editor/src/view.rs` `mod tests` (VisualTestContext) — assert multi-range selection after an alt-drag; assert quad count via existing paint probe.

- [ ] Step: write the failing test (alt-Down then Drag across two rows ⇒ selection.len() == 2).
```rust
#[test]
fn alt_drag_makes_a_box(cx: &mut gpui::TestAppContext) {
    // doc "abcd\nabcd"; alt-mouse-down at row0 col1, drag to row1 col3
    // simulate MouseDownEvent{ modifiers.alt } then MouseMoveEvent(pressed) ...
    // assert selection has 2 ranges each col1..3
}
```
- [ ] Step: run `cargo test -p lini-editor alt_drag_makes_a_box` — Expected: FAIL.
- [ ] Step: minimal implementation — in `on_mouse`, alt-`Down` sets `box_anchor = Some(snap.byte_to_point(b))` (and clears `drag_anchor`); `Drag { byte, .. }` when `box_anchor` is set computes `head_pt = snap.byte_to_point(byte)` and `doc.set_selection(column_selection(buf, anchor_pt, head_pt))`; `Up` clears `box_anchor`. Add the field + `Rc::new(Cell::new(None))` in the view constructor and clone into the closure. No element paint change (quad path already loops ranges).
- [ ] Step: run `cargo test -p lini-editor alt_drag_makes_a_box` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/view.rs crates/editor/src/element.rs && git commit -m "feat(editor): alt-drag box selection via column_selection"`

Gate: run `cargo xtask check` (green before next task).

## Workstream D: Goal-column memory

### Task D1: `move_vertical_goal` — remember the widest column

**Files:**
- Modify: `crates/editor/src/input.rs` (add `move_vertical_goal`; keep `move_vertical` as `goals=&[]`)
- Test: `crates/editor/src/input.rs` `mod tests`

- [ ] Step: write the failing test.
```rust
#[test]
fn goal_column_survives_short_line() {
    // "abcdef\nxy\nabcdef" : caret row0 col5; down (short row1 col2), down back to row2 -> col5
    let b = Buffer::new("abcdef\nxy\nabcdef");
    let sel = Selection::cursor(5); // row0 col5
    let (s1, g1) = move_vertical_goal(&b, &sel, 1, false, &[]);      // -> row1 clamped col2
    assert_eq!(s1.primary().head, 9); // row1 "xy" end = byte 9
    let (s2, _g2) = move_vertical_goal(&b, &s1, 1, false, &g1);      // -> row2 col5
    assert_eq!(s2.primary().head, 15); // row2 start=10, col5 = byte 15
}
```
- [ ] Step: run `cargo test -p lini-editor goal_column_survives_short_line` — Expected: FAIL.
- [ ] Step: minimal implementation — per-range: `goal = goals.get(i).copied().flatten()`; requested column = `goal.unwrap_or(grapheme_col(head))`; land at `min(requested, row_len)`; return `used_goal = goal.map(|g| g.max(requested)).unwrap_or(requested)` (the wider), collected into the returned `Vec<usize>`. `move_vertical` delegates with `goals=&[]`.
- [ ] Step: run `cargo test -p lini-editor goal_column_survives_short_line` — Expected: PASS.
- [ ] Step: add a proptest: two downs then two ups through arbitrary short middle lines returns to the start column; run — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/input.rs && git commit -m "feat(editor): move_vertical_goal — goal-column memory across short lines"`

Gate: run `cargo xtask check` (green before next task).

### Task D2: Wire goal columns into the view

**Files:**
- Modify: `crates/editor/src/view.rs` (add `goal_columns: Vec<Option<usize>>`; thread through `on_move_up/down`, `on_select_up/down`, `on_page_up/down`; reset in every horizontal/edit handler and in `edit_with`)
- Test: `crates/editor/src/view.rs` `mod tests` (VisualTestContext): up/up/down keystrokes preserve column across a short line.

- [ ] Step: write the failing test (drive `MoveDown` twice through a short middle line via `simulate_keystrokes`, assert primary head column).
- [ ] Step: run `cargo test -p lini-editor view_goal_column` — Expected: FAIL.
- [ ] Step: minimal implementation — vertical handlers call `let (sel, goals) = input::move_vertical_goal(buf, sel, delta, extend, &self.goal_columns); doc.set_selection(sel); self.goal_columns = goals.into_iter().map(Some).collect();`. In `move_selection` add a `reset_goal: bool` (or reset in the specific horizontal handlers) and set `self.goal_columns.clear()`; clear it in `edit_with` too. Guard length mismatch by clearing when `goals.len() != sel.len()`.
- [ ] Step: run `cargo test -p lini-editor view_goal_column` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/view.rs && git commit -m "feat(editor): view remembers goal columns; resets on horizontal move/edit"`

Gate: run `cargo xtask check` (green before next task).

## Workstream E: Smart-select expand / shrink

### Task E1: `syntax::syntactic_expand` node-range walker [REVIEW]

**Files:**
- Create: `crates/syntax/src/select.rs`
- Modify: `crates/syntax/src/lib.rs` (`mod select; pub use select::syntactic_expand;`)
- Test: `crates/syntax/src/select.rs` `mod tests`

- [ ] Step: write the failing test.
```rust
#[test]
fn syntactic_expand_grows_to_containing_node() {
    let snap = lini_text::Buffer::new("fn main() { let x = 1; }").snapshot();
    let tree = crate::reparse(&snap, None, crate::LanguageId::Rust, &|| false).unwrap();
    // caret inside "x" (byte 16..17) expands to a strictly larger node
    let e = syntactic_expand(&tree, 16..17).unwrap();
    assert!(e.start <= 16 && e.end >= 17 && (e.start < 16 || e.end > 17));
    // expanding again grows further
    let e2 = syntactic_expand(&tree, e.clone()).unwrap();
    assert!(e2.start <= e.start && e2.end >= e.end && (e2.start < e.start || e2.end > e.end));
}
```
- [ ] Step: run `cargo test -p lini-syntax syntactic_expand_grows` — Expected: FAIL (module absent).
- [ ] Step: minimal implementation (spec §3.5):
```rust
//! Syntactic range expansion for smart-select (spec §3.5).
use std::ops::Range;
/// The smallest named node range strictly larger than `range` that fully contains it.
pub fn syntactic_expand(tree: &tree_sitter::Tree, range: Range<usize>) -> Option<Range<usize>> {
    let mut node = tree.root_node().descendant_for_byte_range(range.start, range.end)?;
    loop {
        let nr = node.start_byte()..node.end_byte();
        if nr.start <= range.start && nr.end >= range.end && (nr.start < range.start || nr.end > range.end) {
            return Some(nr);
        }
        node = node.parent()?;
    }
}
```
- [ ] Step: run `cargo test -p lini-syntax syntactic_expand_grows` — Expected: PASS.
- [ ] Step: commit — `git add crates/syntax/src/select.rs crates/syntax/src/lib.rs && git commit -m "feat(syntax): syntactic_expand — smart-select node-range walker"`

Gate: run `cargo xtask check` (green before next task).

### Task E2: Expose the tree + expand/shrink actions in the view

**Files:**
- Modify: `crates/editor/src/syntax_state.rs` (add `with_tree`)
- Modify: `crates/editor/src/input.rs` (`actions!` += `ExpandSelection`, `ShrinkSelection`; `bind_command` arms)
- Modify: `crates/editor/src/view.rs` (add `smart_select_stack: Vec<lini_text::Selection>`; `on_expand_selection`/`on_shrink_selection`; clear stack in `move_selection`/`edit_with` unless the change is expand/shrink)
- Test: `crates/editor/src/view.rs` `mod tests` (VisualTestContext) — expand then shrink returns the original selection.

- [ ] Step: write the failing test (open a Rust doc with syntax, caret in an identifier, dispatch `ExpandSelection`, assert selection grew; dispatch `ShrinkSelection`, assert it returned).
- [ ] Step: run `cargo test -p lini-editor smart_select_expand_shrink` — Expected: FAIL.
- [ ] Step: minimal implementation — `EditorSyntax::with_tree`:
```rust
pub fn with_tree<R>(&self, f: impl FnOnce(&tree_sitter::Tree) -> R) -> Option<R> {
    self.syntax.tree().map(f)
}
```
View handler:
```rust
fn on_expand_selection(&mut self, _: &ExpandSelection, _w: &mut Window, cx: &mut Context<Self>) {
    let Some(syntax) = self.syntax.as_ref() else { return };
    let cur = self.document.read(cx).selection().clone();
    let r = cur.primary();
    if let Some(Some(expanded)) = syntax.with_tree(|t| lini_syntax::syntactic_expand(t, r.min()..r.max())) {
        self.smart_select_stack.push(cur.clone());
        let ranges: Vec<_> = cur.ranges().to_vec();
        let mut ranges = ranges; ranges[cur.primary_index()] = SelectionRange { anchor: expanded.start, head: expanded.end };
        self.document.update(cx, |doc, cx| { doc.set_selection(lini_text::Selection::with_ranges(ranges, cur.primary_index())); cx.notify(); });
    }
}
fn on_shrink_selection(&mut self, _: &ShrinkSelection, _w: &mut Window, cx: &mut Context<Self>) {
    if let Some(prev) = self.smart_select_stack.pop() {
        self.document.update(cx, |doc, cx| { doc.set_selection(prev); cx.notify(); });
    }
}
```
Clear `smart_select_stack` at the top of `move_selection` and `edit_with` (both non-smart paths). Register both `.on_action` handlers in `render`; add keymap rows (CURSOR-D8).
- [ ] Step: run `cargo test -p lini-editor smart_select_expand_shrink` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/syntax_state.rs crates/editor/src/input.rs crates/editor/src/view.rs && git commit -m "feat(editor): smart-select expand/shrink with a selection stack"`

Gate: run `cargo xtask check` (green before next task).

## Workstream F: Keymap wiring & render integration

### Task F1: Data-driven keymap rows for the new commands

**Files:**
- Modify: the editor default keymap TOML (grep for the existing `editor.moveLeft` row under `crates/workbench`/`crates/commands`; add rows for the new command ids)
- Modify: `crates/editor/src/view.rs` `render` (ensure every new action is registered with `.on_action(cx.listener(...))`)
- Test: `crates/editor/src/input.rs` (assert `bind_command` returns `Some` for each new id)

- [ ] Step: write the failing test.
```rust
#[test]
fn bind_command_covers_new_cursor_commands() {
    for id in ["editor.addCursorAbove","editor.addCursorBelow","editor.addSelectionToNextMatch",
               "editor.selectAllMatches","editor.expandSelection","editor.shrinkSelection"] {
        assert!(bind_command(id, "cmd-d", Some("Editor")).is_some(), "{id} unbound");
    }
}
```
- [ ] Step: run `cargo test -p lini-editor bind_command_covers_new_cursor_commands` — Expected: FAIL (arms missing until B2/B3/E2 landed; if already added, adjust to assert keystrokes).
- [ ] Step: minimal implementation — confirm the `bind_command` arms from B2/B3/E2 exist; add the keymap TOML rows:
```toml
[[binding]] command = "editor.addCursorAbove"          key = "cmd-alt-up"          when = "editorFocus"
[[binding]] command = "editor.addCursorBelow"          key = "cmd-alt-down"        when = "editorFocus"
[[binding]] command = "editor.addSelectionToNextMatch" key = "cmd-d"               when = "editorFocus"
[[binding]] command = "editor.selectAllMatches"        key = "cmd-shift-l"         when = "editorFocus"
[[binding]] command = "editor.expandSelection"         key = "ctrl-shift-cmd-right" when = "editorFocus"
[[binding]] command = "editor.shrinkSelection"         key = "ctrl-shift-cmd-left"  when = "editorFocus"
```
(match the exact schema of the existing rows — key names/`when` clause as the file uses.)
- [ ] Step: run `cargo test -p lini-editor bind_command_covers_new_cursor_commands` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/input.rs crates/editor/src/view.rs crates/*/…keymap.toml && git commit -m "feat(editor): keymap rows for add-cursor/occurrence/smart-select commands"`

Gate: run `cargo xtask check` (green before next task).

### Task F2: Multi-caret paint + O(visible) probe test [REVIEW]

**Files:**
- Modify: `crates/editor/src/element.rs` (extend caret paint ~L556 to draw a caret quad for EVERY collapsed range's head that is visible, not just `prepaint.caret`; keep the primary caret color, others same color)
- Modify: `crates/editor/src/element.rs` prepaint (~L434) to collect `Vec<CaretLayout>` for all visible heads
- Test: `crates/editor/src/element.rs` `mod tests` (VisualTestContext + `lines_shaped` probe)

- [ ] Step: write the failing test.
```rust
#[test]
fn all_carets_paint_and_stay_o_visible(cx: &mut gpui::TestAppContext) {
    // 200-line doc, 3 carets on visible rows; draw; assert lines_shaped <= visible rows
    lini_editor::lines_shaped_reset();
    // ... build view with Selection of 3 carets, VisualTestContext::draw ...
    assert!(lini_editor::lines_shaped() <= 40, "shaping must stay O(visible)");
}
```
- [ ] Step: run `cargo test -p lini-editor all_carets_paint_and_stay_o_visible` — Expected: FAIL (only primary caret today).
- [ ] Step: minimal implementation — in prepaint, replace the single `caret: Option<CaretLayout>` with `carets: Vec<CaretLayout>` gathered by looping `sel.ranges()` collapsed heads within `[visible.start, visible.end)` (reuse the existing single-head layout math); in paint, loop and `paint_quad` each. Selection highlight loop is already multi-range (no change).
- [ ] Step: run `cargo test -p lini-editor all_carets_paint_and_stay_o_visible` — Expected: PASS.
- [ ] Step: run the full existing element test suite `cargo test -p lini-editor` — Expected: PASS (single-caret path is the N=1 case).
- [ ] Step: commit — `git add crates/editor/src/element.rs && git commit -m "feat(editor): paint every visible caret; O(visible) probe-gated"`

Gate: run `cargo xtask check` (green before next task).
