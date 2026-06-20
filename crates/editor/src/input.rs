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
        Redo,
        PageUp,
        PageDown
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
        KeyBinding::new("pageup", PageUp, Some("Editor")),
        KeyBinding::new("pagedown", PageDown, Some("Editor")),
    ]
}

/// Clamp a proposed scroll offset (fractional lines) to `[0, max_scroll]` where
/// `max_scroll = max(0, line_count - rows_in_view)`. Pure; unit-tested.
pub fn clamp_scroll(proposed: f32, line_count: usize, rows_in_view: f32) -> f32 {
    let max_scroll = (line_count as f32 - rows_in_view).max(0.0);
    proposed.clamp(0.0, max_scroll)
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

/// Move the caret one row up (`delta = -1`) or down (`delta = +1`), preserving the byte-column
/// offset within the line.  The target column is clamped to the target line's byte length, then
/// snapped to the nearest grapheme boundary at-or-before that position so the caret never lands
/// mid-grapheme.  When `extend` is `true` the anchor is kept (shift+arrow selection); when
/// `false` the result is a collapsed cursor.
///
/// **Goal-column memory** (remembering the *widest* column across a sequence of vertical moves
/// through short intervening lines) is deferred to a later phase; passing through a line that is
/// shorter than `col` will shorten the column for subsequent moves in the same sequence.
pub fn move_vertical(buf: &Buffer, sel: &Selection, delta: isize, extend: bool) -> Selection {
    let head = sel.primary().head;
    let p = buf.byte_to_point(head);
    let target_row = if delta < 0 {
        p.row.saturating_sub(1)
    } else {
        p.row + 1 // point_to_byte clamps row to the last real line
    };
    let raw = buf.point_to_byte(lini_core::Point {
        row: target_row,
        col: p.col,
    });
    let new_head = buf.clip_to_grapheme(raw);
    if extend {
        Selection::new(
            vec![SelectionRange {
                anchor: sel.primary().anchor,
                head: new_head,
            }],
            0,
        )
    } else {
        Selection::new(
            vec![SelectionRange {
                anchor: new_head,
                head: new_head,
            }],
            0,
        )
    }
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

    // ── vertical motion ──────────────────────────────────────────────────────

    #[test]
    fn move_up_goes_to_the_row_above_same_column() {
        // "abc\ndef\nghi" — col 2 on row 2 should land at col 2 on row 1.
        let b = Buffer::new("abc\ndef\nghi");
        // Row 2 starts at byte 8 ('g'); col 2 = byte 10 ('i').
        let sel = Selection::cursor(10);
        let next = move_vertical(&b, &sel, -1, false);
        // Row 1 starts at byte 4 ('d'); col 2 = byte 6 ('f').
        assert_eq!(next.primary().head, 6);
        assert_eq!(next.primary().anchor, 6); // collapsed
    }

    #[test]
    fn move_down_goes_to_the_row_below() {
        let b = Buffer::new("abc\ndef\nghi");
        // Row 0, col 2 → byte 2 ('c').
        let sel = Selection::cursor(2);
        let next = move_vertical(&b, &sel, 1, false);
        // Row 1 starts at byte 4 ('d'); col 2 = byte 6 ('f').
        assert_eq!(next.primary().head, 6);
    }

    #[test]
    fn move_up_at_top_row_clamps() {
        // Already on row 0 — moving up should stay on row 0 at the same (clamped) col.
        let b = Buffer::new("hello\nworld");
        let sel = Selection::cursor(3); // row 0, col 3 ('l')
        let next = move_vertical(&b, &sel, -1, false);
        assert_eq!(next.primary().head, 3); // unchanged
    }

    #[test]
    fn move_down_at_last_row_clamps() {
        // "abc\nde" — row 1 is the last row; moving down should stay on row 1.
        let b = Buffer::new("abc\nde");
        // Row 1, col 1 → byte 5 ('e').
        let sel = Selection::cursor(5);
        let next = move_vertical(&b, &sel, 1, false);
        assert_eq!(next.primary().head, 5); // row 1, col 1 again
    }

    #[test]
    fn vertical_motion_lands_on_grapheme_boundary() {
        // Row 0: "a😀b" (a=1 byte, 😀=4 bytes, b=1 byte → 6 bytes total)
        // Row 1: "abcdef" (all single-byte)
        // Caret at row 1, col 3 (byte 10 = 'd'); moving up should land at col 3 on row 0.
        // Col 3 on row 0 = start byte 3 = mid-emoji (byte offset 3 within the emoji).
        // clip_to_grapheme(3) should snap back to byte 1 (start of 'a' → actually it snaps to
        // the boundary *at or before* the offset: the emoji starts at byte 1, so boundary 1).
        let b = Buffer::new("a😀b\nabcdef");
        // Row 0 bytes:  0='a', 1..4='😀' (4 bytes, boundaries 0,1,5), 5='b' → len=6, row ends at \n byte 6
        // Row 1 starts at byte 7.
        // col 3 on row 1 = byte 7+3 = 10 = 'd'
        let sel = Selection::cursor(10);
        let next = move_vertical(&b, &sel, -1, false);
        // col 3 on row 0: point_to_byte({row:0, col:3}) = byte 3 (mid-😀 at byte offset 3 within the line? no:
        // col is the byte offset within the line, so byte 0+3 = 3 (absolute)).
        // clip_to_grapheme(3) → mid-😀 → snaps to boundary 1.
        assert_eq!(next.primary().head, 1);
        // Verify it IS a grapheme boundary by checking the next move is correct.
        assert!(next.primary().head <= b.len_bytes());
    }

    #[test]
    fn clamp_scroll_bounds_the_offset() {
        assert_eq!(clamp_scroll(-5.0, 100, 10.0), 0.0);
        assert_eq!(clamp_scroll(999.0, 100, 10.0), 90.0); // max_scroll = 100 - 10
        assert_eq!(clamp_scroll(20.0, 100, 10.0), 20.0);
        // Fewer lines than rows_in_view → max_scroll is 0, always clamp to 0.
        assert_eq!(clamp_scroll(5.0, 5, 10.0), 0.0);
    }

    #[test]
    fn select_up_keeps_anchor_extends_head() {
        // "hello\nworld" — anchor at byte 9 ('l' in "world"), move head up 1 row with extend.
        let b = Buffer::new("hello\nworld");
        // Start with a collapsed cursor at byte 9, then extend up.
        let sel = Selection::new(vec![SelectionRange { anchor: 9, head: 9 }], 0);
        let next = move_vertical(&b, &sel, -1, true);
        // anchor stays at 9; head moves to row 0, col 3 = byte 3 ('l' in "hello").
        assert_eq!(next.primary().anchor, 9);
        assert_eq!(next.primary().head, 3);
    }
}
