//! Keyboard input (spec §7): the editor `actions!` set, a hardcoded Phase-2 keymap, and the pure
//! key/action → `text::Transaction` translation (motions via `Buffer` grapheme methods; edits via
//! the single Buffer::apply chokepoint). No mouse selection, no IME yet.

use gpui::{actions, KeyBinding};
use lini_text::{Buffer, Origin, Selection, SelectionRange, TextError, Transaction};

actions!(
    editor,
    [
        MoveLeft,
        MoveRight,
        MoveUp,
        MoveDown,
        WordLeft,
        WordRight,
        LineStart,
        LineEnd,
        DocStart,
        DocEnd,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        Backspace,
        DeleteForward,
        InsertNewline,
        Undo,
        Redo
    ]
);

/// The hardcoded Phase-2 keymap. Call `cx.bind_keys(default_keymap())` in the binary and in tests.
pub fn default_keymap() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("left", MoveLeft, Some("Editor")),
        KeyBinding::new("right", MoveRight, Some("Editor")),
        KeyBinding::new("up", MoveUp, Some("Editor")),
        KeyBinding::new("down", MoveDown, Some("Editor")),
        KeyBinding::new("home", LineStart, Some("Editor")),
        KeyBinding::new("end", LineEnd, Some("Editor")),
        KeyBinding::new("ctrl-home", DocStart, Some("Editor")),
        KeyBinding::new("ctrl-end", DocEnd, Some("Editor")),
        KeyBinding::new("shift-left", SelectLeft, Some("Editor")),
        KeyBinding::new("shift-right", SelectRight, Some("Editor")),
        KeyBinding::new("shift-up", SelectUp, Some("Editor")),
        KeyBinding::new("shift-down", SelectDown, Some("Editor")),
        KeyBinding::new("backspace", Backspace, Some("Editor")),
        KeyBinding::new("delete", DeleteForward, Some("Editor")),
        KeyBinding::new("enter", InsertNewline, Some("Editor")),
        KeyBinding::new("ctrl-z", Undo, Some("Editor")),
        KeyBinding::new("ctrl-shift-z", Redo, Some("Editor")),
    ]
}

/// Insert `text` at the primary selection range (collapsing it). Builds a `Transaction` from the
/// current buffer state and the text to insert.
pub fn insert_text(buf: &Buffer, sel: &Selection, text: &str) -> Result<Transaction, TextError> {
    let r = sel.primary();
    let lo = r.anchor.min(r.head);
    let hi = r.anchor.max(r.head);
    Transaction::edit(buf.len_bytes(), lo..hi, text, Origin::Type)
}

/// Backspace: delete one grapheme before the caret (or the selection if non-empty).
pub fn backspace(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let r = sel.primary();
    let lo = r.anchor.min(r.head);
    let hi = r.anchor.max(r.head);
    if lo != hi {
        return Transaction::edit(buf.len_bytes(), lo..hi, "", Origin::Command);
    }
    let prev = buf.prev_grapheme_boundary(lo);
    Transaction::edit(buf.len_bytes(), prev..lo, "", Origin::Command)
}

/// Delete forward: delete one grapheme after the caret (or the selection if non-empty).
pub fn delete_forward(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let r = sel.primary();
    let lo = r.anchor.min(r.head);
    let hi = r.anchor.max(r.head);
    if lo != hi {
        return Transaction::edit(buf.len_bytes(), lo..hi, "", Origin::Command);
    }
    let next = buf.next_grapheme_boundary(hi);
    Transaction::edit(buf.len_bytes(), hi..next, "", Origin::Command)
}

/// Move the caret one grapheme to the left (collapses any selection to the lower end).
pub fn move_left(buf: &Buffer, sel: &Selection) -> Selection {
    let r = sel.primary();
    let lo = r.anchor.min(r.head);
    let hi = r.anchor.max(r.head);
    // If a selection exists, collapse to the lower end; otherwise move left one grapheme.
    let pos = if lo != hi {
        lo
    } else {
        buf.prev_grapheme_boundary(lo)
    };
    Selection::new(
        vec![SelectionRange {
            anchor: pos,
            head: pos,
        }],
        0,
    )
}

/// Move the caret one grapheme to the right (collapses any selection to the higher end).
pub fn move_right(buf: &Buffer, sel: &Selection) -> Selection {
    let r = sel.primary();
    let lo = r.anchor.min(r.head);
    let hi = r.anchor.max(r.head);
    // If a selection exists, collapse to the higher end; otherwise move right one grapheme.
    let pos = if lo != hi {
        hi
    } else {
        buf.next_grapheme_boundary(hi)
    };
    Selection::new(
        vec![SelectionRange {
            anchor: pos,
            head: pos,
        }],
        0,
    )
}

/// Move the caret to the start of its line.
pub fn line_start(buf: &Buffer, sel: &Selection) -> Selection {
    let head = buf.line_start(sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: head, head }], 0)
}

/// Move the caret to the end of its line (before any trailing newline).
pub fn line_end(buf: &Buffer, sel: &Selection) -> Selection {
    let head = buf.line_end(sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: head, head }], 0)
}

/// Move the caret to the very start of the document.
pub fn doc_start() -> Selection {
    Selection::cursor(0)
}

/// Move the caret to the very end of the document.
pub fn doc_end(buf: &Buffer) -> Selection {
    let end = buf.len_bytes();
    Selection::cursor(end)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::{Buffer, Selection, SelectionRange};

    #[test]
    fn insert_text_appends_at_end() {
        let mut b = Buffer::new("abc");
        let sel = Selection::new(vec![SelectionRange { anchor: 3, head: 3 }], 0);
        let tx = insert_text(&b, &sel, "d").unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "abcd");
    }

    #[test]
    fn insert_text_replaces_selection() {
        let mut b = Buffer::new("abc");
        let sel = Selection::new(vec![SelectionRange { anchor: 1, head: 3 }], 0);
        let tx = insert_text(&b, &sel, "X").unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "aX");
    }

    #[test]
    fn backspace_deletes_one_grapheme() {
        // 'é' is 2 bytes (UTF-8); caret at byte 3 (after é)
        let mut b = Buffer::new("aé");
        let sel = Selection::new(vec![SelectionRange { anchor: 3, head: 3 }], 0);
        let tx = backspace(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a");
    }

    #[test]
    fn backspace_at_start_is_noop() {
        let mut b = Buffer::new("ab");
        let sel = Selection::cursor(0);
        let tx = backspace(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "ab"); // no change: prev boundary of 0 is 0
    }

    #[test]
    fn backspace_with_selection_deletes_range() {
        let mut b = Buffer::new("abcd");
        let sel = Selection::new(vec![SelectionRange { anchor: 1, head: 3 }], 0);
        let tx = backspace(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "ad");
    }

    #[test]
    fn delete_forward_removes_next_grapheme() {
        // emoji '😀' is 4 bytes; caret at 0
        let mut b = Buffer::new("😀b");
        let sel = Selection::cursor(0);
        let tx = delete_forward(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "b");
    }

    #[test]
    fn move_left_steps_one_grapheme() {
        let b = Buffer::new("aé"); // é is 2 bytes, so boundaries: 0, 1, 3
        let sel = Selection::cursor(3);
        let next_sel = move_left(&b, &sel);
        assert_eq!(next_sel.primary().head, 1);
    }

    #[test]
    fn move_right_steps_one_grapheme() {
        let b = Buffer::new("aé");
        let sel = Selection::cursor(0);
        let next_sel = move_right(&b, &sel);
        assert_eq!(next_sel.primary().head, 1);
    }

    #[test]
    fn move_left_with_selection_collapses_to_lower() {
        let b = Buffer::new("abcd");
        let sel = Selection::new(vec![SelectionRange { anchor: 1, head: 3 }], 0);
        let next_sel = move_left(&b, &sel);
        assert_eq!(next_sel.primary().head, 1);
        assert_eq!(next_sel.primary().anchor, 1);
    }

    #[test]
    fn move_right_with_selection_collapses_to_higher() {
        let b = Buffer::new("abcd");
        let sel = Selection::new(vec![SelectionRange { anchor: 1, head: 3 }], 0);
        let next_sel = move_right(&b, &sel);
        assert_eq!(next_sel.primary().head, 3);
        assert_eq!(next_sel.primary().anchor, 3);
    }

    #[test]
    fn line_start_moves_to_beginning_of_line() {
        let b = Buffer::new("hello\nworld");
        let sel = Selection::cursor(9); // in "world"
        let next_sel = line_start(&b, &sel);
        assert_eq!(next_sel.primary().head, 6); // start of "world"
    }

    #[test]
    fn line_end_moves_to_end_of_line() {
        let b = Buffer::new("hello\nworld");
        let sel = Selection::cursor(2); // in "hello"
        let next_sel = line_end(&b, &sel);
        assert_eq!(next_sel.primary().head, 5); // before '\n'
    }

    #[test]
    fn doc_start_goes_to_zero() {
        let next_sel = doc_start();
        assert_eq!(next_sel.primary().head, 0);
    }

    #[test]
    fn doc_end_goes_to_buffer_end() {
        let b = Buffer::new("hello");
        let next_sel = doc_end(&b);
        assert_eq!(next_sel.primary().head, 5);
    }
}
