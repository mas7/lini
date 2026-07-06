# Lini Gap — Cursor & Multi-Selection (Design)

**Status:** draft · **Date:** 2026-07-06 · **Umbrella:** VS Code editor-gap roadmap · **Roadmap phase:** 1

**Goal:** Turn lini's already-multi-range `text::Selection` into a *usable* multi-cursor editor: every edit and motion drives all ranges, N contiguous replaces land in one atomic `Transaction`, and the standard add-cursor / column-select / smart-select gestures work.

---

## 1. Summary

`text::Selection` already stores N sorted, non-overlapping `SelectionRange`s with a primary index and a correct `map(&ChangeSet)` remap (see `crates/text/src/selection.rs`). It is the data model for multi-cursor — but **every command reads only `sel.primary()`**: `input::insert_text`/`backspace`/`delete_forward` build a `Transaction` from the primary range alone, and `move_left`/`move_vertical`/… collapse to a single `SelectionRange`. Multi-cursor is data-model-only today.

This area OWNS the *usable multi-cursor core* and is the enabler every downstream cursor feature (add-cursor commands, column selection, smart-select) depends on. It fits lini's layering cleanly:

- **Pure core (`text`/`core`, proptested, no gpui):** a new `ChangeSet::replace_many` primitive that folds N sorted disjoint replaces into one `ChangeSet`; `Selection` mutation helpers (`add_range`, `with_primary`, `cycle_primary`, `map_edit`); per-range edit/motion planners in `editor::input` that loop over `sel.ranges()`; a pure visual-column metric; a `syntax::select` syntactic-range walker.
- **Shell (`editor`/`workbench`):** the `EditorView` action handlers dispatch to the pure planners through the existing `edit_with`/`move_selection` seams; the `EditorElement` reuses its per-visible-row quad path to paint every caret and every selection range (it already loops `sel.ranges()` for highlights — only the caret paint is primary-only); mouse handling gains a `modifiers` field so alt-click adds a caret and alt-drag paints a box.

**Depends on (enabler specs):** goal-column memory and multi-cursor motion touch the same `move_vertical` that the *word/line editing* area also uses — this area owns the vertical-motion goal-column change (`docs/superpowers/specs/2026-07-06-lini-gap-word-line-editing-design.md` references it, does not redefine it). Smart-select consumes the tree-sitter tree owned by `syntax` (`crates/syntax/src/parse.rs`). No dependency on the decorations-model or widgets specs.

**Unlocks:** multi-caret typing/deletion, add-cursor-above/below, alt-click cursors, Cmd-D add-next-occurrence, select-all-occurrences, column/box selection, and Cmd-Ctrl-Shift expand/shrink smart-select.

## 2. Decisions

| # | Decision | Choice |
|---|----------|--------|
| CURSOR-D1 | How to apply N edits atomically | Add a pure `ChangeSet::replace_many(old_len, edits)` that builds ONE `ChangeSet` from sorted, non-overlapping `(Range, text)` edits, then one `Transaction` → one `Buffer::apply`. **Recommended default.** Rejected: composing N single-range `ChangeSet`s (O(N²) section walks, fragile coordinate bookkeeping). |
| CURSOR-D2 | Where the per-range edit/motion loop lives | In pure `editor::input` planners that consume `sel.ranges()` and return a `Transaction` carrying an explicit post-edit `Selection` (`Transaction.selection = Some(..)`). Keeps `EditorView` a thin dispatcher; the loop is headless-testable. |
| CURSOR-D3 | Post-edit caret placement | The planner computes each new caret directly (running byte delta of prior edits + inserted len) and stores it as the `Transaction`'s explicit selection, rather than relying on `Selection::map`. Deterministic and proptestable against a re-apply oracle. |
| CURSOR-D4 | Overlapping cursors after an edit/motion | Rely on `Selection::new`'s existing sort+merge invariant: coincident carets collapse to one. No new dedup code. |
| CURSOR-D5 | Visual-column metric for vertical moves & box select | Reuse the existing `grapheme_col`/`byte_at_grapheme_col` helpers in `motion`-adjacent `input.rs` (monospace ⇒ 1 grapheme = 1 cell). Tabs count as one cell for v1 (documented non-goal: elastic tab width). |
| CURSOR-D6 | Goal-column memory ownership | `EditorView` holds an ephemeral `Vec<Option<usize>>` (one goal per range, parallel to `sel.ranges()`), threaded into a pure `move_vertical_goal`. Reset to `None` on any horizontal motion or edit. **Recommended** over storing goal in `SelectionRange` (would pollute the pure data model / undo history). |
| CURSOR-D7 | Occurrence search (Cmd-D / select-all) | Pure literal substring scan over the `Snapshot` rope in `text` (`Buffer::find_next`/`find_all`), case-sensitive, whole-buffer, respecting a whole-word flag when the seed is a bare caret's word. No dependency on the `search` crate (that is file-scoped ripgrep). |
| CURSOR-D8 | Add-cursor / box gesture bindings | `AddCursorAbove`=`cmd-alt-up`, `AddCursorBelow`=`cmd-alt-down`, `AddSelectionToNextMatch`(Cmd-D)=`cmd-d`, `SelectAllMatches`=`cmd-shift-l`, `ExpandSelection`=`ctrl-shift-cmd-right`, `ShrinkSelection`=`ctrl-shift-cmd-left`; alt-click adds a caret, alt-drag paints a box. Added to the data-driven keymap + `editor::bind_command`. |
| CURSOR-D9 | Smart-select shrink state | `EditorView` holds a `smart_select_stack: Vec<Selection>`; Expand pushes the current selection then replaces it with the syntactic parent range; Shrink pops. Any non-smart-select selection change clears the stack. Pure `syntax::syntactic_expand` computes the parent range from the tree. |

## 3. Architecture

### 3.1 Usable multi-cursor core (drive every edit/motion over ALL ranges)

**Pure model (`text`).** New primitive that turns N disjoint replaces into one change:

```rust
// crates/text/src/change.rs
impl ChangeSet {
    /// Build ONE change replacing each `edits[i].0` with `edits[i].1` over a document of
    /// `old_len` bytes. `edits` MUST be sorted by `range.start` and non-overlapping
    /// (`edits[i].end <= edits[i+1].start`); returns `TextError::InvalidRange` otherwise.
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
}
```

```rust
// crates/text/src/transaction.rs
impl Transaction {
    /// A user edit replacing N sorted, non-overlapping ranges, keeping `selection` as the
    /// explicit post-edit multi-caret set.
    pub fn edit_many(
        old_len: usize,
        edits: &[(std::ops::Range<usize>, String)],
        selection: Selection,
        origin: Origin,
    ) -> Result<Self, TextError> {
        Ok(Self {
            changes: ChangeSet::replace_many(old_len, edits)?,
            selection: Some(selection),
            origin,
            add_to_history: true,
        })
    }
}
```

`Selection` grows mutation helpers (ranges stay private):

```rust
// crates/text/src/selection.rs
impl Selection {
    /// Add a range, re-normalizing (sort + merge); make it primary.
    pub fn add_range(&self, r: SelectionRange) -> Selection { /* push, Selection::new, primary=index of r */ }
    /// Replace all ranges (primary clamped).
    pub fn with_ranges(ranges: Vec<SelectionRange>, primary: usize) -> Selection { Selection::new(ranges, primary) }
    /// Move the primary index (Cmd-U / cursor cycling), wrapping.
    pub fn cycle_primary(&self, forward: bool) -> Selection { /* .. */ }
    /// The number of ranges.
    pub fn len(&self) -> usize { self.ranges.len() }
}
```

**Per-range planners (`editor::input`).** Rewrite the three edit builders and the motion builders to loop. Each edit planner computes per-range `(Range, replacement)` in ascending order, plus the resulting caret, and returns `Transaction::edit_many` with the explicit new selection:

```rust
// crates/editor/src/input.rs
pub fn insert_text(buf: &Buffer, sel: &Selection, text: &str) -> Result<Transaction, TextError> {
    let mut edits = Vec::with_capacity(sel.len());
    let mut carets = Vec::with_capacity(sel.len());
    let mut delta: isize = 0; // running new−old shift from prior edits
    for r in sel.ranges() {                     // sel.ranges() is already sorted, disjoint
        let (lo, hi) = (r.min(), r.max());
        edits.push((lo..hi, text.to_string()));
        let new_caret = (lo as isize + delta + text.len() as isize) as usize;
        carets.push(SelectionRange::cursor(new_caret));
        delta += text.len() as isize - (hi - lo) as isize;
    }
    Transaction::edit_many(buf.len_bytes(), &edits, Selection::with_ranges(carets, sel.primary_index()), Origin::Type)
}
```

`backspace`/`delete_forward` follow the same shape: for a collapsed range, delete one grapheme (`prev_grapheme_boundary`/`next_grapheme_boundary`); for a non-empty range, delete the range; skip a no-op (doc-edge) range so a mixed selection still edits the others. Motions (`move_left`, `move_right`, `line_start`, `line_end`, `select_left`, `select_right`) map `sel.ranges().iter().map(...)` and rebuild via `Selection::with_ranges`, letting `Selection::new` merge coincident carets.

**Files.** Modify `crates/text/src/change.rs` (+`replace_many`), `crates/text/src/transaction.rs` (+`edit_many`), `crates/text/src/selection.rs` (+`add_range`/`with_ranges`/`cycle_primary`/`len`/`primary_index`), `crates/editor/src/input.rs` (loop rewrite of `insert_text`/`backspace`/`delete_forward`/`move_*`/`select_*`). `EditorView::edit_with`/`move_selection` (`crates/editor/src/view.rs`) are unchanged — they already funnel through the pure planners and `Buffer::apply`.

**Reuses:** the single `Buffer::apply(Transaction)` chokepoint (one apply for N edits ⇒ one undo step, one reparse); `Selection::new`'s sort/merge; the element's per-visible-row selection quad path already iterates `sel.ranges()`.

### 3.2 Add cursor above/below · alt-click · Cmd-D · select-all-occurrences

**Model.** Pure planners in `input.rs`:

```rust
/// Add a collapsed caret one row above (delta=-1) / below (delta=+1) the PRIMARY head,
/// at its grapheme goal column; the new caret becomes primary. Returns the same selection
/// (clamped) when already at the top/bottom row.
pub fn add_cursor_vertical(buf: &Buffer, sel: &Selection, delta: isize) -> Selection { /* grapheme_col + byte_at_grapheme_col, then sel.add_range(cursor) */ }

/// Add a caret at an arbitrary byte (alt-click); becomes primary.
pub fn add_cursor_at(buf: &Buffer, sel: &Selection, byte: usize) -> Selection {
    sel.add_range(SelectionRange::cursor(buf.clip_to_grapheme(byte)))
}
```

Occurrence search is a pure `text` scan:

```rust
// crates/text/src/search_in_buffer.rs  (new module in text)
impl Buffer {
    /// The byte range of the next literal occurrence of `needle` at or after `from`, wrapping to 0.
    pub fn find_next(&self, needle: &str, from: usize, whole_word: bool) -> Option<Range<usize>>;
    /// All non-overlapping literal occurrences of `needle`, document order.
    pub fn find_all(&self, needle: &str, whole_word: bool) -> Vec<Range<usize>>;
}
```

Cmd-D planner: seed = the primary range's text (or, if collapsed, the word under the caret via the existing `word_range`); `find_next` after the max range; `sel.add_range(new_range)`. Select-all planner: `find_all` → `Selection::with_ranges`.

**Interaction (`editor`).** New actions `AddCursorAbove`, `AddCursorBelow`, `AddSelectionToNextMatch`, `SelectAllMatches` in `input.rs::actions!`, with `bind_command` arms and keymap rows (CURSOR-D8). `EditorView` handlers call `move_selection(|buf, sel| input::add_cursor_vertical(buf, sel, ±1), cx)` etc. Alt-click extends `EditorMouse::Down` with a `modifiers` field; the view's `on_mouse` closure branches: `alt && click_count==1` → `add_cursor_at`; plain click → existing single caret.

**Files.** Create `crates/text/src/search_in_buffer.rs`; modify `crates/text/src/lib.rs` (module), `crates/editor/src/input.rs` (actions + planners + `bind_command`), `crates/editor/src/view.rs` (handlers + `on_mouse` alt branch), `crates/editor/src/element.rs` (`EditorMouse::Down{..,modifiers}`, thread modifiers from the paint listener), the data-driven keymap TOML in `crates/commands`/`workbench`.

**Reuses:** `word_range` (already in `view.rs`) for the collapsed-caret seed; `grapheme_col`/`byte_at_grapheme_col` for the column; `Selection::add_range`; existing mouse hit-test `EditorHit::byte_at`.

### 3.3 Column / box (rectangular) selection

**Model.** Pure planner producing one range per spanned row between two visual (row, grapheme-col) points:

```rust
// crates/editor/src/input.rs
/// One caret/range per row in `[min(row0,row1), max]`, from grapheme column `col0` to `col1`
/// on each row (clamped to that row's content end). Collapsed columns ⇒ carets. `primary` is
/// the row containing `head_pt`.
pub fn column_selection(buf: &Buffer, anchor_pt: Point, head_pt: Point) -> Selection {
    let (r_lo, r_hi) = (anchor_pt.row.min(head_pt.row), anchor_pt.row.max(head_pt.row));
    let (c_lo, c_hi) = (col_min, col_max);        // grapheme columns
    let mut ranges = Vec::new();
    for row in r_lo..=r_hi {
        let ls = buf.point_to_byte(Point { row, col: 0 });
        let end = buf.line_end(ls);
        let a = byte_at_grapheme_col(buf, ls, end, c_lo);
        let b = byte_at_grapheme_col(buf, ls, end, c_hi);
        ranges.push(SelectionRange { anchor: a, head: b });
    }
    Selection::with_ranges(ranges, primary_row_index)
}
```

**Interaction.** Alt-drag paints the box: on `EditorMouse::Down{ alt: true }` the view records a `box_anchor: Cell<Option<Point>>`; on `EditorMouse::Drag` with the box anchor set, it computes `head_pt = snap.byte_to_point(byte)` (col recomputed as grapheme column) and calls `column_selection`. The element already paints every `sel.ranges()` selection quad — box rows render for free through the per-visible-row quad path.

**Files.** Modify `crates/editor/src/input.rs` (+`column_selection`), `crates/editor/src/view.rs` (+`box_anchor`, alt-drag branch), reuse `EditorMouse` modifiers from §3.2. No element paint change (quad path already loops ranges).

**Reuses:** `byte_at_grapheme_col`, `Snapshot::byte_to_point`, `Buffer::line_end`, the multi-range selection quad path.

### 3.4 Goal-column memory across vertical moves

Today `move_vertical` recomputes the goal column from the current head each call, so passing through a short line permanently narrows the column (documented gap in `motion`/`input`). Fix: the *view* remembers a goal column per range and feeds it back in.

```rust
// crates/editor/src/input.rs
/// Like `move_vertical`, but `goal[i]` (grapheme column) overrides the computed column for
/// range i when `Some`. Returns the new selection AND the goal columns to persist (the wider
/// of the used and requested column), so a sequence of Up/Down keeps the widest column.
pub fn move_vertical_goal(
    buf: &Buffer, sel: &Selection, delta: isize, extend: bool, goals: &[Option<usize>],
) -> (Selection, Vec<usize>);
```

`EditorView` holds `goal_columns: Vec<Option<usize>>` (parallel to ranges). Vertical handlers pass it and store the returned goals; **every** horizontal/edit handler (`move_left`, `line_start`, insert, backspace, …) resets it to empty. When the goals length ≠ range count (after an edit added/removed cursors) it is treated as all-`None` and recomputed.

**Files.** Modify `crates/editor/src/input.rs` (+`move_vertical_goal`, keeping `move_vertical` as the `goals=&[]` case), `crates/editor/src/view.rs` (+`goal_columns` field, thread through `on_move_up/down`/`on_select_up/down`/`on_page_*`, reset elsewhere).

**Reuses:** `grapheme_col`/`byte_at_grapheme_col`; the existing `move_vertical` clamping-to-content-end logic (factored so both entry points share it).

### 3.5 Smart-select expand / shrink

**Model (`syntax`).** New pure walker over the tree-sitter tree:

```rust
// crates/syntax/src/select.rs
/// The smallest named node range STRICTLY larger than `range` that fully contains it — the
/// syntactic parent to expand to. `None` when `tree` is absent or `range` is already the root.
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

Expose the tree from the editor's syntax state:

```rust
// crates/editor/src/syntax_state.rs
impl EditorSyntax { pub fn with_tree<R>(&self, f: impl FnOnce(&tree_sitter::Tree) -> R) -> Option<R> {
    self.syntax.tree().map(f) } }
```

**Interaction.** Actions `ExpandSelection`/`ShrinkSelection`. `EditorView` holds `smart_select_stack: Vec<Selection>`. Expand: for the primary range, compute `syntactic_expand`; push the current selection, set the primary range to the expanded node range (keep other cursors). Shrink: pop the stack. Any selection change from another handler clears the stack (guard in `move_selection`/`edit_with`).

**Files.** Create `crates/syntax/src/select.rs`; modify `crates/syntax/src/lib.rs` (module + re-export), `crates/editor/src/syntax_state.rs` (`with_tree`), `crates/editor/src/input.rs` (actions + `bind_command`), `crates/editor/src/view.rs` (stack + handlers + clear guard), the keymap TOML.

**Reuses:** the parse tree owned by `syntax::parse`; `EditorView::move_selection` seam; `Selection::with_ranges`.

## 4. Definition of Done

- [ ] **Multi-cursor core:** `ChangeSet::replace_many` + `Transaction::edit_many` proptested against an N-range re-apply oracle; `insert_text`/`backspace`/`delete_forward` edit every range in ONE `Buffer::apply` (one undo step); typing over a 3-caret selection inserts at all 3, carets land after the inserted text; motions move every caret; coincident carets merge.
- [ ] **Add cursors:** `cmd-alt-up`/`down` add a caret above/below at the goal column; alt-click adds a caret at the click; `cmd-d` adds the next occurrence of the primary word/selection and makes it primary; `cmd-shift-l` selects all occurrences; `Buffer::find_next`/`find_all` proptested (whole-word + wrap).
- [ ] **Column selection:** alt-drag produces one range per spanned row clamped to each row's content end; `column_selection` unit-tested for ragged lines and reversed drags; box renders via the existing quad path.
- [ ] **Goal-column memory:** Up→Up→Up through a short middle line returns to the original column; `move_vertical_goal` proptested (widest column preserved); goal resets on any horizontal move/edit.
- [ ] **Smart-select:** `syntactic_expand` returns strictly-larger containing node ranges; `ctrl-shift-cmd-right` expands to the syntactic parent, repeated presses climb to the root; `ctrl-shift-cmd-left` retraces the exact prior selections; stack clears on any other selection change; a `VisualTestContext::draw` test asserts multi-range highlight paint.
- [ ] `cargo xtask check` green (fmt + clippy `-D unwrap/expect` + tests + preflight); `text` coverage ≥ 90%.

## 5. Non-goals / explicitly deferred

- Elastic/variable tab width in the visual-column metric (tabs = 1 cell for v1).
- Regex/case-insensitive occurrence search for Cmd-D (literal, case-sensitive only; regex lives with the future find-in-file work).
- Multi-cursor snippet/auto-indent interaction (owned by the intellisense/word-line specs).
- Column selection via keyboard (`cmd-alt-shift-arrow`) — v1 ships alt-drag; keyboard box-select is a fast follow.
- Per-range independent smart-select stacks (v1 expands the primary range; other cursors ride along).
- Cursor-undo (Cmd-U to remove the last-added cursor) beyond `cycle_primary` scaffolding.

## 6. Testing strategy

- **Headless proptests (`text`, no gpui):** `replace_many` vs a fold of single applies (same output rope); `replace_many` rejects overlapping/unsorted edits; `edit_many` round-trips through `Buffer::apply` + `invert` (undo restores); `find_next`/`find_all` against a brute-force `str::match_indices` oracle incl. whole-word and wrap; `Selection::add_range`/`with_ranges` preserve sort/merge invariants.
- **Headless unit tests (`editor::input`, `Buffer` only):** `insert_text`/`backspace`/`delete_forward` over 2–3 range selections (mixed empty/non-empty); `add_cursor_vertical` column preservation and top/bottom clamping; `column_selection` ragged + reversed; `move_vertical_goal` widest-column memory; `syntactic_expand` on parsed Rust/TS snippets (uses `syntax::reparse`).
- **`VisualTestContext::draw` element tests (`editor`):** multi-caret + multi-range selection paints N quads (extend the existing selection-quad test); alt-click via `simulate_event(MouseDownEvent{ modifiers: alt })` adds a caret; alt-drag paints a box. Reuse the `double_click_selects_word` harness.
- **Probe/gate:** assert the multi-cursor edit path keeps rendering O(visible) — `lini_editor::lines_shaped` after a 100-caret edit on a long doc stays ≤ visible-row count (no full-doc shaping).

## 7. Risks & mitigations

- **Coordinate drift in `replace_many` / post-edit carets.** Mitigation: CURSOR-D3 computes carets from an explicit running delta and proptests against a re-apply oracle; `Buffer::apply` validates char boundaries and rejects atomically (no partial edit).
- **Overlapping cursors after motion/edit corrupt state.** Mitigation: all rebuilds go through `Selection::new`'s sort+merge; a proptest asserts non-overlap post-edit.
- **Goal-column vector desync with range count after edits.** Mitigation: length-mismatch ⇒ treat as all-`None` and recompute; reset on every horizontal/edit handler (explicit list in DoD).
- **Smart-select stack staleness after an edit invalidates byte ranges.** Mitigation: the stack clears on any non-expand/shrink selection change and on every edit (guard in `edit_with`); expand always recomputes from the live tree.
- **`descendant_for_byte_range` on a stale/in-flight tree.** Mitigation: `with_tree` reads only the installed tree; when `None` (parse in flight / plain text) expand is a no-op, never a panic.
- **Performance of `find_all` on a huge buffer.** Mitigation: single rope scan via `TextSlice`/`match_indices`, O(n); select-all is an explicit user gesture, not per-frame.
