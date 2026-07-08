//! `ViewModel` — model `Point` ↔ `ViewPoint` (view row/col). A model line may span N view rows once
//! soft-wrap is on (WS-H); `identity` is 1:1 so the projection is a proven no-op refactor. Pure.

use lini_core::Point;
use lini_text::Snapshot;
use std::ops::Range;

/// A position in VIEW coordinates: `view_row` after wrapping, `col` = byte col within that row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewPoint {
    /// Zero-based view row (after soft-wrap; equals `model_row` in the identity map).
    pub view_row: usize,
    /// Byte column within the view row's segment.
    pub col: usize,
}

/// Byte break offsets (within a line's text) where that model row wraps. Empty ⇒ one view row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineWrap {
    /// Byte offsets (relative to line start) at which new view rows begin.
    pub breaks: Vec<usize>,
}

/// The model↔view coordinate converter.
///
/// In the identity configuration (wrap off) there is exactly one view row per model row and the
/// mapping is transparent. Soft-wrap fills this in Workstream H.
#[derive(Debug, Clone)]
pub struct ViewModel {
    /// Wrap breaks per model row (identity: all empty).
    wraps: Vec<LineWrap>,
    /// Prefix sum: `starts[i]` = first view row of model row `i`; `starts[len]` = total view rows.
    starts: Vec<usize>,
}

impl ViewModel {
    /// Build a 1-view-row-per-model-row mapping (wrap off).
    pub fn identity(line_count: usize) -> Self {
        let wraps = vec![LineWrap::default(); line_count];
        let starts = (0..=line_count).collect();
        Self { wraps, starts }
    }

    /// Rebuild `starts` from `wraps` after a `rewrap_line` call.
    fn rebuild_starts(&mut self) {
        self.starts.clear();
        let mut acc = 0usize;
        for w in &self.wraps {
            self.starts.push(acc);
            acc += w.breaks.len() + 1;
        }
        self.starts.push(acc);
    }

    /// Total number of view rows.
    pub fn view_row_count(&self) -> usize {
        *self.starts.last().unwrap_or(&0)
    }

    /// Resolve a view row to `(model_row, segment_index, byte_range_within_line)`.
    ///
    /// `byte_range` is the segment's byte span relative to the model line's start. Under the
    /// identity map this is always `0..line_len_bytes`.
    pub fn resolve_view_row(
        &self,
        snap: &Snapshot,
        view_row: usize,
    ) -> (usize, usize, Range<usize>) {
        // model_row = last index i where starts[i] <= view_row
        let model_row = self
            .starts
            .partition_point(|&s| s <= view_row)
            .saturating_sub(1);
        let seg = view_row - self.starts[model_row];
        let line_len = snap.line(model_row).len_bytes();
        let w = &self.wraps[model_row];
        let seg_start = if seg == 0 { 0 } else { w.breaks[seg - 1] };
        let seg_end = w.breaks.get(seg).copied().unwrap_or(line_len);
        (model_row, seg, seg_start..seg_end)
    }

    /// Model `Point` → `ViewPoint`.
    pub fn model_to_view(&self, _snap: &Snapshot, p: Point) -> ViewPoint {
        let base = self.starts.get(p.row).copied().unwrap_or(0);
        let w = self.wraps.get(p.row);
        let seg = w
            .map(|w| w.breaks.partition_point(|&b| b <= p.col))
            .unwrap_or(0);
        let seg_start = w
            .and_then(|w| seg.checked_sub(1).map(|i| w.breaks[i]))
            .unwrap_or(0);
        ViewPoint {
            view_row: base + seg,
            col: p.col - seg_start,
        }
    }

    /// `ViewPoint` → model `Point`.
    pub fn view_to_model(&self, snap: &Snapshot, v: ViewPoint) -> Point {
        let (model_row, _seg, range) = self.resolve_view_row(snap, v.view_row);
        Point {
            row: model_row,
            col: range.start + v.col,
        }
    }

    /// Replace one model row's break offsets (stage H); rebuilds the prefix sum.
    pub fn rewrap_line(&mut self, model_row: usize, breaks: Vec<usize>) {
        if let Some(w) = self.wraps.get_mut(model_row) {
            w.breaks = breaks;
            self.rebuild_starts();
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_core::Point;
    use lini_text::Buffer;
    use proptest::prelude::*;

    #[test]
    fn identity_is_one_view_row_per_model_row() {
        let snap = Buffer::new("aa\nbb\ncc").snapshot();
        let vm = ViewModel::identity(snap.len_lines());
        assert_eq!(vm.view_row_count(), snap.len_lines());
        let vp = vm.model_to_view(&snap, Point { row: 2, col: 1 });
        assert_eq!(
            vp,
            ViewPoint {
                view_row: 2,
                col: 1
            }
        );
        assert_eq!(vm.view_to_model(&snap, vp), Point { row: 2, col: 1 });
    }

    proptest! {
        #[test]
        fn identity_view_to_model_inverts(doc in "[a-c\n]{0,40}", r in 0usize..40, c in 0usize..4) {
            let snap = Buffer::new(&doc).snapshot();
            let vm = ViewModel::identity(snap.len_lines());
            let row = r.min(snap.len_lines().saturating_sub(1));
            let p = Point { row, col: c };
            let back = vm.view_to_model(&snap, vm.model_to_view(&snap, p));
            prop_assert_eq!(back.row, row);
        }
    }

    #[test]
    fn wrapped_line_spans_multiple_view_rows() {
        let snap = Buffer::new("abcdefghij\nk\n").snapshot(); // row 0 = 10 chars
        let mut vm = ViewModel::identity(snap.len_lines());
        vm.rewrap_line(0, vec![4, 8]); // breaks at byte 4 and 8 => 3 view rows for model row 0
        assert_eq!(
            vm.view_row_count(),
            3 /*row0 segs*/ + 1 /*row1*/ + 1 /*trailing empty line*/
        );
        // model (row 0, col 6) is in segment 1 (bytes 4..8), col within row = 2.
        let vp = vm.model_to_view(&snap, Point { row: 0, col: 6 });
        assert_eq!(
            vp,
            ViewPoint {
                view_row: 1,
                col: 2
            }
        );
        assert_eq!(vm.view_to_model(&snap, vp), Point { row: 0, col: 6 });
    }

    proptest! {
        #[test]
        fn wrapped_round_trip(cols in proptest::collection::vec(1usize..9, 0..3)) {
            let snap = Buffer::new("abcdefghij\n").snapshot();
            let mut vm = ViewModel::identity(snap.len_lines());
            let mut brks: Vec<usize> = cols.into_iter().scan(0, |a, d| { *a += d; Some(*a) })
                .filter(|&b| b < 10).collect();
            brks.dedup();
            vm.rewrap_line(0, brks);
            for col in 0..=10usize {
                let vp = vm.model_to_view(&snap, Point { row: 0, col });
                prop_assert_eq!(vm.view_to_model(&snap, vp), Point { row: 0, col });
            }
        }
    }
}
