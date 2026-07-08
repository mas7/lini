//! `HeightMap` — prefix-sum of per-view-row heights (Fenwick/BIT). Default `base` per row, so with
//! no overrides `y_for_view_row(r) == base * r`, bit-identical to the old `row_top`. Pure, no gpui.

/// Prefix-sum layout over view rows.
///
/// A Fenwick/BIT over per-row heights lets `y_for_view_row` and `view_row_at_y` run in O(log n),
/// while `set_row_height` updates a single row in O(log n). The identity case (all rows equal
/// `base`) is numerically equivalent to the old `vp.line_height * row` formula.
#[derive(Debug, Clone)]
pub struct HeightMap {
    base: f32,
    rows: usize,
    /// Actual height of each row (parallel to the BIT, kept for O(1) delta computation).
    heights: Vec<f32>,
    /// 1-indexed Fenwick tree of heights (index 0 unused).
    tree: Vec<f32>,
}

impl HeightMap {
    /// Build a `HeightMap` where every row has height `base`.
    pub fn uniform(rows: usize, base: f32) -> Self {
        let mut hm = Self {
            base,
            rows,
            heights: vec![base; rows],
            tree: vec![0.0; rows + 1],
        };
        for i in 0..rows {
            hm.add(i, base);
        }
        hm
    }

    /// Add `delta` to the BIT at 0-based index `i`. O(log n).
    fn add(&mut self, i: usize, delta: f32) {
        let mut idx = i + 1;
        while idx <= self.rows {
            self.tree[idx] += delta;
            idx += idx & idx.wrapping_neg();
        }
    }

    /// Prefix sum of heights[0..count]. O(log n).
    fn prefix(&self, count: usize) -> f32 {
        let mut idx = count;
        let mut s = 0.0f32;
        while idx > 0 {
            s += self.tree[idx];
            idx -= idx & idx.wrapping_neg();
        }
        s
    }

    /// Override the height of `view_row`. O(log n).
    pub fn set_row_height(&mut self, view_row: usize, height: f32) {
        if view_row >= self.rows {
            return;
        }
        let delta = height - self.heights[view_row];
        self.heights[view_row] = height;
        self.add(view_row, delta);
    }

    /// Top y (document space, logical px) of `view_row` — the prefix sum of the rows above it.
    ///
    /// With a uniform map this equals `base * view_row`. Scroll is applied separately by the caller.
    /// O(log n).
    pub fn y_for_view_row(&self, view_row: usize) -> f32 {
        self.prefix(view_row.min(self.rows))
    }

    /// `(row, fractional offset within the row)` at document-space pixel `y`. O(log n) binary search.
    pub fn view_row_at_y(&self, y: f32) -> (usize, f32) {
        if y <= 0.0 || self.rows == 0 {
            return (0, 0.0);
        }
        // Find the smallest row whose top > y, then step back one.
        let (mut lo, mut hi) = (0usize, self.rows);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.y_for_view_row(mid) <= y {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let row = lo.saturating_sub(1).min(self.rows - 1);
        (row, y - self.y_for_view_row(row))
    }

    /// Total document pixel height (sum of all row heights).
    pub fn total_height(&self) -> f32 {
        self.prefix(self.rows)
    }

    /// Base line height (used by `view_row_top` to convert line-unit scroll to pixels).
    pub fn base(&self) -> f32 {
        self.base
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn uniform_matches_row_times_base() {
        let hm = HeightMap::uniform(10, 20.0);
        assert_eq!(hm.y_for_view_row(0), 0.0);
        assert_eq!(hm.y_for_view_row(5), 100.0);
        assert_eq!(hm.total_height(), 200.0);
    }

    #[test]
    fn set_row_height_shifts_rows_below_by_delta() {
        let mut hm = HeightMap::uniform(4, 20.0);
        hm.set_row_height(1, 50.0); // +30 over base
        assert_eq!(hm.y_for_view_row(1), 20.0);
        assert_eq!(hm.y_for_view_row(2), 70.0); // was 40, +30
        assert_eq!(hm.total_height(), 80.0 + 30.0);
    }

    proptest! {
        #[test]
        fn row_at_y_inverts_y_for_row(rows in 1usize..200, base in 8.0f32..40.0, r in 0usize..200) {
            let hm = HeightMap::uniform(rows, base);
            let r = r.min(rows - 1);
            let y = hm.y_for_view_row(r);
            prop_assert_eq!(hm.view_row_at_y(y + 0.1).0, r);
        }
    }
}
