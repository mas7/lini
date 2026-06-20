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

    fn map(&self, c: &ChangeSet) -> Self {
        // Left bias: an edit exactly at an endpoint keeps the endpoint before inserted text.
        Self {
            anchor: c.map_pos(self.anchor, Bias::Left),
            head: c.map_pos(self.head, Bias::Left),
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
    /// # Panics
    ///
    /// Panics if `ranges` is empty — a selection must have at least one range.
    pub fn new(mut ranges: Vec<SelectionRange>, primary: usize) -> Self {
        assert!(
            !ranges.is_empty(),
            "a selection must have at least one range"
        );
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
}
