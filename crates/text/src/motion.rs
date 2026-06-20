//! Grapheme- and line-aware motion primitives over the rope. Char-aligned windows keep
//! `byte_slice` calls on valid boundaries; the window widens if a grapheme exceeds it.

use crate::Buffer;
use unicode_segmentation::UnicodeSegmentation;

impl Buffer {
    /// The next grapheme-cluster boundary at or after `byte` (clamped to the document end).
    pub fn next_grapheme_boundary(&self, byte: usize) -> usize {
        let rope = self.rope();
        let len = rope.len_bytes();
        if byte >= len {
            return len;
        }
        let c0 = rope.byte_to_char(byte);
        let total = rope.len_chars();
        let mut win = 32usize;
        loop {
            let c_end = (c0 + win).min(total);
            let end = rope.char_to_byte(c_end);
            let chunk: String = rope.byte_slice(byte..end).chunks().collect();
            match chunk.grapheme_indices(true).nth(1) {
                Some((i, _)) => return byte + i,
                None => {
                    if c_end == total {
                        return len; // the whole remainder is a single grapheme
                    }
                    win *= 2;
                }
            }
        }
    }

    /// The previous grapheme-cluster boundary strictly before `byte` (clamped to 0).
    pub fn prev_grapheme_boundary(&self, byte: usize) -> usize {
        let rope = self.rope();
        if byte == 0 {
            return 0;
        }
        let c1 = rope.byte_to_char(byte);
        let mut win = 32usize;
        loop {
            let c0 = c1.saturating_sub(win);
            let start = rope.char_to_byte(c0);
            let chunk: String = rope.byte_slice(start..byte).chunks().collect();
            match chunk.grapheme_indices(true).next_back() {
                Some((i, _)) => {
                    // If the last grapheme starts at the window start AND the window didn't reach
                    // doc start, it may extend earlier — widen and retry.
                    if i == 0 && c0 > 0 {
                        win *= 2;
                        continue;
                    }
                    return start + i;
                }
                None => return start,
            }
        }
    }

    /// Byte offset of the start of the line containing `byte`.
    pub fn line_start(&self, byte: usize) -> usize {
        let rope = self.rope();
        rope.line_to_byte(rope.byte_to_line(byte))
    }

    /// Byte offset of the end of the line containing `byte` (before any trailing `\n`/`\r\n`).
    pub fn line_end(&self, byte: usize) -> usize {
        let rope = self.rope();
        let line = rope.byte_to_line(byte);
        let next = if line + 1 < rope.len_lines() {
            rope.line_to_byte(line + 1)
        } else {
            rope.len_bytes()
        };
        let start = self.line_start(byte);
        let s: String = rope.byte_slice(start..next).chunks().collect();
        next - (s.len() - s.trim_end_matches(['\n', '\r']).len())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use crate::Buffer;
    use proptest::prelude::*;
    use unicode_segmentation::UnicodeSegmentation;

    proptest! {
        #[test]
        fn next_grapheme_matches_oracle(doc in "[a-zé€😀\u{0301}\u{200d}]{0,40}") {
            let b = Buffer::new(&doc);
            let bounds: Vec<usize> = std::iter::once(0)
                .chain(doc.grapheme_indices(true).map(|(i, g)| i + g.len()))
                .collect();
            for w in bounds.windows(2) {
                prop_assert_eq!(b.next_grapheme_boundary(w[0]), w[1]);
            }
            prop_assert_eq!(b.next_grapheme_boundary(doc.len()), doc.len());
        }

        #[test]
        fn prev_grapheme_matches_oracle(doc in "[a-zé€😀\u{0301}\u{200d}]{0,40}") {
            let b = Buffer::new(&doc);
            let bounds: Vec<usize> = std::iter::once(0)
                .chain(doc.grapheme_indices(true).map(|(i, g)| i + g.len()))
                .collect();
            for w in bounds.windows(2) {
                prop_assert_eq!(b.prev_grapheme_boundary(w[1]), w[0]);
            }
            prop_assert_eq!(b.prev_grapheme_boundary(0), 0);
        }
    }

    #[test]
    fn line_start_end_on_crlf_and_last_line() {
        let b = Buffer::new("ab\r\ncd\nef");
        assert_eq!(b.line_start(1), 0);
        assert_eq!(b.line_end(1), 2); // before the \r\n
        let len = b.len_bytes();
        assert_eq!(b.line_end(len), len); // last line has no trailing newline
        assert_eq!(b.line_start(len), len - 2); // "ef"
    }
}
