//! Pure line/word/case/comment/indent transforms. Each returns a `Transaction` built through
//! `ChangeSet::replace` over a single contiguous byte span (the single `Buffer::apply` chokepoint).
use crate::{Buffer, Origin, Selection, SelectionRange, TextError, Transaction};

/// The byte span `[start, end)` covering every line the selection touches, plus the row indices.
fn line_block(buf: &Buffer, sel: &Selection) -> (usize, usize, usize, usize) {
    let r = sel.primary();
    let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    let first = buf.byte_to_point(lo).row;
    let last = buf.byte_to_point(hi).row;
    let start = buf.point_to_byte(lini_core::Point { row: first, col: 0 });
    let end = if last + 1 < buf.len_lines() {
        buf.point_to_byte(lini_core::Point {
            row: last + 1,
            col: 0,
        })
    } else {
        buf.len_bytes()
    };
    (start, end, first, last)
}

/// Indent every line the selection touches by one unit.
pub fn indent_lines(
    buf: &Buffer,
    sel: &Selection,
    use_spaces: bool,
    tab_width: usize,
) -> Result<Transaction, TextError> {
    let (start, end, _f, _l) = line_block(buf, sel);
    let block: String = buf.byte_slice(start..end).chunks().collect();
    let unit = if use_spaces {
        " ".repeat(tab_width)
    } else {
        "\t".to_string()
    };
    let mut out = String::with_capacity(block.len());
    for (i, line) in block.split_inclusive('\n').enumerate() {
        if i > 0 || !line.is_empty() {
            out.push_str(&unit);
        }
        out.push_str(line);
    }
    let mut tx = Transaction::edit(buf.len_bytes(), start..end, &out, Origin::Command)?;
    tx.selection = Some(Selection::new(
        vec![SelectionRange {
            anchor: start,
            head: start + out.len(),
        }],
        0,
    ));
    Ok(tx)
}

/// Remove up to one unit of leading whitespace from every touched line.
pub fn outdent_lines(
    buf: &Buffer,
    sel: &Selection,
    tab_width: usize,
) -> Result<Transaction, TextError> {
    let (start, end, _f, _l) = line_block(buf, sel);
    let block: String = buf.byte_slice(start..end).chunks().collect();
    let mut out = String::with_capacity(block.len());
    for line in block.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix('\t') {
            out.push_str(rest);
            continue;
        }
        let spaces = line
            .chars()
            .take_while(|c| *c == ' ')
            .count()
            .min(tab_width);
        out.push_str(&line[spaces..]);
    }
    let mut tx = Transaction::edit(buf.len_bytes(), start..end, &out, Origin::Command)?;
    tx.selection = Some(Selection::new(
        vec![SelectionRange {
            anchor: start,
            head: start + out.len(),
        }],
        0,
    ));
    Ok(tx)
}

/// Insert a Tab at the caret (or indent the block when a selection spans lines).
pub fn tab_insert(
    buf: &Buffer,
    sel: &Selection,
    use_spaces: bool,
    tab_width: usize,
) -> Result<Transaction, TextError> {
    let r = sel.primary();
    if r.anchor != r.head {
        return indent_lines(buf, sel, use_spaces, tab_width);
    }
    let unit = if use_spaces {
        let col = r.head - buf.line_start(r.head);
        " ".repeat(tab_width - (col % tab_width))
    } else {
        "\t".to_string()
    };
    Transaction::edit(buf.len_bytes(), r.head..r.head, &unit, Origin::Type)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    #[test]
    fn indent_adds_one_unit_per_line() {
        let mut b = Buffer::new("a\nb");
        let sel = Selection::new(vec![SelectionRange { anchor: 0, head: 3 }], 0);
        let tx = indent_lines(&b, &sel, true, 2).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "  a\n  b");
    }

    #[test]
    fn indent_uses_hard_tab_when_not_spaces() {
        let mut b = Buffer::new("a\nb");
        let sel = Selection::new(vec![SelectionRange { anchor: 0, head: 3 }], 0);
        let tx = indent_lines(&b, &sel, false, 4).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "\ta\n\tb");
    }

    #[test]
    fn outdent_removes_one_unit() {
        let mut b = Buffer::new("    a\n\tb");
        let sel = Selection::new(
            vec![SelectionRange {
                anchor: 0,
                head: b.len_bytes(),
            }],
            0,
        );
        let tx = outdent_lines(&b, &sel, 4).unwrap();
        b.apply(tx).unwrap();
        // Four leading spaces on line 1 drop to zero; the single hard tab on line 2 is removed.
        assert_eq!(b.text(), "a\nb");
    }

    #[test]
    fn outdent_removes_at_most_tab_width_spaces() {
        let mut b = Buffer::new("      x"); // six leading spaces, tab_width 4
        let sel = Selection::new(vec![SelectionRange { anchor: 0, head: 0 }], 0);
        let tx = outdent_lines(&b, &sel, 4).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "  x");
    }

    #[test]
    fn tab_insert_aligns_to_stop() {
        // Caret at column 1 with tab_width 4 → pads to the next 4-column stop (3 spaces).
        let mut b = Buffer::new("x");
        let sel = Selection::new(vec![SelectionRange { anchor: 1, head: 1 }], 0);
        let tx = tab_insert(&b, &sel, true, 4).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "x   ");
    }

    #[test]
    fn tab_insert_at_line_start_is_full_width() {
        let mut b = Buffer::new("x");
        let sel = Selection::new(vec![SelectionRange { anchor: 0, head: 0 }], 0);
        let tx = tab_insert(&b, &sel, true, 4).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "    x");
    }

    #[test]
    fn tab_insert_hard_tab_when_not_spaces() {
        let mut b = Buffer::new("x");
        let sel = Selection::new(vec![SelectionRange { anchor: 1, head: 1 }], 0);
        let tx = tab_insert(&b, &sel, false, 4).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "x\t");
    }

    #[test]
    fn tab_insert_with_range_indents_block() {
        let mut b = Buffer::new("a\nb");
        let sel = Selection::new(vec![SelectionRange { anchor: 0, head: 3 }], 0);
        let tx = tab_insert(&b, &sel, true, 2).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "  a\n  b");
    }

    proptest::proptest! {
        /// Oracle: indenting every line by one soft-tab unit prepends exactly `tab_width`
        /// spaces to each line, and outdenting is its inverse (round-trips to the original).
        #[test]
        fn indent_then_outdent_round_trips(
            // Non-empty lines only: a blank interior line is a separate edge (indent still
            // pads it), so the simple "every line gains a unit" oracle needs non-empty rows.
            lines in proptest::collection::vec("[ a-z]{1,6}", 1..6),
            tab_width in 1usize..6,
        ) {
            let original = lines.join("\n");
            let mut b = Buffer::new(&original);
            let whole = Selection::new(
                vec![SelectionRange { anchor: 0, head: b.len_bytes() }],
                0,
            );
            let tx = indent_lines(&b, &whole, true, tab_width).unwrap();
            b.apply(tx).unwrap();

            // Oracle: each source line gains exactly `tab_width` leading spaces.
            let unit = " ".repeat(tab_width);
            let expected_indented: Vec<String> =
                lines.iter().map(|l| format!("{unit}{l}")).collect();
            proptest::prop_assert_eq!(b.text(), expected_indented.join("\n"));

            let whole2 = Selection::new(
                vec![SelectionRange { anchor: 0, head: b.len_bytes() }],
                0,
            );
            let tx = outdent_lines(&b, &whole2, tab_width).unwrap();
            b.apply(tx).unwrap();
            proptest::prop_assert_eq!(b.text(), original);
        }
    }
}
