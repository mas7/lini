//! Pure fuzzy matcher backed by `nucleo-matcher` (the low-level synchronous
//! API of the `nucleo` crate).
//!
//! This module is **pure**: no disk access, no async, no GPUI.  It is safe to
//! call `FuzzyMatcher::match_candidates` from any thread.  The workbench is
//! responsible for spawning the call on a background executor and for
//! epoch-superseding stale results (spec D3).
//!
//! # Algorithm
//!
//! We use `nucleo::Matcher` (re-exported from `nucleo_matcher`) directly in a
//! single-threaded, synchronous loop — not the async `Nucleo` worker, which is
//! designed for live-updating UIs and would violate the "pure, headless"
//! invariant (spec D2, AGENTS.md Invariant 3).
//!
//! For each non-empty pattern we build one `nucleo::pattern::Atom` with
//! `AtomKind::Fuzzy` (case-smart, unicode-smart) and call
//! `Atom::indices` on every candidate to obtain both the score and the matched
//! character positions.  Results are collected, sorted by descending score with
//! ties broken by `Candidate.id` ascending (spec §5 / AGENTS.md Invariant 5),
//! and returned as `Vec<Scored>`.

use nucleo::{
    pattern::{Atom, AtomKind, CaseMatching, Normalization},
    Config, Matcher,
};

use crate::types::{Candidate, Scored};

/// Pure fuzzy matcher over opaque candidate strings.
///
/// Construct once and reuse across multiple `match_candidates` calls to amortise
/// the ~135 KB heap allocation that `Matcher::new` performs.
pub struct FuzzyMatcher {
    inner: Matcher,
}

impl FuzzyMatcher {
    /// Construct a new matcher.
    ///
    /// Internally allocates the nucleo scratch matrix (~135 KB) once.  Prefer
    /// to reuse a single `FuzzyMatcher` per background-task lifetime rather
    /// than creating one per query.
    pub fn new() -> Self {
        Self {
            inner: Matcher::new(Config::DEFAULT),
        }
    }

    /// Match `candidates` against `pattern` and return ranked results.
    ///
    /// # Contract
    ///
    /// - An **empty** `pattern` returns ALL candidates as `Scored` in **input
    ///   order**, each with `score = 0` and `match_indices = []`.
    /// - A **non-empty** `pattern` returns only candidates that match, sorted
    ///   by **descending** score; ties are broken by `candidate_id` ascending.
    /// - `match_indices` are the UTF-32 character positions in
    ///   `Candidate::text` that the pattern matched — they are **in-range** and
    ///   **strictly increasing**.
    /// - Output is **deterministic**: the same inputs always produce the same
    ///   output (no hidden randomness).
    ///
    /// # Thread safety
    ///
    /// `FuzzyMatcher` is not `Sync` (the internal `Matcher` holds mutable
    /// scratch), but it is `Send`.  Callers should create one instance per
    /// background task.
    pub fn match_candidates(&mut self, candidates: &[Candidate], pattern: &str) -> Vec<Scored> {
        if pattern.is_empty() {
            // Empty pattern → return all candidates in input order (spec §5).
            return candidates
                .iter()
                .map(|c| Scored {
                    candidate_id: c.id,
                    score: 0,
                    match_indices: Vec::new(),
                })
                .collect();
        }

        // Build a single fuzzy Atom for the pattern (smart case + smart
        // normalisation).  We do NOT use `Pattern::parse` (which splits on
        // whitespace) because the spec asks for generic opaque-string ranking:
        // the whole `pattern` string is one unit.
        let atom = Atom::new(
            pattern,
            CaseMatching::Smart,
            Normalization::Smart,
            AtomKind::Fuzzy,
            // escape_whitespace = false: treat spaces as literal characters in
            // the needle.
            false,
        );

        // Pre-allocate a scratch buffer for the UTF-32 conversion of each
        // haystack.  `Utf32Str::new` uses this buffer for non-ASCII strings and
        // refers to the ASCII bytes in-place.
        let mut haystack_buf = Vec::new();
        let mut indices_scratch: Vec<u32> = Vec::new();

        let mut results: Vec<Scored> = candidates
            .iter()
            .filter_map(|c| {
                // SAFETY: nucleo requires haystack ≤ 2^32-1 codepoints.
                // Candidate::text is user-provided, so we skip silently rather
                // than panic if it is pathologically long.
                let char_count = c.text.chars().count();
                if char_count > u32::MAX as usize {
                    return None;
                }

                let haystack = nucleo::Utf32Str::new(&c.text, &mut haystack_buf);

                // Clear the scratch buffer for each candidate — `indices` is
                // never cleared by `Atom::indices`.
                indices_scratch.clear();

                let score = atom.indices(haystack, &mut self.inner, &mut indices_scratch)?;

                // Dedup & sort indices: nucleo guarantees strictly increasing
                // indices in single-atom mode, but we sort+dedup defensively so
                // that the invariant holds even if the contract changes.
                indices_scratch.sort_unstable();
                indices_scratch.dedup();

                Some(Scored {
                    candidate_id: c.id,
                    // `score` is a `u16`; widen to `u32` for the public API
                    // (leaves headroom for composite scoring in future tasks).
                    score: u32::from(score),
                    match_indices: indices_scratch.clone(),
                })
            })
            .collect();

        // Sort: descending score, ties broken by candidate_id ascending
        // (spec §5 / AGENTS.md Invariant 5 — deterministic, id-ordered).
        results.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.candidate_id.cmp(&b.candidate_id))
        });

        results
    }
}

impl Default for FuzzyMatcher {
    fn default() -> Self {
        Self::new()
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::types::Candidate;

    // ── helpers ──────────────────────────────────────────────────────────────

    fn cands(items: &[&str]) -> Vec<Candidate> {
        items
            .iter()
            .enumerate()
            .map(|(i, s)| Candidate {
                id: i as u32,
                text: (*s).to_owned(),
            })
            .collect()
    }

    fn matcher() -> FuzzyMatcher {
        FuzzyMatcher::new()
    }

    // ── unit tests ────────────────────────────────────────────────────────────

    #[test]
    fn empty_pattern_returns_all_in_input_order() {
        let cs = cands(&["zebra", "apple", "mango"]);
        let results = matcher().match_candidates(&cs, "");
        assert_eq!(results.len(), 3);
        let ids: Vec<u32> = results.iter().map(|s| s.candidate_id).collect();
        assert_eq!(ids, vec![0, 1, 2]);
        for s in &results {
            assert_eq!(s.score, 0);
            assert!(s.match_indices.is_empty());
        }
    }

    #[test]
    fn empty_pattern_on_empty_slice() {
        let results = matcher().match_candidates(&[], "");
        assert!(results.is_empty());
    }

    #[test]
    fn non_matching_candidates_excluded() {
        let cs = cands(&["xyz", "abc"]);
        let results = matcher().match_candidates(&cs, "foo");
        assert!(
            results.is_empty(),
            "neither 'xyz' nor 'abc' should match 'foo'"
        );
    }

    /// An exact-prefix match must outscore a pure-subsequence match (spec §5 /
    /// AGENTS.md §Tests).  We use "foo" as the prefix, and "fqoqo" as the
    /// subsequence — every character of "foo" appears in order but spread out.
    #[test]
    fn prefix_outscores_subsequence() {
        let cs = cands(&[
            "fqoqo",  // subsequence match  (id=0)
            "foobar", // exact-prefix match (id=1)
        ]);
        let results = matcher().match_candidates(&cs, "foo");
        assert_eq!(results.len(), 2, "both should match");
        // The prefix match must rank first (highest score).
        assert_eq!(
            results[0].candidate_id, 1,
            "prefix match (foobar) must rank before subsequence (fqoqo)"
        );
        assert!(
            results[0].score >= results[1].score,
            "prefix score must be ≥ subsequence score"
        );
    }

    #[test]
    fn deterministic_scores() {
        let cs = cands(&["alpha", "beta", "gamma", "delta"]);
        let pattern = "a";
        let r1 = matcher().match_candidates(&cs, pattern);
        let r2 = matcher().match_candidates(&cs, pattern);
        assert_eq!(
            r1, r2,
            "scores must be deterministic across matcher instances"
        );
    }

    #[test]
    fn tie_breaking_by_candidate_id() {
        // Identical texts → identical scores → must break ties by id ascending.
        let cs = vec![
            Candidate {
                id: 3,
                text: "alpha".to_owned(),
            },
            Candidate {
                id: 1,
                text: "alpha".to_owned(),
            },
            Candidate {
                id: 5,
                text: "alpha".to_owned(),
            },
        ];
        let results = matcher().match_candidates(&cs, "a");
        let ids: Vec<u32> = results.iter().map(|s| s.candidate_id).collect();
        assert_eq!(ids, vec![1, 3, 5], "ties must be broken by id ascending");
    }

    #[test]
    fn match_indices_in_range_and_strictly_increasing() {
        let cs = cands(&["foobar"]);
        let results = matcher().match_candidates(&cs, "foo");
        assert_eq!(results.len(), 1);
        let indices = &results[0].match_indices;
        let char_count = "foobar".chars().count() as u32;
        for &idx in indices {
            assert!(idx < char_count, "index {idx} out of range for 'foobar'");
        }
        for w in indices.windows(2) {
            assert!(w[0] < w[1], "indices must be strictly increasing");
        }
    }

    #[test]
    fn single_candidate_match() {
        let cs = cands(&["src/main.rs"]);
        let results = matcher().match_candidates(&cs, "main");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].candidate_id, 0);
        assert!(!results[0].match_indices.is_empty());
    }

    // ── proptest invariants ───────────────────────────────────────────────────

    proptest! {
        /// Empty pattern always returns all candidates in input order.
        #[test]
        fn prop_empty_pattern_all_in_order(
            texts in prop::collection::vec("[a-z]{1,20}", 0..20usize)
        ) {
            let cs: Vec<Candidate> = texts
                .iter()
                .enumerate()
                .map(|(i, s)| Candidate { id: i as u32, text: s.clone() })
                .collect();
            let results = matcher().match_candidates(&cs, "");
            let ids: Vec<u32> = results.iter().map(|s| s.candidate_id).collect();
            let expected: Vec<u32> = (0..cs.len() as u32).collect();
            prop_assert_eq!(ids, expected);
            for s in &results {
                prop_assert_eq!(s.score, 0);
                prop_assert!(s.match_indices.is_empty());
            }
        }

        /// Scores are deterministic across two independent matcher instances.
        #[test]
        fn prop_deterministic_scores(
            texts in prop::collection::vec("[a-z]{1,15}", 1..15usize),
            pattern in "[a-z]{1,8}"
        ) {
            let cs: Vec<Candidate> = texts
                .iter()
                .enumerate()
                .map(|(i, s)| Candidate { id: i as u32, text: s.clone() })
                .collect();
            let r1 = matcher().match_candidates(&cs, &pattern);
            let r2 = matcher().match_candidates(&cs, &pattern);
            prop_assert_eq!(r1, r2);
        }

        /// Identical candidates with the same pattern must be ordered by id ascending.
        #[test]
        fn prop_tie_broken_by_id(
            ids in prop::collection::vec(0u32..100, 2..8usize),
            text in "[a-z]{3,12}",
            pattern in "[a-z]{1,3}"
        ) {
            // Deduplicate ids to keep them unique.
            let mut unique_ids = ids.clone();
            unique_ids.sort_unstable();
            unique_ids.dedup();
            if unique_ids.len() < 2 {
                return Ok(());
            }
            let cs: Vec<Candidate> = unique_ids
                .iter()
                .map(|&id| Candidate { id, text: text.clone() })
                .collect();
            let results = matcher().match_candidates(&cs, &pattern);
            // Walk consecutive pairs in the sorted result vec.
            // Since all candidates share the same text and pattern, all scores
            // are equal, so the only ordering constraint is id ascending.
            for w in results.windows(2) {
                if w[0].score == w[1].score {
                    prop_assert!(
                        w[0].candidate_id < w[1].candidate_id,
                        "tied candidates must be ordered by id ascending"
                    );
                } else {
                    prop_assert!(
                        w[0].score > w[1].score,
                        "scores must be in descending order"
                    );
                }
            }
        }

        /// match_indices are in-range and strictly increasing.
        #[test]
        fn prop_indices_in_range_and_strictly_increasing(
            text in "[a-z]{2,30}",
            pattern in "[a-z]{1,6}"
        ) {
            let cs = vec![Candidate { id: 0, text: text.clone() }];
            let results = matcher().match_candidates(&cs, &pattern);
            if let Some(scored) = results.first() {
                let char_count = text.chars().count() as u32;
                let indices = &scored.match_indices;
                for &idx in indices {
                    prop_assert!(idx < char_count,
                        "index {idx} out of range for text of {} chars", char_count);
                }
                for w in indices.windows(2) {
                    prop_assert!(w[0] < w[1], "indices must be strictly increasing");
                }
            }
        }

        /// Output order is results sorted descending by score, then ascending by id.
        #[test]
        fn prop_output_order(
            texts in prop::collection::vec("[a-z]{1,15}", 1..15usize),
            pattern in "[a-z]{1,5}"
        ) {
            let cs: Vec<Candidate> = texts
                .iter()
                .enumerate()
                .map(|(i, s)| Candidate { id: i as u32, text: s.clone() })
                .collect();
            let results = matcher().match_candidates(&cs, &pattern);
            for w in results.windows(2) {
                if w[0].score == w[1].score {
                    prop_assert!(
                        w[0].candidate_id < w[1].candidate_id,
                        "ties broken by id ascending"
                    );
                } else {
                    prop_assert!(w[0].score > w[1].score, "scores must be descending");
                }
            }
        }
    }
}
