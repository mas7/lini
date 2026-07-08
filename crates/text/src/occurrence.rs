//! Word-under-caret detection and whole-word occurrence search (spec §3.4).
//!
//! `word_at` finds the word the caret sits on; `occurrences` collects all whole-word
//! matches of that word in the document. No regex — the text crate has no regex dep.
use crate::Snapshot;
use std::ops::Range;

/// Returns `true` for characters that form a word token.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The byte range of the word under `caret`, or `None` when the caret is not on a word character.
///
/// Scans left/right from `caret` in document order, stopping at the first non-word character.
/// `caret` must be a valid byte offset (≤ `snap.len_bytes()`); out-of-range values return `None`.
pub fn word_at(snap: &Snapshot, caret: usize) -> Option<Range<usize>> {
    let text = snap.text();
    let bytes = text.as_bytes();
    // Caret at or past end, or caret mid-multibyte: check char boundary.
    if caret >= bytes.len() {
        return None;
    }
    // Verify caret is on a char boundary and on a word char.
    if !text.is_char_boundary(caret) {
        return None;
    }
    let ch = text[caret..].chars().next()?;
    if !is_word_char(ch) {
        return None;
    }
    // Scan left to find word start.
    let mut start = caret;
    while start > 0 {
        let prev = text[..start]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0);
        let c = text[prev..].chars().next().unwrap_or('\0');
        if !is_word_char(c) {
            break;
        }
        start = prev;
    }
    // Scan right to find word end.
    let mut end = caret;
    for c in text[caret..].chars() {
        if !is_word_char(c) {
            break;
        }
        end += c.len_utf8();
    }
    Some(start..end)
}

/// All whole-word literal occurrences of the word at `word` in the document (document order).
///
/// Includes the word itself. Returns an empty `Vec` when the word text is shorter than 2 characters
/// (single-char words produce too many spurious matches). No regex — uses `str::match_indices`.
pub fn occurrences(snap: &Snapshot, word: Range<usize>) -> Vec<Range<usize>> {
    let text = snap.text();
    let needle = &text[word.clone()];
    // Guard: suppress highlights for single-char (or empty) words.
    if needle.chars().count() < 2 {
        return Vec::new();
    }
    text.match_indices(needle)
        .map(|(i, m)| i..i + m.len())
        .filter(|r| is_whole_word_match(&text, r))
        .collect()
}

/// Returns `true` when the match at `r` in `hay` is bounded by non-word characters.
fn is_whole_word_match(hay: &str, r: &Range<usize>) -> bool {
    let before = hay[..r.start].chars().next_back();
    let after = hay[r.end..].chars().next();
    before.is_none_or(|c| !is_word_char(c)) && after.is_none_or(|c| !is_word_char(c))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::Buffer;

    #[test]
    fn occurrences_include_self_and_all_whole_words() {
        let b = Buffer::new("foo food foo");
        let snap = b.snapshot();
        let word = word_at(&snap, 1).unwrap(); // caret inside first "foo"
        assert_eq!(word, 0..3);
        let occ = occurrences(&snap, word);
        assert_eq!(occ, vec![0..3, 9..12], "'food' is NOT a whole-word match");
    }

    #[test]
    fn short_word_yields_nothing() {
        let b = Buffer::new("a a a");
        let snap = b.snapshot();
        // word_at on "a" gives 0..1 (1 char < 2)
        let word = word_at(&snap, 0).unwrap();
        assert_eq!(word, 0..1);
        assert!(occurrences(&snap, word).is_empty());
    }

    #[test]
    fn word_at_returns_none_off_word_char() {
        let b = Buffer::new("foo bar");
        let snap = b.snapshot();
        // byte 3 is the space between "foo" and "bar"
        assert!(word_at(&snap, 3).is_none());
    }

    #[test]
    fn word_at_returns_none_at_end_of_doc() {
        let b = Buffer::new("foo");
        let snap = b.snapshot();
        assert!(word_at(&snap, 3).is_none()); // past the end
    }

    #[test]
    fn occurrences_whole_word_only() {
        let b = Buffer::new("foobar foo foo_baz foo");
        let snap = b.snapshot();
        // caret at offset 7 (second word "foo")
        let word = word_at(&snap, 7).unwrap();
        assert_eq!(&snap.text()[word.clone()], "foo");
        let occ = occurrences(&snap, word);
        // Only standalone "foo" at bytes 7..10 and 19..22 are whole-word;
        // "foobar" at 0..6 and "foo_baz" at 11..18 are NOT.
        assert_eq!(occ, vec![7..10, 19..22]);
    }
}
