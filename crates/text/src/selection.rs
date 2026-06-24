//! Multi-range selection: an ordered, non-overlapping set of ranges, mapped through changes.

use crate::change::ChangeSet;
use lini_core::Bias;

/// One selection range: `anchor` is the fixed end, `head` is the moving end (the caret).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionRange {
    /// The fixed end (byte offset).
    pub anchor: usize,
    /// The moving end / caret (byte offset).
    pub head: usize,
}

impl SelectionRange {
    /// A collapsed range (caret) at `pos`.
    pub fn cursor(pos: usize) -> Self {
        Self {
            anchor: pos,
            head: pos,
        }
    }

    /// The lower byte offset of the range.
    pub fn min(&self) -> usize {
        self.anchor.min(self.head)
    }

    /// The higher byte offset of the range.
    pub fn max(&self) -> usize {
        self.anchor.max(self.head)
    }

    /// Map this range through a change with CodeMirror-6-style position bias: the lower offset
    /// uses [`Bias::Left`] (stays before inserted text), the higher uses [`Bias::Right`] (grows
    /// with it), and a collapsed caret uses [`Bias::Right`] so typing advances the caret (review
    /// H1: caret used to be left behind by inserted text).
    fn map(&self, c: &ChangeSet) -> Self {
        if self.head == self.anchor {
            let p = c.map_pos(self.head, Bias::Right);
            Self { anchor: p, head: p }
        } else if self.head > self.anchor {
            Self {
                anchor: c.map_pos(self.anchor, Bias::Left),
                head: c.map_pos(self.head, Bias::Right),
            }
        } else {
            Self {
                anchor: c.map_pos(self.anchor, Bias::Right),
                head: c.map_pos(self.head, Bias::Left),
            }
        }
    }
}

/// A non-empty, sorted, non-overlapping set of selection ranges with a primary index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    ranges: Vec<SelectionRange>,
    primary: usize,
}

impl Selection {
    /// A single caret at `pos`.
    pub fn cursor(pos: usize) -> Self {
        Self {
            ranges: vec![SelectionRange::cursor(pos)],
            primary: 0,
        }
    }

    /// Build from ranges, normalizing: sort by start, merge overlaps, clamp the primary index.
    ///
    /// An empty `ranges` slice is normalized to a single caret at offset 0 rather than
    /// panicking — a selection always has at least one range, and a caller that passes an
    /// empty vec (a bug at a higher layer) degrades safely to the origin caret instead of
    /// aborting the UI.
    pub fn new(mut ranges: Vec<SelectionRange>, primary: usize) -> Self {
        if ranges.is_empty() {
            return Self::cursor(0);
        }
        ranges.sort_by_key(|r| r.min());
        let mut merged: Vec<SelectionRange> = Vec::new();
        for r in ranges {
            if let Some(last) = merged.last_mut() {
                if r.min() <= last.max() {
                    let lo = last.min().min(r.min());
                    let hi = last.max().max(r.max());
                    *last = SelectionRange {
                        anchor: lo,
                        head: hi,
                    };
                    continue;
                }
            }
            merged.push(r);
        }
        let primary = primary.min(merged.len() - 1);
        Self {
            ranges: merged,
            primary,
        }
    }

    /// The ranges, sorted and non-overlapping.
    pub fn ranges(&self) -> &[SelectionRange] {
        &self.ranges
    }

    /// The primary range (where the main caret is).
    pub fn primary(&self) -> SelectionRange {
        self.ranges[self.primary]
    }

    /// Map every range through a change (remap selection across an edit).
    pub fn map(&self, c: &ChangeSet) -> Self {
        Self::new(self.ranges.iter().map(|r| r.map(c)).collect(), self.primary)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn cursor_maps_through_insert() {
        let sel = Selection::cursor(5);
        let c = ChangeSet::replace(10, 0..0, "abc").unwrap(); // insert 3 at start
        let mapped = sel.map(&c);
        assert_eq!(mapped.primary().head, 8);
    }

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]
        #[test]
        fn caret_follows_typed_text(doc in "[a-z]{0,20}", at in 0usize..20, ins in "[a-z]{1,6}") {
            let len = doc.len();
            let pos = at.min(len);
            let sel = Selection::cursor(pos);
            let c = ChangeSet::replace(len, pos..pos, &ins).unwrap();
            let mapped = sel.map(&c);
            // A collapsed caret advances past the inserted text by exactly its byte length.
            prop_assert_eq!(mapped.primary().head, pos + ins.len());
            prop_assert_eq!(mapped.primary().anchor, pos + ins.len());
        }

        #[test]
        fn forward_selection_head_grows_with_insert(doc in "[a-z]{2,20}", ins in "[a-z]{1,6}") {
            let len = doc.len();
            // Forward selection [1, len): insert AT the head (len) -> head includes the new text.
            let sel = Selection::new(vec![SelectionRange { anchor: 1, head: len }], 0);
            let c = ChangeSet::replace(len, len..len, &ins).unwrap();
            let mapped = sel.map(&c);
            prop_assert_eq!(mapped.primary().anchor, 1);          // low end stays (Left)
            prop_assert_eq!(mapped.primary().head, len + ins.len()); // high end grows (Right)
        }
    }

    #[test]
    fn map_pos_left_branch_is_exercised() {
        // Directly assert the Bias::Left branch selection mapping uses: an insert exactly at an
        // anchor that is the LOW end keeps the anchor BEFORE the inserted text.
        let c = ChangeSet::replace(4, 2..2, "XY").unwrap();
        let sel = Selection::new(vec![SelectionRange { anchor: 2, head: 4 }], 0);
        let mapped = sel.map(&c);
        assert_eq!(mapped.primary().anchor, 2); // Left: stays before "XY"
        assert_eq!(mapped.primary().head, 6); // Right: 4 + 2
    }

    #[test]
    fn new_empty_falls_back_to_origin_caret() {
        // An empty range vec must degrade to a single caret at 0, not panic.
        let sel = Selection::new(Vec::new(), 0);
        assert_eq!(sel, Selection::cursor(0));
    }

    #[test]
    fn normalizes_sorted_non_overlapping() {
        let sel = Selection::new(
            vec![
                SelectionRange { anchor: 6, head: 8 },
                SelectionRange { anchor: 0, head: 2 },
            ],
            0,
        );
        assert_eq!(sel.ranges()[0].min(), 0);
        assert_eq!(sel.ranges()[1].min(), 6);
    }

    #[test]
    fn merges_overlapping() {
        let sel = Selection::new(
            vec![
                SelectionRange { anchor: 0, head: 4 },
                SelectionRange { anchor: 2, head: 6 },
            ],
            0,
        );
        assert_eq!(sel.ranges().len(), 1);
        assert_eq!(sel.ranges()[0].min(), 0);
        assert_eq!(sel.ranges()[0].max(), 6);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]
        #[test]
        fn multi_range_mapping_stays_sorted_and_merged(
            starts in proptest::collection::vec(0usize..30, 1..5), at in 0usize..30, ins in "[a-z]{0,6}"
        ) {
            let ranges: Vec<SelectionRange> = starts.iter().map(|&s| SelectionRange { anchor: s, head: s + 1 }).collect();
            let sel = Selection::new(ranges, 0);
            let max_len = 40;
            let pos = at.min(max_len);
            let c = ChangeSet::replace(max_len, pos..pos, &ins).unwrap();
            let mapped = sel.map(&c);
            // After mapping, ranges remain sorted by start and non-overlapping (Selection::new invariant).
            let r = mapped.ranges();
            for w in r.windows(2) {
                prop_assert!(w[0].min() <= w[1].min(), "not sorted: {:?}", r);
                prop_assert!(w[0].max() <= w[1].min(), "overlap after map: {:?}", r);
            }
        }
    }
}
