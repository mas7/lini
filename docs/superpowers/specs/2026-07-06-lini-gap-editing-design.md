# Lini Gap — Editing (clipboard, brackets, IME, drag-drop) (Design)

**Status:** draft · **Date:** 2026-07-06 · **Umbrella:** VS Code editor-gap roadmap · **Roadmap phase:** 1

**Goal:** Close the four remaining *interactive-editing* gaps — system clipboard (cut/copy/paste/select-all), bracket auto-pairing & selection-wrap, IME/composition (marked text), and in-editor text drag-and-drop — all funnelled through the existing `Buffer::apply` chokepoint and the per-visible-row quad paint path, with the pure decision logic kept headless and proptested.

---

## 1. Summary

Lini today has single-caret typing, backspace/delete, undo/redo, arrow/word/page motion, mouse click+drag *selection*, double-click word select, and buffer-local find — all routed through `lini_editor::input` (pure, `lini_text`-only) into `EditorView::edit_with`/`move_selection` and down to `Buffer::apply(Transaction)` (the single edit chokepoint). What is missing for a usable editor is the *interactive-editing* surface: you cannot copy/paste, brackets do not auto-close, non-Latin/dead-key/emoji composition does not work (the `on_key_down` printable-char path inserts final chars only, never marked/composing text), and text cannot be dragged.

This area adds exactly those four, respecting the layering:

- **Pure model / decision logic** lives in `lini_editor::input` (already a pure, gpui-free, unit+proptested module returning `Transaction`/`Selection`) and, for the bracket table, a tiny data table in `lini_syntax` keyed by `LanguageId`. Clipboard/bracket/drag edits are ordinary `Transaction`s; the caret-between-brackets and wrap cases use the already-honoured `Transaction { selection: Option<Selection>, .. }` field (`Buffer::apply` uses `tx.selection` when `Some`, else maps the current selection through the change — verified in `crates/text/src/buffer.rs`).
- **GPUI wiring** is confined to `EditorView` (`crates/editor/src/view.rs`) and `EditorElement` (`crates/editor/src/element.rs`): clipboard I/O via `App::write_to_clipboard`/`read_from_clipboard` + `ClipboardItem`; IME via the `gpui::EntityInputHandler` trait on `EditorView` + `Window::handle_input(&focus, ElementInputHandler::new(bounds, view), cx)` in `EditorElement::paint`; drag via the existing `EditorMouse` handler and `on_mouse_event` seams, extended with a modifier flag and a marked-drag hover quad reusing the `window.paint_quad(gpui::fill(..))` decoration path.
- **Command/keymap plumbing** reuses the Task-17 data-driven path: new `editor.cut/copy/paste/selectAll` actions in `crates/editor/src/input.rs` `actions!` + `bind_command`, TOML rows in `crates/commands/keymaps/default.toml`, palette contributions in `crates/extension/src/builtins/commands.rs`, `CMD_*`/`PaletteAction`/`DispatchTable` rows in `crates/workbench/src/commands_setup.rs`.

**Depends on (enablers owned elsewhere — referenced, not redefined here):**

- **Usable multi-cursor core** — `docs/superpowers/specs/2026-07-06-lini-gap-cursor-selection-design.md`. `text::Selection` already stores N ranges + primary, but every command reads only `sel.primary()`. This area's clipboard is **written multi-range-aware in the pure layer** (copy joins all ranges, paste can distribute) but its *interactive* behaviour today operates on the primary range only; it becomes multi-caret the moment that enabler lands, with no change to the pure functions. Stated as a soft dependency; nothing here blocks on it.
- **Word/subword boundary classifier in text** — `docs/superpowers/specs/2026-07-06-lini-gap-word-line-editing-design.md`. Copy-whole-line-when-collapsed reuses `Buffer::line_start`/`line_end`; no word classifier needed for this area.

This area **owns** no cross-area enabler; it consumes the clipboard (gpui App), the IME seam (gpui `EntityInputHandler`), and adds one small owned primitive: the per-language **bracket-pair table** in `lini_syntax` (see EDIT-D3).

## 2. Decisions

| # | Decision | Choice |
|---|----------|--------|
| EDIT-D1 | Where does clipboard edit logic live? | Pure functions in `lini_editor::input` (`copy_payload`, `cut`, `paste`, `select_all`) returning `String`/`Transaction`/`Selection`; **only** the `App::read/write_to_clipboard` calls live in `EditorView` handlers. Keeps the decision logic proptestable and gpui-free. **Recommended default.** |
| EDIT-D2 | Copy/cut with a **collapsed** caret | Copy the whole caret line **including its trailing newline** (VS Code default), tagged so paste re-inserts it as a full line above the caret. A non-empty selection copies exactly the selected bytes. **Recommended default.** |
| EDIT-D3 | Where does the bracket-pair table live? | A `&'static [BracketPair]` per `LanguageId` in `lini_syntax` (`brackets.rs`), since pairs are language-scoped and `LanguageId` already lives there. The pure *typing decision* (`auto_pair`, `skip_over`, `wrap_selection`) lives in `lini_editor::input` (which already depends on `lini_syntax`). Rejected: putting the table in `config` (not language-indexed) or `text` (would force `text` to know languages). **Recommended default.** |
| EDIT-D4 | Auto-pair caret placement & undo | The insert-open-and-close edit sets `Transaction { selection: Some(caret between) , add_to_history: true, origin: Origin::Type }`; `Buffer::apply` already honours `tx.selection`. Skip-over (typing `)` right before an auto-inserted `)`) is a pure **caret move**, not an edit (no history entry). **Recommended default.** |
| EDIT-D5 | Wrap-selection / auto-surround trigger | With a **non-empty** selection, typing an opening bracket (or quote) wraps the selection in `open`+`close` and keeps the selection over the inner text (anchors expand). Typing a closing bracket with a selection inserts literally (no wrap). **Recommended default.** |
| EDIT-D6 | IME seam | Implement `gpui::EntityInputHandler` on `EditorView`; call `window.handle_input(&self.focus, ElementInputHandler::new(bounds, view), cx)` in `EditorElement::paint` (only when a strong `Entity<EditorView>` upgrades from the element's weak handle). Marked (composing) text is stored as a `Cell`-free `Option<Range<usize>>` field on `EditorView` and painted with a dedicated underline quad. **Recommended default.** |
| EDIT-D7 | IME range units | gpui `EntityInputHandler` ranges are **UTF-16 code units**; convert at the boundary with the existing `Snapshot::byte_to_utf16`/`utf16_to_byte`. All internal offsets stay bytes. **Recommended default.** |
| EDIT-D8 | Does IME replace the `on_key_down` printable path? | No — keep `on_key_down` for the non-composing common case; `EntityInputHandler::replace_text_in_range` handles committed IME text and `replace_and_mark_text_in_range` handles composition. gpui routes printable keys to the input handler only while composing (`prefers_ime_for_printable_keys` follows `accepts_text_input`). **Recommended default.** |
| EDIT-D9 | Drag-and-drop trigger & default action | A left-press that lands **inside an existing selection** arms a *pending* drag; movement past a small threshold starts it. Drop **moves** the text (delete-at-source + insert-at-target, one composed `Transaction`); holding `alt` at drop time **copies** instead. Dropping inside the source range is a no-op. **Recommended default.** |
| EDIT-D10 | Drag as one undo step | The move-drop is a single `Transaction` whose `ChangeSet` composes the source-delete and target-insert (`ChangeSet::compose`), so one undo reverts the whole drag. `origin: Origin::Command`. **Recommended default.** |

## 3. Architecture

### 3.1 Clipboard: cut / copy / paste / select-all

**Pure model (`crates/text` unchanged; logic in `crates/editor/src/input.rs`).** Four pure functions, gpui-free, operating on `&Buffer` + `&Selection`, returning plain data / `Transaction` / `Selection`:

```rust
// crates/editor/src/input.rs
use lini_text::{Buffer, Origin, Selection, SelectionRange, Transaction, TextError};

/// The clipboard payload for the current selection. When every range is collapsed we copy the
/// primary caret's whole line (with its trailing '\n'); `whole_line` records that so paste can
/// re-insert it as a full line above the caret (EDIT-D2). Otherwise we join each non-empty range's
/// bytes with '\n' (multi-range-aware; today only the primary is non-empty).
pub struct ClipboardPayload {
    pub text: String,
    pub whole_line: bool,
}

pub fn copy_payload(buf: &Buffer, sel: &Selection) -> ClipboardPayload {
    let any_non_empty = sel.ranges().iter().any(|r| r.min() != r.max());
    let snap = buf.snapshot();
    if any_non_empty {
        let text = sel.ranges().iter()
            .filter(|r| r.min() != r.max())
            .map(|r| snap.byte_slice(r.min()..r.max()).to_string())
            .collect::<Vec<_>>().join("\n");
        ClipboardPayload { text, whole_line: false }
    } else {
        let head = sel.primary().head;
        let ls = buf.line_start(head);
        let le = buf.line_end(head);                    // before the '\n'
        let end = buf.next_grapheme_boundary(le).max(le); // include the newline if present
        ClipboardPayload { text: snap.byte_slice(ls..end).to_string(), whole_line: true }
    }
}

/// Cut = the copy payload plus the deleting transaction (whole line when collapsed).
pub fn cut(buf: &Buffer, sel: &Selection) -> Result<(ClipboardPayload, Transaction), TextError> { /* delete range/line */ }

/// Paste `text` over the primary range (replacing a non-empty selection). A `whole_line` payload
/// pasted onto a collapsed caret is inserted at the line start (VS Code semantics).
pub fn paste(buf: &Buffer, sel: &Selection, text: &str, whole_line: bool) -> Result<Transaction, TextError> { /* Origin::Paste */ }

/// Select the whole document (anchor 0, head len).
pub fn select_all(buf: &Buffer) -> Selection {
    Selection::new(vec![SelectionRange { anchor: 0, head: buf.len_bytes() }], 0)
}
```

**GPUI wiring (`crates/editor/src/view.rs`).** New `actions!` entries `Cut, Copy, Paste, SelectAll` + `on_action` listeners. Handlers read/write the clipboard through `cx` (which `Deref`s to `App`) and route edits through the existing `edit_with`:

```rust
fn on_copy(&mut self, _: &Copy, _w: &mut Window, cx: &mut Context<Self>) {
    let doc = self.document.read(cx);
    let payload = crate::input::copy_payload(doc.buffer_ref(), doc.selection());
    let item = gpui::ClipboardItem::new_string_with_metadata(
        payload.text, if payload.whole_line { "line".into() } else { String::new() });
    cx.write_to_clipboard(item);
}
fn on_paste(&mut self, _: &Paste, _w: &mut Window, cx: &mut Context<Self>) {
    let Some(item) = cx.read_from_clipboard() else { return };
    let Some(text) = item.text() else { return };
    let whole_line = item.metadata().map(|m| m == "line").unwrap_or(false);
    self.edit_with(move |buf, sel| crate::input::paste(buf, sel, &text, whole_line), cx);
}
fn on_cut(&mut self, _: &Cut, _w: &mut Window, cx: &mut Context<Self>) { /* copy_payload → write; edit_with(cut-tx) */ }
fn on_select_all(&mut self, _: &SelectAll, _w: &mut Window, cx: &mut Context<Self>) {
    self.move_selection(|buf, _| crate::input::select_all(buf), cx);
}
```

`edit_with` already handles the syntax reparse + `ensure_caret_visible`; paste's `Origin::Paste` already breaks undo coalescing (`crates/text/src/buffer.rs` tests confirm Paste does not coalesce into a Type burst). Select-all reuses `move_selection` (no history entry). The selection highlight for select-all is painted by the *existing* per-visible-row `selection_spans_for_row` → `SELECTION_COLOR` quad path — no element change.

**Files:** Modify `crates/editor/src/input.rs` (+4 pure fns), `crates/editor/src/view.rs` (+4 actions, +4 handlers, register on the `div()` in `render`), `crates/editor/src/input.rs` `bind_command` (+4 ids), `crates/commands/keymaps/default.toml` (+4 rows: `cmd-x/c/v/a`), `crates/extension/src/builtins/commands.rs` (+4 contributions, `when = editorFocused`), `crates/workbench/src/commands_setup.rs` (+4 `CMD_*`, +4 `PaletteAction`, +4 dispatch rows) — and route those `PaletteAction`s in `workbench.rs`'s `dispatch_palette_action` to the focused editor.

### 3.2 Bracket auto-close / auto-pair / wrap-selection / auto-surround

**Pure data (`crates/syntax/src/brackets.rs`, new).** A tiny table keyed by `LanguageId`:

```rust
// crates/syntax/src/brackets.rs
/// One auto-pairing pair: type `open` and `close` is inserted; both are single chars.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BracketPair { pub open: char, pub close: char, pub is_quote: bool }

/// The auto-pairs for `lang` (brackets + quotes). Plain text (`None` language) uses `DEFAULT_PAIRS`.
pub fn bracket_pairs(lang: LanguageId) -> &'static [BracketPair] {
    const CODE: &[BracketPair] = &[
        BracketPair { open: '(', close: ')', is_quote: false },
        BracketPair { open: '[', close: ']', is_quote: false },
        BracketPair { open: '{', close: '}', is_quote: false },
        BracketPair { open: '"', close: '"', is_quote: true },
        BracketPair { open: '\'', close: '\'', is_quote: true },
    ];
    match lang { LanguageId::Rust | LanguageId::Json => CODE }
}
```

**Pure decision logic (`crates/editor/src/input.rs`).** Three pure functions consulted by the printable-char path. They take the pair set + the buffer + selection and return an `Option<Transaction>` (or a caret-move `Selection`), so they stay proptestable:

```rust
use lini_syntax::BracketPair;

/// If typing `ch` should auto-pair (collapsed caret, `ch` is an opener, and — for quotes — the next
/// char is not a word char / same quote), return the insert-`open+close` transaction with the caret
/// placed BETWEEN the pair (EDIT-D4). Returns None to fall through to a literal insert.
pub fn auto_pair(buf: &Buffer, sel: &Selection, ch: char, pairs: &[BracketPair]) -> Option<Transaction> { /* set tx.selection = caret between */ }

/// If typing `ch` is a closer identical to the char immediately AFTER a collapsed caret, return the
/// caret-move that "types over" it instead of inserting a duplicate (EDIT-D4). No edit, no history.
pub fn skip_over(buf: &Buffer, sel: &Selection, ch: char, pairs: &[BracketPair]) -> Option<Selection> { /* next grapheme == close */ }

/// With a NON-empty selection and `ch` an opener, wrap the selection in `open`+`close`, keeping the
/// selection over the inner text (EDIT-D5). Returns the composed transaction (two inserts).
pub fn wrap_selection(buf: &Buffer, sel: &Selection, ch: char, pairs: &[BracketPair]) -> Option<Transaction> { /* ChangeSet::compose(insert@lo, insert@hi) */ }
```

**GPUI wiring (`crates/editor/src/view.rs`).** `EditorView` already owns `syntax: Option<EditorSyntax>` which carries the `LanguageId`; expose the pair set once per keystroke. The existing `on_key_down` printable path gains a bracket pre-check *before* the plain `insert_text`:

```rust
fn on_key_down(&mut self, ev: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
    // ... existing guards (key_char Some, non-empty, no ctrl/platform/alt) ...
    let text = ch.clone();
    let pairs = self.syntax.as_ref().map(|s| lini_syntax::bracket_pairs(s.language()))
        .unwrap_or(lini_syntax::DEFAULT_PAIRS);
    if let Some(one_char) = text.chars().next().filter(|_| text.chars().count() == 1) {
        // 1) wrap a non-empty selection; 2) skip over a matching closer; 3) auto-pair an opener
        let (buf, sel) = { let d = self.document.read(cx); (d.buffer_ref(), d.selection().clone()) };
        if sel.primary().min() != sel.primary().max() {
            if let Some(tx) = crate::input::wrap_selection(buf, &sel, one_char, pairs) { return self.apply_tx(tx, cx); }
        } else if let Some(next_sel) = crate::input::skip_over(buf, &sel, one_char, pairs) {
            return self.move_selection(|_,_| next_sel.clone(), cx);
        } else if let Some(tx) = crate::input::auto_pair(buf, &sel, one_char, pairs) {
            return self.apply_tx(tx, cx);
        }
    }
    self.edit_with(move |buf, sel| crate::input::insert_text(buf, sel, &text), cx);
}
```

`apply_tx` is a thin variant of `edit_with` that applies an already-built `Transaction` (needed because `wrap_selection`/`auto_pair` build the transaction from the *current* snapshot, including a `Some(selection)`), then runs the same syntax-reparse tail. No element change: brackets render through the normal glyph path; the between-caret is the ordinary caret quad.

**Files:** Create `crates/syntax/src/brackets.rs` (+`pub mod brackets` + re-export in `crates/syntax/src/lib.rs`). Modify `crates/editor/src/input.rs` (+3 pure fns), `crates/editor/src/view.rs` (`on_key_down` pre-check + `apply_tx` helper). Reuses `ChangeSet::compose`, `Transaction.selection`, `Buffer::apply`.

### 3.3 IME / composition input (marked text)

**Pure model.** IME needs no new pure `text` logic; committed and composing text are ordinary byte-range replacements through `Buffer::apply`. The only new state is the *marked range* (the composing region), stored on `EditorView`:

```rust
// crates/editor/src/view.rs — new field on EditorView
/// The active IME composition (marked-text) byte range, or None when not composing. Painted with a
/// dedicated underline quad; committed on `replace_text_in_range` / `unmark_text` (EDIT-D6/D7).
marked: Option<std::ops::Range<usize>>,
```

**GPUI wiring — `impl gpui::EntityInputHandler for EditorView`** (`crates/editor/src/view.rs`), all ranges converted UTF-16↔byte via `Snapshot::utf16_to_byte`/`byte_to_utf16` (EDIT-D7):

```rust
impl gpui::EntityInputHandler for EditorView {
    fn selected_text_range(&mut self, _ignore: bool, _w: &mut Window, cx: &mut Context<Self>) -> Option<gpui::UTF16Selection> {
        let snap = self.document.read(cx).snapshot();
        let r = self.document.read(cx).selection().primary();
        Some(gpui::UTF16Selection { range: snap.byte_to_utf16(r.min())..snap.byte_to_utf16(r.max()), reversed: r.head < r.anchor })
    }
    fn marked_text_range(&self, _w: &mut Window, cx: &mut Context<Self>) -> Option<Range<usize>> {
        let snap = self.document.read(cx).snapshot();
        self.marked.clone().map(|r| snap.byte_to_utf16(r.start)..snap.byte_to_utf16(r.end))
    }
    fn text_for_range(&mut self, range_utf16: Range<usize>, adj: &mut Option<Range<usize>>, _w: &mut Window, cx: &mut Context<Self>) -> Option<String> { /* byte_slice */ }
    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _w: &mut Window, cx: &mut Context<Self>) {
        // commit: byte range = range (or marked, or selection); edit_with(insert); clear marked.
    }
    fn replace_and_mark_text_in_range(&mut self, range: Option<Range<usize>>, new_text: &str, new_sel: Option<Range<usize>>, _w: &mut Window, cx: &mut Context<Self>) {
        // compose: replace target with new_text, set self.marked to the new byte range, set caret.
    }
    fn unmark_text(&mut self, _w: &mut Window, cx: &mut Context<Self>) { self.marked = None; cx.notify(); }
    fn bounds_for_range(&mut self, range_utf16: Range<usize>, bounds: Bounds<Pixels>, _w: &mut Window, cx: &mut Context<Self>) -> Option<Bounds<Pixels>> { /* row_top + x_for_index for candidate window */ }
    fn character_index_for_point(&mut self, point: Point<Pixels>, _w: &mut Window, cx: &mut Context<Self>) -> Option<usize> { /* reuse EditorHit::byte_at → byte_to_utf16 */ }
}
```

**Element (`crates/editor/src/element.rs`).** In `paint`, after the existing quads, register the input handler and paint the marked-region underline:

```rust
// in EditorElement::paint, gated on a strong upgrade of the weak view handle:
if let Some(view) = self.view.as_ref().and_then(|w| w.upgrade()) {
    window.handle_input(&self.focus, gpui::ElementInputHandler::new(bounds, view), cx);
}
// marked underline: for each visible row, project self.marked (passed in like find_highlights)
// to [start_x, end_x] via the shaped line and paint a thin quad at the row baseline (reuses the
// per-visible-row quad path — same shape as SELECTION/FIND highlights).
```

The element already receives `view: Option<WeakEntity<EditorView>>`; it gains a `focus: FocusHandle` param and a `marked: Option<Range<usize>>` param (mirroring `find_highlights`). `bounds_for_range` feeds the OS candidate window position so CJK/emoji pickers appear at the caret.

**Files:** Modify `crates/editor/src/view.rs` (+`marked` field, `impl EntityInputHandler`, pass `marked` + `focus` to `EditorElement::new`), `crates/editor/src/element.rs` (`EditorElement::new` +2 params, `paint`: `window.handle_input(...)` + marked underline quad, and a new `MARKED_UNDERLINE_COLOR` const next to `SELECTION_COLOR`/`FIND_HIGHLIGHT_COLOR`).

### 3.4 Drag-and-drop text within the editor

**Pure model (`crates/editor/src/input.rs`).** One pure function computes the composed move/copy edit; no gpui:

```rust
/// Build the transaction that drags the text of `source` (a byte range) to collapsed `target`.
/// `copy=false` deletes the source and inserts at the target as ONE composed change (single undo,
/// EDIT-D10); `copy=true` only inserts. Dropping inside `source` returns None (no-op). The result
/// selection covers the re-inserted text at its landing site.
pub fn drag_text(buf: &Buffer, source: std::ops::Range<usize>, target: usize, copy: bool)
    -> Result<Option<Transaction>, TextError> {
    if !copy && (source.start..source.end).contains(&target) { return Ok(None); }
    let text = buf.snapshot().byte_slice(source.clone()).to_string();
    // compose delete(source) then insert(text)@target-adjusted-for-delete via ChangeSet::compose
    // set tx.selection over the landing range; origin = Origin::Command.
}
```

**GPUI wiring — extend the existing mouse handler.** `EditorView::render` already builds the `on_mouse` closure over `EditorMouse::{Down,Drag,Up}` and owns `drag_anchor: Rc<Cell<Option<usize>>>`. Add a parallel `text_drag: Rc<Cell<Option<TextDrag>>>` state:

```rust
#[derive(Clone, Copy)]
struct TextDrag { source: (usize, usize), started: bool } // source = selection at press
```

- `EditorMouse::Down { byte, .. }`: if `byte` lands **inside** the current non-empty primary selection (and it is a single click), set `text_drag = Some(TextDrag { source: (min,max), started:false })` and do **not** collapse the caret yet (defer to Up). Otherwise the existing caret/word behaviour runs.
- `EditorMouse::Drag { byte }`: if `text_drag` is armed, mark `started = true` and store a *drop indicator* byte (a new `Rc<Cell<Option<usize>>>` painted as a caret-thin quad via the existing quad path) instead of extending the selection.
- `EditorMouse::Up`: if a `text_drag` `started`, read `alt` held (see below) → `edit_with(|buf,sel| drag_text(buf, source, drop_byte, copy).map(..))`; else (armed but never moved) collapse the caret to the click (the deferred single-click behaviour). Clear `text_drag` + drop indicator.

`EditorMouse` gains the modifier + a `Move`-vs-`Copy` signal: extend the enum's `Down`/`Drag`/`Up` (or add `modifiers: gpui::Modifiers`) so `element.rs`'s `on_mouse_event` closures forward `ev.modifiers`/`ev.pressed_button`. The drop indicator reuses `window.paint_quad(gpui::fill(caret_bounds, DROP_INDICATOR_COLOR))` — the same shape as the caret quad, positioned at the hovered byte.

**Files:** Modify `crates/editor/src/input.rs` (+`drag_text` pure fn), `crates/editor/src/view.rs` (`text_drag`/`drop_at` `Rc<Cell<..>>` fields, `on_mouse` closure branches, pass `drop_at` to the element), `crates/editor/src/element.rs` (`EditorMouse` gains `modifiers`; `on_mouse_event` closures forward them; `paint` draws the drop-indicator quad; `EditorElement::new` +1 param for `drop_at`). Reuses `ChangeSet::compose`, `Buffer::apply`, and the caret quad path.

## 4. Definition of Done

- **Clipboard**
  - [ ] `copy_payload`, `cut`, `paste`, `select_all` are pure, unit+proptested (round-trips, multi-range join, whole-line collapse).
  - [ ] `⌘C`/`⌘X`/`⌘V`/`⌘A` work via real dispatch (`simulate_keystrokes`) in a `VisualTestContext`; `⌘X` then `⌘V` restores the text; `⌘A` selects `0..len`.
  - [ ] Copy with a collapsed caret copies the whole line + newline; pasting it on another line inserts a full line (EDIT-D2).
  - [ ] Paste uses `Origin::Paste` (does not coalesce into the surrounding typing undo step).
  - [ ] Palette shows Cut/Copy/Paste/Select All gated on `editorFocused`; `commands_setup` frozen-set test updated.
- **Brackets**
  - [ ] `bracket_pairs(Rust)`/`(Json)` return the 5 pairs; `auto_pair`, `skip_over`, `wrap_selection` are proptested.
  - [ ] Typing `(` with a collapsed caret inserts `()` and leaves the caret between them (single undo removes both).
  - [ ] Typing `)` immediately left of an auto-inserted `)` moves over it (no duplicate, no history entry).
  - [ ] With a selection, typing `(` (or `"`) wraps it and keeps the inner selection; typing `)` inserts literally.
  - [ ] Quote auto-pair is suppressed when the next char is a word char (no `""` mid-identifier).
- **IME**
  - [ ] `EditorView: EntityInputHandler` implemented; `EditorElement::paint` calls `window.handle_input` only when focused + the weak view upgrades.
  - [ ] A composition sequence (`replace_and_mark_text_in_range` × N → `replace_text_in_range`) commits the final text and clears `marked`; `unmark_text` clears an aborted composition.
  - [ ] All handler ranges convert UTF-16↔byte; a composition over emoji/CJK lands on grapheme boundaries.
  - [ ] The marked region paints an underline quad; `bounds_for_range` returns the caret rect for the candidate window.
- **Drag-drop**
  - [ ] `drag_text` is pure+proptested: move composes to one change; drop-inside-source is a no-op; copy leaves the source intact.
  - [ ] A press inside a selection + drag + release moves the text to the drop byte as **one** undo step; `alt` copies.
  - [ ] A press inside a selection with **no** movement collapses the caret at the click (deferred single-click).
  - [ ] The drop indicator quad renders at the hovered byte during a drag.
- **Global:** `cargo xtask check` green; no `unwrap`/`expect` outside `#[cfg(test)]`; `#![deny(missing_docs)]` satisfied; new `lini_syntax::brackets` items documented.

## 5. Non-goals / explicitly deferred

- **Multi-caret interactive** clipboard/brackets/drag (drives all `Selection` ranges) — owned by the cursor-selection enabler spec; the pure functions are written N-range-aware but interactive behaviour uses the primary range until that lands.
- **Bracket matching / colourisation / auto-indent-on-newline** (typing `{`+Enter expanding to an indented block) — a later editing/indent phase.
- **Cross-application drag-and-drop** and **file drag into the editor** — this area is intra-editor text drag only (feature scope: "within the editor").
- **Rich clipboard** (HTML/RTF, image paste, multi-cursor clipboard ring) — plain-string entries only.
- **Configurable / user-editable bracket-pair tables** and **`autoClosingPairs` language-config JSON** — hard-coded table now; config-driven pairs later.
- **Snippet expansion / smart quote substitution** — owned by the intellisense/snippet enabler.

## 6. Testing strategy

- **Headless proptests (pure, in `crates/editor/src/input.rs` and `crates/syntax/src/brackets.rs`, `#![allow(clippy::unwrap_used, clippy::expect_used)]` at module scope):**
  - Clipboard: `copy_payload` then `paste` over an empty doc reproduces the copied bytes; cut-then-paste at the same caret is identity; `select_all` yields `0..len` for random docs; whole-line copy always ends in `\n` when the line is non-terminal.
  - Brackets: for every pair, `auto_pair` inserts exactly `open+close` and the caret sits between; `skip_over` fires **iff** the next grapheme equals the closer; `wrap_selection` preserves the inner slice and never crosses a grapheme boundary; auto-pair over multibyte/emoji neighbours never splits a codepoint.
  - Drag: `drag_text` move is length-preserving; the landing selection slice equals the source slice; drop-inside-source ⇒ `None`; copy leaves `buf` unchanged when applied then compared (source still present).
- **`VisualTestContext::draw` element/view tests (`#[gpui::test]`, in `view.rs`/`element.rs`):**
  - Clipboard round-trips via `vcx.write_to_clipboard`/`read_from_clipboard` + `simulate_keystrokes("cmd-c" / "cmd-v" / "cmd-x" / "cmd-a")` (mirrors the existing `undo_redo_round_trip_via_dispatch` pattern).
  - Bracket auto-pair/skip/wrap driven through `simulate_keystrokes` on a `with_language(.., Rust, ..)` view; assert `doc.snapshot().text()` and `selection().primary()`.
  - IME: call the `EntityInputHandler` methods directly on the view entity (`view.update(vcx, |v, cx| v.replace_and_mark_text_in_range(..))`) and assert buffer text + `marked`; a draw pass asserts no panic and (probe) that `handle_input` was registered.
  - Drag: `simulate_mouse_down` inside a pre-set selection → `simulate_mouse_move` → `simulate_mouse_up` (reusing `drag_selects_a_range`'s harness) and assert the text moved + one undo reverts it.
- **Probe/gate tests:** extend the existing virtualization/quad probes so the marked-underline and drop-indicator quads are counted under the O(visible) budget (they must only paint for visible rows); assert `commands_setup` frozen-set + dispatch-table parity tests include the 4 clipboard commands.

## 7. Risks & mitigations

- **IME platform variance (dead keys vs full CJK vs emoji).** Marked-text callbacks differ per IME. *Mitigation:* keep all logic in the `EntityInputHandler` methods (unit-testable by direct call), convert strictly through the existing UTF-16 helpers, and never assume a byte==code-unit; the `on_key_down` fast path stays for the non-composing majority.
- **`on_key_down` vs input-handler double-insertion.** With `handle_input` registered, gpui may route printable keys to the IME path *and* `on_key_down`. *Mitigation:* `accepts_text_input`/`prefers_ime_for_printable_keys` control this; the printable `on_key_down` guard already ignores modified keys, and we early-return from `on_key_down` while `marked.is_some()`.
- **Bracket auto-pair fighting the user (unwanted `()`/`""`).** *Mitigation:* suppress quote-pairing before word chars (EDIT-D3 heuristic), keep skip-over so closers never duplicate, and make every auto-pair a single undo — matching VS Code muscle memory.
- **Drag ambiguity: click-in-selection vs start-drag.** *Mitigation:* defer the caret-collapse to `Up` and require a movement threshold before a drag "starts"; a plain click inside a selection still collapses the caret (EDIT-D9), so no behaviour regresses.
- **Clipboard absent in headless/CI.** `read_from_clipboard` returns `Option`; *mitigation:* handlers no-op on `None`, and tests use the `TestAppContext`/`VisualTestContext` in-memory clipboard rather than the OS pasteboard.
- **Multi-range divergence.** Writing pure functions N-range-aware while interactive code uses the primary risks silent single-caret behaviour. *Mitigation:* the DoD notes the primary-only interactive scope explicitly and the cursor enabler flips it on with no pure-function change.
