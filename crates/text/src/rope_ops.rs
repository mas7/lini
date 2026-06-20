//! The single unit-conversion site, factored over `&Rope` so `Buffer` and `Snapshot` share one
//! implementation (review H4). All conversions are total: out-of-range inputs clamp to the
//! nearest valid boundary and never panic.

use ropey::Rope;

/// Byte offset → char index, clamped to `[0, len_bytes]`.
pub(crate) fn byte_to_char(rope: &Rope, byte: usize) -> usize {
    rope.byte_to_char(byte.min(rope.len_bytes()))
}

/// Char index → byte offset, clamped to `[0, len_chars]`.
pub(crate) fn char_to_byte(rope: &Rope, ch: usize) -> usize {
    rope.char_to_byte(ch.min(rope.len_chars()))
}

/// Byte offset → UTF-16 code-unit index, clamped to `[0, len_bytes]`.
pub(crate) fn byte_to_utf16(rope: &Rope, byte: usize) -> usize {
    rope.char_to_utf16_cu(rope.byte_to_char(byte.min(rope.len_bytes())))
}

/// UTF-16 code-unit index → byte offset, clamped to `[0, len_utf16]`.
pub(crate) fn utf16_to_byte(rope: &Rope, cu: usize) -> usize {
    rope.char_to_byte(rope.utf16_cu_to_char(cu.min(rope.len_utf16_cu())))
}

/// Byte offset → row/col `Point` (`col` = byte offset within the line), clamped.
pub(crate) fn byte_to_point(rope: &Rope, byte: usize) -> lini_core::Point {
    let byte = byte.min(rope.len_bytes());
    let row = rope.byte_to_line(byte);
    lini_core::Point {
        row,
        col: byte - rope.line_to_byte(row),
    }
}

/// `Point` → byte offset, clamping `row` to a real line and `col` to that line's byte length.
pub(crate) fn point_to_byte(rope: &Rope, p: lini_core::Point) -> usize {
    let row = p.row.min(rope.len_lines().saturating_sub(1));
    let line_len = rope.line(row).len_bytes();
    rope.line_to_byte(row) + p.col.min(line_len)
}
