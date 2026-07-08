//! Pure indentation analysis for indent guides. No gpui.
use lini_text::Snapshot;

/// Count the number of leading whitespace columns in a line string.
///
/// Returns `None` if the line is blank (only whitespace or a line break).
fn leading_width(line: &str, tab_width: usize) -> Option<usize> {
    let mut cols = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => cols += 1,
            '\t' => cols += tab_width - (cols % tab_width),
            '\n' | '\r' => return None, // blank line
            _ => return Some(cols),
        }
    }
    None // whitespace-only / empty => blank
}

/// Indent depth of `row` in guide columns (leading whitespace / `tab_width`).
///
/// A blank line inherits `max` of nearest non-blank neighbors above and below (VS Code behavior)
/// so guides bridge blanks without a gap.
pub fn indent_columns(snap: &Snapshot, row: usize, tab_width: usize) -> usize {
    let line: String = snap.line(row).chunks().collect();
    if let Some(w) = leading_width(&line, tab_width) {
        return w / tab_width;
    }
    // blank: scan up and down for the nearest non-blank neighbor.
    let up = (0..row).rev().find_map(|r| {
        let l: String = snap.line(r).chunks().collect();
        leading_width(&l, tab_width)
    });
    let down = (row + 1..snap.len_lines()).find_map(|r| {
        let l: String = snap.line(r).chunks().collect();
        leading_width(&l, tab_width)
    });
    up.unwrap_or(0).max(down.unwrap_or(0)) / tab_width
}

/// The active guide column for the caret row — the caret's indent block minus one tab stop.
///
/// Returns `None` when the caret row has zero indent (no active block to highlight).
pub fn active_indent_column(snap: &Snapshot, caret_row: usize, tab_width: usize) -> Option<usize> {
    let c = indent_columns(snap, caret_row, tab_width);
    c.checked_sub(1)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Buffer;

    #[test]
    fn indent_columns_counts_leading_ws() {
        let snap = Buffer::new("fn f() {\n    x\n        y\n}\n").snapshot();
        assert_eq!(indent_columns(&snap, 0, 4), 0);
        assert_eq!(indent_columns(&snap, 1, 4), 1); // 4 spaces / tab_width 4
        assert_eq!(indent_columns(&snap, 2, 4), 2); // 8 spaces
    }

    #[test]
    fn blank_line_bridges_neighbors() {
        let snap = Buffer::new("    a\n\n    b\n").snapshot();
        assert_eq!(
            indent_columns(&snap, 1, 4),
            1,
            "blank line inherits neighbor indent"
        );
    }
}
