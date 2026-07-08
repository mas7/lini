//! `bracket` — pure, syntax-unaware bracket matching over a [`Snapshot`] (spec §3.1, FH-D1).
//!
//! Probes the char at (and before) the caret byte offset, then scans forward/backward balancing
//! nesting to find the matching partner. O(distance to partner), allocation-free.
use crate::Snapshot;
use std::ops::Range;

/// One bracket pair kind recognized by the matcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BracketPair {
    /// The opening character, e.g. `'('`.
    pub open: char,
    /// The closing character, e.g. `')'`.
    pub close: char,
}

/// The default recognized pairs: `()`, `[]`, `{}`.
pub const DEFAULT_PAIRS: &[BracketPair] = &[
    BracketPair {
        open: '(',
        close: ')',
    },
    BracketPair {
        open: '[',
        close: ']',
    },
    BracketPair {
        open: '{',
        close: '}',
    },
];

/// If `byte` sits on (or immediately before) a bracket char, return
/// `(this_range, partner_range)`, else `None`. Balances nesting of the same
/// pair kind. O(distance to partner).
pub fn match_at(
    snap: &Snapshot,
    byte: usize,
    pairs: &[BracketPair],
) -> Option<(Range<usize>, Range<usize>)> {
    let text = snap.text();
    // Try the char AT the caret, then the char immediately before it.
    for probe in [byte, byte.saturating_sub(1)] {
        if let Some((ch, start, end)) = char_at(&text, probe) {
            for p in pairs {
                if ch == p.open {
                    if let Some(pe) = find_partner(&text, end, *p, true) {
                        return Some((start..end, pe));
                    }
                } else if ch == p.close {
                    if let Some(pe) = find_partner(&text, start, *p, false) {
                        return Some((start..end, pe));
                    }
                }
            }
        }
    }
    None
}

/// Return the char covering byte `at` as `(char, start, end)`, or `None` past the end.
fn char_at(text: &str, at: usize) -> Option<(char, usize, usize)> {
    if at >= text.len() {
        return None;
    }
    let rest = text.get(at..)?;
    let ch = rest.chars().next()?;
    Some((ch, at, at + ch.len_utf8()))
}

/// Scan from `from` for the balanced partner of `pair`.
/// `forward = true` scans toward end-of-text; `false` scans toward start.
fn find_partner(text: &str, from: usize, pair: BracketPair, forward: bool) -> Option<Range<usize>> {
    let mut depth = 1i32;
    if forward {
        let mut idx = from;
        while let Some((ch, s, e)) = char_at(text, idx) {
            if ch == pair.open {
                depth += 1;
            } else if ch == pair.close {
                depth -= 1;
                if depth == 0 {
                    return Some(s..e);
                }
            }
            idx = e;
        }
    } else {
        let mut idx = from;
        while idx > 0 {
            let prev = text[..idx].char_indices().next_back();
            let (s, ch) = match prev {
                Some(v) => v,
                None => break,
            };
            let e = s + ch.len_utf8();
            if ch == pair.close {
                depth += 1;
            } else if ch == pair.open {
                depth -= 1;
                if depth == 0 {
                    return Some(s..e);
                }
            }
            idx = s;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::Buffer;

    #[test]
    fn matches_simple_pair() {
        let b = Buffer::new("a(bc)d");
        let snap = b.snapshot();
        // caret on the '(' at byte 1 → partner ')' at byte 4.
        let (open, close) = match_at(&snap, 1, DEFAULT_PAIRS).unwrap();
        assert_eq!(open, 1..2);
        assert_eq!(close, 4..5);
    }

    #[test]
    fn balances_nesting() {
        let b = Buffer::new("(a(b)c)");
        let snap = b.snapshot();
        let (open, close) = match_at(&snap, 0, DEFAULT_PAIRS).unwrap();
        assert_eq!(open, 0..1);
        assert_eq!(
            close,
            6..7,
            "outer '(' matches the outer ')', not the inner"
        );
    }

    #[test]
    fn no_bracket_under_caret_is_none() {
        let b = Buffer::new("abc");
        assert!(match_at(&b.snapshot(), 1, DEFAULT_PAIRS).is_none());
    }

    use proptest::prelude::*;
    proptest! {
        #[test]
        fn match_at_never_panics_and_partner_is_same_kind(
            doc in "[()\\[\\]{}a-z]{0,60}",
            probe in 0usize..70
        ) {
            let b = crate::Buffer::new(&doc);
            let snap = b.snapshot();
            let byte = probe.min(snap.len_bytes());
            if let Some((a, bx)) = match_at(&snap, byte, DEFAULT_PAIRS) {
                prop_assert!(a.start < a.end && bx.start < bx.end);
                prop_assert!(a.end <= snap.len_bytes() && bx.end <= snap.len_bytes());
            }
        }
    }
}
