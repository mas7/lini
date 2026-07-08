//! Literal, case-sensitive in-buffer occurrence search (spec §3.2, CURSOR-D7).
//!
//! Provides [`Buffer::find_all`] and [`Buffer::find_next`] for scanning the buffer for literal
//! needle matches with optional whole-word filtering. All scanning materialises the rope into a
//! `String` once per call (O(n)) — suitable for interactive find/replace; for very large buffers
//! a chunk-based approach is a later optimisation.

use crate::Buffer;
use std::ops::Range;

impl Buffer {
    /// All non-overlapping literal occurrences of `needle` in document order.
    ///
    /// Returns an empty `Vec` when `needle` is empty. When `whole_word` is `true` each match
    /// is additionally required to be delimited by word boundaries: the character immediately
    /// before the match (if any) and immediately after (if any) must both be non-word characters
    /// (`!is_word_char`). Word characters are ASCII alphanumerics and `_`.
    pub fn find_all(&self, needle: &str, whole_word: bool) -> Vec<Range<usize>> {
        if needle.is_empty() {
            return Vec::new();
        }
        let hay = self.text();
        hay.match_indices(needle)
            .map(|(i, _)| i..i + needle.len())
            .filter(|r| !whole_word || is_word_bounded(&hay, r))
            .collect()
    }

    /// The next occurrence of `needle` at or after byte `from`, wrapping to the document start.
    ///
    /// Returns `None` when `needle` is empty or no match exists. When `whole_word` is `true`
    /// the same boundary filter as [`find_all`] is applied. The wrap means a document with
    /// exactly one match always returns `Some` regardless of `from`.
    pub fn find_next(&self, needle: &str, from: usize, whole_word: bool) -> Option<Range<usize>> {
        let all = self.find_all(needle, whole_word);
        all.iter()
            .find(|r| r.start >= from)
            .or_else(|| all.first())
            .cloned()
    }
}

/// Returns `true` when the match at `r` in `hay` is bounded by non-word characters on both sides.
///
/// A word character is an ASCII alphanumeric or `_`. The boundary check looks at the Unicode
/// scalar immediately before `r.start` and immediately after `r.end` in the haystack string.
fn is_word_bounded(hay: &str, r: &Range<usize>) -> bool {
    let before = hay[..r.start].chars().next_back();
    let after = hay[r.end..].chars().next();
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    before.is_none_or(|c| !is_word(c)) && after.is_none_or(|c| !is_word(c))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn find_all_finds_every_literal_occurrence() {
        let b = Buffer::new("foo bar foo baz foo");
        let all = b.find_all("foo", false);
        assert_eq!(all, vec![0..3, 8..11, 16..19]);
    }

    #[test]
    fn find_next_wraps() {
        let b = Buffer::new("foo bar foo");
        assert_eq!(b.find_next("foo", 4, false), Some(8..11));
        assert_eq!(b.find_next("foo", 9, false), Some(0..3)); // wrap
    }

    #[test]
    fn whole_word_rejects_substring() {
        let b = Buffer::new("foobar foo");
        assert_eq!(b.find_all("foo", true), vec![7..10]);
    }

    #[test]
    fn find_all_empty_needle_returns_empty() {
        let b = Buffer::new("hello");
        assert!(b.find_all("", false).is_empty());
    }

    #[test]
    fn find_next_empty_needle_returns_none() {
        let b = Buffer::new("hello");
        assert!(b.find_next("", 0, false).is_none());
    }

    #[test]
    fn find_next_no_match_returns_none() {
        let b = Buffer::new("hello");
        assert!(b.find_next("xyz", 0, false).is_none());
    }

    #[test]
    fn whole_word_both_boundaries_must_match() {
        // "foo" surrounded by word chars on both sides: no match
        let b = Buffer::new("xfoox");
        assert!(b.find_all("foo", true).is_empty());
        // "foo" at document start with word char after: no match
        let b2 = Buffer::new("foobar");
        assert!(b2.find_all("foo", true).is_empty());
        // "foo" at document end with word char before: no match
        let b3 = Buffer::new("barfoo");
        assert!(b3.find_all("foo", true).is_empty());
    }

    proptest! {
        #[test]
        fn find_all_matches_str_oracle(doc in "[ab]{0,30}", needle in "[ab]{1,3}") {
            let b = Buffer::new(&doc);
            let oracle: Vec<_> = doc
                .match_indices(needle.as_str())
                .map(|(i, _)| i..i + needle.len())
                .collect();
            prop_assert_eq!(b.find_all(&needle, false), oracle);
        }
    }
}
