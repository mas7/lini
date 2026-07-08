//! Pure greedy soft-wrap break finder. Widths are measured in the element and passed in. No gpui.

/// Byte offsets where the line must break so each segment's width ≤ `wrap_width`.
///
/// `boundary_x` is a slice of `(byte_offset, cumulative_x)` pairs at each grapheme boundary,
/// in ascending byte-offset order. The function never breaks mid-grapheme; a single grapheme
/// wider than `wrap_width` occupies its own (over-wide) segment.
///
/// Returns an empty `Vec` when `wrap_width <= 0` or when fewer than two boundaries are supplied
/// (a single boundary → nothing to break). Each returned break `b` satisfies
/// `breaks[i-1] < b <= boundary_x.last().byte` and the sequence is strictly ascending.
pub fn wrap_breaks(boundary_x: &[(usize, f32)], wrap_width: f32) -> Vec<usize> {
    if wrap_width <= 0.0 || boundary_x.len() < 2 {
        return Vec::new();
    }
    let mut breaks = Vec::new();
    let mut seg_origin_x = 0.0_f32;
    let mut last_fit: Option<usize> = None; // last boundary byte that fits in the current segment

    for &(byte, x) in boundary_x {
        if x - seg_origin_x <= wrap_width {
            last_fit = Some(byte);
        } else {
            // Overflow: break at last_fit, or force-break here if a single grapheme overflows.
            let brk = match last_fit {
                Some(b) if b > *breaks.last().unwrap_or(&0) => b,
                _ => byte,
            };
            breaks.push(brk);
            // Advance the segment origin to the x of the break boundary.
            seg_origin_x = boundary_x
                .iter()
                .find(|(b, _)| *b == brk)
                .map(|(_, ox)| *ox)
                .unwrap_or(x);
            // The current boundary may now fit in the new segment.
            if x - seg_origin_x <= wrap_width {
                last_fit = Some(byte);
            } else {
                last_fit = None;
            }
        }
    }
    breaks
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn breaks_where_width_exceeded() {
        // 6 grapheme boundaries at x=0,10,20,30,40,50; wrap_width 25 => break after the boundary <=25.
        let bx = vec![
            (0, 0.0),
            (1, 10.0),
            (2, 20.0),
            (3, 30.0),
            (4, 40.0),
            (5, 50.0),
        ];
        let breaks = wrap_breaks(&bx, 25.0);
        assert_eq!(breaks, vec![2, 4]); // segment [0,2) fits (x<=25), then [2,4), then [4,..)
    }

    proptest! {
        #[test]
        fn breaks_are_monotonic_and_in_range(n in 1usize..40, w in 5.0f32..100.0) {
            let bx: Vec<(usize, f32)> = (0..=n).map(|i| (i, i as f32 * 7.0)).collect();
            let breaks = wrap_breaks(&bx, w);
            let mut prev = 0;
            for &b in &breaks { prop_assert!(b > prev && b <= n); prev = b; }
        }
    }
}
