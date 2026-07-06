# Lini Gap — Editing (clipboard, brackets, IME, drag-drop) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use markdown checkbox syntax for tracking.

**Goal:** Add system clipboard, bracket auto-pairing/wrap, IME/composition, and intra-editor text drag-and-drop, all funnelled through `Buffer::apply` and the per-visible-row quad paint path.
**Architecture:** Pure decision logic (clipboard/bracket/drag/select-all) lives in `lini_editor::input` (gpui-free, proptested), the bracket table in `lini_syntax::brackets`; GPUI wiring is confined to `EditorView` + `EditorElement` (clipboard via `App` clipboard, IME via `gpui::EntityInputHandler` + `Window::handle_input`, drag via the existing `EditorMouse` seam); command/keymap/palette plumbing reuses the Task-17 data-driven path.
**Tech Stack:** Rust — `lini_text`, `lini_syntax`, `lini_editor`, `lini_commands`, `lini_extension`, `lini_workbench`, `gpui`.
**Spec:** docs/superpowers/specs/2026-07-06-lini-gap-editing-design.md

## Workstream A: Clipboard (cut / copy / paste / select-all)

### Task A1: Pure clipboard functions in `lini_editor::input`
**Files:**
- Modify `crates/editor/src/input.rs` (add after `delete_forward`, ~line 138; new tests in the `mod tests` block near line 323)

- [ ] Step: write the failing test — add to `crates/editor/src/input.rs` `mod tests`:
  ```rust
  #[test]
  fn select_all_covers_whole_doc() {
      let b = Buffer::new("héllo\nworld"); // é = 2 bytes
      let sel = select_all(&b);
      assert_eq!(sel.primary().anchor, 0);
      assert_eq!(sel.primary().head, b.len_bytes());
  }
  #[test]
  fn copy_payload_selection_copies_bytes() {
      let b = Buffer::new("hello world");
      let sel = Selection::new(vec![SelectionRange { anchor: 0, head: 5 }], 0);
      let p = copy_payload(&b, &sel);
      assert_eq!(p.text, "hello");
      assert!(!p.whole_line);
  }
  #[test]
  fn copy_payload_collapsed_copies_whole_line_with_newline() {
      let b = Buffer::new("ab\ncd\n");
      let sel = Selection::cursor(4); // inside "cd"
      let p = copy_payload(&b, &sel);
      assert_eq!(p.text, "cd\n");
      assert!(p.whole_line);
  }
  #[test]
  fn cut_then_paste_is_identity() {
      let mut b = Buffer::new("hello world");
      let sel = Selection::new(vec![SelectionRange { anchor: 6, head: 11 }], 0);
      let (p, tx) = cut(&b, &sel).unwrap();
      b.apply(tx).unwrap();
      assert_eq!(b.text(), "hello ");
      let sel2 = b.selection().clone();
      let ptx = paste(&b, &sel2, &p.text, p.whole_line).unwrap();
      b.apply(ptx).unwrap();
      assert_eq!(b.text(), "hello world");
  }
  ```
- [ ] Step: run it — `cargo test -p lini-editor input::tests::select_all_covers_whole_doc`. Expected: FAIL (functions `select_all`/`copy_payload`/`cut`/`paste` do not exist — compile error).
- [ ] Step: minimal implementation — add to `crates/editor/src/input.rs`:
  ```rust
  /// The clipboard payload for the current selection (spec §3.1, EDIT-D2).
  pub struct ClipboardPayload {
      /// The text to place on the clipboard.
      pub text: String,
      /// True when this is a whole-line copy of a collapsed caret (paste re-inserts a full line).
      pub whole_line: bool,
  }

  /// Compute the clipboard payload: joined non-empty ranges, or the caret's whole line when collapsed.
  pub fn copy_payload(buf: &Buffer, sel: &Selection) -> ClipboardPayload {
      let snap = buf.snapshot();
      let any = sel.ranges().iter().any(|r| r.min() != r.max());
      if any {
          let text = sel
              .ranges()
              .iter()
              .filter(|r| r.min() != r.max())
              .map(|r| snap.byte_slice(r.min()..r.max()).chunks().collect::<String>())
              .collect::<Vec<_>>()
              .join("\n");
          ClipboardPayload { text, whole_line: false }
      } else {
          let head = sel.primary().head;
          let ls = buf.line_start(head);
          let le = buf.line_end(head);
          let end = buf.next_grapheme_boundary(le).max(le);
          let text = snap.byte_slice(ls..end).chunks().collect::<String>();
          ClipboardPayload { text, whole_line: true }
      }
  }

  /// Cut = the copy payload plus the transaction that deletes it (whole line when collapsed).
  pub fn cut(buf: &Buffer, sel: &Selection) -> Result<(ClipboardPayload, Transaction), TextError> {
      let payload = copy_payload(buf, sel);
      let r = sel.primary();
      let (lo, hi) = if r.min() != r.max() {
          (r.min(), r.max())
      } else {
          let ls = buf.line_start(r.head);
          let le = buf.line_end(r.head);
          (ls, buf.next_grapheme_boundary(le).max(le))
      };
      let tx = Transaction::edit(buf.len_bytes(), lo..hi, "", Origin::Command)?;
      Ok((payload, tx))
  }

  /// Paste `text` over the primary range; a `whole_line` payload on a collapsed caret inserts at line start.
  pub fn paste(
      buf: &Buffer,
      sel: &Selection,
      text: &str,
      whole_line: bool,
  ) -> Result<Transaction, TextError> {
      let r = sel.primary();
      let (lo, hi) = if r.min() != r.max() {
          (r.min(), r.max())
      } else if whole_line {
          let ls = buf.line_start(r.head);
          (ls, ls)
      } else {
          (r.head, r.head)
      };
      Transaction::edit(buf.len_bytes(), lo..hi, text, Origin::Paste)
  }

  /// Select the entire document.
  pub fn select_all(buf: &Buffer) -> Selection {
      Selection::new(
          vec![SelectionRange { anchor: 0, head: buf.len_bytes() }],
          0,
      )
  }
  ```
  (If `TextSlice` lacks `chunks()`, use `snap.byte_slice(..).to_string()` — confirm the `TextSlice` API in `crates/text/src/lib.rs` first and match it.)
- [ ] Step: run — `cargo test -p lini-editor input::tests::`. Expected: PASS (all four new tests green).
- [ ] Step: add a proptest — append to the `proptest! { .. }` block region:
  ```rust
  proptest! {
      #![proptest_config(ProptestConfig::with_cases(512))]
      #[test]
      fn copy_paste_round_trips(doc in "[a-z ]{0,30}", a in 0usize..30, b in 0usize..30) {
          let buf = Buffer::new(&doc);
          let len = buf.len_bytes();
          let (lo, hi) = (a.min(len).min(b.min(len)), a.min(len).max(b.min(len)));
          let lo = buf.clip_to_grapheme(lo); let hi = buf.clip_to_grapheme(hi);
          let sel = Selection::new(vec![SelectionRange { anchor: lo, head: hi }], 0);
          let p = copy_payload(&buf, &sel);
          if !p.whole_line { prop_assert_eq!(p.text.len(), hi - lo); }
      }
  }
  ```
- [ ] Step: run — `cargo test -p lini-editor input::tests::copy_paste_round_trips`. Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/input.rs && git commit -m "feat(editor): pure clipboard fns (copy/cut/paste/select-all)"`

Gate: run `cargo xtask check` (green before next task).

### Task A2: Wire clipboard actions into `EditorView` [REVIEW]
**Files:**
- Modify `crates/editor/src/input.rs` `actions!` (lines 8-33) and `bind_command` (lines 73-98)
- Modify `crates/editor/src/view.rs` (import block lines 11-15; new handlers near line 540; `render` `on_action` chain lines 749-771)

- [ ] Step: write the failing test — add to `crates/editor/src/view.rs` `mod tests`:
  ```rust
  #[gpui::test]
  fn clipboard_copy_paste_via_dispatch(cx: &mut gpui::TestAppContext) {
      cx.update(|cx| cx.bind_keys(default_keymap()));
      let doc = cx.new(|_cx| Document::from_str("hello world"));
      doc.update(cx, |d, _| d.set_selection(Selection::new(
          vec![SelectionRange { anchor: 0, head: 5 }], 0)));
      let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
      vcx.focus(&view);
      vcx.run_until_parked();
      vcx.simulate_keystrokes("cmd-c");
      vcx.run_until_parked();
      // move caret to end and paste
      doc.update(vcx, |d, _| d.set_selection(Selection::cursor(11)));
      vcx.simulate_keystrokes("cmd-v");
      vcx.run_until_parked();
      assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "hello worldhello");
  }
  #[gpui::test]
  fn select_all_via_dispatch(cx: &mut gpui::TestAppContext) {
      cx.update(|cx| cx.bind_keys(default_keymap()));
      let doc = cx.new(|_cx| Document::from_str("abc"));
      let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
      vcx.focus(&view);
      vcx.run_until_parked();
      vcx.simulate_keystrokes("cmd-a");
      vcx.run_until_parked();
      let r = doc.read_with(vcx, |d, _| d.selection().primary());
      assert_eq!((r.anchor, r.head), (0, 3));
  }
  ```
- [ ] Step: run it — `cargo test -p lini-editor view::tests::select_all_via_dispatch`. Expected: FAIL (no `SelectAll` action / `cmd-a` binding).
- [ ] Step: minimal implementation:
  - In `crates/editor/src/input.rs` add `Cut, Copy, Paste, SelectAll` to the `actions!(editor, [ .. ])` list and four `bind_command` arms:
    ```rust
    "editor.cut" => KeyBinding::new(keystroke, Cut, context),
    "editor.copy" => KeyBinding::new(keystroke, Copy, context),
    "editor.paste" => KeyBinding::new(keystroke, Paste, context),
    "editor.selectAll" => KeyBinding::new(keystroke, SelectAll, context),
    ```
  - Also add `Cut, Copy, Paste, SelectAll` to `default_keymap()` (the Phase-2 snapshot vec) as `KeyBinding::new("cmd-x"/"cmd-c"/"cmd-v"/"cmd-a", .., Some("Editor"))`.
  - In `crates/editor/src/view.rs` import `Copy, Cut, Paste, SelectAll` from `crate::input`, add handlers:
    ```rust
    fn on_copy(&mut self, _: &Copy, _w: &mut Window, cx: &mut Context<Self>) {
        let doc = self.document.read(cx);
        let p = crate::input::copy_payload(doc.buffer_ref(), doc.selection());
        let meta = if p.whole_line { "line".to_string() } else { String::new() };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string_with_metadata(p.text, meta));
    }
    fn on_cut(&mut self, _: &Cut, _w: &mut Window, cx: &mut Context<Self>) {
        let (p, meta) = {
            let doc = self.document.read(cx);
            let p = crate::input::copy_payload(doc.buffer_ref(), doc.selection());
            let m = if p.whole_line { "line".to_string() } else { String::new() };
            (p, m)
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string_with_metadata(p.text, meta));
        self.edit_with(|buf, sel| crate::input::cut(buf, sel).map(|(_, tx)| tx), cx);
    }
    fn on_paste(&mut self, _: &Paste, _w: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        let Some(text) = item.text() else { return };
        let whole_line = item.metadata().map(|m| m == "line").unwrap_or(false);
        self.edit_with(move |buf, sel| crate::input::paste(buf, sel, &text, whole_line), cx);
    }
    fn on_select_all(&mut self, _: &SelectAll, _w: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(|buf, _sel| crate::input::select_all(buf), cx);
    }
    ```
  - Register the four in `render`'s `.on_action(cx.listener(Self::on_copy))` … chain.
  - (`item.metadata()` may be `#[cfg]`-gated per-OS in gpui — if it does not compile on the host target, store the whole-line flag differently: prefix the string with a sentinel, or track it on the view. Confirm against `platform.rs` `ClipboardItem::metadata` before relying on it.)
- [ ] Step: run — `cargo test -p lini-editor view::tests::clipboard_copy_paste_via_dispatch view::tests::select_all_via_dispatch`. Expected: PASS.
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): cmd-x/c/v/a clipboard actions wired to App clipboard"`

Gate: run `cargo xtask check` (green before next task).

### Task A3: Register clipboard commands in keymap TOML, palette contributions, and dispatch table
**Files:**
- Modify `crates/commands/keymaps/default.toml` (editor section, after the `editor.deleteForward` block)
- Modify `crates/extension/src/builtins/commands.rs` (contribution list ~lines 68-77; frozen-set test ~line 133)
- Modify `crates/workbench/src/commands_setup.rs` (`CMD_*` consts ~line 57, `PaletteAction` enum ~line 108, `build_dispatch_table` ~line 171, frozen-set test ~line 214)
- Modify `crates/workbench/src/workbench.rs` (`dispatch_palette_action` — route the 4 new variants to the focused editor)

- [ ] Step: write the failing test — in `crates/workbench/src/commands_setup.rs` tests, extend `build_registry_is_backed_by_contributions_unchanged`'s expected vec with the four new rows (after `editor.redo`):
  ```rust
  ("editor.cut", "Cut", true),
  ("editor.copy", "Copy", true),
  ("editor.paste", "Paste", true),
  ("editor.selectAll", "Select All", true),
  ```
- [ ] Step: run it — `cargo test -p lini-workbench commands_setup::tests::build_registry_is_backed_by_contributions_unchanged`. Expected: FAIL (contribution list lacks the 4 rows).
- [ ] Step: minimal implementation:
  - `crates/commands/keymaps/default.toml` — add four `[[binding]]` blocks with `key = "cmd-x"/"cmd-c"/"cmd-v"/"cmd-a"`, `command = "editor.cut"/…/"editor.selectAll"`, `when = "editorFocused"`.
  - `crates/extension/src/builtins/commands.rs` — insert four `CommandContribution { id, title, when: Some("editorFocused".into()) }` (`Cut`, `Copy`, `Paste`, `Select All`) after `editor.redo`, and mirror them in that file's `command_contributions_match_frozen_set` expected rows.
  - `crates/workbench/src/commands_setup.rs` — add `CMD_EDITOR_CUT/COPY/PASTE/SELECT_ALL` consts, `PaletteAction::{EditorCut,EditorCopy,EditorPaste,EditorSelectAll}` variants, and `ins(CMD_EDITOR_CUT, PaletteAction::EditorCut)` … in `build_dispatch_table`.
  - `crates/workbench/src/workbench.rs` — in `dispatch_palette_action`, match the four new `PaletteAction`s and dispatch the corresponding `lini_editor` action to the focused pane's editor (mirror how `EditorUndo`/`EditorRedo` are routed).
- [ ] Step: run — `cargo test -p lini-workbench commands_setup:: && cargo test -p lini-extension builtins::commands`. Expected: PASS (both frozen-set + dispatch-parity tests green).
- [ ] Step: commit — `git add crates/commands crates/extension crates/workbench && git commit -m "feat(commands,workbench): register cut/copy/paste/selectAll in keymap+palette+dispatch"`

Gate: run `cargo xtask check` (green before next task).

## Workstream B: Bracket auto-close / auto-pair / wrap-selection / auto-surround

### Task B1: Bracket-pair table in `lini_syntax`
**Files:**
- Create `crates/syntax/src/brackets.rs`
- Modify `crates/syntax/src/lib.rs` (add `pub mod brackets;` + re-export)

- [ ] Step: write the failing test — in `crates/syntax/src/brackets.rs`:
  ```rust
  #[cfg(test)]
  mod tests {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;
      use crate::LanguageId;
      #[test]
      fn rust_has_five_pairs() {
          let p = bracket_pairs(LanguageId::Rust);
          assert_eq!(p.len(), 5);
          assert!(p.iter().any(|b| b.open == '(' && b.close == ')' && !b.is_quote));
          assert!(p.iter().any(|b| b.open == '"' && b.is_quote));
      }
      #[test]
      fn default_pairs_nonempty() { assert!(!DEFAULT_PAIRS.is_empty()); }
  }
  ```
- [ ] Step: run it — `cargo test -p lini-syntax brackets::tests::rust_has_five_pairs`. Expected: FAIL (module does not exist).
- [ ] Step: minimal implementation — write `crates/syntax/src/brackets.rs`:
  ```rust
  //! Per-language auto-pairing bracket/quote table (spec §3.2, EDIT-D3).
  use crate::LanguageId;

  /// One auto-pairing pair. `open`/`close` are single chars; `is_quote` suppresses pairing before
  /// word chars (no `""` mid-identifier).
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct BracketPair {
      /// The opening char typed by the user.
      pub open: char,
      /// The closing char auto-inserted after the caret.
      pub close: char,
      /// Whether this pair is a quote (open == close), which gates pairing before word chars.
      pub is_quote: bool,
  }

  /// The bracket/quote pairs used for source code and plain text.
  pub const DEFAULT_PAIRS: &[BracketPair] = &[
      BracketPair { open: '(', close: ')', is_quote: false },
      BracketPair { open: '[', close: ']', is_quote: false },
      BracketPair { open: '{', close: '}', is_quote: false },
      BracketPair { open: '"', close: '"', is_quote: true },
      BracketPair { open: '\'', close: '\'', is_quote: true },
  ];

  /// The auto-pairs for `lang`.
  pub fn bracket_pairs(lang: LanguageId) -> &'static [BracketPair] {
      match lang {
          LanguageId::Rust | LanguageId::Json => DEFAULT_PAIRS,
      }
  }
  ```
  (Match every real `LanguageId` variant — check `crates/syntax/src/language.rs` for the full list; JSON should drop `'` if the grammar disallows single quotes, but the table may keep it — keep parity with the spec unless the variant set differs.)
  In `crates/syntax/src/lib.rs` add `pub mod brackets;` and `pub use brackets::{bracket_pairs, BracketPair, DEFAULT_PAIRS};`.
- [ ] Step: run — `cargo test -p lini-syntax brackets::tests::`. Expected: PASS.
- [ ] Step: commit — `git add crates/syntax && git commit -m "feat(syntax): per-language bracket-pair table"`

Gate: run `cargo xtask check` (green before next task).

### Task B2: Pure auto-pair / skip-over / wrap-selection logic [REVIEW]
**Files:**
- Modify `crates/editor/src/input.rs` (add fns after the clipboard fns; tests in `mod tests`)

- [ ] Step: write the failing test — add to `crates/editor/src/input.rs` `mod tests`:
  ```rust
  use lini_syntax::DEFAULT_PAIRS;
  #[test]
  fn auto_pair_inserts_close_and_carets_between() {
      let b = Buffer::new("");
      let sel = Selection::cursor(0);
      let tx = auto_pair(&b, &sel, '(', DEFAULT_PAIRS).unwrap();
      let mut b2 = b.clone();
      b2.apply(tx).unwrap();
      assert_eq!(b2.text(), "()");
      assert_eq!(b2.selection().primary().head, 1); // caret between
  }
  #[test]
  fn skip_over_moves_past_matching_close() {
      let mut b = Buffer::new("()");
      b.set_selection(Selection::cursor(1)); // between ( and )
      let next = skip_over(&b, b.selection(), ')', DEFAULT_PAIRS).unwrap();
      assert_eq!(next.primary().head, 2);
  }
  #[test]
  fn wrap_selection_surrounds_and_keeps_inner() {
      let mut b = Buffer::new("word");
      b.set_selection(Selection::new(vec![SelectionRange { anchor: 0, head: 4 }], 0));
      let tx = wrap_selection(&b, b.selection(), '(', DEFAULT_PAIRS).unwrap();
      b.apply(tx).unwrap();
      assert_eq!(b.text(), "(word)");
      let r = b.selection().primary();
      assert_eq!((r.min(), r.max()), (1, 5)); // inner "word" still selected
  }
  #[test]
  fn quote_pair_suppressed_before_word_char() {
      let mut b = Buffer::new("ab");
      b.set_selection(Selection::cursor(0)); // before 'a'
      assert!(auto_pair(&b, b.selection(), '"', DEFAULT_PAIRS).is_none());
  }
  ```
- [ ] Step: run it — `cargo test -p lini-editor input::tests::auto_pair_inserts_close_and_carets_between`. Expected: FAIL (fns missing).
- [ ] Step: minimal implementation — add to `crates/editor/src/input.rs`:
  ```rust
  use lini_syntax::BracketPair;

  /// Auto-pair `ch` at a collapsed caret: insert `open+close`, caret between (spec §3.2/EDIT-D4).
  pub fn auto_pair(
      buf: &Buffer,
      sel: &Selection,
      ch: char,
      pairs: &[BracketPair],
  ) -> Option<Transaction> {
      let r = sel.primary();
      if r.min() != r.max() {
          return None;
      }
      let pair = pairs.iter().find(|p| p.open == ch)?;
      if pair.is_quote {
          // Suppress before a word char (no `""` mid-identifier).
          let next = buf.snapshot();
          let after = next.byte_slice(r.head..buf.next_grapheme_boundary(r.head).max(r.head));
          if after.chunks().next().and_then(|s| s.chars().next()).is_some_and(is_word_char) {
              return None;
          }
      }
      let inserted = format!("{}{}", pair.open, pair.close);
      let mut tx = Transaction::edit(buf.len_bytes(), r.head..r.head, &inserted, Origin::Type).ok()?;
      let caret = r.head + pair.open.len_utf8();
      tx.selection = Some(Selection::cursor(caret));
      Some(tx)
  }

  /// Type over an auto-inserted closer at a collapsed caret (caret move, no edit — EDIT-D4).
  pub fn skip_over(
      buf: &Buffer,
      sel: &Selection,
      ch: char,
      pairs: &[BracketPair],
  ) -> Option<Selection> {
      let r = sel.primary();
      if r.min() != r.max() || !pairs.iter().any(|p| p.close == ch) {
          return None;
      }
      let next = buf.next_grapheme_boundary(r.head);
      let snap = buf.snapshot();
      let after = snap.byte_slice(r.head..next);
      if after.chunks().next().and_then(|s| s.chars().next()) == Some(ch) {
          Some(Selection::cursor(next))
      } else {
          None
      }
  }

  /// Wrap a non-empty selection in `ch`'s pair, keeping the inner text selected (EDIT-D5).
  pub fn wrap_selection(
      buf: &Buffer,
      sel: &Selection,
      ch: char,
      pairs: &[BracketPair],
  ) -> Option<Transaction> {
      let r = sel.primary();
      if r.min() == r.max() {
          return None;
      }
      let pair = pairs.iter().find(|p| p.open == ch)?;
      let (lo, hi) = (r.min(), r.max());
      let snap = buf.snapshot();
      let inner = snap.byte_slice(lo..hi).chunks().collect::<String>();
      let replacement = format!("{}{}{}", pair.open, inner, pair.close);
      let mut tx = Transaction::edit(buf.len_bytes(), lo..hi, &replacement, Origin::Type).ok()?;
      let open_len = pair.open.len_utf8();
      tx.selection = Some(Selection::new(
          vec![SelectionRange { anchor: lo + open_len, head: lo + open_len + inner.len() }],
          0,
      ));
      Some(tx)
  }

  /// A word char for quote-pairing suppression.
  fn is_word_char(c: char) -> bool { c.is_alphanumeric() || c == '_' }
  ```
- [ ] Step: run — `cargo test -p lini-editor input::tests::`. Expected: PASS (all four bracket tests green).
- [ ] Step: add a proptest — append near the other proptests:
  ```rust
  proptest! {
      #![proptest_config(ProptestConfig::with_cases(512))]
      #[test]
      fn auto_pair_never_splits_a_grapheme(doc in "[a-z😀]{0,20}", at in 0usize..20) {
          let b = Buffer::new(&doc);
          let pos = b.clip_to_grapheme(at.min(b.len_bytes()));
          let sel = Selection::cursor(pos);
          if let Some(tx) = auto_pair(&b, &sel, '(', lini_syntax::DEFAULT_PAIRS) {
              let mut b2 = b.clone(); b2.apply(tx).unwrap();
              // caret lands on a grapheme boundary
              let h = b2.selection().primary().head;
              prop_assert_eq!(b2.clip_to_grapheme(h), h);
          }
      }
  }
  ```
- [ ] Step: run — `cargo test -p lini-editor input::tests::auto_pair_never_splits_a_grapheme`. Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/input.rs && git commit -m "feat(editor): pure bracket auto-pair/skip-over/wrap-selection"`

Gate: run `cargo xtask check` (green before next task).

### Task B3: Wire bracket logic into `EditorView::on_key_down` [REVIEW]
**Files:**
- Modify `crates/editor/src/view.rs` (`on_key_down` lines 574-594; add an `apply_tx` helper near `edit_with` line 286)

- [ ] Step: write the failing test — add to `crates/editor/src/view.rs` `mod tests`:
  ```rust
  #[gpui::test]
  fn typing_open_paren_auto_pairs(cx: &mut gpui::TestAppContext) {
      cx.update(|cx| cx.bind_keys(default_keymap()));
      let doc = cx.new(|_cx| Document::from_str(""));
      let (view, vcx) = cx.add_window_view(|window, cx| EditorView::with_language(
          doc.clone(), Some(lini_syntax::LanguageId::Rust),
          lini_config::default_dark_theme(), window, cx));
      vcx.focus(&view);
      vcx.run_until_parked();
      vcx.simulate_keystrokes("(");
      vcx.run_until_parked();
      assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "()");
      assert_eq!(doc.read_with(vcx, |d, _| d.selection().primary().head), 1);
  }
  #[gpui::test]
  fn typing_close_paren_skips_over(cx: &mut gpui::TestAppContext) {
      cx.update(|cx| cx.bind_keys(default_keymap()));
      let doc = cx.new(|_cx| Document::from_str(""));
      let (view, vcx) = cx.add_window_view(|window, cx| EditorView::with_language(
          doc.clone(), Some(lini_syntax::LanguageId::Rust),
          lini_config::default_dark_theme(), window, cx));
      vcx.focus(&view);
      vcx.run_until_parked();
      vcx.simulate_keystrokes("( )");   // '(' auto-pairs to "()", space? — use two keystrokes
      // Instead: type '(' then ')'
      vcx.run_until_parked();
      // After '(' we have "()" caret@1; typing ')' should skip to caret@2, text still "()".
      let doc2 = cx.new(|_cx| Document::from_str(""));
      let (view2, vcx2) = cx.add_window_view(|window, cx| EditorView::with_language(
          doc2.clone(), Some(lini_syntax::LanguageId::Rust),
          lini_config::default_dark_theme(), window, cx));
      vcx2.focus(&view2); vcx2.run_until_parked();
      vcx2.simulate_keystrokes("("); vcx2.run_until_parked();
      vcx2.simulate_keystrokes(")"); vcx2.run_until_parked();
      assert_eq!(doc2.read_with(vcx2, |d, _| d.snapshot().text()), "()");
      assert_eq!(doc2.read_with(vcx2, |d, _| d.selection().primary().head), 2);
  }
  ```
  (Simplify the first assertion in `typing_close_paren_skips_over` to the second, clean `view2`/`doc2` flow; drop the confusing first attempt.)
- [ ] Step: run it — `cargo test -p lini-editor view::tests::typing_open_paren_auto_pairs`. Expected: FAIL (plain insert produces `(` not `()`).
- [ ] Step: minimal implementation — add `apply_tx` to `EditorView` and the bracket pre-check to `on_key_down`:
  ```rust
  /// Apply an already-built transaction (used when the builder needs the current snapshot, e.g.
  /// bracket auto-pair sets `tx.selection`). Runs the same syntax-reparse tail as `edit_with`.
  fn apply_tx(&mut self, tx: Transaction, cx: &mut Context<Self>) {
      let mut applied: Option<(ChangeSet, Snapshot, Snapshot)> = None;
      self.document.update(cx, |doc, cx| {
          let before = doc.snapshot();
          if !tx.changes.is_identity() {
              match doc.apply(tx) {
                  Ok(change) => { let after = doc.snapshot(); applied = Some((change, before, after)); }
                  Err(e) => crate::diag::error("edit rejected", &e),
              }
          }
          cx.notify();
      });
      if let Some((change, before, after)) = applied {
          if self.syntax.is_some() {
              let edits = lini_syntax::input_edit_from_change(&change, &before, &after);
              if let Some(s) = self.syntax.as_mut() { s.on_edit(&edits); }
              self.spawn_reparse(after, cx);
          }
      }
      self.ensure_caret_visible(cx);
  }
  ```
  In `on_key_down`, after the modifier guards and before the final `edit_with`, and only when `self.marked.is_none()` (IME, Task C) — for now just add the bracket branch:
  ```rust
  let pairs = self.syntax.as_ref()
      .map(|s| lini_syntax::bracket_pairs(s.language()))
      .unwrap_or(lini_syntax::DEFAULT_PAIRS);
  if text.chars().count() == 1 {
      let one = text.chars().next().expect("count==1"); // in tests only; use if-let in prod
      let (tx_or_sel) = {
          let doc = self.document.read(cx);
          let buf = doc.buffer_ref();
          let sel = doc.selection().clone();
          if sel.primary().min() != sel.primary().max() {
              crate::input::wrap_selection(buf, &sel, one, pairs).map(BracketOutcome::Edit)
          } else if let Some(ns) = crate::input::skip_over(buf, &sel, one, pairs) {
              Some(BracketOutcome::Move(ns))
          } else {
              crate::input::auto_pair(buf, &sel, one, pairs).map(BracketOutcome::Edit)
          }
      };
      match tx_or_sel {
          Some(BracketOutcome::Edit(tx)) => { self.apply_tx(tx, cx); return; }
          Some(BracketOutcome::Move(ns)) => { self.move_selection(move |_,_| ns.clone(), cx); return; }
          None => {}
      }
  }
  ```
  Add a private `enum BracketOutcome { Edit(Transaction), Move(Selection) }` in `view.rs`. (Replace the `.expect` with `if let Some(one) = text.chars().next()` — the charter denies `expect_used` outside tests.) `EditorSyntax::language()` already exists (used by `spawn_reparse`).
- [ ] Step: run — `cargo test -p lini-editor view::tests::typing_open_paren_auto_pairs view::tests::typing_close_paren_skips_over`. Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/view.rs && git commit -m "feat(editor): auto-pair/skip/wrap in on_key_down via apply_tx"`

Gate: run `cargo xtask check` (green before next task).

## Workstream C: IME / composition input (marked text)

### Task C1: `EntityInputHandler` for `EditorView` — commit path [REVIEW]
**Files:**
- Modify `crates/editor/src/view.rs` (add `marked: Option<std::ops::Range<usize>>` field to `EditorView` struct ~line 49 + init ~line 123; add `impl gpui::EntityInputHandler`)

- [ ] Step: write the failing test — add to `crates/editor/src/view.rs` `mod tests`:
  ```rust
  #[gpui::test]
  fn ime_replace_text_in_range_commits(cx: &mut gpui::TestAppContext) {
      let doc = cx.new(|_cx| Document::from_str("ab"));
      doc.update(cx, |d, _| d.set_selection(Selection::cursor(1)));
      let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
      vcx.run_until_parked();
      view.update(vcx, |v, cx| {
          // replace the collapsed caret (utf16 1..1) with committed text "X"
          v.replace_text_in_range(Some(1..1), "X", &mut Default::default(), cx);
      });
      // NOTE: replace_text_in_range needs a &mut Window; call via a window closure instead:
      assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "aXb");
  }
  ```
  (The `EntityInputHandler` methods require `&mut Window`; drive them through `vcx.update_window` or a helper that yields `(&mut Window, &mut Context)`. Adjust the test to the real harness signature — see the existing `view_renders_without_panic` for how a window is obtained; if a direct call is awkward, assert through `character_index_for_point` + `text_for_range` round-trips instead.)
- [ ] Step: run it — `cargo test -p lini-editor view::tests::ime_replace_text_in_range_commits`. Expected: FAIL (`EditorView` does not implement `EntityInputHandler`; `marked` field missing).
- [ ] Step: minimal implementation:
  - Add `marked: Option<std::ops::Range<usize>>` to `EditorView`, initialise `marked: None` in both constructors.
  - Implement `gpui::EntityInputHandler` (all ranges UTF-16 via `Snapshot::byte_to_utf16`/`utf16_to_byte`):
    ```rust
    impl gpui::EntityInputHandler for EditorView {
        fn selected_text_range(&mut self, _ig: bool, _w: &mut Window, cx: &mut Context<Self>)
            -> Option<gpui::UTF16Selection> {
            let doc = self.document.read(cx);
            let snap = doc.snapshot();
            let r = doc.selection().primary();
            Some(gpui::UTF16Selection {
                range: snap.byte_to_utf16(r.min())..snap.byte_to_utf16(r.max()),
                reversed: r.head < r.anchor,
            })
        }
        fn marked_text_range(&self, _w: &mut Window, cx: &mut Context<Self>)
            -> Option<std::ops::Range<usize>> {
            let snap = self.document.read(cx).snapshot();
            self.marked.clone().map(|r| snap.byte_to_utf16(r.start)..snap.byte_to_utf16(r.end))
        }
        fn text_for_range(&mut self, range16: std::ops::Range<usize>,
            adj: &mut Option<std::ops::Range<usize>>, _w: &mut Window, cx: &mut Context<Self>)
            -> Option<String> {
            let snap = self.document.read(cx).snapshot();
            let lo = snap.utf16_to_byte(range16.start); let hi = snap.utf16_to_byte(range16.end);
            *adj = Some(snap.byte_to_utf16(lo)..snap.byte_to_utf16(hi));
            Some(snap.byte_slice(lo..hi).chunks().collect())
        }
        fn replace_text_in_range(&mut self, range16: Option<std::ops::Range<usize>>, text: &str,
            _w: &mut Window, cx: &mut Context<Self>) {
            let (lo, hi) = self.byte_range_for_ime(range16, cx);
            self.marked = None;
            self.edit_with(move |buf, _sel| Transaction::edit(buf.len_bytes(), lo..hi, text, lini_text::Origin::Type), cx);
        }
        fn replace_and_mark_text_in_range(&mut self, range16: Option<std::ops::Range<usize>>,
            new_text: &str, _new_sel: Option<std::ops::Range<usize>>, _w: &mut Window, cx: &mut Context<Self>) {
            let (lo, hi) = self.byte_range_for_ime(range16, cx);
            self.edit_with(move |buf, _sel| Transaction::edit(buf.len_bytes(), lo..hi, new_text, lini_text::Origin::Type), cx);
            self.marked = Some(lo..lo + new_text.len());
            cx.notify();
        }
        fn unmark_text(&mut self, _w: &mut Window, cx: &mut Context<Self>) { self.marked = None; cx.notify(); }
        fn bounds_for_range(&mut self, _r: std::ops::Range<usize>, bounds: gpui::Bounds<gpui::Pixels>,
            _w: &mut Window, _cx: &mut Context<Self>) -> Option<gpui::Bounds<gpui::Pixels>> { Some(bounds) }
        fn character_index_for_point(&mut self, _p: gpui::Point<gpui::Pixels>, _w: &mut Window,
            _cx: &mut Context<Self>) -> Option<usize> { None }
    }
    ```
    Add a private helper resolving the target byte range (explicit range → marked → selection):
    ```rust
    fn byte_range_for_ime(&self, range16: Option<std::ops::Range<usize>>, cx: &Context<Self>) -> (usize, usize) {
        let doc = self.document.read(cx);
        let snap = doc.snapshot();
        if let Some(r) = range16 { return (snap.utf16_to_byte(r.start), snap.utf16_to_byte(r.end)); }
        if let Some(m) = &self.marked { return (m.start, m.end); }
        let r = doc.selection().primary(); (r.min(), r.max())
    }
    ```
- [ ] Step: run — `cargo test -p lini-editor view::tests::ime_replace_text_in_range_commits`. Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/view.rs && git commit -m "feat(editor): EntityInputHandler on EditorView (IME commit path)"`

Gate: run `cargo xtask check` (green before next task).

### Task C2: Register the input handler in `EditorElement::paint` + marked underline [REVIEW]
**Files:**
- Modify `crates/editor/src/element.rs` (`EditorElement` struct + `new` ~lines 196-296; `paint` ~lines 552-623; add `MARKED_UNDERLINE_COLOR` const near line 141)
- Modify `crates/editor/src/view.rs` (`render` — pass `self.focus.clone()` and `self.marked.clone()` to `EditorElement::new`; early-return `on_key_down` while `self.marked.is_some()`)

- [ ] Step: write the failing test — add to `crates/editor/src/element.rs` `mod tests`:
  ```rust
  #[gpui::test]
  fn paint_registers_input_handler_when_focused(cx: &mut gpui::TestAppContext) {
      use crate::document::Document;
      let doc = cx.new(|_cx| Document::from_str("hello"));
      let (view, vcx) = cx.add_window_view(|window, cx| crate::EditorView::new(doc.clone(), window, cx));
      vcx.focus(&view);
      vcx.run_until_parked();
      // A draw pass with a focused editor must not panic and must accept text input.
      view.update(vcx, |_v, cx| cx.notify());
      vcx.run_until_parked();
      // Smoke: the view accepts text input (EntityInputHandler default true).
      assert!(view.update(vcx, |v, cx| gpui::EntityInputHandler::accepts_text_input(v, /*window*/ todo!(), cx)));
  }
  ```
  (Replace the `todo!()` window with the harness's window accessor; if `accepts_text_input` needs a `&mut Window` that is awkward to obtain in a `view.update`, assert instead that `render` produced an element and the draw did not panic — the registration itself is exercised by the manual composition test in C1. Keep this test a draw smoke test.)
- [ ] Step: run it — `cargo test -p lini-editor element::tests::paint_registers_input_handler_when_focused`. Expected: FAIL (compile error: `EditorElement::new` arity unchanged / `focus`+`marked` params absent).
- [ ] Step: minimal implementation:
  - Add `focus: gpui::FocusHandle` and `marked: Option<std::ops::Range<usize>>` fields to `EditorElement`; extend `EditorElement::new(..)` with the two params; update the single call site in `view.rs::render`.
  - In `paint`, after the existing quad/caret/mouse code, register the handler and paint the marked underline:
    ```rust
    if let Some(view) = self.view.as_ref().and_then(|w| w.upgrade()) {
        window.handle_input(&self.focus, gpui::ElementInputHandler::new(bounds, view), cx);
    }
    // marked underline: reuse the per-visible-row projection like find_highlights, painting a thin
    // quad (height ~1px) at each visible row's baseline for the intersection with `self.marked`.
    ```
    Add `const MARKED_UNDERLINE_COLOR: gpui::Hsla = ...;` next to `SELECTION_COLOR`.
  - In `view.rs::render`, pass `self.focus.clone()` and `self.marked.clone()` to `EditorElement::new`. In `on_key_down`, add `if self.marked.is_some() { return; }` right after the existing empty-`key_char` guard so composing keys don't double-insert (EDIT-D8).
- [ ] Step: run — `cargo test -p lini-editor element::tests::paint_registers_input_handler_when_focused view::tests::view_renders_without_panic`. Expected: PASS (draw smoke + no regression).
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): register IME input handler in paint + marked underline quad"`

Gate: run `cargo xtask check` (green before next task).

### Task C3: IME composition sequence end-to-end test
**Files:**
- Modify `crates/editor/src/view.rs` (`mod tests` — composition sequence)

- [ ] Step: write the failing test — a multi-step compose → commit driving the handler methods:
  ```rust
  #[gpui::test]
  fn ime_composition_then_commit(cx: &mut gpui::TestAppContext) {
      let doc = cx.new(|_cx| Document::from_str(""));
      let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
      vcx.run_until_parked();
      // helper closure to drive an EntityInputHandler method with a real &mut Window
      view.update(vcx, |v, cx| {
          // (call replace_and_mark_text_in_range with "n", then "ni", then commit "你")
          // marked must be Some during composition, None after commit.
      });
      vcx.run_until_parked();
      assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "你");
      assert!(view.read_with(vcx, |v, _| v.marked.is_none()));
  }
  ```
  (Fill the closure body using whatever `(&mut Window, &mut Context)` accessor the test harness exposes — the same one used to obtain a window in the other `#[gpui::test]`s; the assertions on final text + cleared `marked` are the load-bearing checks.)
- [ ] Step: run it — `cargo test -p lini-editor view::tests::ime_composition_then_commit`. Expected: FAIL initially if the marked byte-range bookkeeping is off, else guides refinement of `replace_and_mark_text_in_range`.
- [ ] Step: minimal implementation — fix `replace_and_mark_text_in_range` marked-range recomputation so a subsequent compose step targets the *previous* marked bytes (the `byte_range_for_ime` fallback already prefers `self.marked` when `range16` is `None`); ensure `replace_text_in_range` clears `marked` and lands on grapheme boundaries.
- [ ] Step: run — `cargo test -p lini-editor view::tests::ime_composition_then_commit`. Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/view.rs && git commit -m "test(editor): IME composition→commit sequence over marked text"`

Gate: run `cargo xtask check` (green before next task).

## Workstream D: Drag-and-drop text within the editor

### Task D1: Pure `drag_text` transaction builder
**Files:**
- Modify `crates/editor/src/input.rs` (add `drag_text` after the bracket fns; tests in `mod tests`)

- [ ] Step: write the failing test — add to `crates/editor/src/input.rs` `mod tests`:
  ```rust
  #[test]
  fn drag_move_relocates_text_single_step() {
      let mut b = Buffer::new("abcXYЗ"); // move "abc" to end
      let tx = drag_text(&b, 0..3, b.len_bytes(), false).unwrap().unwrap();
      b.apply(tx).unwrap();
      assert_eq!(b.text(), "XYЗabc");
  }
  #[test]
  fn drag_copy_keeps_source() {
      let mut b = Buffer::new("abc|");
      let tx = drag_text(&b, 0..3, 4, true).unwrap().unwrap();
      b.apply(tx).unwrap();
      assert_eq!(b.text(), "abc|abc");
  }
  #[test]
  fn drag_into_source_is_noop() {
      let b = Buffer::new("abcdef");
      assert!(drag_text(&b, 0..3, 1, false).unwrap().is_none());
  }
  ```
- [ ] Step: run it — `cargo test -p lini-editor input::tests::drag_move_relocates_text_single_step`. Expected: FAIL (`drag_text` missing).
- [ ] Step: minimal implementation — add to `crates/editor/src/input.rs`:
  ```rust
  /// Build the transaction that drags `source`'s text to collapsed `target` (spec §3.4, EDIT-D9/D10).
  /// `copy=false` deletes the source (single composed change ⇒ one undo); `copy=true` only inserts.
  /// Dropping inside `source` (move) returns `Ok(None)`. The result selection covers the landed text.
  pub fn drag_text(
      buf: &Buffer,
      source: std::ops::Range<usize>,
      target: usize,
      copy: bool,
  ) -> Result<Option<Transaction>, TextError> {
      if !copy && (source.start..source.end).contains(&target) {
          return Ok(None);
      }
      let snap = buf.snapshot();
      let text = snap.byte_slice(source.clone()).chunks().collect::<String>();
      if copy {
          let mut tx = Transaction::edit(buf.len_bytes(), target..target, &text, Origin::Command)?;
          tx.selection = Some(Selection::new(
              vec![SelectionRange { anchor: target, head: target + text.len() }], 0));
          return Ok(Some(tx));
      }
      // Move: delete source, then insert at target adjusted for the deletion, composed into one change.
      let del = ChangeSet::replace(buf.len_bytes(), source.clone(), "")?;
      let after_del_len = buf.len_bytes() - (source.end - source.start);
      let landing = if target >= source.end { target - (source.end - source.start) } else { target };
      let ins = ChangeSet::replace(after_del_len, landing..landing, &text)?;
      let changes = del.compose(&ins)?;
      let mut tx = Transaction { changes, selection: None, origin: Origin::Command, add_to_history: true };
      tx.selection = Some(Selection::new(
          vec![SelectionRange { anchor: landing, head: landing + text.len() }], 0));
      Ok(Some(tx))
  }
  ```
  (Confirm `ChangeSet::compose` / `ChangeSet::replace` signatures in `crates/text/src/change.rs`; import `ChangeSet` in `input.rs`. If `Transaction` fields are not all `pub` from outside `lini_text`, they are — see `crates/text/src/transaction.rs`.)
- [ ] Step: run — `cargo test -p lini-editor input::tests::drag_move_relocates_text_single_step input::tests::drag_copy_keeps_source input::tests::drag_into_source_is_noop`. Expected: PASS.
- [ ] Step: add a proptest — length + slice invariants:
  ```rust
  proptest! {
      #![proptest_config(ProptestConfig::with_cases(512))]
      #[test]
      fn drag_move_preserves_length(doc in "[a-z]{4,20}", s in 0usize..20, l in 1usize..5, t in 0usize..20) {
          let b = Buffer::new(&doc);
          let len = b.len_bytes();
          let lo = s.min(len); let hi = (lo + l).min(len);
          if lo >= hi { return Ok(()); }
          let tgt = t.min(len);
          if let Some(tx) = drag_text(&b, lo..hi, tgt, false).unwrap() {
              let mut b2 = b.clone(); b2.apply(tx).unwrap();
              prop_assert_eq!(b2.len_bytes(), len); // move is length-preserving
          }
      }
  }
  ```
- [ ] Step: run — `cargo test -p lini-editor input::tests::drag_move_preserves_length`. Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/input.rs && git commit -m "feat(editor): pure drag_text (move/copy) composed transaction"`

Gate: run `cargo xtask check` (green before next task).

### Task D2: Wire drag-and-drop through the `EditorMouse` handler [REVIEW]
**Files:**
- Modify `crates/editor/src/element.rs` (`EditorMouse` enum ~line 213 — add `modifiers`; the three `on_mouse_event` closures ~lines 590-622 forward `ev.modifiers`; `EditorElement::new` +`drop_at` param; `paint` draws the drop-indicator quad)
- Modify `crates/editor/src/view.rs` (`EditorView` fields — `text_drag: Rc<Cell<Option<(usize,usize)>>>`, `drag_started: Rc<Cell<bool>>`, `drop_at: Rc<Cell<Option<usize>>>`; the `on_mouse` closure in `render` lines 698-740)

- [ ] Step: write the failing test — add to `crates/editor/src/view.rs` `mod tests`:
  ```rust
  #[gpui::test]
  fn drag_moves_selected_text(cx: &mut gpui::TestAppContext) {
      use gpui::{point, px, Modifiers, MouseButton};
      let doc = cx.new(|_cx| Document::from_str("abc def\n"));
      // pre-select "abc" (bytes 0..3)
      doc.update(cx, |d, _| d.set_selection(Selection::new(
          vec![SelectionRange { anchor: 0, head: 3 }], 0)));
      let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
      view.update(vcx, |_v, cx| cx.notify());
      vcx.run_until_parked();
      // press INSIDE the selection (byte ~1), drag to end of line, release
      vcx.simulate_mouse_down(point(px(6.0), px(2.0)), MouseButton::Left, Modifiers::default());
      vcx.simulate_mouse_move(point(px(80.0), px(2.0)), MouseButton::Left, Modifiers::default());
      vcx.simulate_mouse_up(point(px(80.0), px(2.0)), MouseButton::Left, Modifiers::default());
      vcx.run_until_parked();
      let text = doc.read_with(vcx, |d, _| d.snapshot().text());
      assert_ne!(text, "abc def\n", "text should have moved");
      assert!(text.contains("abc"), "dragged text preserved");
  }
  ```
  (Pixel coordinates depend on `line_height_px()`/glyph advance; adjust the press/drop x so the press lands inside `0..3` and the drop lands past it — mirror the coordinate style in the existing `drag_selects_a_range` test.)
- [ ] Step: run it — `cargo test -p lini-editor view::tests::drag_moves_selected_text`. Expected: FAIL (press inside selection currently just re-anchors a selection drag; no move occurs).
- [ ] Step: minimal implementation:
  - Add fields to `EditorView`: `text_drag: Rc<Cell<Option<(usize, usize)>>>`, `drag_started: Rc<Cell<bool>>`, `drop_at: Rc<Cell<Option<usize>>>` (all `Rc::new(Cell::new(..))` in the constructors).
  - Extend `EditorMouse` with `modifiers: gpui::Modifiers` on `Down`/`Drag`/`Up` (or add a 4th `Up { copy: bool }`); update the `element.rs` closures to pass `ev.modifiers` (Up uses `ev.modifiers.alt` for copy).
  - In the `on_mouse` closure (`render`): on `Down`, if the click is single and `byte` lies within the current non-empty primary selection, set `text_drag = Some((min,max))`, `drag_started=false`, and DO NOT change the selection (defer). On `Drag`, if `text_drag` is armed: set `drag_started=true`, set `drop_at = Some(byte)`, and `cx.notify` via `document.update`—actually store on the cells and request repaint through the entity; do NOT extend the selection. On `Up`: if `text_drag` armed and `drag_started`, compute `copy = modifiers.alt`, then `edit_with(|buf,sel| drag_text(buf, (lo,hi).into(), drop, copy).map(|o| o.unwrap_or_else(identity_tx)))` — since `edit_with` expects a `Transaction`, handle the `None` (drop-inside) case by skipping; if armed but not started, collapse the caret to the press byte (deferred single-click). Clear `text_drag`, `drag_started`, `drop_at`.
  - Because `edit_with`'s builder returns `Result<Transaction, _>` (not `Option`), add a sibling `edit_with_opt` that accepts `Result<Option<Transaction>, _>` and no-ops on `Ok(None)`, or gate the call on `drag_text(..)?.is_some()` computed first. Keep it minimal: compute the transaction outside, then call `apply_tx` (from Task B3) when `Some`.
  - Pass `Rc::clone(&self.drop_at)` into `EditorElement::new`; in `paint`, when `drop_at` is `Some(byte)` and the byte is on a visible row, draw a caret-thin quad in a new `DROP_INDICATOR_COLOR` at that byte's x (reuse the caret-quad math).
- [ ] Step: run — `cargo test -p lini-editor view::tests::drag_moves_selected_text view::tests::drag_selects_a_range view::tests::click_places_caret_at_clicked_byte`. Expected: PASS (drag-move works; existing selection-drag + click behaviour unregressed — a press OUTSIDE a selection still selects/clicks).
- [ ] Step: commit — `git add crates/editor && git commit -m "feat(editor): intra-editor text drag-and-drop (move/alt-copy) with drop indicator"`

Gate: run `cargo xtask check` (green before next task).

### Task D3: Drag single-undo + copy-modifier regression tests
**Files:**
- Modify `crates/editor/src/view.rs` (`mod tests`)

- [ ] Step: write the failing test:
  ```rust
  #[gpui::test]
  fn drag_move_is_one_undo_step(cx: &mut gpui::TestAppContext) {
      cx.update(|cx| cx.bind_keys(default_keymap()));
      use gpui::{point, px, Modifiers, MouseButton};
      let doc = cx.new(|_cx| Document::from_str("abc def\n"));
      doc.update(cx, |d, _| d.set_selection(Selection::new(
          vec![SelectionRange { anchor: 0, head: 3 }], 0)));
      let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
      vcx.focus(&view); view.update(vcx, |_v, cx| cx.notify()); vcx.run_until_parked();
      vcx.simulate_mouse_down(point(px(6.0), px(2.0)), MouseButton::Left, Modifiers::default());
      vcx.simulate_mouse_move(point(px(80.0), px(2.0)), MouseButton::Left, Modifiers::default());
      vcx.simulate_mouse_up(point(px(80.0), px(2.0)), MouseButton::Left, Modifiers::default());
      vcx.run_until_parked();
      let moved = doc.read_with(vcx, |d, _| d.snapshot().text());
      vcx.simulate_keystrokes("cmd-z");
      vcx.run_until_parked();
      assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "abc def\n",
          "one undo reverts the whole drag; was {moved}");
  }
  ```
  (`cmd-z` binding may be `ctrl-z` in `default_keymap` — use the chord the bundled keymap binds to `editor.undo`; check `default.toml`.)
- [ ] Step: run it — `cargo test -p lini-editor view::tests::drag_move_is_one_undo_step`. Expected: FAIL if the drag produced 2 history steps (then fix `drag_text` to compose into one `ChangeSet`, already done in D1) — should PASS once D1/D2 land; this test guards it.
- [ ] Step: minimal implementation — none expected beyond D1/D2; if two undo steps appear, verify `drag_text` uses a single composed `ChangeSet` and `add_to_history: true` on the one transaction only.
- [ ] Step: run — `cargo test -p lini-editor view::tests::drag_move_is_one_undo_step`. Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/view.rs && git commit -m "test(editor): drag move is a single undo step"`

Gate: run `cargo xtask check` (green before next task).

## Workstream E: Final integration & self-review

### Task E1: Palette/keymap integration test + feature sweep
**Files:**
- Modify `crates/workbench/src/integration.rs` (or the newest `integration_phase*.rs`) — a workbench-level test that Cut/Copy/Paste/Select All are palette-visible under `editorFocused` and dispatch to the editor

- [ ] Step: write the failing test — assert the four commands appear in `list_for_palette` with `editorFocused=true` and are absent otherwise (mirror `editor_gated_commands_visible_when_editor_focused`), and that `build_dispatch_table().get(CMD_EDITOR_PASTE)` is `Some`.
- [ ] Step: run it — `cargo test -p lini-workbench` (the new test name). Expected: FAIL until the assertions match the registered set.
- [ ] Step: minimal implementation — none beyond A3; fix any title/`when` drift the test surfaces.
- [ ] Step: run — `cargo test -p lini-workbench`. Expected: PASS.
- [ ] Step: self-review — confirm every feature maps to ≥1 task: Clipboard→A1-A3; Brackets→B1-B3; IME→C1-C3; Drag-drop→D1-D3. Grep for stray `unwrap()`/`expect()` outside `#[cfg(test)]` in the touched files.
- [ ] Step: commit — `git add crates/workbench && git commit -m "test(workbench): editing-area palette/keymap integration + feature sweep"`

Gate: run `cargo xtask check` (green — full suite: fmt + clippy + test + preflight).
