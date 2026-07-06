# Lini Gap — Word & Line Editing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use markdown checkbox syntax for tracking.

**Goal:** Add real word/subword motion + deletion, Tab/indent handling, auto-indent on newline, and the full family of line operations (move, duplicate, delete, join, sort, case, comment) to lini.

**Architecture:** Pure, proptested transforms live in `text` (`motion` classifier + new `edit_ops` module) and return a `Transaction`; a tiny `syntax::lang_config` table supplies per-language indent/comment tokens as plain params; `editor` wires new `actions!` + `on_*` handlers that funnel through the existing `EditorView::edit_with` → `Document::apply` → `Buffer::apply` chokepoint; `commands` adds data-driven keymap rows.

**Tech Stack:** Rust — `lini-text`, `lini-syntax`, `lini-editor`, `lini-commands` (`crates/text`, `crates/syntax`, `crates/editor`, `crates/commands`), `proptest`, `gpui` (`VisualTestContext`), `unicode-segmentation`.

**Spec:** `docs/superpowers/specs/2026-07-06-lini-gap-word-line-editing-design.md`

---

## Workstream A: Word & subword motion + deletion (Feature 1)

### Task A1: `CharClass` + word-boundary probes in `text` [REVIEW]

**Files:**
- Modify: `crates/text/src/motion.rs` (add after `line_end`, before `#[cfg(test)]` ~L145)
- Test: `crates/text/src/motion.rs` (`#[cfg(test)] mod tests`)

- [ ] Step: write the failing test (in `motion.rs` tests module).
```rust
#[test]
fn word_boundaries_basic() {
    let b = Buffer::new("foo bar_baz  qux()");
    // from 0 (start of "foo"): next word end is 3 (after "foo")
    assert_eq!(b.next_word_boundary(0), 3);
    // from 3 (the space): skip ws, consume "bar_baz" → 11
    assert_eq!(b.next_word_boundary(3), 11);
    // prev from 11 lands at start of "bar_baz" = 4
    assert_eq!(b.prev_word_boundary(11), 4);
    // punctuation run "()" is its own class
    assert_eq!(b.next_word_boundary(16), 18);
}
```
- [ ] Step: run it — `cargo test -p lini-text word_boundaries_basic`. Expected: FAIL (no method `next_word_boundary`).
- [ ] Step: minimal implementation (add to `impl Buffer` in `motion.rs`).
```rust
/// Character class for word-wise motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharClass { Whitespace, Word, Punctuation }

/// Classify a scalar for word motion: word = alphanumeric, `_`, or non-ASCII alphabetic.
pub fn classify(c: char) -> CharClass {
    if c.is_whitespace() {
        CharClass::Whitespace
    } else if c == '_' || c.is_alphanumeric() {
        CharClass::Word
    } else {
        CharClass::Punctuation
    }
}

impl Buffer {
    /// End of the next word to the right: skip whitespace, then consume one run of a single
    /// non-whitespace class. Total; clamps to `len_bytes()`; lands on a char boundary.
    pub fn next_word_boundary(&self, byte: usize) -> usize {
        let text = self.text();
        let len = text.len();
        let mut at = self.clip_to_grapheme(byte.min(len));
        let mut chars = text[at..].char_indices().map(|(i, c)| (at + i, c)).peekable();
        // skip whitespace
        while let Some(&(i, c)) = chars.peek() {
            if classify(c) == CharClass::Whitespace { at = i + c.len_utf8(); chars.next(); } else { break; }
        }
        let Some(&(_, first)) = chars.peek() else { return len };
        let cls = classify(first);
        while let Some(&(i, c)) = chars.peek() {
            if classify(c) == cls { at = i + c.len_utf8(); chars.next(); } else { break; }
        }
        at
    }

    /// Start of the previous word to the left (symmetric).
    pub fn prev_word_boundary(&self, byte: usize) -> usize {
        let text = self.text();
        let start = self.clip_to_grapheme(byte.min(text.len()));
        let mut prev: Vec<(usize, char)> = text[..start].char_indices().collect();
        // skip trailing whitespace
        while let Some(&(_, c)) = prev.last() {
            if classify(c) == CharClass::Whitespace { prev.pop(); } else { break; }
        }
        let Some(&(_, last)) = prev.last() else { return 0 };
        let cls = classify(last);
        let mut idx = start;
        while let Some(&(i, c)) = prev.last() {
            if classify(c) == cls { idx = i; prev.pop(); } else { break; }
        }
        idx
    }
}
```
- [ ] Step: run — `cargo test -p lini-text word_boundaries_basic`. Expected: PASS.
- [ ] Step: add a proptest against a `unicode-segmentation` word oracle.
```rust
proptest! {
    #[test]
    fn word_boundary_is_total_no_panic(doc in "[a-zA-Z0-9_ .,;😀é\r\n]{0,40}", probe in 0usize..90) {
        let b = Buffer::new(&doc);
        let len = b.len_bytes();
        for &p in &[probe, len, len.saturating_add(9)] {
            prop_assert!(b.next_word_boundary(p) <= len);
            prop_assert!(b.prev_word_boundary(p) <= len);
        }
    }
}
```
- [ ] Step: run — `cargo test -p lini-text word_boundary_is_total_no_panic`. Expected: PASS.
- [ ] Step: commit — `git add crates/text/src/motion.rs && git commit -m "feat(text): word-boundary classifier + next/prev_word_boundary"`.

Gate: run `cargo xtask check` (green before next task).

### Task A2: subword (camel/snake) boundary probes

**Files:**
- Modify: `crates/text/src/motion.rs` (`impl Buffer`, after `prev_word_boundary`)
- Test: `crates/text/src/motion.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn subword_boundaries_camel_and_snake() {
    let b = Buffer::new("fooBar_bazQux");
    // from 0: stop at the camel hump before 'B' (byte 3)
    assert_eq!(b.next_subword_boundary(0), 3);
    // from 3: "Bar" then the underscore breaks → 6 (before '_')
    assert_eq!(b.next_subword_boundary(3), 6);
    // prev from 13 (end) → start of "Qux" = 10
    assert_eq!(b.prev_subword_boundary(13), 10);
}
```
- [ ] Step: run — `cargo test -p lini-text subword_boundaries_camel_and_snake`. Expected: FAIL.
- [ ] Step: minimal implementation.
```rust
impl Buffer {
    /// Subword boundary: like `next_word_boundary` but also breaks at camelCase humps
    /// (lower/digit → Upper), letter↔digit transitions, and `_` runs.
    pub fn next_subword_boundary(&self, byte: usize) -> usize {
        let text = self.text();
        let len = text.len();
        let at = self.clip_to_grapheme(byte.min(len));
        let mut it = text[at..].char_indices().map(|(i, c)| (at + i, c)).peekable();
        // skip whitespace / underscores at the cursor
        while let Some(&(i, c)) = it.peek() {
            if c.is_whitespace() || c == '_' { it.next(); let _ = i; } else { break; }
        }
        let Some((mut pos, first)) = it.next() else { return len };
        let mut prev = first;
        pos += first.len_utf8();
        while let Some(&(i, c)) = it.peek() {
            if subword_break(prev, c) { return i; }
            prev = c; pos = i + c.len_utf8(); it.next();
        }
        pos
    }

    /// Start of the previous subword to the left.
    pub fn prev_subword_boundary(&self, byte: usize) -> usize {
        let text = self.text();
        let start = self.clip_to_grapheme(byte.min(text.len()));
        let cols: Vec<(usize, char)> = text[..start].char_indices().collect();
        let mut i = cols.len();
        // skip trailing ws/underscores
        while i > 0 && (cols[i - 1].1.is_whitespace() || cols[i - 1].1 == '_') { i -= 1; }
        if i == 0 { return 0; }
        let end = i;
        while i > 1 && !subword_break(cols[i - 2].1, cols[i - 1].1) { i -= 1; }
        let _ = end;
        cols[i - 1].0
    }
}

/// A subword break exists between `prev` and `next` at a camel hump or letter↔digit change.
fn subword_break(prev: char, next: char) -> bool {
    (prev.is_lowercase() || prev.is_numeric()) && next.is_uppercase()
        || prev.is_alphabetic() && next.is_numeric()
        || prev.is_numeric() && next.is_alphabetic()
        || next == '_'
}
```
- [ ] Step: run — `cargo test -p lini-text subword_boundaries_camel_and_snake`. Expected: PASS.
- [ ] Step: add totality proptest `subword_boundary_is_total` (mirror A1's, calling the subword probes).
- [ ] Step: run — `cargo test -p lini-text subword_boundary_is_total`. Expected: PASS.
- [ ] Step: commit — `git add crates/text/src/motion.rs && git commit -m "feat(text): subword (camel/snake) boundary probes"`.

Gate: run `cargo xtask check` (green before next task).

### Task A3: wire real word motion + select-word into the editor

**Files:**
- Modify: `crates/editor/src/input.rs` (add `word_left/word_right/select_word_left/select_word_right`, `WordPartLeft/Right` fns; `actions!`; `bind_command`)
- Modify: `crates/editor/src/view.rs` (replace stub `on_word_left/right` ~L531-539; add select-word/word-part handlers + `.on_action`)
- Modify: `crates/commands/keymaps/default.toml`
- Test: `crates/editor/src/input.rs` + `crates/editor/src/view.rs`

- [ ] Step: write the failing test (`input.rs` tests).
```rust
#[test]
fn word_left_right_move_by_words() {
    let b = Buffer::new("foo bar baz");
    let sel = Selection::cursor(0);
    assert_eq!(word_right(&b, &sel).primary().head, 3);
    let sel2 = Selection::cursor(11);
    assert_eq!(word_left(&b, &sel2).primary().head, 8); // start of "baz"
}
```
- [ ] Step: run — `cargo test -p lini-editor word_left_right_move_by_words`. Expected: FAIL.
- [ ] Step: minimal implementation (`input.rs`).
```rust
pub fn word_left(buf: &Buffer, sel: &Selection) -> Selection {
    let p = buf.prev_word_boundary(sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: p, head: p }], 0)
}
pub fn word_right(buf: &Buffer, sel: &Selection) -> Selection {
    let p = buf.next_word_boundary(sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: p, head: p }], 0)
}
pub fn select_word_left(buf: &Buffer, sel: &Selection) -> Selection {
    let head = buf.prev_word_boundary(sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: sel.primary().anchor, head }], 0)
}
pub fn select_word_right(buf: &Buffer, sel: &Selection) -> Selection {
    let head = buf.next_word_boundary(sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: sel.primary().anchor, head }], 0)
}
pub fn word_part_left(buf: &Buffer, sel: &Selection) -> Selection {
    let p = buf.prev_subword_boundary(sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: p, head: p }], 0)
}
pub fn word_part_right(buf: &Buffer, sel: &Selection) -> Selection {
    let p = buf.next_subword_boundary(sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: p, head: p }], 0)
}
```
Add to `actions!`: `SelectWordLeft, SelectWordRight, WordPartLeft, WordPartRight`. Add matching `bind_command` arms (`"editor.selectWordLeft"` … `"editor.wordPartRight"`) and `default_keymap()` rows.
- [ ] Step: run — `cargo test -p lini-editor word_left_right_move_by_words`. Expected: PASS.
- [ ] Step: replace the view stubs and register handlers (`view.rs`).
```rust
fn on_word_left(&mut self, _: &WordLeft, _w: &mut Window, cx: &mut Context<Self>) {
    self.move_selection(crate::input::word_left, cx);
}
fn on_word_right(&mut self, _: &WordRight, _w: &mut Window, cx: &mut Context<Self>) {
    self.move_selection(crate::input::word_right, cx);
}
fn on_select_word_left(&mut self, _: &SelectWordLeft, _w: &mut Window, cx: &mut Context<Self>) {
    self.move_selection(crate::input::select_word_left, cx);
}
// … on_select_word_right, on_word_part_left, on_word_part_right (analogous)
```
Add `.on_action(cx.listener(Self::on_select_word_left))` etc. in `render`, and import the new actions.
- [ ] Step: add a dispatch test (`view.rs` tests).
```rust
#[gpui::test]
fn word_right_via_dispatch(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.bind_keys(default_keymap()));
    let doc = cx.new(|_cx| Document::from_str("foo bar"));
    let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
    vcx.focus(&view); vcx.run_until_parked();
    vcx.simulate_keystrokes("alt-right");
    vcx.run_until_parked();
    assert_eq!(doc.read_with(vcx, |d, _| d.selection().primary().head), 3);
}
```
- [ ] Step: add the keymap rows to `default.toml` (`alt-left`→`editor.wordLeft` already present; add `shift-alt-left/right`→select-word, `ctrl-left/right`→word-part). Run — `cargo test -p lini-editor word_right_via_dispatch`. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat(editor): real word motion + select-word + subword motion"`.

Gate: run `cargo xtask check` (green before next task).

### Task A4: delete-word and delete-subword

**Files:**
- Modify: `crates/editor/src/input.rs` (`delete_word_left/right`, `delete_word_part_left/right`; `actions!`; `bind_command`)
- Modify: `crates/editor/src/view.rs` (handlers + `.on_action`)
- Modify: `crates/commands/keymaps/default.toml`
- Test: `crates/editor/src/input.rs`, `crates/editor/src/view.rs`

- [ ] Step: write the failing test (`input.rs`).
```rust
#[test]
fn delete_word_left_removes_prev_word() {
    let mut b = Buffer::new("foo bar");
    let sel = Selection::cursor(7);
    let tx = delete_word_left(&b, &sel).unwrap();
    b.apply(tx).unwrap();
    assert_eq!(b.text(), "foo ");
}
```
- [ ] Step: run — `cargo test -p lini-editor delete_word_left_removes_prev_word`. Expected: FAIL.
- [ ] Step: minimal implementation.
```rust
pub fn delete_word_left(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let r = sel.primary(); let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    if lo != hi { return Transaction::edit(buf.len_bytes(), lo..hi, "", Origin::Command); }
    let start = buf.prev_word_boundary(lo);
    Transaction::edit(buf.len_bytes(), start..lo, "", Origin::Command)
}
pub fn delete_word_right(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let r = sel.primary(); let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    if lo != hi { return Transaction::edit(buf.len_bytes(), lo..hi, "", Origin::Command); }
    let end = buf.next_word_boundary(hi);
    Transaction::edit(buf.len_bytes(), hi..end, "", Origin::Command)
}
// delete_word_part_left/right — identical but call prev/next_subword_boundary.
```
Add `actions!`: `DeleteWordLeft, DeleteWordRight, DeleteWordPartLeft, DeleteWordPartRight` + `bind_command` arms + `default_keymap()` rows.
- [ ] Step: run — `cargo test -p lini-editor delete_word_left_removes_prev_word`. Expected: PASS.
- [ ] Step: add view handlers (`on_delete_word_left` etc.) calling `self.edit_with(crate::input::delete_word_left, cx)`, register `.on_action`, add `default.toml` rows (`alt-backspace`→`editor.deleteWordLeft`, `alt-delete`→`editor.deleteWordRight`, `ctrl-backspace`→`editor.deleteWordPartLeft`).
- [ ] Step: add dispatch test `delete_word_left_via_dispatch` (`simulate_keystrokes("alt-backspace")`, assert text). Run — `cargo test -p lini-editor delete_word_left_via_dispatch`. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat(editor): delete-word and delete-subword"`.

Gate: run `cargo xtask check` (green before next task).

---

## Workstream B: Indentation (Feature 2)

### Task B1: `edit_ops` module + `IndentConfig` + indent/outdent transforms [REVIEW]

**Files:**
- Create: `crates/text/src/edit_ops.rs`
- Modify: `crates/text/src/lib.rs` (`mod edit_ops; pub use edit_ops::{...};`)
- Create: `crates/syntax/src/lang_config.rs` (`IndentConfig` only, for now)
- Modify: `crates/syntax/src/lib.rs` (`mod lang_config; pub use lang_config::IndentConfig;`)
- Test: `crates/text/src/edit_ops.rs`

- [ ] Step: create `edit_ops.rs` with the failing test.
```rust
//! Pure line/word/case/comment/indent transforms. Each returns a `Transaction` built through
//! `ChangeSet::replace` over a single contiguous byte span (the single `Buffer::apply` chokepoint).
use crate::{Buffer, Origin, Selection, SelectionRange, TextError, Transaction};

/// The byte span `[start, end)` covering every line the selection touches, plus the row indices.
fn line_block(buf: &Buffer, sel: &Selection) -> (usize, usize, usize, usize) {
    let r = sel.primary();
    let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    let first = buf.byte_to_point(lo).row;
    let last = buf.byte_to_point(hi).row;
    let start = buf.point_to_byte(lini_core::Point { row: first, col: 0 });
    let end = if last + 1 < buf.len_lines() {
        buf.point_to_byte(lini_core::Point { row: last + 1, col: 0 })
    } else { buf.len_bytes() };
    (start, end, first, last)
}

/// Indent every line the selection touches by one unit.
pub fn indent_lines(buf: &Buffer, sel: &Selection, use_spaces: bool, tab_width: usize) -> Result<Transaction, TextError> {
    let (start, end, _f, _l) = line_block(buf, sel);
    let block: String = buf.byte_slice(start..end).chunks().collect();
    let unit = if use_spaces { " ".repeat(tab_width) } else { "\t".to_string() };
    let mut out = String::with_capacity(block.len());
    for (i, line) in block.split_inclusive('\n').enumerate() {
        if i > 0 || !line.is_empty() { out.push_str(&unit); }
        out.push_str(line);
    }
    let mut tx = Transaction::edit(buf.len_bytes(), start..end, &out, Origin::Command)?;
    tx.selection = Some(Selection::new(vec![SelectionRange { anchor: start, head: start + out.len() }], 0));
    Ok(tx)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    #[test]
    fn indent_adds_one_unit_per_line() {
        let mut b = Buffer::new("a\nb");
        let sel = Selection::new(vec![SelectionRange { anchor: 0, head: 3 }], 0);
        let tx = indent_lines(&b, &sel, true, 2).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "  a\n  b");
    }
}
```
- [ ] Step: wire `mod edit_ops; pub use edit_ops::{indent_lines, outdent_lines, tab_insert};` in `crates/text/src/lib.rs` (add stubs returning `unimplemented!` only if needed to compile — prefer implementing outdent/tab now).
- [ ] Step: run — `cargo test -p lini-text indent_adds_one_unit_per_line`. Expected: FAIL then, after impl, structure exists. Run again Expected: PASS.
- [ ] Step: add `outdent_lines` + `tab_insert` + `IndentConfig` (in `syntax/src/lang_config.rs`).
```rust
// syntax/src/lang_config.rs
//! Per-language indent/comment configuration (this area owns it). Pure data; the transforms in
//! `lini_text` receive these as plain params so `text` stays language-agnostic.
use crate::LanguageId;

/// Indentation settings for a language (soft vs hard tabs, tab width).
#[derive(Debug, Clone, Copy)]
pub struct IndentConfig { pub use_spaces: bool, pub tab_width: usize, pub colon_blocks: bool }
impl Default for IndentConfig {
    fn default() -> Self { Self { use_spaces: true, tab_width: 4, colon_blocks: false } }
}
/// The indent config for `lang` (Python/YAML use colon blocks; the Go family uses hard tabs).
pub fn indent_config(lang: LanguageId) -> IndentConfig {
    match lang {
        LanguageId::Go => IndentConfig { use_spaces: false, tab_width: 4, colon_blocks: false },
        LanguageId::Python => IndentConfig { use_spaces: true, tab_width: 4, colon_blocks: true },
        _ => IndentConfig::default(),
    }
}
```
```rust
// text/src/edit_ops.rs
/// Remove up to one unit of leading whitespace from every touched line.
pub fn outdent_lines(buf: &Buffer, sel: &Selection, tab_width: usize) -> Result<Transaction, TextError> {
    let (start, end, _f, _l) = line_block(buf, sel);
    let block: String = buf.byte_slice(start..end).chunks().collect();
    let mut out = String::with_capacity(block.len());
    for line in block.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix('\t') { out.push_str(rest); continue; }
        let spaces = line.chars().take_while(|c| *c == ' ').count().min(tab_width);
        out.push_str(&line[spaces..]);
    }
    let mut tx = Transaction::edit(buf.len_bytes(), start..end, &out, Origin::Command)?;
    tx.selection = Some(Selection::new(vec![SelectionRange { anchor: start, head: start + out.len() }], 0));
    Ok(tx)
}

/// Insert a Tab at the caret (or indent the block when a selection spans lines).
pub fn tab_insert(buf: &Buffer, sel: &Selection, use_spaces: bool, tab_width: usize) -> Result<Transaction, TextError> {
    let r = sel.primary();
    if r.anchor != r.head { return indent_lines(buf, sel, use_spaces, tab_width); }
    let unit = if use_spaces {
        let col = r.head - buf.line_start(r.head);
        " ".repeat(tab_width - (col % tab_width))
    } else { "\t".to_string() };
    Transaction::edit(buf.len_bytes(), r.head..r.head, &unit, Origin::Type)
}
```
- [ ] Step: add tests `outdent_removes_one_unit` and `tab_insert_aligns_to_stop`; run — `cargo test -p lini-text -- edit_ops`. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat(text,syntax): edit_ops module + IndentConfig + indent/outdent/tab_insert"`.

Gate: run `cargo xtask check` (green before next task).

### Task B2: wire Tab / Shift-Tab into the editor

**Files:**
- Modify: `crates/editor/src/input.rs` (`actions!`: `Tab, Outdent`; `bind_command`)
- Modify: `crates/editor/src/view.rs` (fields `indent_cfg`; `on_tab`, `on_outdent`; `.on_action`; `on_key_down` must NOT insert a literal tab)
- Modify: `crates/commands/keymaps/default.toml`
- Test: `crates/editor/src/view.rs`

- [ ] Step: add `indent_cfg: lini_syntax::IndentConfig` to `EditorView`, defaulting via `with_language` from `language.map(indent_config).unwrap_or_default()`.
- [ ] Step: write the failing dispatch test.
```rust
#[gpui::test]
fn tab_inserts_spaces_via_dispatch(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.bind_keys(default_keymap()));
    let doc = cx.new(|_cx| Document::from_str("x"));
    doc.update(cx, |d, _| d.set_selection(Selection::cursor(0)));
    let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
    vcx.focus(&view); vcx.run_until_parked();
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "    x");
}
```
- [ ] Step: run — `cargo test -p lini-editor tab_inserts_spaces_via_dispatch`. Expected: FAIL.
- [ ] Step: implement `on_tab`/`on_outdent` (call `edit_with(|b, s| edit_ops::tab_insert(b, s, cfg.use_spaces, cfg.tab_width), cx)` — capture `cfg` before the closure), register `.on_action`, add `Tab`/`Outdent` actions + `bind_command`, add `default.toml` rows (`tab`→`editor.tab`, `shift-tab`→`editor.outdent`).
- [ ] Step: run — `cargo test -p lini-editor tab_inserts_spaces_via_dispatch`. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat(editor): Tab/Shift-Tab indent handling"`.

Gate: run `cargo xtask check` (green before next task).

---

## Workstream C: Auto-indent on newline (Feature 3)

### Task C1: `newline_with_indent` pure transform

**Files:**
- Modify: `crates/text/src/edit_ops.rs`
- Test: `crates/text/src/edit_ops.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn newline_continues_indent_and_opens_block() {
    let mut b = Buffer::new("    foo {");
    let sel = Selection::cursor(9); // end of line, right of '{'
    let tx = newline_with_indent(&b, &sel, true, 4, true).unwrap();
    b.apply(tx).unwrap();
    assert_eq!(b.text(), "    foo {\n        "); // 4 continued + 4 extra
}
```
- [ ] Step: run — `cargo test -p lini-text newline_continues_indent_and_opens_block`. Expected: FAIL.
- [ ] Step: minimal implementation.
```rust
/// A newline that continues the current line's leading whitespace, adding one unit after an
/// opener (`{`/`(`/`[`, or a trailing `:` when `colon_blocks`).
pub fn newline_with_indent(
    buf: &Buffer, sel: &Selection, use_spaces: bool, tab_width: usize, colon_blocks: bool,
) -> Result<Transaction, TextError> {
    let r = sel.primary();
    let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    let ls = buf.line_start(lo);
    let line_to_caret: String = buf.byte_slice(ls..lo).chunks().collect();
    let indent: String = line_to_caret.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let unit = if use_spaces { " ".repeat(tab_width) } else { "\t".to_string() };
    let before = line_to_caret.trim_end();
    let opener = matches!(before.chars().last(), Some('{') | Some('(') | Some('['))
        || (colon_blocks && before.ends_with(':'));
    let insert = if opener { format!("\n{indent}{unit}") } else { format!("\n{indent}") };
    let mut tx = Transaction::edit(buf.len_bytes(), lo..hi, &insert, Origin::Type)?;
    let caret = lo + insert.len();
    tx.selection = Some(Selection::new(vec![SelectionRange { anchor: caret, head: caret }], 0));
    Ok(tx)
}
```
- [ ] Step: run — `cargo test -p lini-text newline_continues_indent_and_opens_block`. Expected: PASS.
- [ ] Step: add a proptest `newline_indent_matches_source_ws` (result line's leading ws equals source's up to caret, plus unit iff opener) over `[ a-z{}():\n]{0,30}`. Run. Expected: PASS.
- [ ] Step: commit — `git add crates/text/src/edit_ops.rs && git commit -m "feat(text): newline_with_indent (auto-indent heuristic)"`.

Gate: run `cargo xtask check` (green before next task).

### Task C2: wire auto-indent into `InsertNewline`

**Files:**
- Modify: `crates/editor/src/view.rs` (`on_insert_newline` uses `newline_with_indent`; view already stores `indent_cfg` from B2)
- Test: `crates/editor/src/view.rs`

- [ ] Step: write the failing dispatch test.
```rust
#[gpui::test]
fn enter_auto_indents_via_dispatch(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.bind_keys(default_keymap()));
    let doc = cx.new(|_cx| Document::from_str("    ab"));
    doc.update(cx, |d, _| d.set_selection(Selection::cursor(6)));
    let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
    vcx.focus(&view); vcx.run_until_parked();
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "    ab\n    ");
}
```
- [ ] Step: run — `cargo test -p lini-editor enter_auto_indents_via_dispatch`. Expected: FAIL.
- [ ] Step: change `on_insert_newline` body.
```rust
let cfg = self.indent_cfg;
self.edit_with(
    move |buf, sel| lini_text::newline_with_indent(buf, sel, cfg.use_spaces, cfg.tab_width, cfg.colon_blocks),
    cx,
);
```
- [ ] Step: run — `cargo test -p lini-editor enter_auto_indents_via_dispatch`. Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/view.rs && git commit -m "feat(editor): auto-indent on Enter"`.

Gate: run `cargo xtask check` (green before next task).

---

## Workstream D: Line operations (Feature 4)

### Task D1: move line up/down [REVIEW]

**Files:**
- Modify: `crates/text/src/edit_ops.rs` (`LineDir`, `move_lines`)
- Modify: `crates/editor/src/input.rs` (`MoveLineUp/Down` actions + `bind_command`), `view.rs` (handlers + `.on_action`), `default.toml`
- Test: `crates/text/src/edit_ops.rs`, `crates/editor/src/view.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn move_line_down_swaps_with_next() {
    let mut b = Buffer::new("a\nb\nc");
    let sel = Selection::cursor(0); // row 0 ("a")
    let tx = move_lines(&b, &sel, LineDir::Down).unwrap();
    b.apply(tx).unwrap();
    assert_eq!(b.text(), "b\na\nc");
}
```
- [ ] Step: run — `cargo test -p lini-text move_line_down_swaps_with_next`. Expected: FAIL.
- [ ] Step: minimal implementation.
```rust
/// Direction for line-wise operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineDir { Up, Down }

/// Swap the selection's line block with the neighboring row in `dir`. No-op at the boundary.
pub fn move_lines(buf: &Buffer, sel: &Selection, dir: LineDir) -> Result<Transaction, TextError> {
    let (start, end, first, last) = line_block(buf, sel);
    let n = buf.len_lines();
    match dir {
        LineDir::Up if first == 0 => Transaction::edit(buf.len_bytes(), start..start, "", Origin::Command),
        LineDir::Down if last + 1 >= n => Transaction::edit(buf.len_bytes(), start..start, "", Origin::Command),
        LineDir::Up => {
            let prev_start = buf.point_to_byte(lini_core::Point { row: first - 1, col: 0 });
            let block: String = buf.byte_slice(start..end).chunks().collect();
            let prev: String = buf.byte_slice(prev_start..start).chunks().collect();
            // block currently ends the doc? ensure the moved prev line keeps its terminator.
            let (b_body, moved) = normalize_swap(&block, &prev);
            let mut tx = Transaction::edit(buf.len_bytes(), prev_start..end, &format!("{b_body}{moved}"), Origin::Command)?;
            let shift = start - prev_start;
            tx.selection = Some(shift_selection(sel, -(shift as isize)));
            Ok(tx)
        }
        LineDir::Down => {
            let next_end = if last + 2 < n { buf.point_to_byte(lini_core::Point { row: last + 2, col: 0 }) } else { buf.len_bytes() };
            let block: String = buf.byte_slice(start..end).chunks().collect();
            let next: String = buf.byte_slice(end..next_end).chunks().collect();
            let (n_body, moved) = normalize_swap(&next, &block);
            let mut tx = Transaction::edit(buf.len_bytes(), start..next_end, &format!("{n_body}{moved}"), Origin::Command)?;
            let shift = next.len();
            tx.selection = Some(shift_selection(sel, shift as isize));
            Ok(tx)
        }
    }
}
```
Add helper `normalize_swap` (guarantees both fragments carry a trailing `\n`, moving the sole terminator to the fragment that becomes non-final) and `shift_selection` (offsets the primary range by a signed delta, clamped). Keep both `fn` private in `edit_ops`.
- [ ] Step: run — `cargo test -p lini-text move_line_down_swaps_with_next` + a `move_line_up_at_top_is_noop` test. Expected: PASS.
- [ ] Step: wire `MoveLineUp/MoveLineDown` (actions, `bind_command`, `on_*` calling `edit_with`, `.on_action`, `default.toml` `alt-up`/`alt-down`).
- [ ] Step: add dispatch test `move_line_down_via_dispatch` (`simulate_keystrokes("alt-down")`). Run. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat: move line up/down"`.

Gate: run `cargo xtask check` (green before next task).

### Task D2: duplicate line up/down

**Files:**
- Modify: `crates/text/src/edit_ops.rs` (`duplicate_lines`)
- Modify: `crates/editor/src/input.rs`, `view.rs`, `default.toml`
- Test: `crates/text/src/edit_ops.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn duplicate_line_down_copies_block() {
    let mut b = Buffer::new("a\nb");
    let sel = Selection::cursor(0);
    let tx = duplicate_lines(&b, &sel, LineDir::Down).unwrap();
    b.apply(tx).unwrap();
    assert_eq!(b.text(), "a\na\nb");
}
```
- [ ] Step: run — `cargo test -p lini-text duplicate_line_down_copies_block`. Expected: FAIL.
- [ ] Step: implement.
```rust
/// Duplicate the selection's line block above/below itself.
pub fn duplicate_lines(buf: &Buffer, sel: &Selection, dir: LineDir) -> Result<Transaction, TextError> {
    let (start, end, _f, last) = line_block(buf, sel);
    let mut block: String = buf.byte_slice(start..end).chunks().collect();
    let final_line = last + 1 >= buf.len_lines();
    if final_line && !block.ends_with('\n') { block.push('\n'); } // synthesize a break between copies
    let (at, caret_shift) = match dir {
        LineDir::Up => (start, 0isize),
        LineDir::Down => (start, block.len() as isize),
    };
    let mut tx = Transaction::edit(buf.len_bytes(), at..at, &block, Origin::Command)?;
    tx.selection = Some(shift_selection(sel, caret_shift));
    Ok(tx)
}
```
- [ ] Step: run — `cargo test -p lini-text duplicate_line_down_copies_block`. Expected: PASS.
- [ ] Step: wire `DuplicateLineUp/Down` (`shift-alt-up`/`shift-alt-down`), add dispatch test, run. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat: duplicate line up/down"`.

Gate: run `cargo xtask check` (green before next task).

### Task D3: delete line

**Files:**
- Modify: `crates/text/src/edit_ops.rs` (`delete_lines`)
- Modify: `crates/editor/src/input.rs`, `view.rs`, `default.toml`
- Test: `crates/text/src/edit_ops.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn delete_line_removes_the_block() {
    let mut b = Buffer::new("a\nb\nc");
    let sel = Selection::cursor(2); // row 1 ("b")
    let tx = delete_lines(&b, &sel).unwrap();
    b.apply(tx).unwrap();
    assert_eq!(b.text(), "a\nc");
}
```
- [ ] Step: run — `cargo test -p lini-text delete_line_removes_the_block`. Expected: FAIL.
- [ ] Step: implement (`delete_lines`: remove `start..end`; if it was the final block with no trailing `\n`, also consume the preceding `\n`; caret to `start` clamped).
- [ ] Step: run — Expected: PASS.
- [ ] Step: wire `DeleteLine` (`cmd-shift-k`), dispatch test, run. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat: delete line"`.

Gate: run `cargo xtask check` (green before next task).

### Task D4: copy line up/down (duplicate-and-move-caret variant)

**Files:**
- Modify: `crates/text/src/edit_ops.rs` (`copy_line` = `duplicate_lines` with caret onto the copy)
- Modify: `crates/editor/src/input.rs`, `view.rs`, `default.toml`
- Test: `crates/text/src/edit_ops.rs`

- [ ] Step: write the failing test `copy_line_up_moves_caret_to_copy` (assert text duplicated AND `tx.selection` head sits on the upper copy).
- [ ] Step: run — Expected: FAIL.
- [ ] Step: implement `copy_line(buf, sel, dir)` delegating to `duplicate_lines` but overriding `tx.selection` so the caret lands on the copy in `dir`.
- [ ] Step: run — Expected: PASS.
- [ ] Step: wire `CopyLineUp/Down` (palette; optional `shift-alt-up/down` already used by duplicate, so keep copy palette-only), dispatch test via direct `edit_with` call, run. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat: copy line up/down"`.

Gate: run `cargo xtask check` (green before next task).

### Task D5: join lines

**Files:**
- Modify: `crates/text/src/edit_ops.rs` (`join_lines`)
- Modify: `crates/editor/src/input.rs`, `view.rs`, `default.toml`
- Test: `crates/text/src/edit_ops.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn join_collapses_break_to_single_space() {
    let mut b = Buffer::new("foo\n   bar");
    let sel = Selection::new(vec![SelectionRange { anchor: 0, head: 10 }], 0);
    let tx = join_lines(&b, &sel).unwrap();
    b.apply(tx).unwrap();
    assert_eq!(b.text(), "foo bar");
}
```
- [ ] Step: run — Expected: FAIL.
- [ ] Step: implement (`join_lines`: over the line block, for each interior terminator, trim the trailing ws of the left and leading ws of the right, join with a single space; a bare caret joins the current line with the next).
- [ ] Step: run — Expected: PASS.
- [ ] Step: wire `JoinLines` (`ctrl-shift-j`), dispatch test, run. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat: join lines"`.

Gate: run `cargo xtask check` (green before next task).

---

## Workstream E: Line filters (Feature 5)

### Task E1: sort lines (asc/desc)

**Files:**
- Modify: `crates/text/src/edit_ops.rs` (`sort_lines`, private `split_block_lines`/`join_block_lines` helpers)
- Modify: `crates/editor/src/input.rs`, `view.rs`, `default.toml`
- Test: `crates/text/src/edit_ops.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn sort_lines_ascending() {
    let mut b = Buffer::new("banana\napple\ncherry");
    let sel = Selection::new(vec![SelectionRange { anchor: 0, head: b.len_bytes() }], 0);
    let tx = sort_lines(&b, &sel, true).unwrap();
    b.apply(tx).unwrap();
    assert_eq!(b.text(), "apple\nbanana\ncherry");
}
```
- [ ] Step: run — Expected: FAIL.
- [ ] Step: implement. Add helpers that split the block into `(content, terminator)` rows (terminator via `line_end`/`line_start`) and rejoin, so the final line's missing terminator is handled. `sort_lines` sorts contents, then re-emits terminators positionally (the last row keeps "no terminator" if the original block had none).
```rust
/// Sort the selection's lines lexicographically (ascending or descending).
pub fn sort_lines(buf: &Buffer, sel: &Selection, ascending: bool) -> Result<Transaction, TextError> {
    let (start, end, _f, _l) = line_block(buf, sel);
    let block: String = buf.byte_slice(start..end).chunks().collect();
    let trailing_nl = block.ends_with('\n');
    let mut rows: Vec<&str> = block.split('\n').collect();
    if trailing_nl { rows.pop(); } // drop the empty tail from the final '\n'
    rows.sort();
    if !ascending { rows.reverse(); }
    let mut out = rows.join("\n");
    if trailing_nl { out.push('\n'); }
    let mut tx = Transaction::edit(buf.len_bytes(), start..end, &out, Origin::Command)?;
    tx.selection = Some(Selection::new(vec![SelectionRange { anchor: start, head: start + out.len() }], 0));
    Ok(tx)
}
```
- [ ] Step: run — Expected: PASS.
- [ ] Step: add a proptest `sort_matches_vec_oracle` (split on `\n`, sort a `Vec<&str>`, compare) over `"[a-c\n]{0,20}"`. Run. Expected: PASS.
- [ ] Step: wire `SortLinesAsc/Desc` (palette-only), dispatch test via direct call, run. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat: sort lines asc/desc"`.

Gate: run `cargo xtask check` (green before next task).

### Task E2: reverse lines

**Files:**
- Modify: `crates/text/src/edit_ops.rs` (`reverse_lines`), `crates/editor/src/input.rs`, `view.rs`, `default.toml`
- Test: `crates/text/src/edit_ops.rs`

- [ ] Step: write the failing test `reverse_lines_flips_order` (`"a\nb\nc"` → `"c\nb\na"`).
- [ ] Step: run — Expected: FAIL.
- [ ] Step: implement `reverse_lines` reusing the split/join helpers from E1 (`rows.reverse()`).
- [ ] Step: run — Expected: PASS.
- [ ] Step: wire `ReverseLines` (palette), run. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat: reverse lines"`.

Gate: run `cargo xtask check` (green before next task).

### Task E3: remove duplicate lines

**Files:**
- Modify: `crates/text/src/edit_ops.rs` (`dedup_lines`), `crates/editor/src/input.rs`, `view.rs`, `default.toml`
- Test: `crates/text/src/edit_ops.rs`

- [ ] Step: write the failing test `dedup_removes_repeats` (`"a\na\nb\na"` → `"a\nb"`, global first-wins).
- [ ] Step: run — Expected: FAIL.
- [ ] Step: implement `dedup_lines` (retain first occurrence via a `HashSet<&str>` over the split rows, preserve order).
- [ ] Step: run — Expected: PASS.
- [ ] Step: wire `DedupLines` (palette), run. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat: remove duplicate lines"`.

Gate: run `cargo xtask check` (green before next task).

### Task E4: trim trailing whitespace

**Files:**
- Modify: `crates/text/src/edit_ops.rs` (`trim_trailing_whitespace`), `crates/editor/src/input.rs`, `view.rs`, `default.toml`
- Test: `crates/text/src/edit_ops.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn trim_strips_line_trailing_ws_only() {
    let mut b = Buffer::new("a  \nb\t\nc");
    let tx = trim_trailing_whitespace(&b).unwrap();
    b.apply(tx).unwrap();
    assert_eq!(b.text(), "a\nb\nc");
}
```
- [ ] Step: run — Expected: FAIL.
- [ ] Step: implement (`trim_trailing_whitespace(buf)`: whole doc; for each line trim trailing `' '`/`'\t'` before the terminator; rebuild; returns an identity `replace` when already clean so `edit_with` skips it). Signature takes only `&Buffer`.
- [ ] Step: run — Expected: PASS. Add `trim_is_noop_when_clean` test asserting `tx.changes.is_identity()`.
- [ ] Step: wire `TrimTrailingWhitespace` (palette), `on_*` calls `edit_with(|b, _| edit_ops::trim_trailing_whitespace(b), cx)`, run. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat: trim trailing whitespace"`.

Gate: run `cargo xtask check` (green before next task).

### Task E5: insert final newline

**Files:**
- Modify: `crates/text/src/edit_ops.rs` (`insert_final_newline`), `crates/editor/src/input.rs`, `view.rs`, `default.toml`
- Test: `crates/text/src/edit_ops.rs`

- [ ] Step: write the failing test `final_newline_appends_one` (`"abc"` → `"abc\n"`, and `"abc\n"` stays `is_identity`).
- [ ] Step: run — Expected: FAIL.
- [ ] Step: implement `insert_final_newline(buf)` (append `"\n"` at `len_bytes()` iff the last byte isn't already `\n` and the doc is non-empty; else identity).
- [ ] Step: run — Expected: PASS.
- [ ] Step: wire `InsertFinalNewline` (palette), run. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat: insert final newline"`.

Gate: run `cargo xtask check` (green before next task).

---

## Workstream F: Case, transpose, smart-home, open-line (Feature 6)

### Task F1: case transforms (upper/lower/title/snake/camel) [REVIEW]

**Files:**
- Modify: `crates/text/src/edit_ops.rs` (`CaseKind`, `transform_case`)
- Modify: `crates/editor/src/input.rs`, `view.rs`, `default.toml`
- Test: `crates/text/src/edit_ops.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn case_transforms_selection_or_word() {
    let mut b = Buffer::new("fooBar");
    let sel = Selection::cursor(0); // no selection → word under caret
    let up = transform_case(&b, &sel, CaseKind::Upper).unwrap();
    b.apply(up).unwrap();
    assert_eq!(b.text(), "FOOBAR");
    let mut b2 = Buffer::new("foo_bar");
    let sel2 = Selection::new(vec![SelectionRange { anchor: 0, head: 7 }], 0);
    let cam = transform_case(&b2, &sel2, CaseKind::Camel).unwrap();
    b2.apply(cam).unwrap();
    assert_eq!(b2.text(), "fooBar");
}
```
- [ ] Step: run — `cargo test -p lini-text case_transforms_selection_or_word`. Expected: FAIL.
- [ ] Step: minimal implementation.
```rust
/// Case transform kinds.
#[derive(Debug, Clone, Copy)] pub enum CaseKind { Upper, Lower, Title, Snake, Camel }

/// The target span: the selection when non-empty, else the word under the caret (via the classifier).
fn case_span(buf: &Buffer, sel: &Selection) -> (usize, usize) {
    let r = sel.primary(); let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    if lo != hi { return (lo, hi); }
    (buf.prev_word_boundary(buf.next_word_boundary(lo)), buf.next_word_boundary(buf.prev_word_boundary(lo)))
}

/// Transform the case of the selection (or the word under the caret).
pub fn transform_case(buf: &Buffer, sel: &Selection, kind: CaseKind) -> Result<Transaction, TextError> {
    let (lo, hi) = case_span(buf, sel);
    let src: String = buf.byte_slice(lo..hi).chunks().collect();
    let out = match kind {
        CaseKind::Upper => src.to_uppercase(),
        CaseKind::Lower => src.to_lowercase(),
        CaseKind::Title => title_case(&src),
        CaseKind::Snake => to_snake(&src),
        CaseKind::Camel => to_camel(&src),
    };
    let mut tx = Transaction::edit(buf.len_bytes(), lo..hi, &out, Origin::Command)?;
    tx.selection = Some(Selection::new(vec![SelectionRange { anchor: lo, head: lo + out.len() }], 0));
    Ok(tx)
}
```
Add private `title_case`, `to_snake`, `to_camel` helpers (token split via `classify`/`subword_break` logic; snake inserts `_` at humps + lowercases; camel drops `_` + upper-cases the following letter).
- [ ] Step: run — Expected: PASS.
- [ ] Step: add proptests `snake_camel_round_trip` (`to_camel(to_snake(x)) == x` for `[a-z][a-zA-Z0-9]{0,10}`) and `upper_lower_idempotent`. Run. Expected: PASS.
- [ ] Step: wire `UpperCase/LowerCase/TitleCase/SnakeCase/CamelCase` (palette), `on_*` handlers, run. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat: case transforms (upper/lower/title/snake/camel)"`.

Gate: run `cargo xtask check` (green before next task).

### Task F2: transpose

**Files:**
- Modify: `crates/text/src/edit_ops.rs` (`transpose`), `crates/editor/src/input.rs`, `view.rs`, `default.toml`
- Test: `crates/text/src/edit_ops.rs`

- [ ] Step: write the failing test `transpose_swaps_graphemes` (`"ab"` caret at 1 → `"ba"`, caret at 2).
- [ ] Step: run — Expected: FAIL.
- [ ] Step: implement `transpose` (let `hi = head`, `lo = prev_grapheme_boundary(hi)`, `mid = prev_grapheme_boundary(lo)`; replace `mid..hi` with `graph(lo..hi)+graph(mid..lo)`; caret to `hi`; no-op at doc start/end).
- [ ] Step: run — Expected: PASS.
- [ ] Step: wire `Transpose` (`ctrl-t`), dispatch test, run. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat: transpose characters"`.

Gate: run `cargo xtask check` (green before next task).

### Task F3: smart-home

**Files:**
- Modify: `crates/editor/src/input.rs` (`smart_home` fn; rebind `on_line_start` handler to it)
- Modify: `crates/editor/src/view.rs` (`on_line_start` calls `smart_home`)
- Test: `crates/editor/src/input.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn smart_home_toggles_first_nonws_and_col0() {
    let b = Buffer::new("    foo");
    let at_end = Selection::cursor(7);
    // first press → first non-ws (byte 4)
    assert_eq!(smart_home(&b, &at_end).primary().head, 4);
    let at_first = Selection::cursor(4);
    // already at first non-ws → col 0
    assert_eq!(smart_home(&b, &at_first).primary().head, 0);
}
```
- [ ] Step: run — Expected: FAIL.
- [ ] Step: implement.
```rust
/// Smart-home (WLE-D10): toggle between the first non-whitespace column and column 0.
pub fn smart_home(buf: &Buffer, sel: &Selection) -> Selection {
    let head = sel.primary().head;
    let ls = buf.line_start(head);
    let le = buf.line_end(head);
    let line: String = buf.byte_slice(ls..le).chunks().collect();
    let first_nonws = ls + line.chars().take_while(|c| c.is_whitespace()).map(|c| c.len_utf8()).sum::<usize>();
    let target = if head == first_nonws { ls } else { first_nonws };
    Selection::new(vec![SelectionRange { anchor: target, head: target }], 0)
}
```
- [ ] Step: run — Expected: PASS.
- [ ] Step: point `on_line_start` at `crate::input::smart_home` (keep the `editor.lineStart` binding). Add dispatch test `home_smart_via_dispatch`. Run. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat: smart-home (first-non-ws ↔ col 0)"`.

Gate: run `cargo xtask check` (green before next task).

### Task F4: insert line above/below

**Files:**
- Modify: `crates/text/src/edit_ops.rs` (`insert_line_above`, `insert_line_below`)
- Modify: `crates/editor/src/input.rs`, `view.rs`, `default.toml`
- Test: `crates/text/src/edit_ops.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn insert_line_below_opens_indented_line() {
    let mut b = Buffer::new("  foo");
    let sel = Selection::cursor(2); // anywhere on the line
    let tx = insert_line_below(&b, &sel, true, 4).unwrap();
    b.apply(tx).unwrap();
    assert_eq!(b.text(), "  foo\n  "); // continues the line's indent
}
```
- [ ] Step: run — Expected: FAIL.
- [ ] Step: implement `insert_line_below`/`insert_line_above` (compute the current line's leading indent; below → insert `"\n"+indent` at `line_end`; above → insert `indent+"\n"` at `line_start`; caret onto the new line's end).
- [ ] Step: run — Expected: PASS.
- [ ] Step: wire `InsertLineBelow` (`cmd-enter`) / `InsertLineAbove` (`cmd-shift-enter`), dispatch test, run. Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat: insert line above/below"`.

Gate: run `cargo xtask check` (green before next task).

---

## Workstream G: Toggle comments (Feature 7)

### Task G1: `CommentConfig` table + `toggle_line_comment` [REVIEW]

**Files:**
- Modify: `crates/syntax/src/lang_config.rs` (`CommentConfig`, `comment_config`)
- Modify: `crates/syntax/src/lib.rs` (`pub use lang_config::{CommentConfig, comment_config, indent_config};`)
- Modify: `crates/text/src/edit_ops.rs` (`toggle_line_comment`)
- Test: `crates/syntax/src/lang_config.rs`, `crates/text/src/edit_ops.rs`

- [ ] Step: write the failing config test (`lang_config.rs`).
```rust
#[test]
fn comment_tokens_per_language() {
    assert_eq!(comment_config(LanguageId::Rust).line, Some("//"));
    assert_eq!(comment_config(LanguageId::Python).line, Some("#"));
    assert_eq!(comment_config(LanguageId::Css).block, Some(("/*", "*/")));
}
```
- [ ] Step: run — `cargo test -p lini-syntax comment_tokens_per_language`. Expected: FAIL.
- [ ] Step: implement `CommentConfig` + `comment_config`.
```rust
/// Line/block comment delimiters for a language.
#[derive(Debug, Clone, Copy)]
pub struct CommentConfig { pub line: Option<&'static str>, pub block: Option<(&'static str, &'static str)> }
/// The comment delimiters for `lang`.
pub fn comment_config(lang: LanguageId) -> CommentConfig {
    use LanguageId::*;
    match lang {
        Rust | JavaScript | TypeScript | Tsx | Go | C | Php => CommentConfig { line: Some("//"), block: Some(("/*", "*/")) },
        Python => CommentConfig { line: Some("#"), block: None },
        Css => CommentConfig { line: None, block: Some(("/*", "*/")) },
        Html => CommentConfig { line: None, block: Some(("<!--", "-->")) },
        Json | Markdown => CommentConfig { line: None, block: None },
    }
}
```
- [ ] Step: run — Expected: PASS.
- [ ] Step: write the failing transform test (`edit_ops.rs`).
```rust
#[test]
fn toggle_line_comment_round_trips() {
    let mut b = Buffer::new("  foo\n  bar");
    let sel = Selection::new(vec![SelectionRange { anchor: 0, head: b.len_bytes() }], 0);
    let on = toggle_line_comment(&b, &sel, "//").unwrap();
    b.apply(on).unwrap();
    assert_eq!(b.text(), "  // foo\n  // bar");
    let sel2 = Selection::new(vec![SelectionRange { anchor: 0, head: b.len_bytes() }], 0);
    let off = toggle_line_comment(&b, &sel2, "//").unwrap();
    b.apply(off).unwrap();
    assert_eq!(b.text(), "  foo\n  bar");
}
```
- [ ] Step: run — `cargo test -p lini-text toggle_line_comment_round_trips`. Expected: FAIL.
- [ ] Step: implement `toggle_line_comment` (compute min indent of non-blank lines; if every non-blank line already starts with `token` after its indent → remove `token` + one optional following space; else insert `token+" "` at the min-indent column; single block `replace`).
- [ ] Step: run — Expected: PASS. Add a `toggle_line_comment_idempotent` proptest (`toggle∘toggle == identity` over `"[ a-z\n]{0,20}"`).
- [ ] Step: commit — `git add -A && git commit -m "feat(syntax,text): CommentConfig table + toggle_line_comment"`.

Gate: run `cargo xtask check` (green before next task).

### Task G2: `toggle_block_comment` + wire both comment actions

**Files:**
- Modify: `crates/text/src/edit_ops.rs` (`toggle_block_comment`)
- Modify: `crates/editor/src/view.rs` (add `comment: CommentConfig` field from `language`; `on_toggle_line_comment`, `on_toggle_block_comment`)
- Modify: `crates/editor/src/input.rs` (`ToggleLineComment, ToggleBlockComment` actions + `bind_command`)
- Modify: `crates/commands/keymaps/default.toml`
- Test: `crates/text/src/edit_ops.rs`, `crates/editor/src/view.rs`

- [ ] Step: write the failing test.
```rust
#[test]
fn toggle_block_comment_wraps_and_unwraps() {
    let mut b = Buffer::new("foo");
    let sel = Selection::new(vec![SelectionRange { anchor: 0, head: 3 }], 0);
    let on = toggle_block_comment(&b, &sel, "/*", "*/").unwrap();
    b.apply(on).unwrap();
    assert_eq!(b.text(), "/*foo*/");
    let sel2 = Selection::new(vec![SelectionRange { anchor: 0, head: b.len_bytes() }], 0);
    let off = toggle_block_comment(&b, &sel2, "/*", "*/").unwrap();
    b.apply(off).unwrap();
    assert_eq!(b.text(), "foo");
}
```
- [ ] Step: run — `cargo test -p lini-text toggle_block_comment_wraps_and_unwraps`. Expected: FAIL.
- [ ] Step: implement `toggle_block_comment` (if the selected span is already exactly `open..close`-wrapped, strip; else wrap `lo..hi` with `open`/`close`; a bare caret wraps the current line).
- [ ] Step: run — Expected: PASS.
- [ ] Step: add `comment: CommentConfig` to `EditorView` (from `language.map(comment_config).unwrap_or(CommentConfig { line: None, block: None })`); implement `on_toggle_line_comment` (resolve token: `comment.line.or(comment.block…)`; when both `None` → build an identity tx so `edit_with` skips it) and `on_toggle_block_comment`; register `.on_action`; add actions + `bind_command` + `default.toml` rows (`cmd-/`→`editor.toggleLineComment`, `shift-alt-a`→`editor.toggleBlockComment`).
- [ ] Step: add dispatch test `toggle_line_comment_via_dispatch` (open a Rust doc via `with_language(Some(LanguageId::Rust), …)`, `simulate_keystrokes("cmd-/")`, assert `// ` prefix). Run — Expected: PASS.
- [ ] Step: commit — `git add -A && git commit -m "feat(editor): toggle line/block comment"`.

Gate: run `cargo xtask check` (green before next task).

---

## Workstream H: Keymap guard + final review

### Task H1: extend the keymap migration snapshot + full regression

**Files:**
- Modify: `crates/editor/src/input.rs` or the existing keymap-oracle test location (the `default.toml` ↔ `default_keymap()` snapshot test)
- Test: wherever the migration oracle lives (search: `grep -rn "default_keymap" crates/*/src | grep -i test`)

- [ ] Step: write a failing assertion that every new `editor.*` command id added in Workstreams A–G appears in BOTH `default_keymap()` and `crates/commands/keymaps/default.toml` (extend the existing snapshot oracle set).
- [ ] Step: run the migration test — Expected: FAIL (new ids missing from one side).
- [ ] Step: reconcile any gaps (add missing rows/arms); run — Expected: PASS.
- [ ] Step: run the full gate — `cargo xtask check`. Expected: PASS (fmt + clippy + test + preflight all green; `text` coverage ≥ 90%).
- [ ] Step: self-review checklist — every one of the 7 features maps to a landed task (F1→A1-A4, F2→B1-B2, F3→C1-C2, F4→D1-D5, F5→E1-E5, F6→F1-F4, F7→G1-G2); no `unwrap`/`expect` outside tests; every action bound in both keymap sources.
- [ ] Step: commit — `git add -A && git commit -m "test: keymap migration guard covers all word/line-editing actions"`.

Gate: run `cargo xtask check` (green — final).
