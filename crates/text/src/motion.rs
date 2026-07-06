//! Grapheme- and line-aware motion primitives over the rope. Char-aligned windows keep
//! `byte_slice` calls on valid boundaries; the window widens if a grapheme exceeds it.

use crate::Buffer;
use unicode_segmentation::UnicodeSegmentation;

/// The maximum byte length of any Unicode line terminator recognised by `line_end`. The longest
/// are U+2028 LINE SEPARATOR and U+2029 PARAGRAPH SEPARATOR, each 3 bytes in UTF-8. `\r\n` is
/// only 2 bytes, so 3 bytes is the tightest safe tail probe for stripping all terminators.
const MAX_TERMINATOR_BYTES: usize = 3;

impl Buffer {
    /// The next grapheme-cluster boundary at or after `byte` (clamped to the document end).
    pub fn next_grapheme_boundary(&self, byte: usize) -> usize {
        let rope = self.rope();
        let len = rope.len_bytes();
        let byte = byte.min(len);
        if byte >= len {
            return len;
        }
        // Snap to a char boundary so byte_slice(byte..) is always valid.
        let byte = rope.char_to_byte(rope.byte_to_char(byte));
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
        let byte = byte.min(rope.len_bytes());
        if byte == 0 {
            return 0;
        }
        // Snap to a char boundary so byte_slice(start..byte) is always valid.
        let byte = rope.char_to_byte(rope.byte_to_char(byte));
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

    /// Snap `byte` down to the nearest grapheme-cluster boundary at or before it (clamped to the
    /// document end). The fifth motion primitive (Phase-1 design §4.3): used to align a fuzzy
    /// offset (UI click, search hit) onto a grapheme boundary before a caret lands there.
    pub fn clip_to_grapheme(&self, byte: usize) -> usize {
        let rope = self.rope();
        let len = rope.len_bytes();
        let byte = byte.min(len);
        if byte == len {
            return byte;
        }
        // Clamp to the nearest char boundary at or before `byte`: `byte_to_char` rounds down to
        // the index of the containing char, then `char_to_byte` gives its start byte. A UTF-8
        // continuation byte is never a grapheme boundary and cannot be passed to `byte_slice`.
        let char_start = rope.char_to_byte(rope.byte_to_char(byte));
        // `char_start` is now the start of the char that contains (or equals) `byte`. Check
        // whether it is itself a grapheme boundary. If yes, return it; if not, step back one
        // grapheme. `is_grapheme_boundary` is safe because `char_start` is a char boundary.
        if self.is_grapheme_boundary(char_start) {
            char_start
        } else {
            self.prev_grapheme_boundary(char_start)
        }
    }

    /// Whether `byte` sits exactly on a grapheme-cluster boundary.
    /// Precondition: `byte` must be on a char boundary.
    fn is_grapheme_boundary(&self, byte: usize) -> bool {
        if byte == 0 {
            return true;
        }
        // `next_grapheme_boundary(prev_boundary) == byte` iff `byte` is a boundary.
        self.next_grapheme_boundary(self.prev_grapheme_boundary(byte)) == byte
    }

    /// Byte offset of the start of the line containing `byte`.
    pub fn line_start(&self, byte: usize) -> usize {
        let rope = self.rope();
        let byte = byte.min(rope.len_bytes());
        rope.line_to_byte(rope.byte_to_line(byte))
    }

    /// Byte offset of the end of the line containing `byte`, before any trailing Unicode line
    /// terminator. Strips the full set recognised by ropey's `unicode_lines` feature: `\n`,
    /// `\r\n`, VT (`\u{000B}`), FF (`\u{000C}`), NEL (`\u{0085}`), LINE SEPARATOR (`\u{2028}`),
    /// and PARAGRAPH SEPARATOR (`\u{2029}`).
    pub fn line_end(&self, byte: usize) -> usize {
        let rope = self.rope();
        let byte = byte.min(rope.len_bytes());
        let line = rope.byte_to_line(byte);
        let next = if line + 1 < rope.len_lines() {
            rope.line_to_byte(line + 1)
        } else {
            rope.len_bytes()
        };
        let start = self.line_start(byte);
        // Only the row's final ≤ MAX_TERMINATOR_BYTES can hold a line terminator; probe just that
        // tail rather than collecting the full (possibly 32 KiB) line into a String. The longest
        // recognised terminator is U+2028/U+2029 (3 bytes in UTF-8); `\r\n` is 2 bytes.
        // Anchoring at `prev_grapheme_boundary` ensures `tail_start` lands on a char boundary.
        let tail_start = self
            .prev_grapheme_boundary(next.saturating_sub(MAX_TERMINATOR_BYTES))
            .max(start);
        let tail: String = rope.byte_slice(tail_start..next).chunks().collect();
        let trimmed_len = tail
            .trim_end_matches([
                '\n', '\r', '\u{000B}', '\u{000C}', '\u{0085}', '\u{2028}', '\u{2029}',
            ])
            .len();
        next - (tail.len() - trimmed_len)
    }
}

/// Character class for word-wise motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharClass {
    /// Whitespace scalars (`char::is_whitespace`).
    Whitespace,
    /// Word scalars: alphanumeric or `_`.
    Word,
    /// Everything else (punctuation, symbols).
    Punctuation,
}

/// Classify a scalar for word motion: word = alphanumeric or `_`.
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
    /// The word class of the grapheme cluster starting at grapheme-boundary `byte`, or `None` if
    /// `byte` is at (or past) the document end. A cluster is classified by its *base* scalar
    /// (`char` at `byte`), so trailing combining marks (Unicode Mn/Me) and ZWJ joiners inherit the
    /// base's class instead of splitting off as their own `Punctuation` run — this is what keeps
    /// word motion from landing between a base char and its combining accent. Precondition: `byte`
    /// is a grapheme boundary (as produced by the grapheme primitives); it is therefore a char
    /// boundary, so `rope.char` is safe.
    fn word_class_at(&self, byte: usize) -> Option<CharClass> {
        Some(classify(self.base_char_at(byte)?))
    }

    /// The *base* scalar of the grapheme cluster starting at grapheme-boundary `byte`, or `None`
    /// if `byte` is at (or past) the document end. Trailing combining marks / ZWJ joiners are not
    /// returned — only the base char, so subword logic classifies a whole cluster by one scalar and
    /// never lands between a base char and its mark. Precondition: `byte` is a grapheme boundary.
    fn base_char_at(&self, byte: usize) -> Option<char> {
        let rope = self.rope();
        if byte >= rope.len_bytes() {
            return None;
        }
        Some(rope.char(rope.byte_to_char(byte)))
    }

    /// End of the next word to the right: skip whitespace, then consume one run of a single
    /// non-whitespace class. Total; clamps to `len_bytes()`; lands on a grapheme-cluster boundary.
    ///
    /// Walks grapheme clusters via [`Buffer::next_grapheme_boundary`] over bounded rope windows —
    /// it never materialises the document (cf. `line_end`'s bounded-tail discipline).
    pub fn next_word_boundary(&self, byte: usize) -> usize {
        let len = self.len_bytes();
        let mut at = self.clip_to_grapheme(byte.min(len));
        // Skip whitespace clusters.
        while self.word_class_at(at) == Some(CharClass::Whitespace) {
            at = self.next_grapheme_boundary(at);
        }
        // Consume one run of a single non-whitespace class.
        let Some(cls) = self.word_class_at(at) else {
            return len;
        };
        while self.word_class_at(at) == Some(cls) {
            at = self.next_grapheme_boundary(at);
        }
        at
    }

    /// Start of the previous word to the left (symmetric). Total; clamps to 0; lands on a
    /// grapheme-cluster boundary. Walks clusters via [`Buffer::prev_grapheme_boundary`] over
    /// bounded rope windows — no whole-document allocation.
    pub fn prev_word_boundary(&self, byte: usize) -> usize {
        let mut at = self.clip_to_grapheme(byte.min(self.len_bytes()));
        // Skip trailing whitespace clusters (scanning left).
        while at > 0 {
            let prev = self.prev_grapheme_boundary(at);
            if self.word_class_at(prev) == Some(CharClass::Whitespace) {
                at = prev;
            } else {
                break;
            }
        }
        if at == 0 {
            return 0;
        }
        // Consume one run of a single non-whitespace class to the left.
        let cls = self.word_class_at(self.prev_grapheme_boundary(at));
        while at > 0 {
            let prev = self.prev_grapheme_boundary(at);
            if self.word_class_at(prev) == cls {
                at = prev;
            } else {
                break;
            }
        }
        at
    }

    /// Subword boundary: a *refinement* of [`Buffer::next_word_boundary`]. It stops everywhere word
    /// motion stops (word-class change: whitespace/word/punctuation) and *additionally* breaks at
    /// camelCase humps (lower/digit → Upper), letter↔digit transitions, and before each `_`. Total;
    /// clamps to `len_bytes()`; lands on a grapheme-cluster boundary.
    ///
    /// Walks grapheme clusters via [`Buffer::next_grapheme_boundary`] over bounded rope windows and
    /// classifies each cluster by its base scalar — it never materialises the document (cf.
    /// `next_word_boundary`), and cannot strand a caret between a base char and its combining mark.
    pub fn next_subword_boundary(&self, byte: usize) -> usize {
        let len = self.len_bytes();
        let mut at = self.clip_to_grapheme(byte.min(len));
        // Skip leading whitespace / underscore clusters (a subword never starts on them).
        while matches!(self.base_char_at(at), Some(c) if c.is_whitespace() || c == '_') {
            at = self.next_grapheme_boundary(at);
        }
        let Some(mut prev) = self.base_char_at(at) else {
            return len;
        };
        at = self.next_grapheme_boundary(at);
        // Consume one subword: stop at a word-class change or an interior subword break.
        while let Some(next) = self.base_char_at(at) {
            if classify(prev) != classify(next) || subword_break(prev, next) {
                break;
            }
            prev = next;
            at = self.next_grapheme_boundary(at);
        }
        at
    }

    /// Start of the previous subword to the left (symmetric to [`Buffer::next_subword_boundary`]).
    /// Total; clamps to 0; lands on a grapheme-cluster boundary. Walks clusters via
    /// [`Buffer::prev_grapheme_boundary`] over bounded rope windows — no whole-document allocation.
    pub fn prev_subword_boundary(&self, byte: usize) -> usize {
        let mut at = self.clip_to_grapheme(byte.min(self.len_bytes()));
        // Skip trailing whitespace / underscore clusters (scanning left).
        while at > 0 {
            let prev = self.prev_grapheme_boundary(at);
            if matches!(self.base_char_at(prev), Some(c) if c.is_whitespace() || c == '_') {
                at = prev;
            } else {
                break;
            }
        }
        // `at` is the right edge of the subword run; walk left to its start, stopping at a
        // word-class change or an interior subword break.
        loop {
            let cur = self.prev_grapheme_boundary(at); // start of the cluster left of `at`
            if cur == 0 {
                return 0;
            }
            let left = self.prev_grapheme_boundary(cur); // the cluster left of `cur`
            match (self.base_char_at(left), self.base_char_at(cur)) {
                (Some(l), Some(r)) if classify(l) == classify(r) && !subword_break(l, r) => {
                    at = cur;
                }
                _ => return cur,
            }
        }
    }
}

/// A subword break exists between `prev` and `next` at a camel hump (lower/digit → Upper), a
/// letter↔digit transition, or before an underscore.
fn subword_break(prev: char, next: char) -> bool {
    (prev.is_lowercase() || prev.is_numeric()) && next.is_uppercase()
        || prev.is_alphabetic() && next.is_numeric()
        || prev.is_numeric() && next.is_alphabetic()
        || next == '_'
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

    proptest! {
        #[test]
        fn clip_to_grapheme_matches_oracle(doc in "[a-zé€😀\u{0301}\u{200d}]{0,40}", probe in 0usize..200) {
            let b = Buffer::new(&doc);
            // Oracle: the largest grapheme-boundary <= probe (clamped to doc len).
            let p = probe.min(doc.len());
            let bounds: Vec<usize> = std::iter::once(0)
                .chain(doc.grapheme_indices(true).map(|(i, g)| i + g.len()))
                .collect();
            let oracle = *bounds.iter().rfind(|&&x| x <= p).unwrap_or(&0);
            prop_assert_eq!(b.clip_to_grapheme(probe), oracle);
        }
    }

    #[test]
    fn clip_to_grapheme_basics() {
        let b = Buffer::new("a😀b"); // 'a'(1) + 😀(4) + 'b'(1) = 6 bytes; boundaries 0,1,5,6
        assert_eq!(b.clip_to_grapheme(0), 0);
        assert_eq!(b.clip_to_grapheme(3), 1); // mid-emoji -> snaps left to 1
        assert_eq!(b.clip_to_grapheme(5), 5);
        assert_eq!(b.clip_to_grapheme(99), 6); // clamped to doc end (a boundary)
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

    proptest! {
        /// All public motion primitives must be total: no panics for any byte offset, including
        /// values well past `len_bytes()`. Mirrors `buffer.rs::conversions_are_total_no_panic`.
        #[test]
        fn motion_fns_are_total_no_panic(
            doc in "[a-zé€😀\u{0301}\u{200d}\r\n]{0,40}",
            probe in 0usize..90,
        ) {
            let b = Buffer::new(&doc);
            let len = b.len_bytes();
            // Probe values: in-range, at boundary, and well past the end.
            for &p in &[probe, len, len.saturating_add(1), len.saturating_add(50)] {
                let v = b.prev_grapheme_boundary(p);
                prop_assert!(v <= len, "prev_grapheme_boundary({p}) = {v} > len={len}");
                let v = b.next_grapheme_boundary(p);
                prop_assert!(v <= len, "next_grapheme_boundary({p}) = {v} > len={len}");
                let v = b.clip_to_grapheme(p);
                prop_assert!(v <= len, "clip_to_grapheme({p}) = {v} > len={len}");
                let v = b.line_start(p);
                prop_assert!(v <= len, "line_start({p}) = {v} > len={len}");
                let v = b.line_end(p);
                prop_assert!(v <= len, "line_end({p}) = {v} > len={len}");
            }
        }
    }

    /// `line_end` must return the byte BEFORE each Unicode line terminator recognised by ropey's
    /// `unicode_lines` feature (i.e. the content length, not including the break character(s)).
    #[test]
    fn line_end_strips_all_unicode_line_terminators() {
        // Each entry is (description, terminator bytes).  The content is "ab" (2 bytes).
        let cases: &[(&str, &[u8])] = &[
            ("LF", b"\n"),
            ("CRLF", b"\r\n"),
            ("VT", b"\x0B"),
            ("FF", b"\x0C"),
            ("NEL", b"\xC2\x85"),                // U+0085 in UTF-8
            ("LINE SEPARATOR", b"\xE2\x80\xA8"), // U+2028
            ("PARAGRAPH SEP", b"\xE2\x80\xA9"),  // U+2029
        ];
        for &(name, term) in cases {
            let mut text = b"ab".to_vec();
            text.extend_from_slice(term);
            let s = std::str::from_utf8(&text).expect("UTF-8");
            let b = Buffer::new(s);
            // line_end(0) should be 2 (byte length of "ab"), not include the terminator.
            assert_eq!(
                b.line_end(0),
                2,
                "line_end(0) for terminator {name} should be 2 (content bytes), got {}",
                b.line_end(0)
            );
        }
    }

    /// B6: `line_end` must compute the correct offset using only a bounded tail probe (≤
    /// [`MAX_TERMINATOR_BYTES`]), not a full-row String. Pin with a multibyte terminator case
    /// (U+2028, 3 bytes) and a multibyte content row to confirm content bytes are not trimmed.
    #[test]
    fn line_end_tail_probe_multibyte_terminator() {
        // Row 0: "café" (5 bytes: c-a-f-é(2)) + U+2028 (3 bytes) → line_end = 5.
        // Row 1: "hi" (no terminator) → line_end = 7 (5 + 3 + 2 = 10, but row 1 starts at 8).
        let src = "café\u{2028}hi";
        let b = Buffer::new(src);
        // "café" = 5 bytes, then U+2028 = 3 bytes → next row starts at byte 8.
        assert_eq!(
            b.line_end(0),
            5,
            "line_end for row with U+2028 must exclude the 3-byte terminator"
        );
        // "hi" has no terminator.
        let hi_start = b.line_start(8);
        assert_eq!(
            b.line_end(hi_start),
            src.len(),
            "last row has no terminator"
        );
    }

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

    proptest! {
        #[test]
        fn word_boundary_is_total_no_panic(
            doc in "[a-zA-Z0-9_ .,;😀é\u{0301}\u{200d}\r\n]{0,40}",
            probe in 0usize..90,
        ) {
            let b = Buffer::new(&doc);
            let len = b.len_bytes();
            for &p in &[probe, len, len.saturating_add(9)] {
                let n = b.next_word_boundary(p);
                let v = b.prev_word_boundary(p);
                prop_assert!(n <= len);
                prop_assert!(v <= len);
                // Never land mid-grapheme: the result must be a grapheme-cluster boundary
                // (idempotent under `clip_to_grapheme`). This catches carets stranded between a
                // base char and its combining mark / ZWJ joiner.
                prop_assert_eq!(b.clip_to_grapheme(n), n, "next mid-grapheme at {}", p);
                prop_assert_eq!(b.clip_to_grapheme(v), v, "prev mid-grapheme at {}", p);
            }
        }
    }

    proptest! {
        #[test]
        fn subword_boundary_is_total(
            doc in "[a-zA-Z0-9_ .,;😀é\u{0301}\u{200d}\u{0915}\u{093E}\r\n]{0,40}",
            probe in 0usize..90,
        ) {
            let b = Buffer::new(&doc);
            let len = b.len_bytes();
            for &p in &[probe, len, len.saturating_add(9)] {
                let n = b.next_subword_boundary(p);
                let v = b.prev_subword_boundary(p);
                prop_assert!(n <= len);
                prop_assert!(v <= len);
                // Never land mid-grapheme: subword probes must also snap to grapheme boundaries.
                prop_assert_eq!(b.clip_to_grapheme(n), n, "next mid-grapheme at {}", p);
                prop_assert_eq!(b.clip_to_grapheme(v), v, "prev mid-grapheme at {}", p);
            }
        }
    }

    /// Grapheme boundaries of `doc` (0 and `len` included), ascending.
    fn word_bounds(doc: &str) -> Vec<usize> {
        std::iter::once(0)
            .chain(doc.grapheme_indices(true).map(|(i, g)| i + g.len()))
            .collect()
    }

    /// Class of the grapheme cluster starting at grapheme-boundary byte `b` (its base scalar).
    fn gclass(doc: &str, b: usize) -> super::CharClass {
        super::classify(doc[b..].chars().next().expect("grapheme has a base char"))
    }

    fn oracle_next_word(doc: &str, byte: usize) -> usize {
        let bounds = word_bounds(doc);
        let last = bounds.len() - 1;
        let p = byte.min(doc.len());
        let mut i = bounds.iter().rposition(|&x| x <= p).expect("0 <= p");
        while i < last && gclass(doc, bounds[i]) == super::CharClass::Whitespace {
            i += 1;
        }
        if i == last {
            return doc.len();
        }
        let cls = gclass(doc, bounds[i]);
        while i < last && gclass(doc, bounds[i]) == cls {
            i += 1;
        }
        bounds[i]
    }

    fn oracle_prev_word(doc: &str, byte: usize) -> usize {
        let bounds = word_bounds(doc);
        let p = byte.min(doc.len());
        let mut i = bounds.iter().rposition(|&x| x <= p).expect("0 <= p");
        while i > 0 && gclass(doc, bounds[i - 1]) == super::CharClass::Whitespace {
            i -= 1;
        }
        if i == 0 {
            return 0;
        }
        let cls = gclass(doc, bounds[i - 1]);
        while i > 0 && gclass(doc, bounds[i - 1]) == cls {
            i -= 1;
        }
        bounds[i]
    }

    /// Base scalar of the grapheme cluster starting at grapheme-boundary byte `b`.
    fn base_of(doc: &str, b: usize) -> char {
        doc[b..].chars().next().expect("grapheme has a base char")
    }

    /// Reference `next_subword_boundary`: skip leading whitespace/underscore clusters, then consume
    /// clusters until the base-scalar word-class changes or an interior subword break appears.
    fn oracle_next_subword(doc: &str, byte: usize) -> usize {
        let bounds = word_bounds(doc);
        let last = bounds.len() - 1; // index of `doc.len()`
        let p = byte.min(doc.len());
        let mut k = bounds.iter().rposition(|&x| x <= p).expect("0 <= p");
        while k < last {
            let c = base_of(doc, bounds[k]);
            if c.is_whitespace() || c == '_' {
                k += 1;
            } else {
                break;
            }
        }
        if k == last {
            return doc.len();
        }
        let mut j = k + 1;
        while j < last {
            let l = base_of(doc, bounds[j - 1]);
            let r = base_of(doc, bounds[j]);
            if super::classify(l) != super::classify(r) || super::subword_break(l, r) {
                break;
            }
            j += 1;
        }
        bounds[j]
    }

    /// Reference `prev_subword_boundary` (symmetric to [`oracle_next_subword`]).
    fn oracle_prev_subword(doc: &str, byte: usize) -> usize {
        let bounds = word_bounds(doc);
        let p = byte.min(doc.len());
        let mut k = bounds.iter().rposition(|&x| x <= p).expect("0 <= p");
        while k > 0 {
            let c = base_of(doc, bounds[k - 1]);
            if c.is_whitespace() || c == '_' {
                k -= 1;
            } else {
                break;
            }
        }
        if k == 0 {
            return 0;
        }
        while k > 1 {
            let l = base_of(doc, bounds[k - 2]);
            let r = base_of(doc, bounds[k - 1]);
            if super::classify(l) != super::classify(r) || super::subword_break(l, r) {
                break;
            }
            k -= 1;
        }
        bounds[k - 1]
    }

    proptest! {
        /// Oracle-based correctness: subword motion must match a grapheme-cluster reference that
        /// classifies each cluster by its base scalar. The alphabet includes a combining mark
        /// (U+0301), a ZWJ joiner (U+200D), and an Alphabetic *spacing* mark (U+093E) so both a
        /// whitespace/punctuation walk-through and a mid-grapheme landing would fail here.
        #[test]
        fn subword_boundary_matches_oracle(
            doc in "[a-zA-Z0-9_ .,;😀é\u{0301}\u{200d}\u{0915}\u{093E}\r\n]{0,40}",
            probe in 0usize..90,
        ) {
            let b = Buffer::new(&doc);
            for &p in &[probe, doc.len(), doc.len().saturating_add(5)] {
                prop_assert_eq!(
                    b.next_subword_boundary(p), oracle_next_subword(&doc, p), "next at {}", p
                );
                prop_assert_eq!(
                    b.prev_subword_boundary(p), oracle_prev_subword(&doc, p), "prev at {}", p
                );
            }
        }
    }

    proptest! {
        /// Oracle-based correctness: word motion must match a grapheme-cluster reference that
        /// classifies each cluster by its base scalar. The alphabet deliberately includes a
        /// combining mark (U+0301) and a ZWJ joiner (U+200D) so a mid-grapheme landing fails here.
        #[test]
        fn word_boundary_matches_oracle(
            doc in "[a-zA-Z0-9_ .,;😀é\u{0301}\u{200d}\r\n]{0,40}",
            probe in 0usize..90,
        ) {
            let b = Buffer::new(&doc);
            for &p in &[probe, doc.len(), doc.len().saturating_add(5)] {
                prop_assert_eq!(b.next_word_boundary(p), oracle_next_word(&doc, p), "next at {}", p);
                prop_assert_eq!(b.prev_word_boundary(p), oracle_prev_word(&doc, p), "prev at {}", p);
            }
        }
    }
}
