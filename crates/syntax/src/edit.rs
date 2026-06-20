//! Minting `tree_sitter::InputEdit`s from a `text::ChangeSet`, at the single conversion site (spec
//! §5). Byte AND row/col both come from the same change applied to the text, so they cannot drift.

use lini_text::{ChangeSet, Snapshot};

/// Convert a `ChangeSet` (applied to `before`, yielding `after`) into the `tree_sitter::InputEdit`s
/// tree-sitter needs to interpolate the old tree before reparsing. The `Point` offsets are taken
/// from each snapshot's `byte_to_point` so they describe the SAME edit as the byte offsets — a
/// mismatch would silently corrupt the tree.
///
/// Phase-3 edits are single contiguous replacements (one `Transaction`), so this returns a 1-element
/// vec for a non-empty change and an empty vec for a no-op. The `Vec` return shape accommodates a
/// future multi-section change without an API break.
pub fn input_edit_from_change(
    change: &ChangeSet,
    before: &Snapshot,
    after: &Snapshot,
) -> Vec<tree_sitter::InputEdit> {
    let (start, old_end, new_end) = change.edited_byte_range();
    if start == old_end && old_end == new_end {
        return Vec::new(); // a no-op change (no bytes inserted or removed)
    }
    let to_ts_point = |snap: &Snapshot, byte: usize| {
        let p = snap.byte_to_point(byte);
        tree_sitter::Point {
            row: p.row,
            column: p.col,
        }
    };
    vec![tree_sitter::InputEdit {
        start_byte: start,
        old_end_byte: old_end,
        new_end_byte: new_end,
        start_position: to_ts_point(before, start),
        old_end_position: to_ts_point(before, old_end),
        new_end_position: to_ts_point(after, new_end),
    }]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::{Buffer, Origin, Transaction};

    /// Apply `range`-replace `text` to `before` and return (before_snap, after_snap, change).
    fn edit(
        src: &str,
        range: std::ops::Range<usize>,
        text: &str,
    ) -> (
        lini_text::Snapshot,
        lini_text::Snapshot,
        lini_text::ChangeSet,
    ) {
        let mut b = Buffer::new(src);
        let before = b.snapshot();
        let tx = Transaction::edit(b.len_bytes(), range, text, Origin::Type).unwrap();
        let change = b.apply(tx).unwrap();
        (before, b.snapshot(), change)
    }

    #[test]
    fn insert_yields_matching_input_edit() {
        let (before, after, change) = edit("foo\nbar", 4..4, "X"); // insert at row1 col0
        let edits = input_edit_from_change(&change, &before, &after);
        assert_eq!(edits.len(), 1);
        let e = &edits[0];
        assert_eq!(e.start_byte, 4);
        assert_eq!(e.old_end_byte, 4);
        assert_eq!(e.new_end_byte, 5);
        assert_eq!(e.start_position, tree_sitter::Point { row: 1, column: 0 });
        assert_eq!(e.new_end_position, tree_sitter::Point { row: 1, column: 1 });
    }

    proptest::proptest! {
        #[test]
        fn input_edit_byte_offsets_bracket_the_change(
            src in "[a-z\n]{0,40}", text in "[a-z\n]{0,5}", at in 0usize..40
        ) {
            let len = src.len();
            let at = at.min(len);
            // snap to a char boundary (ascii here, so always a boundary; kept for clarity).
            let (before, after, change) = edit(&src, at..at, &text);
            let edits = input_edit_from_change(&change, &before, &after);
            // For a pure insert: exactly one edit, start==old_end==at, new_end==at+text.len().
            if !text.is_empty() {
                proptest::prop_assert_eq!(edits.len(), 1);
                let e = &edits[0];
                proptest::prop_assert_eq!(e.start_byte, at);
                proptest::prop_assert_eq!(e.old_end_byte, at);
                proptest::prop_assert_eq!(e.new_end_byte, at + text.len());
                // points agree with the snapshots' byte_to_point.
                let sp = before.byte_to_point(e.start_byte);
                proptest::prop_assert_eq!(e.start_position.row, sp.row);
                proptest::prop_assert_eq!(e.start_position.column, sp.col);
            }
        }
    }
}
