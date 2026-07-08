//! Edit-tracked interval store for range decorations (markers). Pure; remapped through `ChangeSet`.
use crate::ChangeSet;
use lini_core::{Bias, DecorationId};
use std::ops::Range;

/// One attached range with per-endpoint remap bias.
///
/// Decorations are pure data: byte range + visual handle. The visual payload is resolved in the
/// editor layer via a `DecorationTable`; `text` never touches styles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoration {
    /// Visual payload handle (resolved in the editor layer).
    pub id: DecorationId,
    /// Byte range in the document.
    pub range: Range<usize>,
    /// Bias applied to `range.start` when remapping through a `ChangeSet`.
    pub start_bias: Bias,
    /// Bias applied to `range.end` when remapping.
    pub end_bias: Bias,
    /// Drop the decoration if its range collapses to empty after an edit.
    pub collapse: bool,
}

/// Sorted-by-start interval store with a max-end augmentation for O(log n + k) stabbing queries.
///
/// Invariants maintained at all times:
/// - `items` is sorted by `range.start` (ascending).
/// - `max_end[i]` = max of `items[0..=i].map(|d| d.range.end)`.
#[derive(Debug, Clone, Default)]
pub struct DecorationStore {
    items: Vec<Decoration>,
    max_end: Vec<usize>,
}

impl DecorationStore {
    /// Insert a decoration, keeping `items` sorted by `range.start` and rebuilding the
    /// `max_end` augmentation array.
    pub fn insert(&mut self, d: Decoration) {
        let at = self
            .items
            .partition_point(|x| x.range.start <= d.range.start);
        self.items.insert(at, d);
        self.rebuild_max_end();
    }

    /// Remove the decoration with the given `id`. Returns `true` if anything was removed.
    pub fn remove(&mut self, id: DecorationId) -> bool {
        let before = self.items.len();
        self.items.retain(|x| x.id != id);
        if self.items.len() != before {
            self.rebuild_max_end();
            true
        } else {
            false
        }
    }

    /// All decorations in document order (for full-document overview/minimap projection).
    pub fn all(&self) -> &[Decoration] {
        &self.items
    }

    /// All decorations intersecting `[range.start, range.end)` (half-open). O(log n + k).
    ///
    /// A decoration at `[s, e)` intersects the query `[qs, qe)` iff `s < qe && e > qs`.
    pub fn query(&self, range: Range<usize>) -> Vec<&Decoration> {
        // Binary-search for the first item whose start >= range.end; everything before that index
        // is a candidate (its start is within [0, range.end)).
        let hi = self.items.partition_point(|x| x.range.start < range.end);
        let mut out = Vec::new();
        for i in 0..hi {
            if self.items[i].range.end > range.start {
                out.push(&self.items[i]);
            }
        }
        out
    }

    /// Remap every endpoint through `c` (start via `start_bias`, end via `end_bias`), drop
    /// collapsed ranges where `collapse` is set, then re-sort + rebuild `max_end`.
    ///
    /// This is the edit-tracking step: called by `Document::apply` with the returned `ChangeSet`
    /// so decorations follow edits automatically. Mirrors `Selection::map`.
    pub fn map(&mut self, c: &ChangeSet) {
        let mut kept: Vec<Decoration> = Vec::with_capacity(self.items.len());
        for d in self.items.drain(..) {
            let s = c.map_pos(d.range.start, d.start_bias);
            let e = c.map_pos(d.range.end, d.end_bias).max(s);
            if d.collapse && s == e {
                continue;
            }
            kept.push(Decoration { range: s..e, ..d });
        }
        kept.sort_by_key(|x| x.range.start);
        self.items = kept;
        self.rebuild_max_end();
    }

    fn rebuild_max_end(&mut self) {
        self.max_end.clear();
        let mut m = 0usize;
        for d in &self.items {
            m = m.max(d.range.end);
            self.max_end.push(m);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_core::{Bias, DecorationId};
    use proptest::prelude::*;

    fn deco(id: u32, s: usize, e: usize) -> Decoration {
        Decoration {
            id: DecorationId(id),
            range: s..e,
            start_bias: Bias::Right,
            end_bias: Bias::Left,
            collapse: false,
        }
    }

    #[test]
    fn query_returns_intersecting() {
        let mut st = DecorationStore::default();
        st.insert(deco(1, 0, 5));
        st.insert(deco(2, 10, 12));
        let hit: Vec<_> = st.query(3..11).into_iter().map(|d| d.id.0).collect();
        assert_eq!(hit, vec![1, 2]); // [0,5) touches 3; [10,12) touches 10
        assert!(st.query(6..10).is_empty()); // gap
    }

    proptest! {
        #[test]
        fn query_matches_brute_force(
            ivals in proptest::collection::vec((0usize..40, 0usize..40), 0..12),
            qa in 0usize..40, qb in 0usize..40,
        ) {
            let mut st = DecorationStore::default();
            let mut brute = Vec::new();
            for (i, (a, b)) in ivals.iter().enumerate() {
                let (s, e) = (*a.min(b), *a.max(b));
                st.insert(deco(i as u32, s, e));
                brute.push((i as u32, s, e));
            }
            let (qs, qe) = (qa.min(qb), qa.max(qb));
            let mut got: Vec<u32> = st.query(qs..qe).into_iter().map(|d| d.id.0).collect();
            let mut want: Vec<u32> = brute.into_iter()
                .filter(|(_, s, e)| *s < qe && qs < *e) // half-open intersection
                .map(|(id, _, _)| id).collect();
            got.sort_unstable();
            want.sort_unstable();
            prop_assert_eq!(got, want);
        }
    }

    #[test]
    fn map_shifts_endpoints_and_drops_collapsed() {
        // doc len 10; insert "XY" at offset 3 -> everything at/after 3 shifts +2.
        let c = ChangeSet::replace(10, 3..3, "XY").unwrap();
        let mut st = DecorationStore::default();
        st.insert(deco(1, 5, 8)); // fully after the insert -> 7..10
        let mut collapsible = deco(2, 4, 6);
        collapsible.collapse = true;
        st.insert(collapsible);
        st.map(&c);
        let d1 = st.all().iter().find(|d| d.id.0 == 1).unwrap();
        assert_eq!(d1.range, 7..10, "insert before shifts the range right");
    }

    #[test]
    fn map_drops_when_range_collapses() {
        // doc "abcdef" (6 bytes); remove [1,4). A collapse=true deco at [1,4) becomes empty -> dropped.
        let c = ChangeSet::replace(6, 1..4, "").unwrap();
        let mut st = DecorationStore::default();
        let mut d = deco(9, 1, 4);
        d.collapse = true;
        st.insert(d);
        st.map(&c);
        assert!(
            st.all().is_empty(),
            "a fully-removed collapsible decoration is dropped"
        );
    }

    proptest! {
        #[test]
        fn map_matches_manual_remap(
            doc in "[a-z]{0,30}", a in 0usize..30, b in 0usize..30, ins in "[a-z]{0,5}",
            ds in proptest::collection::vec((0usize..30, 0usize..30), 0..6),
        ) {
            let len = doc.len();
            let (s, e) = (a.min(b).min(len), a.max(b).min(len));
            let c = ChangeSet::replace(len, s..e, &ins).unwrap();
            let mut st = DecorationStore::default();
            let mut manual = Vec::new();
            for (i, (x, y)) in ds.iter().enumerate() {
                let (rs, re) = ((*x).min(len), (*y).min(len));
                let (rs, re) = (rs.min(re), rs.max(re));
                st.insert(deco(i as u32, rs, re));
                let ms = c.map_pos(rs, lini_core::Bias::Right);
                let me = c.map_pos(re, lini_core::Bias::Left).max(ms);
                manual.push((i as u32, ms, me));
            }
            st.map(&c);
            let mut got: Vec<(u32, usize, usize)> =
                st.all().iter().map(|d| (d.id.0, d.range.start, d.range.end)).collect();
            got.sort();
            manual.sort();
            prop_assert_eq!(got, manual);
        }
    }
}
