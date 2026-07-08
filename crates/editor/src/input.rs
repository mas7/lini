//! Keyboard input (spec §7): the editor `actions!` set, a hardcoded Phase-2 keymap, and the pure
//! key/action → `text::Transaction` translation (motions via `Buffer` grapheme methods; edits via
//! the single Buffer::apply chokepoint). No mouse selection, no IME yet.

use gpui::{actions, KeyBinding};
use lini_syntax::BracketPair;
use lini_text::{
    Buffer, ChangeSet, Origin, Selection, SelectionRange, Snapshot, TextError, Transaction,
};

actions!(
    editor,
    [
        MoveLeft,
        MoveRight,
        MoveUp,
        MoveDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        WordPartLeft,
        WordPartRight,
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
        DeleteWordLeft,
        DeleteWordRight,
        DeleteWordPartLeft,
        DeleteWordPartRight,
        InsertNewline,
        Tab,
        Outdent,
        MoveLineUp,
        MoveLineDown,
        DuplicateLineUp,
        DuplicateLineDown,
        DeleteLine,
        CopyLineUp,
        CopyLineDown,
        JoinLines,
        SortLinesAsc,
        SortLinesDesc,
        ReverseLines,
        DedupLines,
        TrimTrailingWhitespace,
        InsertFinalNewline,
        UpperCase,
        LowerCase,
        TitleCase,
        SnakeCase,
        CamelCase,
        Transpose,
        InsertLineBelow,
        InsertLineAbove,
        ToggleLineComment,
        ToggleBlockComment,
        Undo,
        Redo,
        PageUp,
        PageDown,
        Cut,
        Copy,
        Paste,
        SelectAll,
        AddCursorAbove,
        AddCursorBelow,
        AddSelectionToNextMatch,
        SelectAllMatches,
        ExpandSelection,
        ShrinkSelection,
        JumpToBracket,
        SelectToBracket
    ]
);

/// The hardcoded Phase-2 keymap. Call `cx.bind_keys(default_keymap())` in the binary and in tests.
///
/// Retained for the Task-17 migration snapshot oracle (it is the authoritative set of editor
/// bindings the data-driven keymap must reproduce). Production now compiles the data-driven keymap
/// via [`bind_command`]; the workbench's `default_keymap()` is the live binding source.
pub fn default_keymap() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("left", MoveLeft, Some("Editor")),
        KeyBinding::new("right", MoveRight, Some("Editor")),
        KeyBinding::new("up", MoveUp, Some("Editor")),
        KeyBinding::new("down", MoveDown, Some("Editor")),
        KeyBinding::new("alt-left", WordLeft, Some("Editor")),
        KeyBinding::new("alt-right", WordRight, Some("Editor")),
        KeyBinding::new("shift-alt-left", SelectWordLeft, Some("Editor")),
        KeyBinding::new("shift-alt-right", SelectWordRight, Some("Editor")),
        KeyBinding::new("ctrl-left", WordPartLeft, Some("Editor")),
        KeyBinding::new("ctrl-right", WordPartRight, Some("Editor")),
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
        KeyBinding::new("alt-backspace", DeleteWordLeft, Some("Editor")),
        KeyBinding::new("alt-delete", DeleteWordRight, Some("Editor")),
        KeyBinding::new("ctrl-backspace", DeleteWordPartLeft, Some("Editor")),
        KeyBinding::new("enter", InsertNewline, Some("Editor")),
        KeyBinding::new("tab", Tab, Some("Editor")),
        KeyBinding::new("shift-tab", Outdent, Some("Editor")),
        KeyBinding::new("alt-up", MoveLineUp, Some("Editor")),
        KeyBinding::new("alt-down", MoveLineDown, Some("Editor")),
        KeyBinding::new("shift-alt-up", DuplicateLineUp, Some("Editor")),
        KeyBinding::new("shift-alt-down", DuplicateLineDown, Some("Editor")),
        KeyBinding::new("cmd-shift-k", DeleteLine, Some("Editor")),
        KeyBinding::new("ctrl-shift-j", JoinLines, Some("Editor")),
        KeyBinding::new("ctrl-t", Transpose, Some("Editor")),
        KeyBinding::new("cmd-enter", InsertLineBelow, Some("Editor")),
        KeyBinding::new("cmd-shift-enter", InsertLineAbove, Some("Editor")),
        KeyBinding::new("cmd-/", ToggleLineComment, Some("Editor")),
        KeyBinding::new("shift-alt-a", ToggleBlockComment, Some("Editor")),
        KeyBinding::new("ctrl-z", Undo, Some("Editor")),
        KeyBinding::new("ctrl-shift-z", Redo, Some("Editor")),
        KeyBinding::new("pageup", PageUp, Some("Editor")),
        KeyBinding::new("pagedown", PageDown, Some("Editor")),
        KeyBinding::new("cmd-x", Cut, Some("Editor")),
        KeyBinding::new("cmd-c", Copy, Some("Editor")),
        KeyBinding::new("cmd-v", Paste, Some("Editor")),
        KeyBinding::new("cmd-a", SelectAll, Some("Editor")),
    ]
}

/// Compile one data-driven binding for an `editor.*` command into a gpui [`KeyBinding`].
///
/// `command` is the dot-scoped command id (e.g. `"editor.moveLeft"`); `keystroke` is a gpui-style
/// chord; `context` is the gpui key-context the caller derived from the binding's `when`-clause
/// (normally `Some("Editor")`). Returns `None` for any id this surface does not own, so the
/// workbench can try the next surface. This is the editor half of the Task-17 registration table —
/// it keeps the `actions!` structs private to this crate while exposing a data-driven compile path.
pub fn bind_command(command: &str, keystroke: &str, context: Option<&str>) -> Option<KeyBinding> {
    Some(match command {
        "editor.moveLeft" => KeyBinding::new(keystroke, MoveLeft, context),
        "editor.moveRight" => KeyBinding::new(keystroke, MoveRight, context),
        "editor.moveUp" => KeyBinding::new(keystroke, MoveUp, context),
        "editor.moveDown" => KeyBinding::new(keystroke, MoveDown, context),
        "editor.wordLeft" => KeyBinding::new(keystroke, WordLeft, context),
        "editor.wordRight" => KeyBinding::new(keystroke, WordRight, context),
        "editor.selectWordLeft" => KeyBinding::new(keystroke, SelectWordLeft, context),
        "editor.selectWordRight" => KeyBinding::new(keystroke, SelectWordRight, context),
        "editor.wordPartLeft" => KeyBinding::new(keystroke, WordPartLeft, context),
        "editor.wordPartRight" => KeyBinding::new(keystroke, WordPartRight, context),
        "editor.lineStart" => KeyBinding::new(keystroke, LineStart, context),
        "editor.lineEnd" => KeyBinding::new(keystroke, LineEnd, context),
        "editor.docStart" => KeyBinding::new(keystroke, DocStart, context),
        "editor.docEnd" => KeyBinding::new(keystroke, DocEnd, context),
        "editor.selectLeft" => KeyBinding::new(keystroke, SelectLeft, context),
        "editor.selectRight" => KeyBinding::new(keystroke, SelectRight, context),
        "editor.selectUp" => KeyBinding::new(keystroke, SelectUp, context),
        "editor.selectDown" => KeyBinding::new(keystroke, SelectDown, context),
        "editor.backspace" => KeyBinding::new(keystroke, Backspace, context),
        "editor.deleteForward" => KeyBinding::new(keystroke, DeleteForward, context),
        "editor.deleteWordLeft" => KeyBinding::new(keystroke, DeleteWordLeft, context),
        "editor.deleteWordRight" => KeyBinding::new(keystroke, DeleteWordRight, context),
        "editor.deleteWordPartLeft" => KeyBinding::new(keystroke, DeleteWordPartLeft, context),
        "editor.deleteWordPartRight" => KeyBinding::new(keystroke, DeleteWordPartRight, context),
        "editor.insertNewline" => KeyBinding::new(keystroke, InsertNewline, context),
        "editor.tab" => KeyBinding::new(keystroke, Tab, context),
        "editor.outdent" => KeyBinding::new(keystroke, Outdent, context),
        "editor.moveLineUp" => KeyBinding::new(keystroke, MoveLineUp, context),
        "editor.moveLineDown" => KeyBinding::new(keystroke, MoveLineDown, context),
        "editor.duplicateLineUp" => KeyBinding::new(keystroke, DuplicateLineUp, context),
        "editor.duplicateLineDown" => KeyBinding::new(keystroke, DuplicateLineDown, context),
        "editor.deleteLine" => KeyBinding::new(keystroke, DeleteLine, context),
        "editor.joinLines" => KeyBinding::new(keystroke, JoinLines, context),
        "editor.transpose" => KeyBinding::new(keystroke, Transpose, context),
        "editor.insertLineBelow" => KeyBinding::new(keystroke, InsertLineBelow, context),
        "editor.insertLineAbove" => KeyBinding::new(keystroke, InsertLineAbove, context),
        "editor.toggleLineComment" => KeyBinding::new(keystroke, ToggleLineComment, context),
        "editor.toggleBlockComment" => KeyBinding::new(keystroke, ToggleBlockComment, context),
        "editor.undo" => KeyBinding::new(keystroke, Undo, context),
        "editor.redo" => KeyBinding::new(keystroke, Redo, context),
        "editor.pageUp" => KeyBinding::new(keystroke, PageUp, context),
        "editor.pageDown" => KeyBinding::new(keystroke, PageDown, context),
        "editor.cut" => KeyBinding::new(keystroke, Cut, context),
        "editor.copy" => KeyBinding::new(keystroke, Copy, context),
        "editor.paste" => KeyBinding::new(keystroke, Paste, context),
        "editor.selectAll" => KeyBinding::new(keystroke, SelectAll, context),
        "editor.addCursorAbove" => KeyBinding::new(keystroke, AddCursorAbove, context),
        "editor.addCursorBelow" => KeyBinding::new(keystroke, AddCursorBelow, context),
        "editor.addSelectionToNextMatch" => {
            KeyBinding::new(keystroke, AddSelectionToNextMatch, context)
        }
        "editor.selectAllMatches" => KeyBinding::new(keystroke, SelectAllMatches, context),
        "editor.expandSelection" => KeyBinding::new(keystroke, ExpandSelection, context),
        "editor.shrinkSelection" => KeyBinding::new(keystroke, ShrinkSelection, context),
        "editor.jumpToBracket" => KeyBinding::new(keystroke, JumpToBracket, context),
        "editor.selectToBracket" => KeyBinding::new(keystroke, SelectToBracket, context),
        _ => return None,
    })
}

/// Clamp a proposed scroll offset (fractional lines) to `[0, max_scroll]` where
/// `max_scroll = max(0, line_count - rows_in_view)`. Pure; unit-tested.
pub fn clamp_scroll(proposed: f32, line_count: usize, rows_in_view: f32) -> f32 {
    let max_scroll = (line_count as f32 - rows_in_view).max(0.0);
    proposed.clamp(0.0, max_scroll)
}

/// Insert `text` at every selection range (collapsing each).
///
/// Builds a single atomic [`Transaction`] via [`Transaction::edit_many`]: one edit per range
/// in sorted order. The post-edit selection places a collapsed caret after each inserted run,
/// adjusted for the accumulated offset from earlier inserts.
pub fn insert_text(buf: &Buffer, sel: &Selection, text: &str) -> Result<Transaction, TextError> {
    let mut edits = Vec::new();
    let mut carets = Vec::new();
    let mut delta: isize = 0;
    for r in sel.ranges() {
        let lo = r.min();
        let hi = r.max();
        edits.push((lo..hi, text.to_string()));
        // Caret lands after the inserted text, accounting for accumulated delta.
        let caret = (lo as isize + delta) as usize + text.len();
        carets.push(SelectionRange::cursor(caret));
        // Each replace removes (hi-lo) old bytes and inserts text.len() new bytes.
        delta += text.len() as isize - (hi - lo) as isize;
    }
    Transaction::edit_many(
        buf.len_bytes(),
        &edits,
        Selection::with_ranges(carets, sel.primary_index()),
        Origin::Type,
    )
}

/// Backspace: delete one grapheme before each caret (or each selection range if non-empty).
///
/// No-op ranges (caret at doc start with no selection) are skipped; if ALL ranges are
/// no-ops the returned transaction is identity.
pub fn backspace(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let mut edits = Vec::new();
    let mut carets = Vec::new();
    let mut delta: isize = 0;
    for r in sel.ranges() {
        let (lo, hi) = (r.min(), r.max());
        let (start, end) = if lo != hi {
            (lo, hi)
        } else {
            (buf.prev_grapheme_boundary(lo), lo)
        };
        edits.push((start..end, String::new()));
        carets.push(SelectionRange::cursor((start as isize + delta) as usize));
        delta -= (end - start) as isize;
    }
    Transaction::edit_many(
        buf.len_bytes(),
        &edits,
        Selection::with_ranges(carets, sel.primary_index()),
        Origin::Command,
    )
}

/// Delete forward: delete one grapheme after each caret (or each selection range if non-empty).
pub fn delete_forward(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let mut edits = Vec::new();
    let mut carets = Vec::new();
    let mut delta: isize = 0;
    for r in sel.ranges() {
        let (lo, hi) = (r.min(), r.max());
        let (start, end) = if lo != hi {
            (lo, hi)
        } else {
            let next = buf.next_grapheme_boundary(hi);
            (hi, next)
        };
        edits.push((start..end, String::new()));
        carets.push(SelectionRange::cursor((start as isize + delta) as usize));
        delta -= (end - start) as isize;
    }
    Transaction::edit_many(
        buf.len_bytes(),
        &edits,
        Selection::with_ranges(carets, sel.primary_index()),
        Origin::Command,
    )
}

/// Delete from the caret to the previous word boundary (or the selection if non-empty).
pub fn delete_word_left(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let r = sel.primary();
    let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    if lo != hi {
        return Transaction::edit(buf.len_bytes(), lo..hi, "", Origin::Command);
    }
    let start = buf.prev_word_boundary(lo);
    Transaction::edit(buf.len_bytes(), start..lo, "", Origin::Command)
}

/// Delete from the caret to the next word boundary (or the selection if non-empty).
pub fn delete_word_right(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let r = sel.primary();
    let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    if lo != hi {
        return Transaction::edit(buf.len_bytes(), lo..hi, "", Origin::Command);
    }
    let end = buf.next_word_boundary(hi);
    Transaction::edit(buf.len_bytes(), hi..end, "", Origin::Command)
}

/// Delete from the caret to the previous subword boundary (camel/snake; or the selection).
pub fn delete_word_part_left(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let r = sel.primary();
    let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    if lo != hi {
        return Transaction::edit(buf.len_bytes(), lo..hi, "", Origin::Command);
    }
    let start = buf.prev_subword_boundary(lo);
    Transaction::edit(buf.len_bytes(), start..lo, "", Origin::Command)
}

/// Delete from the caret to the next subword boundary (camel/snake; or the selection).
pub fn delete_word_part_right(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let r = sel.primary();
    let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    if lo != hi {
        return Transaction::edit(buf.len_bytes(), lo..hi, "", Origin::Command);
    }
    let end = buf.next_subword_boundary(hi);
    Transaction::edit(buf.len_bytes(), hi..end, "", Origin::Command)
}

/// The clipboard payload for the current selection (spec §3.1, EDIT-D2).
pub struct ClipboardPayload {
    /// The text to place on the clipboard.
    pub text: String,
    /// True when this is a whole-line copy of a collapsed caret (paste re-inserts a full line).
    pub whole_line: bool,
}

/// Compute the clipboard payload: joined non-empty ranges, or the caret's whole line when collapsed.
///
/// Phase-1 asymmetry (reconcile when the multi-cursor core lands — see the cursor-selection
/// workstream): this joins the text of ALL non-empty ranges, but [`cut`] and [`paste`] act on
/// `sel.primary()` only. Harmless today (no command yet produces a multi-range selection); with
/// real multi-cursor, either restrict this to the primary range or make cut/paste act per-range.
pub fn copy_payload(buf: &Buffer, sel: &Selection) -> ClipboardPayload {
    let snap = buf.snapshot();
    let any = sel.ranges().iter().any(|r| r.min() != r.max());
    if any {
        let text = sel
            .ranges()
            .iter()
            .filter(|r| r.min() != r.max())
            .map(|r| {
                snap.byte_slice(r.min()..r.max())
                    .chunks()
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        ClipboardPayload {
            text,
            whole_line: false,
        }
    } else {
        let head = sel.primary().head;
        let ls = buf.line_start(head);
        let le = buf.line_end(head);
        let end = buf.next_grapheme_boundary(le).max(le);
        let text = snap.byte_slice(ls..end).chunks().collect::<String>();
        ClipboardPayload {
            text,
            whole_line: true,
        }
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
    let mut tx = Transaction::edit(buf.len_bytes(), lo..hi, "", Origin::Command)?;
    // Collapse the caret to the deletion point so a following paste re-inserts in place.
    tx.selection = Some(Selection::cursor(lo));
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
        vec![SelectionRange {
            anchor: 0,
            head: buf.len_bytes(),
        }],
        0,
    )
}

/// Move the primary caret to the partner of the bracket at/after the caret; unchanged if none.
pub fn jump_to_bracket(snap: &Snapshot, sel: &Selection) -> Selection {
    match lini_text::match_at(snap, sel.primary().head, lini_text::DEFAULT_PAIRS) {
        Some((_here, partner)) => Selection::cursor(partner.start),
        None => sel.clone(),
    }
}

/// Extend the primary selection head to the partner bracket; unchanged if none.
pub fn select_to_bracket(snap: &Snapshot, sel: &Selection) -> Selection {
    match lini_text::match_at(snap, sel.primary().head, lini_text::DEFAULT_PAIRS) {
        Some((_here, partner)) => Selection::new(
            vec![SelectionRange {
                anchor: sel.primary().anchor,
                head: partner.start,
            }],
            0,
        ),
        None => sel.clone(),
    }
}

/// A word char for quote-pairing suppression.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Auto-pair `ch` at a collapsed caret: insert `open+close`, caret between (spec §3.2/EDIT-D4).
/// `None` when there is a selection, `ch` is not an opener, or a quote would pair before a word char.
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
        let snap = buf.snapshot();
        let after = snap.byte_slice(r.head..buf.next_grapheme_boundary(r.head).max(r.head));
        if after
            .chunks()
            .next()
            .and_then(|s| s.chars().next())
            .is_some_and(is_word_char)
        {
            return None;
        }
    }
    let inserted = format!("{}{}", pair.open, pair.close);
    let mut tx =
        Transaction::edit(buf.len_bytes(), r.head..r.head, &inserted, Origin::Type).ok()?;
    tx.selection = Some(Selection::cursor(r.head + pair.open.len_utf8()));
    Some(tx)
}

/// Type over an auto-inserted closer at a collapsed caret (caret move, no edit — EDIT-D4).
/// `None` unless the next grapheme is exactly `ch` and `ch` is a known closer.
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
        vec![SelectionRange {
            anchor: lo + open_len,
            head: lo + open_len + inner.len(),
        }],
        0,
    ));
    Some(tx)
}

/// Build the transaction that drags `source`'s text to collapsed `target` (spec §3.4, EDIT-D9/D10).
/// `copy=false` deletes the source (single composed change ⇒ one undo); `copy=true` only inserts.
/// Dropping inside `source` (move) returns `Ok(None)`. The result selection covers the landed text.
pub fn drag_text(
    buf: &Buffer,
    source: std::ops::Range<usize>,
    target: usize,
    copy: bool,
) -> Result<Option<Transaction>, TextError> {
    if !copy && source.contains(&target) {
        return Ok(None);
    }
    let snap = buf.snapshot();
    let text = snap.byte_slice(source.clone()).chunks().collect::<String>();
    if copy {
        let mut tx = Transaction::edit(buf.len_bytes(), target..target, &text, Origin::Command)?;
        tx.selection = Some(Selection::new(
            vec![SelectionRange {
                anchor: target,
                head: target + text.len(),
            }],
            0,
        ));
        return Ok(Some(tx));
    }
    // Move: delete source, then insert at target adjusted for the deletion, composed into one change.
    let del = ChangeSet::replace(buf.len_bytes(), source.clone(), "")?;
    let after_del_len = buf.len_bytes() - (source.end - source.start);
    let landing = if target >= source.end {
        target - (source.end - source.start)
    } else {
        target
    };
    let ins = ChangeSet::replace(after_del_len, landing..landing, &text)?;
    let changes = del.compose(ins)?;
    let mut tx = Transaction {
        changes,
        selection: None,
        origin: Origin::Command,
        add_to_history: true,
    };
    tx.selection = Some(Selection::new(
        vec![SelectionRange {
            anchor: landing,
            head: landing + text.len(),
        }],
        0,
    ));
    Ok(Some(tx))
}

/// Move every caret one grapheme to the left (collapses any selection range to its lower end).
pub fn move_left(buf: &Buffer, sel: &Selection) -> Selection {
    let ranges = sel
        .ranges()
        .iter()
        .map(|r| {
            let (lo, hi) = (r.min(), r.max());
            let pos = if lo != hi {
                lo
            } else {
                buf.prev_grapheme_boundary(lo)
            };
            SelectionRange::cursor(pos)
        })
        .collect();
    Selection::with_ranges(ranges, sel.primary_index())
}

/// Move every caret one grapheme to the right (collapses any selection range to its higher end).
pub fn move_right(buf: &Buffer, sel: &Selection) -> Selection {
    let ranges = sel
        .ranges()
        .iter()
        .map(|r| {
            let (lo, hi) = (r.min(), r.max());
            let pos = if lo != hi {
                hi
            } else {
                buf.next_grapheme_boundary(hi)
            };
            SelectionRange::cursor(pos)
        })
        .collect();
    Selection::with_ranges(ranges, sel.primary_index())
}

/// Move every caret to the start of its line (column 0, before any content).
///
/// The `LineStart` (Home) action uses [`smart_home`] for single-caret interactive toggling.
/// This function provides the simple "go to column 0" primitive used by multi-cursor motions.
pub fn line_start(buf: &Buffer, sel: &Selection) -> Selection {
    let ranges = sel
        .ranges()
        .iter()
        .map(|r| {
            let pos = buf.line_start(r.head);
            SelectionRange::cursor(pos)
        })
        .collect();
    Selection::with_ranges(ranges, sel.primary_index())
}

/// Move every caret to the end of its line (before any trailing newline).
pub fn line_end(buf: &Buffer, sel: &Selection) -> Selection {
    let ranges = sel
        .ranges()
        .iter()
        .map(|r| {
            let pos = buf.line_end(r.head);
            SelectionRange::cursor(pos)
        })
        .collect();
    Selection::with_ranges(ranges, sel.primary_index())
}

/// Smart-home (WLE-D10): toggle between the first non-whitespace column and column 0. When the
/// caret sits anywhere other than the first non-whitespace character it jumps there; when it is
/// already at the first non-whitespace character it jumps to the true line start via [`line_start`].
/// A line that is entirely whitespace toggles between its end-of-content and its start.
pub fn smart_home(buf: &Buffer, sel: &Selection) -> Selection {
    let head = sel.primary().head;
    let ls = buf.line_start(head);
    let le = buf.line_end(head);
    let line: String = buf.byte_slice(ls..le).chunks().collect();
    let first_nonws = ls
        + line
            .chars()
            .take_while(|c| c.is_whitespace())
            .map(|c| c.len_utf8())
            .sum::<usize>();
    if head == first_nonws {
        // Already at first non-ws: jump to column 0 using the multi-cursor primitive.
        line_start(buf, sel)
    } else {
        Selection::new(
            vec![SelectionRange {
                anchor: first_nonws,
                head: first_nonws,
            }],
            0,
        )
    }
}

/// Move the caret one row up (`delta = -1`) or down (`delta = +1`), preserving the **grapheme**
/// column within the line.  The delta magnitude is honored (e.g. `delta = -25` moves up 25 rows),
/// which makes PageUp/PageDown work correctly.  The target column is clamped to the target line's
/// CONTENT end (before any trailing `\n`/`\r\n`) and lands on a grapheme boundary, so the caret
/// never sits on a trailing newline or mid-grapheme.  When `extend` is `true` the anchor is kept
/// (shift+arrow selection); when `false` the result is a collapsed cursor.
///
/// The column is counted in grapheme clusters, NOT bytes (m5): `Point::col` is a raw byte offset, so
/// reusing it across lines made a single Up/Down jump several visual columns whenever the source line
/// held multibyte text (accented Latin, CJK, emoji) — a 4-byte emoji advanced `col` by 4. Counting
/// graphemes keeps the caret under the same on-screen cell in this monospace editor.
///
/// **Goal-column memory** (remembering the *widest* column across a sequence of vertical moves
/// through short intervening lines) is deferred to a later phase; passing through a line that is
/// shorter than `col` will shorten the column for subsequent moves in the same sequence.
///
/// Every range in the selection is moved independently (multi-cursor support).
pub fn move_vertical(buf: &Buffer, sel: &Selection, delta: isize, extend: bool) -> Selection {
    move_vertical_goal(buf, sel, delta, extend, &[]).0
}

/// Move each range vertically, honouring a per-range goal column.
///
/// `goals[i]` is the sticky column for range `i`; `None` (or out-of-bounds) means "compute
/// fresh from the current head". Returns the new [`Selection`] plus a `Vec<Option<usize>>`
/// of the goal column to carry forward: at least as wide as the column just visited, so the
/// goal survives traversal through shorter intermediate lines.
pub fn move_vertical_goal(
    buf: &Buffer,
    sel: &Selection,
    delta: isize,
    extend: bool,
    goals: &[Option<usize>],
) -> (Selection, Vec<Option<usize>>) {
    let n = delta.unsigned_abs();
    let mut new_goals = Vec::with_capacity(sel.ranges().len());
    let ranges = sel
        .ranges()
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let head = r.head;
            let p = buf.byte_to_point(head);
            let source_line_start = buf.point_to_byte(lini_core::Point { row: p.row, col: 0 });
            let current_col = grapheme_col(buf, source_line_start, head);
            // Use the sticky goal when available; otherwise the current column.
            let requested = goals.get(i).copied().flatten().unwrap_or(current_col);
            // Carry forward the wider of the two so the goal doesn't shrink on short lines.
            let new_goal = Some(requested.max(current_col));
            new_goals.push(new_goal);
            let target_row = if delta < 0 {
                p.row.saturating_sub(n)
            } else {
                p.row + n
            };
            let target_line_start = buf.point_to_byte(lini_core::Point {
                row: target_row,
                col: 0,
            });
            let target_content_end = buf.line_end(target_line_start);
            let raw = byte_at_grapheme_col(buf, target_line_start, target_content_end, requested);
            let new_head = buf.clip_to_grapheme(raw);
            if extend {
                SelectionRange {
                    anchor: r.anchor,
                    head: new_head,
                }
            } else {
                SelectionRange::cursor(new_head)
            }
        })
        .collect();
    (
        Selection::with_ranges(ranges, sel.primary_index()),
        new_goals,
    )
}

/// Grapheme column of `byte` within its line: the number of grapheme clusters between `line_start`
/// and `byte`. Used by [`move_vertical`] to preserve the visual column across lines (m5).
fn grapheme_col(buf: &Buffer, line_start: usize, byte: usize) -> usize {
    let mut at = line_start;
    let mut col = 0;
    while at < byte {
        let next = buf.next_grapheme_boundary(at);
        if next <= at {
            break; // defensive: never loop on a non-advancing boundary
        }
        at = next;
        col += 1;
    }
    col
}

/// The byte offset `col` graphemes into the line starting at `line_start`, clamped to `content_end`
/// (the line's content end, before any trailing newline). The inverse of [`grapheme_col`] (m5).
fn byte_at_grapheme_col(buf: &Buffer, line_start: usize, content_end: usize, col: usize) -> usize {
    let mut at = line_start;
    for _ in 0..col {
        if at >= content_end {
            return content_end;
        }
        let next = buf.next_grapheme_boundary(at);
        if next > content_end || next <= at {
            return content_end.min(next.max(at));
        }
        at = next;
    }
    at.min(content_end)
}

/// Extend every selection range one grapheme to the left (keep each anchor, move head).
pub fn select_left(buf: &Buffer, sel: &Selection) -> Selection {
    let ranges = sel
        .ranges()
        .iter()
        .map(|r| SelectionRange {
            anchor: r.anchor,
            head: buf.prev_grapheme_boundary(r.head),
        })
        .collect();
    Selection::with_ranges(ranges, sel.primary_index())
}

/// Extend every selection range one grapheme to the right (keep each anchor, move head).
pub fn select_right(buf: &Buffer, sel: &Selection) -> Selection {
    let ranges = sel
        .ranges()
        .iter()
        .map(|r| SelectionRange {
            anchor: r.anchor,
            head: buf.next_grapheme_boundary(r.head),
        })
        .collect();
    Selection::with_ranges(ranges, sel.primary_index())
}

/// Move the caret to the previous word boundary (collapses any selection).
pub fn word_left(buf: &Buffer, sel: &Selection) -> Selection {
    let p = buf.prev_word_boundary(sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: p, head: p }], 0)
}

/// Move the caret to the next word boundary (collapses any selection).
pub fn word_right(buf: &Buffer, sel: &Selection) -> Selection {
    let p = buf.next_word_boundary(sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: p, head: p }], 0)
}

/// Extend the selection to the previous word boundary (keep anchor, move head).
pub fn select_word_left(buf: &Buffer, sel: &Selection) -> Selection {
    let head = buf.prev_word_boundary(sel.primary().head);
    Selection::new(
        vec![SelectionRange {
            anchor: sel.primary().anchor,
            head,
        }],
        0,
    )
}

/// Extend the selection to the next word boundary (keep anchor, move head).
pub fn select_word_right(buf: &Buffer, sel: &Selection) -> Selection {
    let head = buf.next_word_boundary(sel.primary().head);
    Selection::new(
        vec![SelectionRange {
            anchor: sel.primary().anchor,
            head,
        }],
        0,
    )
}

/// Move the caret to the previous subword boundary (camel/snake; collapses any selection).
pub fn word_part_left(buf: &Buffer, sel: &Selection) -> Selection {
    let p = buf.prev_subword_boundary(sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: p, head: p }], 0)
}

/// Move the caret to the next subword boundary (camel/snake; collapses any selection).
pub fn word_part_right(buf: &Buffer, sel: &Selection) -> Selection {
    let p = buf.next_subword_boundary(sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: p, head: p }], 0)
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

/// Add a caret one row above or below the primary caret, preserving the grapheme column.
///
/// `delta` is `+1` (add below) or `-1` (add above). If the target row would be the same as the
/// primary's row (e.g., primary is on row 0 and `delta = -1`) the selection is returned unchanged.
/// The new caret becomes the primary. Column is preserved as a grapheme count.
pub fn add_cursor_vertical(buf: &Buffer, sel: &Selection, delta: isize) -> Selection {
    let head = sel.primary().head;
    let p = buf.byte_to_point(head);
    let n = delta.unsigned_abs();
    let target_row = if delta < 0 {
        p.row.saturating_sub(n)
    } else {
        p.row + n
    };
    if target_row == p.row {
        return sel.clone();
    }
    let ls = buf.point_to_byte(lini_core::Point { row: p.row, col: 0 });
    let goal = grapheme_col(buf, ls, head);
    let tls = buf.point_to_byte(lini_core::Point {
        row: target_row,
        col: 0,
    });
    let end = buf.line_end(tls);
    let pos = buf.clip_to_grapheme(byte_at_grapheme_col(buf, tls, end, goal));
    sel.add_range(SelectionRange::cursor(pos))
}

/// Add a caret at the given `byte` offset (grapheme-clamped) without disturbing other ranges.
///
/// The new caret becomes the primary range.
pub fn add_cursor_at(buf: &Buffer, sel: &Selection, byte: usize) -> Selection {
    sel.add_range(SelectionRange::cursor(buf.clip_to_grapheme(byte)))
}

/// Build a column (box) selection spanning grapheme columns `[min_col, max_col]` for every row
/// in `[min_row, max_row]`, clamping each row's end to its content boundary.
///
/// The primary range is the row containing `head_pt`. Forward and reversed drags (head above or
/// below anchor) produce the same set of ranges; only the primary index differs.
pub fn column_selection(
    buf: &Buffer,
    anchor_pt: lini_core::Point,
    head_pt: lini_core::Point,
) -> Selection {
    let (r_lo, r_hi) = (
        anchor_pt.row.min(head_pt.row),
        anchor_pt.row.max(head_pt.row),
    );
    let col_of = |pt: lini_core::Point| {
        let ls = buf.point_to_byte(lini_core::Point {
            row: pt.row,
            col: 0,
        });
        grapheme_col(buf, ls, buf.point_to_byte(pt))
    };
    let (a_col, h_col) = (col_of(anchor_pt), col_of(head_pt));
    let (c_lo, c_hi) = (a_col.min(h_col), a_col.max(h_col));
    let mut ranges = Vec::new();
    let mut primary = 0usize;
    for (i, row) in (r_lo..=r_hi).enumerate() {
        let ls = buf.point_to_byte(lini_core::Point { row, col: 0 });
        let end = buf.line_end(ls);
        let a = byte_at_grapheme_col(buf, ls, end, c_lo);
        let h = byte_at_grapheme_col(buf, ls, end, c_hi);
        ranges.push(SelectionRange { anchor: a, head: h });
        if row == head_pt.row {
            primary = i;
        }
    }
    Selection::with_ranges(ranges, primary)
}

/// The byte range `[start, end)` of the word at `byte` in `buf`.
///
/// A word is a maximal run of characters satisfying `is_alphanumeric() || c == '_'`. Returns
/// `(byte, byte)` (collapsed) when `byte` is not on a word character. Used as the seed for
/// occurrence-search when the primary selection is collapsed.
pub fn word_bounds(buf: &Buffer, byte: usize) -> (usize, usize) {
    let p = buf.byte_to_point(byte);
    let ls = buf.point_to_byte(lini_core::Point { row: p.row, col: 0 });
    let line: String = buf.byte_slice(ls..buf.line_end(ls)).chunks().collect();
    let off = byte.saturating_sub(ls).min(line.len());
    let is_word = |c: char| c.is_alphanumeric() || c == '_';

    let mut run_start: Option<usize> = None;
    for (i, c) in line.char_indices() {
        if is_word(c) {
            run_start.get_or_insert(i);
        } else if let Some(s) = run_start.take() {
            if (s..i).contains(&off) {
                return (ls + s, ls + i);
            }
        }
    }
    if let Some(s) = run_start {
        let e = line.len();
        if off >= s && off <= e {
            return (ls + s, ls + e);
        }
    }
    (byte, byte)
}

/// Derive the search seed from `sel`: the primary selection text when non-collapsed, or the word
/// under the caret when collapsed.
///
/// Returns `Some((needle, whole_word))` or `None` when no seed can be determined.
fn occurrence_seed(buf: &Buffer, sel: &Selection) -> Option<(String, bool)> {
    let r = sel.primary();
    if r.min() != r.max() {
        Some((buf.byte_slice(r.min()..r.max()).chunks().collect(), false))
    } else {
        let (s, e) = word_bounds(buf, r.head);
        if s == e {
            None
        } else {
            Some((buf.byte_slice(s..e).chunks().collect(), true))
        }
    }
}

/// Add the next occurrence of the primary selection (or the word under the caret) as a new range.
///
/// Searches forward from the end of the last existing range, wrapping to the document start.
/// Returns the selection unchanged when no seed or no new match is found.
pub fn add_next_occurrence(buf: &Buffer, sel: &Selection) -> Selection {
    let Some((needle, ww)) = occurrence_seed(buf, sel) else {
        return sel.clone();
    };
    let from = sel.ranges().iter().map(|r| r.max()).max().unwrap_or(0);
    match buf.find_next(&needle, from, ww) {
        Some(r) => sel.add_range(SelectionRange {
            anchor: r.start,
            head: r.end,
        }),
        None => sel.clone(),
    }
}

/// Select every occurrence of the primary selection (or the word under the caret) in the document.
///
/// Returns the selection unchanged when no seed or no matches are found.
pub fn select_all_occurrences(buf: &Buffer, sel: &Selection) -> Selection {
    let Some((needle, ww)) = occurrence_seed(buf, sel) else {
        return sel.clone();
    };
    let ranges: Vec<_> = buf
        .find_all(&needle, ww)
        .into_iter()
        .map(|r| SelectionRange {
            anchor: r.start,
            head: r.end,
        })
        .collect();
    if ranges.is_empty() {
        sel.clone()
    } else {
        Selection::with_ranges(ranges, 0)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::{Buffer, Selection, SelectionRange};
    use proptest::prelude::*;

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
    fn smart_home_toggles_first_nonws_and_col0() {
        let b = Buffer::new("    foo");
        let at_end = Selection::cursor(7);
        // first press → first non-ws (byte 4)
        assert_eq!(smart_home(&b, &at_end).primary().head, 4);
        let at_first = Selection::cursor(4);
        // already at first non-ws → col 0
        assert_eq!(smart_home(&b, &at_first).primary().head, 0);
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
        // Row 0: "a😀b" (a=1 byte, 😀=4 bytes, b=1 byte → 6 bytes, 3 graphemes)
        // Row 1: "abcdef" (all single-byte)
        // Caret at row 1, grapheme col 3 (byte 10 = 'd'); moving up lands at grapheme col 3 of row 0.
        let b = Buffer::new("a😀b\nabcdef");
        // Row 0 bytes:  0='a', 1..4='😀' (boundaries 0,1,5), 5='b' → len 6, row ends at '\n' byte 6.
        // Row 0 graphemes: col0='a'@0, col1='😀'@1, col2='b'@5, col3=end@6.
        // Row 1 starts at byte 7; grapheme col 3 = byte 10 ('d').
        let sel = Selection::cursor(10);
        let next = move_vertical(&b, &sel, -1, false);
        // Grapheme col 3 on row 0 is the content end (after 'b') = byte 6 — a grapheme boundary, never
        // mid-emoji. (Byte-column motion would have landed at byte 3, mid-😀, clamped down to byte 1.)
        assert_eq!(next.primary().head, 6);
        assert_eq!(
            b.clip_to_grapheme(next.primary().head),
            next.primary().head,
            "result must be a grapheme boundary"
        );
    }

    // ── Fix 1 tests: move_vertical honors the delta magnitude ────────────────

    #[test]
    fn move_vertical_multi_row_up_honors_magnitude() {
        // 20 rows of "x\n"; caret on row 10, col 0.  Moving up by 5 must land on row 5, not row 9.
        let text = "x\n".repeat(20);
        let b = Buffer::new(&text);
        // Row 10 starts at byte 20 (each "x\n" is 2 bytes).
        let sel = Selection::cursor(20);
        let next = move_vertical(&b, &sel, -5, false);
        // Row 5 starts at byte 10.
        assert_eq!(next.primary().head, 10, "should land on row 5 (byte 10)");
    }

    #[test]
    fn move_vertical_multi_row_down_honors_magnitude() {
        // 20 rows; caret on row 10, move down 5 → row 15.
        let text = "x\n".repeat(20);
        let b = Buffer::new(&text);
        // Row 10 starts at byte 20.
        let sel = Selection::cursor(20);
        let next = move_vertical(&b, &sel, 5, false);
        // Row 15 starts at byte 30.
        assert_eq!(next.primary().head, 30, "should land on row 15 (byte 30)");
    }

    // ── Fix 2 tests: move_vertical clamps to content end, not past the '\n' ──

    #[test]
    fn move_vertical_grapheme_column_not_byte_column() {
        // "é\nabcdef" — "é" is 2 bytes (1 grapheme). The caret sits at the END of row 0 (byte 2,
        // grapheme column 1). Moving DOWN must land at grapheme column 1 of row 1 — byte 4, just
        // after 'a' — NOT at byte column 2 (byte 5, after 'b'), which is where reusing the raw byte
        // column would wrongly place it (m5).
        let b = Buffer::new("é\nabcdef");
        // byte 0-1: "é"  byte 2: '\n'  byte 3:'a' 4:'b' 5:'c' 6:'d' 7:'e' 8:'f'
        let sel = Selection::cursor(2); // end of row 0's content
        let next = move_vertical(&b, &sel, 1, false);
        assert_eq!(
            next.primary().head,
            4,
            "down from grapheme col 1 must land after 'a' (byte 4), not after 'b' (byte 5)"
        );
    }

    #[test]
    fn move_vertical_onto_shorter_non_last_line_stays_before_newline() {
        // "ab\nhello" — caret at (row 1, col 4) = byte 7 ('o'); moving UP should land at
        // row 0, clamped to content end = byte 2 (just before '\n'), NOT byte 3 (the '\n').
        let b = Buffer::new("ab\nhello");
        // row 0: "ab\n" (bytes 0-2, content end at byte 2)
        // row 1: "hello" (bytes 3-7, content end at byte 8 = doc end)
        // caret at byte 7 (col 4 within row 1)
        let sel = Selection::cursor(7);
        let next = move_vertical(&b, &sel, -1, false);
        assert_eq!(
            next.primary().head,
            2,
            "should land at byte 2 (row 0, col 2 = content end), not byte 3 (the \\n)"
        );
    }

    #[test]
    fn move_vertical_onto_last_line_no_newline_clamps_correctly() {
        // "hello\nab" — caret at row 0, col 4 = byte 4 ('o'); moving DOWN to row 1 (2 chars,
        // no trailing newline) should clamp to byte 8 = content end of "ab".
        let b = Buffer::new("hello\nab");
        let sel = Selection::cursor(4); // row 0, col 4
        let next = move_vertical(&b, &sel, 1, false);
        // row 1 starts at byte 6 ("ab"), content end at byte 8.
        assert_eq!(
            next.primary().head,
            8,
            "should clamp to content end of last row (byte 8)"
        );
    }

    // ── D1 tests: move_vertical_goal ─────────────────────────────────────────

    #[test]
    fn goal_column_survives_short_line() {
        // "abcde\nab\nabcde" — col 5 (byte 5), move down hits short row1 (2 chars),
        // move down again should land back at col 5 (not col 2).
        let b = Buffer::new("abcde\nab\nabcde");
        let sel = Selection::cursor(5); // row0, col5
        let (s1, g1) = move_vertical_goal(&b, &sel, 1, false, &[]);
        // row1 only has 2 chars + newline; head must clamp to col2 (byte 8)
        assert_eq!(s1.primary().head, 8, "should clamp at content end of row1");
        // goal should remember col5, not col2
        assert_eq!(g1[0], Some(5), "goal must be preserved as 5");
        let (s2, _g2) = move_vertical_goal(&b, &s1, 1, false, &g1);
        // row2 has 5 chars; with goal=5 it lands at col5 (byte 14)
        assert_eq!(s2.primary().head, 14, "goal restores col5 on row2");
    }

    #[test]
    fn goal_column_none_computes_fresh() {
        // No goal supplied: behaves exactly like move_vertical.
        let b = Buffer::new("abcde\nxyz");
        let sel = Selection::cursor(2); // row0, col2
        let (s, g) = move_vertical_goal(&b, &sel, 1, false, &[]);
        assert_eq!(s.primary().head, 8, "should land at row1 col2 (byte 8)");
        assert_eq!(g[0], Some(2), "returned goal = computed col");
    }

    // ── Fix 3 tests: select_left / select_right ───────────────────────────────

    #[test]
    fn select_left_extends_one_grapheme_keeps_anchor() {
        // "aé" (a=byte 0, é=bytes 1-2); caret at byte 3, anchor at byte 3.
        let b = Buffer::new("aé");
        let sel = Selection::new(vec![SelectionRange { anchor: 3, head: 3 }], 0);
        let next = select_left(&b, &sel);
        // é is 2 bytes; prev boundary from 3 = 1.
        assert_eq!(next.primary().anchor, 3, "anchor must stay");
        assert_eq!(
            next.primary().head,
            1,
            "head moves left one grapheme (past é)"
        );
    }

    #[test]
    fn select_right_extends_one_grapheme_keeps_anchor() {
        // "aé"; caret at byte 0, anchor at byte 0.
        let b = Buffer::new("aé");
        let sel = Selection::new(vec![SelectionRange { anchor: 0, head: 0 }], 0);
        let next = select_right(&b, &sel);
        assert_eq!(next.primary().anchor, 0, "anchor must stay");
        assert_eq!(
            next.primary().head,
            1,
            "head moves right one grapheme (past 'a')"
        );
    }

    #[test]
    fn select_left_across_multibyte_emoji() {
        // "😀b" (😀=4 bytes, boundaries: 0,4,5); caret+anchor at byte 5.
        let b = Buffer::new("😀b");
        let sel = Selection::new(vec![SelectionRange { anchor: 5, head: 5 }], 0);
        let next = select_left(&b, &sel);
        assert_eq!(next.primary().anchor, 5);
        assert_eq!(next.primary().head, 4); // prev boundary from 5 = 4 (start of 'b')
    }

    #[test]
    fn select_right_across_multibyte_emoji() {
        // "😀b"; caret+anchor at byte 0.
        let b = Buffer::new("😀b");
        let sel = Selection::new(vec![SelectionRange { anchor: 0, head: 0 }], 0);
        let next = select_right(&b, &sel);
        assert_eq!(next.primary().anchor, 0);
        assert_eq!(next.primary().head, 4); // next boundary from 0 = 4 (end of 😀)
    }

    #[test]
    fn word_left_right_move_by_words() {
        let b = Buffer::new("foo bar baz");
        let sel = Selection::cursor(0);
        assert_eq!(word_right(&b, &sel).primary().head, 3);
        let sel2 = Selection::cursor(11);
        assert_eq!(word_left(&b, &sel2).primary().head, 8); // start of "baz"
    }

    #[test]
    fn delete_word_left_removes_prev_word() {
        let mut b = Buffer::new("foo bar");
        let sel = Selection::cursor(7);
        let tx = delete_word_left(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "foo ");
    }

    #[test]
    fn delete_word_right_removes_next_word() {
        let mut b = Buffer::new("foo bar");
        let sel = Selection::cursor(0);
        let tx = delete_word_right(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), " bar");
    }

    #[test]
    fn delete_word_left_with_selection_deletes_range() {
        let mut b = Buffer::new("foo bar baz");
        let sel = Selection::new(vec![SelectionRange { anchor: 4, head: 7 }], 0);
        let tx = delete_word_left(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "foo  baz");
    }

    #[test]
    fn delete_word_part_left_removes_prev_subword() {
        // "fooBar" — subword boundary before "Bar" is byte 3; caret at end (6).
        let mut b = Buffer::new("fooBar");
        let sel = Selection::cursor(6);
        let tx = delete_word_part_left(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "foo");
    }

    #[test]
    fn delete_word_part_right_removes_next_subword() {
        // "fooBar" — next subword boundary from 0 is byte 3 ("foo").
        let mut b = Buffer::new("fooBar");
        let sel = Selection::cursor(0);
        let tx = delete_word_part_right(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "Bar");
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
        let sel = Selection::new(
            vec![SelectionRange {
                anchor: 6,
                head: 11,
            }],
            0,
        );
        let (p, tx) = cut(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "hello ");
        let sel2 = b.selection().clone();
        let ptx = paste(&b, &sel2, &p.text, p.whole_line).unwrap();
        b.apply(ptx).unwrap();
        assert_eq!(b.text(), "hello world");
    }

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
            // Real round-trip: pasting the payload into an empty buffer through the
            // Buffer::apply chokepoint reproduces exactly the copied text.
            let mut dst = Buffer::new("");
            let tx = paste(&dst, &Selection::cursor(0), &p.text, p.whole_line).unwrap();
            dst.apply(tx).unwrap();
            prop_assert_eq!(dst.text(), p.text);
        }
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

    // ── Bracket auto-pair / skip-over / wrap (editing B2) ──────────────────────
    use lini_syntax::DEFAULT_PAIRS;

    #[test]
    fn auto_pair_inserts_close_and_carets_between() {
        let mut b = Buffer::new("");
        let sel = Selection::cursor(0);
        let tx = auto_pair(&b, &sel, '(', DEFAULT_PAIRS).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "()");
        assert_eq!(b.selection().primary().head, 1); // caret between
    }

    #[test]
    fn skip_over_moves_past_matching_close() {
        let mut b = Buffer::new("()");
        b.set_selection(Selection::cursor(1)); // between ( and )
        let next = skip_over(&b, b.selection(), ')', DEFAULT_PAIRS).unwrap();
        assert_eq!(next.primary().head, 2);
    }

    #[test]
    fn skip_over_none_when_next_is_not_the_close() {
        let mut b = Buffer::new("x)");
        b.set_selection(Selection::cursor(0)); // before 'x', next is not ')'
        assert!(skip_over(&b, b.selection(), ')', DEFAULT_PAIRS).is_none());
    }

    #[test]
    fn wrap_selection_surrounds_and_keeps_inner() {
        let mut b = Buffer::new("word");
        b.set_selection(Selection::new(
            vec![SelectionRange { anchor: 0, head: 4 }],
            0,
        ));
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

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]
        #[test]
        fn auto_pair_never_splits_a_grapheme(doc in "[a-z\u{1F600}]{0,20}", at in 0usize..20) {
            let mut b = Buffer::new(&doc);
            let pos = b.clip_to_grapheme(at.min(b.len_bytes()));
            let sel = Selection::cursor(pos);
            if let Some(tx) = auto_pair(&b, &sel, '(', DEFAULT_PAIRS) {
                b.apply(tx).unwrap();
                let h = b.selection().primary().head;
                prop_assert_eq!(b.clip_to_grapheme(h), h);
            }
        }
    }

    // ── Drag-and-drop text (editing D1) ───────────────────────────────────────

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

    // ── A4: per-range motion planners ────────────────────────────────────────

    #[test]
    fn move_left_moves_every_caret() {
        let b = Buffer::new("abcdef");
        let sel = Selection::with_ranges(
            vec![SelectionRange::cursor(2), SelectionRange::cursor(5)],
            0,
        );
        let next = move_left(&b, &sel);
        assert_eq!(next.len(), 2);
        assert_eq!(next.ranges()[0].head, 1);
        assert_eq!(next.ranges()[1].head, 4);
    }

    #[test]
    fn move_right_moves_every_caret() {
        let b = Buffer::new("abcdef");
        let sel = Selection::with_ranges(
            vec![SelectionRange::cursor(1), SelectionRange::cursor(3)],
            0,
        );
        let next = move_right(&b, &sel);
        assert_eq!(next.len(), 2);
        assert_eq!(next.ranges()[0].head, 2);
        assert_eq!(next.ranges()[1].head, 4);
    }

    #[test]
    fn line_start_moves_every_caret() {
        let b = Buffer::new("abc\ndef");
        let sel = Selection::with_ranges(
            vec![SelectionRange::cursor(2), SelectionRange::cursor(6)],
            0,
        );
        let next = line_start(&b, &sel);
        assert_eq!(next.ranges()[0].head, 0);
        assert_eq!(next.ranges()[1].head, 4);
    }

    #[test]
    fn line_end_moves_every_caret() {
        let b = Buffer::new("abc\ndef");
        let sel = Selection::with_ranges(
            vec![SelectionRange::cursor(1), SelectionRange::cursor(5)],
            0,
        );
        let next = line_end(&b, &sel);
        assert_eq!(next.ranges()[0].head, 3);
        assert_eq!(next.ranges()[1].head, 7);
    }

    #[test]
    fn select_left_extends_every_range() {
        let b = Buffer::new("abcdef");
        let sel = Selection::with_ranges(
            vec![
                SelectionRange { anchor: 3, head: 3 },
                SelectionRange { anchor: 6, head: 6 },
            ],
            0,
        );
        let next = select_left(&b, &sel);
        assert_eq!(next.ranges()[0].anchor, 3);
        assert_eq!(next.ranges()[0].head, 2);
        assert_eq!(next.ranges()[1].anchor, 6);
        assert_eq!(next.ranges()[1].head, 5);
    }

    #[test]
    fn select_right_extends_every_range() {
        let b = Buffer::new("abcdef");
        let sel = Selection::with_ranges(
            vec![
                SelectionRange { anchor: 1, head: 1 },
                SelectionRange { anchor: 3, head: 3 },
            ],
            0,
        );
        let next = select_right(&b, &sel);
        assert_eq!(next.ranges()[0].anchor, 1);
        assert_eq!(next.ranges()[0].head, 2);
        assert_eq!(next.ranges()[1].anchor, 3);
        assert_eq!(next.ranges()[1].head, 4);
    }

    #[test]
    fn move_vertical_moves_every_caret() {
        // "abc\ndef\nghi" — two carets: row 0 col 2 (byte 2) and row 1 col 2 (byte 6).
        // Moving down 1 should land both on row+1 col 2.
        let b = Buffer::new("abc\ndef\nghi");
        let sel = Selection::with_ranges(
            vec![SelectionRange::cursor(2), SelectionRange::cursor(6)],
            0,
        );
        let next = move_vertical(&b, &sel, 1, false);
        assert_eq!(next.len(), 2);
        assert_eq!(next.ranges()[0].head, 6); // row1 col2
        assert_eq!(next.ranges()[1].head, 10); // row2 col2
    }

    // ── A3: per-range edit planners ───────────────────────────────────────────

    #[test]
    fn insert_text_types_at_all_carets() {
        let mut b = Buffer::new("ab cd");
        let sel = Selection::with_ranges(
            vec![SelectionRange::cursor(0), SelectionRange::cursor(3)],
            0,
        );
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
        let sel = Selection::with_ranges(
            vec![SelectionRange::cursor(2), SelectionRange::cursor(5)],
            0,
        );
        let tx = backspace(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a c"); // deleted 'b' (@1) and 'd' (@4)
    }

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
                // Buffer is not Clone; apply on a fresh buffer built from the same source text.
                let mut b2 = Buffer::new(&doc);
                b2.apply(tx).unwrap();
                prop_assert_eq!(b2.len_bytes(), len); // move is length-preserving
            }
        }
    }

    // ── B2: add-cursor-above/below ────────────────────────────────────────────

    #[test]
    fn add_cursor_below_adds_caret_same_column() {
        let b = Buffer::new("abc\ndef\nghi");
        let sel = Selection::cursor(1); // row 0, col 1
        let next = add_cursor_vertical(&b, &sel, 1);
        assert_eq!(next.len(), 2);
        assert_eq!(next.ranges()[1].head, 5); // row 1, col 1 = byte 5
        assert_eq!(next.primary().head, 5); // new caret is primary
    }

    #[test]
    fn add_cursor_above_adds_caret_same_column() {
        let b = Buffer::new("abc\ndef\nghi");
        let sel = Selection::cursor(5); // row 1, col 1
        let next = add_cursor_vertical(&b, &sel, -1);
        assert_eq!(next.len(), 2);
        assert_eq!(next.primary().head, 1); // row 0, col 1 = byte 1
    }

    #[test]
    fn add_cursor_vertical_noop_at_top() {
        let b = Buffer::new("abc");
        let sel = Selection::cursor(1);
        let next = add_cursor_vertical(&b, &sel, -1); // no row above
        assert_eq!(next.len(), 1); // unchanged
    }

    #[test]
    fn add_cursor_at_adds_caret() {
        let b = Buffer::new("abc");
        let sel = Selection::cursor(0);
        let next = add_cursor_at(&b, &sel, 2);
        assert_eq!(next.len(), 2);
        assert_eq!(next.primary().head, 2);
    }

    // ── B3: add-next-occurrence / select-all-occurrences ─────────────────────

    #[test]
    fn add_next_occurrence_selects_following_match() {
        let b = Buffer::new("foo foo foo");
        let sel = Selection::with_ranges(vec![SelectionRange { anchor: 0, head: 3 }], 0); // "foo" @0
        let next = add_next_occurrence(&b, &sel);
        assert_eq!(next.len(), 2);
        assert_eq!((next.primary().min(), next.primary().max()), (4, 7));
    }

    #[test]
    fn select_all_occurrences_selects_every_match() {
        let b = Buffer::new("foo foo foo");
        let sel = Selection::with_ranges(vec![SelectionRange { anchor: 0, head: 3 }], 0);
        let next = select_all_occurrences(&b, &sel);
        assert_eq!(next.len(), 3);
    }

    #[test]
    fn add_next_occurrence_wraps() {
        let b = Buffer::new("foo foo");
        // Select the second "foo" — next should wrap to the first.
        let sel = Selection::with_ranges(vec![SelectionRange { anchor: 4, head: 7 }], 0);
        let next = add_next_occurrence(&b, &sel);
        assert_eq!(next.len(), 2);
        // The wrapped match at 0..3 should be added.
        assert!(next.ranges().iter().any(|r| r.min() == 0 && r.max() == 3));
    }

    #[test]
    fn add_next_occurrence_from_collapsed_caret_uses_word() {
        let b = Buffer::new("foo foo");
        let sel = Selection::cursor(1); // inside first "foo"
        let next = add_next_occurrence(&b, &sel);
        // Should add the second "foo" occurrence.
        assert_eq!(next.len(), 2);
    }

    #[test]
    fn select_all_occurrences_from_collapsed_caret_uses_word() {
        let b = Buffer::new("foo bar foo");
        let sel = Selection::cursor(1); // inside first "foo"
        let next = select_all_occurrences(&b, &sel);
        assert_eq!(next.len(), 2);
    }

    // ── C1: column_selection ─────────────────────────────────────────────────

    #[test]
    fn column_selection_one_range_per_row_clamped() {
        // "abcd\nab\nabcdef": row0=bytes 0-3, row1=bytes 5-6 ("ab"), row2=bytes 8-13 ("abcdef")
        let b = Buffer::new("abcd\nab\nabcdef");
        let anchor = b.byte_to_point(1); // row0 col1
        let head = b.byte_to_point(11); // row2 col3
        let sel = column_selection(&b, anchor, head);
        assert_eq!(sel.len(), 3);
        // row0: col1..3 → bytes 1..3
        assert_eq!((sel.ranges()[0].min(), sel.ranges()[0].max()), (1, 3));
        // row1: "ab" (2 chars); col1=byte6, col3 clamped to line_end
        assert_eq!(sel.ranges()[1].min(), 6);
        assert!(sel.ranges()[1].max() >= 6, "row1 max must be >= 6");
        // row2: col1=byte9, col3=byte11
        assert_eq!((sel.ranges()[2].min(), sel.ranges()[2].max()), (9, 11));
    }

    #[test]
    fn column_selection_reversed_drag_same_ranges() {
        // head above anchor: same ranges, primary on head row (row0)
        let b = Buffer::new("abcd\nab\nabcdef");
        let anchor = b.byte_to_point(11); // row2 col3
        let head = b.byte_to_point(1); // row0 col1
        let sel = column_selection(&b, anchor, head);
        assert_eq!(sel.len(), 3);
        // primary is head row (row0, index 0)
        assert_eq!(sel.primary().head, sel.ranges()[0].head);
    }

    #[test]
    fn bind_command_covers_new_cursor_commands() {
        for id in [
            "editor.addCursorAbove",
            "editor.addCursorBelow",
            "editor.addSelectionToNextMatch",
            "editor.selectAllMatches",
            "editor.expandSelection",
            "editor.shrinkSelection",
        ] {
            assert!(
                bind_command(id, "cmd-d", Some("Editor")).is_some(),
                "{id} unbound"
            );
        }
    }

    #[test]
    fn jump_to_bracket_moves_caret_to_partner() {
        let b = Buffer::new("a(bc)d");
        let snap = b.snapshot();
        let sel = Selection::cursor(1); // on '('
        let next = jump_to_bracket(&snap, &sel);
        assert_eq!(next.primary().head, 4, "caret jumps to the ')' at byte 4");
    }

    #[test]
    fn select_to_bracket_extends_to_partner() {
        let b = Buffer::new("a(bc)d");
        let snap = b.snapshot();
        let sel = Selection::cursor(1);
        let next = select_to_bracket(&snap, &sel);
        assert_eq!(next.primary().anchor, 1);
        assert_eq!(next.primary().head, 4);
    }
}
