//! The single unit-conversion site, factored over `&Rope` so `Buffer` and `Snapshot` share one
//! implementation (review H4). All conversions are total: out-of-range inputs clamp to the
//! nearest valid boundary and never panic.

use ropey::Rope;

/// A borrowed, zero-copy view into buffer text (a windowed read for rendering/search). Wraps a
/// ropey `RopeSlice` without exposing it, so callers get `chunks()`/`Display`/`len_bytes` without
/// allocating a `String` per read (review A6).
pub struct TextSlice<'a>(ropey::RopeSlice<'a>);

impl<'a> TextSlice<'a> {
    /// Construct from a rope slice (crate-internal).
    pub(crate) fn new(inner: ropey::RopeSlice<'a>) -> Self {
        Self(inner)
    }

    /// The borrowed `&str` chunks of this slice, in order (no allocation).
    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        self.0.chunks()
    }

    /// Length in bytes.
    pub fn len_bytes(&self) -> usize {
        self.0.len_bytes()
    }
}

impl std::fmt::Display for TextSlice<'_> {
    /// Render the slice by streaming its chunks (still no intermediate `String`).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for chunk in self.0.chunks() {
            f.write_str(chunk)?;
        }
        Ok(())
    }
}

/// The text of `range` as a zero-copy slice.
pub(crate) fn byte_slice(rope: &Rope, range: std::ops::Range<usize>) -> TextSlice<'_> {
    TextSlice::new(rope.byte_slice(range))
}

/// The text of line `row` (including its trailing break) as a zero-copy slice.
pub(crate) fn line(rope: &Rope, row: usize) -> TextSlice<'_> {
    TextSlice::new(rope.line(row))
}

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

/// The rope chunk containing `byte`, with the chunk's start byte. For a one-past-the-end `byte`
/// ropey returns the last chunk (we clamp to `len_bytes` first, matching the other total accessors).
/// Used by `syntax`'s parser callback to feed the rope chunk-by-chunk (no whole-document `String`).
pub(crate) fn chunk_at_byte(rope: &Rope, byte: usize) -> (&str, usize) {
    let byte = byte.min(rope.len_bytes());
    let (chunk, chunk_byte_idx, _chunk_char_idx, _chunk_line_idx) = rope.chunk_at_byte(byte);
    (chunk, chunk_byte_idx)
}

/// Convert a [`lini_core::Point`] to a byte offset within `rope`.
///
/// `row` is clamped to `[0, len_lines − 1]`; `col` is clamped to `[0, line_len_bytes]`.
/// Clamping `col` to the full line byte length (which includes the trailing line-break byte)
/// means a column equal to `line_len_bytes` is valid — it sits at the start of the next line.
/// The function is total: any `Point` produces a byte offset in `[0, len_bytes]`.
pub(crate) fn point_to_byte(rope: &Rope, p: lini_core::Point) -> usize {
    let row = p.row.min(rope.len_lines().saturating_sub(1));
    let line_len = rope.line(row).len_bytes();
    rope.line_to_byte(row) + p.col.min(line_len)
}
