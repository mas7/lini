//! `find` — buffer-local find (⌘F, spec §3.5, P6-D5/D12).
//!
//! `FindState` computes match byte-ranges over the ACTIVE buffer's text (no project walk —
//! that is ⌘⇧F from Phase 5), reusing `lini_search`'s `Query`/`QueryKind` literal+regex
//! semantics over one in-memory string. It tracks next/prev with wraparound and the match
//! count. `FindView` (Task C5) drives it from keystrokes and paints highlights through the
//! editor's decoration path.

use std::ops::Range;

use lini_search::{Query, QueryKind};
use thiserror::Error;

/// Errors from compiling/running a buffer-local find query.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum FindError {
    /// The regex query did not compile.
    #[error("invalid find regex: {0}")]
    Regex(String),
}

/// Buffer-local find state: the ordered match ranges + the active match index.
#[derive(Debug, Clone, Default)]
pub struct FindState {
    /// Match byte ranges in ascending start order; empty when there is no query/no match.
    matches: Vec<Range<usize>>,
    /// Index of the active match within `matches`, or `None` when `matches` is empty.
    active: Option<usize>,
}

impl FindState {
    /// An empty find state (no query run yet).
    pub fn new() -> Self {
        Self::default()
    }

    /// Recompute the matches of `query` over `text`. On success the active match is reset to
    /// the first match at-or-after `cursor` (so ⌘F from the caret jumps forward naturally),
    /// wrapping to 0 if none follow the caret. A `Word` query is treated as `Literal` here
    /// (buffer-local find offers literal + regex per spec §3.5; `Word` maps to literal).
    pub fn search(&mut self, text: &str, query: &Query, cursor: usize) -> Result<(), FindError> {
        let re = build_regex(query)?;
        let mut matches: Vec<Range<usize>> = re
            .find_iter(text)
            .filter(|m| m.start() != m.end()) // skip zero-width hits (e.g. `x*`)
            .map(|m| m.start()..m.end())
            .collect();
        matches.sort_by_key(|r| r.start);
        self.active = if matches.is_empty() {
            None
        } else {
            Some(matches.iter().position(|r| r.start >= cursor).unwrap_or(0))
        };
        self.matches = matches;
        Ok(())
    }

    /// Clear all matches (find bar closed / query emptied).
    pub fn clear(&mut self) {
        self.matches.clear();
        self.active = None;
    }

    /// Total match count.
    pub fn count(&self) -> usize {
        self.matches.len()
    }

    /// All match ranges (for the decoration/highlight pass).
    pub fn matches(&self) -> &[Range<usize>] {
        &self.matches
    }

    /// The active match range, if any.
    pub fn active_match(&self) -> Option<Range<usize>> {
        self.active.and_then(|i| self.matches.get(i).cloned())
    }

    /// The 1-based active-match ordinal for the `"3 of 7"` readout, or `None` when empty.
    pub fn active_ordinal(&self) -> Option<usize> {
        self.active.map(|i| i + 1)
    }

    /// Advance to the next match (wraparound). No-op when there are no matches.
    pub fn next(&mut self) {
        if let Some(i) = self.active {
            self.active = Some((i + 1) % self.matches.len());
        }
    }

    /// Step to the previous match (wraparound). No-op when there are no matches.
    pub fn prev(&mut self) {
        if let Some(i) = self.active {
            self.active = Some((i + self.matches.len() - 1) % self.matches.len());
        }
    }
}

/// Compile a `regex::Regex` for a buffer-local query: `Literal`/`Word` are escaped, `Regex`
/// is used verbatim; case-insensitive to mirror the search panel's default (D9 parity).
fn build_regex(query: &Query) -> Result<regex::Regex, FindError> {
    let body = match query.kind {
        QueryKind::Literal | QueryKind::Word => regex::escape(&query.pattern),
        QueryKind::Regex => query.pattern.clone(),
    };
    regex::RegexBuilder::new(&body)
        .case_insensitive(true)
        .build()
        .map_err(|e| FindError::Regex(e.to_string()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn lit(p: &str) -> Query {
        Query {
            pattern: p.into(),
            kind: QueryKind::Literal,
        }
    }

    #[test]
    fn literal_find_collects_all_ranges_in_order() {
        let mut s = FindState::new();
        let text = "needle and needle and Needle";
        s.search(text, &lit("needle"), 0).unwrap();
        assert_eq!(s.count(), 3, "case-insensitive: 'Needle' counts too");
        assert_eq!(
            s.matches(),
            &[0..6, 11..17, 22..28],
            "ranges are ascending byte offsets"
        );
        assert_eq!(
            s.active_ordinal(),
            Some(1),
            "first match active from cursor 0"
        );
    }

    #[test]
    fn next_prev_wrap_around() {
        let mut s = FindState::new();
        s.search("a a a", &lit("a"), 0).unwrap();
        assert_eq!(s.active_ordinal(), Some(1));
        s.next();
        assert_eq!(s.active_ordinal(), Some(2));
        s.next();
        s.next(); // 3 → wrap → 1
        assert_eq!(s.active_ordinal(), Some(1));
        s.prev(); // wrap back → 3
        assert_eq!(s.active_ordinal(), Some(3));
    }

    #[test]
    fn search_from_cursor_picks_first_match_at_or_after() {
        let mut s = FindState::new();
        // matches at 0, 4, 8; cursor at 5 → first at-or-after is the one starting at 8.
        s.search(
            "xx  xx  xx",
            &Query {
                pattern: "xx".into(),
                kind: QueryKind::Literal,
            },
            5,
        )
        .unwrap();
        assert_eq!(s.active_match(), Some(8..10));
    }

    #[test]
    fn regex_query_matches_and_bad_regex_errors() {
        let mut s = FindState::new();
        s.search(
            "a1 b2 c3",
            &Query {
                pattern: r"[a-z]\d".into(),
                kind: QueryKind::Regex,
            },
            0,
        )
        .unwrap();
        assert_eq!(s.count(), 3);
        let err = s.search(
            "x",
            &Query {
                pattern: "(".into(),
                kind: QueryKind::Regex,
            },
            0,
        );
        assert!(
            matches!(err, Err(FindError::Regex(_))),
            "an unbalanced regex errors, no panic"
        );
    }

    #[test]
    fn no_match_clears_active() {
        let mut s = FindState::new();
        s.search("hello", &lit("zzz"), 0).unwrap();
        assert_eq!(s.count(), 0);
        assert_eq!(s.active_match(), None);
        assert_eq!(s.active_ordinal(), None);
    }

    #[test]
    fn word_query_treated_as_literal_escape() {
        let mut s = FindState::new();
        // "." in a Word query should be escaped (literal dot), not "any char".
        s.search(
            "a.b axb",
            &Query {
                pattern: "a.b".into(),
                kind: QueryKind::Word,
            },
            0,
        )
        .unwrap();
        assert_eq!(
            s.count(),
            1,
            "Word query escapes the dot; 'axb' must not match"
        );
        assert_eq!(s.active_match(), Some(0..3));
    }

    #[test]
    fn clear_resets_all_state() {
        let mut s = FindState::new();
        s.search("hello world", &lit("hello"), 0).unwrap();
        assert_eq!(s.count(), 1);
        s.clear();
        assert_eq!(s.count(), 0);
        assert_eq!(s.matches(), &[] as &[std::ops::Range<usize>]);
        assert_eq!(s.active_match(), None);
        assert_eq!(s.active_ordinal(), None);
    }

    #[test]
    fn next_and_prev_no_op_when_empty() {
        let mut s = FindState::new();
        s.next(); // must not panic
        s.prev(); // must not panic
        assert_eq!(s.active_ordinal(), None);
    }

    #[test]
    fn zero_width_matches_skipped() {
        let mut s = FindState::new();
        // "x*" matches zero-width between every char; only the "xx" at byte 0 has width > 0.
        s.search(
            "xx y",
            &Query {
                pattern: "x*".into(),
                kind: QueryKind::Regex,
            },
            0,
        )
        .unwrap();
        for r in s.matches() {
            assert!(r.start != r.end, "zero-width hit leaked through: {r:?}");
        }
    }

    #[test]
    fn cursor_past_all_matches_wraps_to_first() {
        let mut s = FindState::new();
        // matches at 0..2 and 3..5; cursor at 10 (past end) → wraps to first
        s.search("ab ab", &lit("ab"), 10).unwrap();
        assert_eq!(
            s.active_ordinal(),
            Some(1),
            "cursor past all matches wraps to index 0"
        );
    }

    #[test]
    fn case_insensitive_regex() {
        let mut s = FindState::new();
        s.search(
            "Hello WORLD hello world",
            &Query {
                pattern: "hello".into(),
                kind: QueryKind::Regex,
            },
            0,
        )
        .unwrap();
        assert_eq!(
            s.count(),
            2,
            "case-insensitive regex: both Hello and hello match"
        );
    }
}
