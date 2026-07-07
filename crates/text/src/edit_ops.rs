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

/// Direction for line-wise operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineDir {
    /// Toward the top of the document.
    Up,
    /// Toward the bottom of the document.
    Down,
}

/// Concatenated as `first ++ second`, guarantee `first` carries a trailing `\n` so the two stay on
/// separate lines, moving the sole document terminator to whichever fragment becomes non-final. When
/// `first` is already terminated the fragments are returned unchanged; otherwise `first` (which had
/// been the document's unterminated final line) gains a `\n` and `second`'s trailing `\n` is dropped
/// (it now becomes the document's final line), preserving the total terminator count.
fn normalize_swap(first: &str, second: &str) -> (String, String) {
    if first.ends_with('\n') {
        (first.to_string(), second.to_string())
    } else {
        let moved = second.strip_suffix('\n').unwrap_or(second).to_string();
        (format!("{first}\n"), moved)
    }
}

/// Offset the primary selection range by a signed byte `delta`, clamped at 0. Collapses to a single
/// primary caret/range (line ops act on `primary()` today).
fn shift_selection(sel: &Selection, delta: isize) -> Selection {
    let r = sel.primary();
    let shift = |x: usize| -> usize { (x as isize + delta).max(0) as usize };
    Selection::new(
        vec![SelectionRange {
            anchor: shift(r.anchor),
            head: shift(r.head),
        }],
        0,
    )
}

/// Swap the selection's line block with the neighboring row in `dir`. No-op (an identity
/// transaction) at the boundary: the first line cannot move up, the last cannot move down.
pub fn move_lines(buf: &Buffer, sel: &Selection, dir: LineDir) -> Result<Transaction, TextError> {
    let (start, end, first, last) = line_block(buf, sel);
    let n = buf.len_lines();
    match dir {
        LineDir::Up if first == 0 => {
            Transaction::edit(buf.len_bytes(), start..start, "", Origin::Command)
        }
        LineDir::Down if last + 1 >= n => {
            Transaction::edit(buf.len_bytes(), start..start, "", Origin::Command)
        }
        LineDir::Up => {
            let prev_start = buf.point_to_byte(lini_core::Point {
                row: first - 1,
                col: 0,
            });
            let block: String = buf.byte_slice(start..end).chunks().collect();
            let prev: String = buf.byte_slice(prev_start..start).chunks().collect();
            let (b_body, moved) = normalize_swap(&block, &prev);
            let mut tx = Transaction::edit(
                buf.len_bytes(),
                prev_start..end,
                &format!("{b_body}{moved}"),
                Origin::Command,
            )?;
            let shift = start - prev_start;
            tx.selection = Some(shift_selection(sel, -(shift as isize)));
            Ok(tx)
        }
        LineDir::Down => {
            let next_end = if last + 2 < n {
                buf.point_to_byte(lini_core::Point {
                    row: last + 2,
                    col: 0,
                })
            } else {
                buf.len_bytes()
            };
            let block: String = buf.byte_slice(start..end).chunks().collect();
            let next: String = buf.byte_slice(end..next_end).chunks().collect();
            let (n_body, moved) = normalize_swap(&next, &block);
            let mut tx = Transaction::edit(
                buf.len_bytes(),
                start..next_end,
                &format!("{n_body}{moved}"),
                Origin::Command,
            )?;
            let shift = next.len();
            tx.selection = Some(shift_selection(sel, shift as isize));
            Ok(tx)
        }
    }
}

/// Duplicate the selection's line block above or below itself. The inserted copy is byte-identical
/// to the source block; when the block is the document's unterminated final line a `\n` is
/// synthesized between the two copies so they stay on separate rows (no data-losing concatenation).
/// For [`LineDir::Down`] the caret rides down onto the lower (original) instance; for
/// [`LineDir::Up`] it stays on the upper instance.
pub fn duplicate_lines(
    buf: &Buffer,
    sel: &Selection,
    dir: LineDir,
) -> Result<Transaction, TextError> {
    let (start, end, _f, last) = line_block(buf, sel);
    let mut block: String = buf.byte_slice(start..end).chunks().collect();
    let final_line = last + 1 >= buf.len_lines();
    if final_line && !block.ends_with('\n') {
        block.push('\n'); // synthesize a break between copies
    }
    let caret_shift = match dir {
        LineDir::Up => 0isize,
        LineDir::Down => block.len() as isize,
    };
    let mut tx = Transaction::edit(buf.len_bytes(), start..start, &block, Origin::Command)?;
    tx.selection = Some(shift_selection(sel, caret_shift));
    Ok(tx)
}

/// Copy the selection's line block above or below itself and land the caret on the **new copy** in
/// `dir` (VS Code "Copy Line Up/Down"). The text edit mirrors [`duplicate_lines`] — the copy is
/// inserted above the block, and for the document's unterminated final line a `\n` is synthesized
/// between the two copies so they never concatenate (no data loss) — but the caret is placed
/// explicitly: for [`LineDir::Up`] it stays on the upper copy (byte offsets unchanged), for
/// [`LineDir::Down`] it rides down onto the lower copy (shifted past the inserted block).
pub fn copy_line(buf: &Buffer, sel: &Selection, dir: LineDir) -> Result<Transaction, TextError> {
    let (start, end, _f, last) = line_block(buf, sel);
    let mut block: String = buf.byte_slice(start..end).chunks().collect();
    if last + 1 >= buf.len_lines() && !block.ends_with('\n') {
        block.push('\n'); // synthesize a break so the copies stay on separate rows
    }
    let caret_shift = match dir {
        LineDir::Up => 0isize, // caret on the upper (newly inserted) copy
        LineDir::Down => block.len() as isize, // caret rides onto the lower copy
    };
    let mut tx = Transaction::edit(buf.len_bytes(), start..start, &block, Origin::Command)?;
    tx.selection = Some(shift_selection(sel, caret_shift));
    Ok(tx)
}

/// Delete the selection's line block. When the block is the document's unterminated final line the
/// preceding `\n` is consumed too, so no dangling blank line is left behind (the terminator that
/// separated the block from the line above goes with it). Deleting the sole line clears the buffer
/// to empty. The caret collapses to the block's start, clamped to the shortened buffer.
pub fn delete_lines(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let (start, end, _first, last) = line_block(buf, sel);
    let block: String = buf.byte_slice(start..end).chunks().collect();
    let final_block = last + 1 >= buf.len_lines();
    // For the unterminated final block, also swallow the preceding break (if any) so the line
    // above does not gain a trailing newline it never had.
    let del_start = if final_block && !block.ends_with('\n') && start > 0 {
        start - 1
    } else {
        start
    };
    let new_len = buf.len_bytes() - (end - del_start);
    let mut tx = Transaction::edit(buf.len_bytes(), del_start..end, "", Origin::Command)?;
    tx.selection = Some(Selection::cursor(start.min(new_len)));
    Ok(tx)
}

/// Join the selection's lines: each interior line terminator over the block is replaced by a single
/// space, trimming the trailing whitespace of the line above and the leading whitespace of the line
/// below (so `"foo\n   bar"` becomes `"foo bar"`). A bare caret (collapsed selection), or a selection
/// that stays within one line, joins the current line with the one **below** it. On the last line —
/// with no line below to join to — the result is an identity (no-op) transaction.
///
/// The terminator that separates the joined block from the rest of the document is preserved (a
/// `\r` before it survives, keeping CRLF documents intact); the first line's leading indentation and
/// the last line's trailing content are left untouched, since only whitespace adjacent to a
/// collapsed interior terminator is trimmed. The caret collapses to the first join boundary.
pub fn join_lines(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let (start, _end, first, last) = line_block(buf, sel);
    let n = buf.len_lines();
    // A single-row block (bare caret or a within-one-line selection) joins with the NEXT line.
    let last_join = if first == last { first + 1 } else { last };
    if last_join >= n {
        // No line below to join to — identity transaction, caret unchanged.
        return Transaction::edit(buf.len_bytes(), start..start, "", Origin::Command);
    }
    let block_end = if last_join + 1 < n {
        buf.point_to_byte(lini_core::Point {
            row: last_join + 1,
            col: 0,
        })
    } else {
        buf.len_bytes()
    };
    let block: String = buf.byte_slice(start..block_end).chunks().collect();
    // A trailing terminator separates the joined block from the rest of the doc — preserve it.
    let trailing_nl = block.ends_with('\n');
    let content = if trailing_nl {
        &block[..block.len() - 1]
    } else {
        &block[..]
    };
    let segs: Vec<&str> = content.split('\n').collect();
    let count = segs.len();
    let mut out = String::with_capacity(content.len());
    let mut caret = start;
    for (i, seg) in segs.iter().enumerate() {
        // Trim leading ws for a right-of-terminator segment, trailing ws for a left-of-terminator one.
        let mut s: &str = seg;
        if i > 0 {
            s = s.trim_start();
        }
        if i + 1 < count {
            s = s.trim_end();
        }
        if i > 0 {
            out.push(' ');
        } else {
            caret = start + s.len(); // caret lands at the first join boundary
        }
        out.push_str(s);
    }
    if trailing_nl {
        out.push('\n');
    }
    let mut tx = Transaction::edit(buf.len_bytes(), start..block_end, &out, Origin::Command)?;
    tx.selection = Some(Selection::cursor(caret));
    Ok(tx)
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

/// A newline that continues the current line's leading whitespace, adding one unit after an
/// opener (`{`/`(`/`[`, or a trailing `:` when `colon_blocks`).
pub fn newline_with_indent(
    buf: &Buffer,
    sel: &Selection,
    use_spaces: bool,
    tab_width: usize,
    colon_blocks: bool,
) -> Result<Transaction, TextError> {
    let r = sel.primary();
    let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    let ls = buf.line_start(lo);
    let line_to_caret: String = buf.byte_slice(ls..lo).chunks().collect();
    let indent: String = line_to_caret
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let unit = if use_spaces {
        " ".repeat(tab_width)
    } else {
        "\t".to_string()
    };
    let before = line_to_caret.trim_end();
    let opener = matches!(before.chars().last(), Some('{') | Some('(') | Some('['))
        || (colon_blocks && before.ends_with(':'));
    let insert = if opener {
        format!("\n{indent}{unit}")
    } else {
        format!("\n{indent}")
    };
    let mut tx = Transaction::edit(buf.len_bytes(), lo..hi, &insert, Origin::Type)?;
    let caret = lo + insert.len();
    tx.selection = Some(Selection::new(
        vec![SelectionRange {
            anchor: caret,
            head: caret,
        }],
        0,
    ));
    Ok(tx)
}

/// Sort the selection's lines lexicographically (ascending or descending).
///
/// The block covering every touched line is split on `\n`; the final row's missing terminator is
/// handled by tracking whether the block ended in `\n` and re-appending it after the join, so a
/// document with no trailing newline stays unterminated. The primary selection is re-anchored over
/// the rewritten block.
pub fn sort_lines(
    buf: &Buffer,
    sel: &Selection,
    ascending: bool,
) -> Result<Transaction, TextError> {
    let (start, end, _f, _l) = line_block(buf, sel);
    let block: String = buf.byte_slice(start..end).chunks().collect();
    let trailing_nl = block.ends_with('\n');
    let mut rows: Vec<&str> = block.split('\n').collect();
    if trailing_nl {
        rows.pop(); // drop the empty tail from the final '\n'
    }
    rows.sort_unstable();
    if !ascending {
        rows.reverse();
    }
    let mut out = rows.join("\n");
    if trailing_nl {
        out.push('\n');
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

/// Reverse the order of the selection's lines. Uses the same split/rejoin convention as
/// [`sort_lines`]: the block's trailing-terminator state is preserved so an unterminated final line
/// stays unterminated. The primary selection is re-anchored over the rewritten block.
pub fn reverse_lines(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let (start, end, _f, _l) = line_block(buf, sel);
    let block: String = buf.byte_slice(start..end).chunks().collect();
    let trailing_nl = block.ends_with('\n');
    let mut rows: Vec<&str> = block.split('\n').collect();
    if trailing_nl {
        rows.pop();
    }
    rows.reverse();
    let mut out = rows.join("\n");
    if trailing_nl {
        out.push('\n');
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

/// Remove duplicate lines from the selection's block, keeping the **first** occurrence of each
/// distinct line in its original position (global first-wins). Uses the same split/rejoin
/// convention as [`sort_lines`], so the block's trailing-terminator state is preserved. The primary
/// selection is re-anchored over the rewritten block.
pub fn dedup_lines(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let (start, end, _f, _l) = line_block(buf, sel);
    let block: String = buf.byte_slice(start..end).chunks().collect();
    let trailing_nl = block.ends_with('\n');
    let mut rows: Vec<&str> = block.split('\n').collect();
    if trailing_nl {
        rows.pop();
    }
    let mut seen = std::collections::HashSet::new();
    rows.retain(|row| seen.insert(*row));
    let mut out = rows.join("\n");
    if trailing_nl {
        out.push('\n');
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

/// Strip trailing spaces and tabs from every line in the whole document (before each line's
/// terminator; a `\r` in a CRLF terminator is preserved). Returns an identity (no-op) transaction
/// when the document is already clean, so [`crate::Transaction::changes`]`.is_identity()` lets the
/// caller skip the edit (no version bump, no phantom undo step). The caret collapses to its current
/// head, clamped to the shortened document.
pub fn trim_trailing_whitespace(buf: &Buffer) -> Result<Transaction, TextError> {
    let text = buf.text();
    let mut out = String::with_capacity(text.len());
    for seg in text.split_inclusive('\n') {
        // Split each segment into its content body and its terminator (`\n`, `\r\n`, or none for
        // an unterminated final line), so only the body's trailing ' '/'\t' are removed.
        let (body, term): (&str, &str) = match seg.strip_suffix('\n') {
            Some(b) => match b.strip_suffix('\r') {
                Some(b2) => (b2, "\r\n"),
                None => (b, "\n"),
            },
            None => (seg, ""),
        };
        out.push_str(body.trim_end_matches([' ', '\t']));
        out.push_str(term);
    }
    if out == text {
        // Already clean — an empty edit is an identity transaction the caller skips.
        return Transaction::edit(buf.len_bytes(), 0..0, "", Origin::Command);
    }
    let new_len = out.len();
    let mut tx = Transaction::edit(buf.len_bytes(), 0..buf.len_bytes(), &out, Origin::Command)?;
    let head = buf.selection().primary().head.min(new_len);
    tx.selection = Some(Selection::cursor(head));
    Ok(tx)
}

/// Append a single `\n` at the end of the document iff it is non-empty and does not already end in
/// a newline. An empty document, or one already newline-terminated, yields an identity (no-op)
/// transaction the caller skips. Appending at the end does not shift any existing byte offset, so
/// the selection is left unchanged.
pub fn insert_final_newline(buf: &Buffer) -> Result<Transaction, TextError> {
    let len = buf.len_bytes();
    if len == 0 || buf.text().ends_with('\n') {
        return Transaction::edit(len, 0..0, "", Origin::Command);
    }
    Transaction::edit(len, len..len, "\n", Origin::Command)
}

/// The kind of case transformation to apply to a span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseKind {
    /// Upper-case every character (`fooBar` → `FOOBAR`).
    Upper,
    /// Lower-case every character (`FooBar` → `foobar`).
    Lower,
    /// Title-case each word: upper the first letter, lower the rest (`foo bar` → `Foo Bar`).
    Title,
    /// snake_case: separate humps with `_` and lower-case (`fooBar` → `foo_bar`).
    Snake,
    /// camelCase: drop separators and upper-case the following letter (`foo_bar` → `fooBar`).
    Camel,
}

/// The target span for a case transform: the selection when it is non-empty, else the word under
/// the caret (delimited by the word-boundary classifier).
fn case_span(buf: &Buffer, sel: &Selection) -> (usize, usize) {
    let r = sel.primary();
    let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    if lo != hi {
        return (lo, hi);
    }
    (
        buf.prev_word_boundary(buf.next_word_boundary(lo)),
        buf.next_word_boundary(buf.prev_word_boundary(lo)),
    )
}

/// Title-case a string: the first alphanumeric of each word is upper-cased, the rest lower-cased;
/// non-alphanumeric characters pass through unchanged and start a new word.
fn title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut at_word_start = true;
    for c in s.chars() {
        if c.is_alphanumeric() {
            if at_word_start {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            at_word_start = false;
        } else {
            out.push(c);
            at_word_start = true;
        }
    }
    out
}

/// Convert an identifier to `snake_case`: insert `_` before each upper-case hump (unless one is
/// already there) and lower-case it; collapse `-`/space separators to a single `_`; other
/// characters (including existing `_`) pass through.
fn to_snake(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for c in s.chars() {
        if c.is_uppercase() {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else if c == '-' || c == ' ' {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Convert an identifier to `camelCase`: drop `_`/`-`/space separators and upper-case the character
/// that follows each; the first character's case is preserved.
fn to_camel(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut upper_next = false;
    for c in s.chars() {
        if c == '_' || c == '-' || c == ' ' {
            upper_next = true;
        } else if upper_next {
            out.extend(c.to_uppercase());
            upper_next = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// Transform the case of the selection (or the word under the caret) per `kind`. The rewritten span
/// becomes the new primary selection.
pub fn transform_case(
    buf: &Buffer,
    sel: &Selection,
    kind: CaseKind,
) -> Result<Transaction, TextError> {
    let (lo, hi) = case_span(buf, sel);
    let src: String = buf.byte_slice(lo..hi).chunks().collect();
    let out = match kind {
        CaseKind::Upper => src.to_uppercase(),
        CaseKind::Lower => src.to_lowercase(),
        CaseKind::Title => title_case(&src),
        CaseKind::Snake => to_snake(&src),
        CaseKind::Camel => to_camel(&src),
    };
    let mut tx = Transaction::edit(buf.len_bytes(), lo..hi, &out, Origin::Command)?;
    tx.selection = Some(Selection::new(
        vec![SelectionRange {
            anchor: lo,
            head: lo + out.len(),
        }],
        0,
    ));
    Ok(tx)
}

/// Transpose the two graphemes on either side of the caret (`ab|` with the caret between them
/// becomes `ba` with the caret after both). A no-op (identity transaction) at the document start or
/// end, where there is no grapheme on one side to swap. Grapheme-aware, so multibyte clusters swap
/// whole. The caret lands just past the swapped pair.
pub fn transpose(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let hi = sel.primary().head;
    let len = buf.len_bytes();
    if hi == 0 || hi >= len {
        return Transaction::edit(len, 0..0, "", Origin::Command);
    }
    let lo = buf.prev_grapheme_boundary(hi);
    let nx = buf.next_grapheme_boundary(hi);
    let before: String = buf.byte_slice(lo..hi).chunks().collect();
    let after: String = buf.byte_slice(hi..nx).chunks().collect();
    let mut tx = Transaction::edit(len, lo..nx, &format!("{after}{before}"), Origin::Command)?;
    tx.selection = Some(Selection::cursor(nx));
    Ok(tx)
}

/// The leading whitespace (spaces/tabs) of the line containing `head`, used to continue the current
/// line's indentation onto a newly opened line.
fn line_indent(buf: &Buffer, head: usize) -> String {
    let ls = buf.line_start(head);
    let le = buf.line_end(head);
    let line: String = buf.byte_slice(ls..le).chunks().collect();
    line.chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

/// Open a new line **below** the caret's line, continuing that line's leading indentation, and move
/// the caret onto the end of the new line (VS Code "Insert Line Below", ⌘⏎). `use_spaces`/`tab_width`
/// are accepted for API symmetry with the other indent-aware ops; the new line reuses the current
/// line's literal indent, so they do not affect the result today.
pub fn insert_line_below(
    buf: &Buffer,
    sel: &Selection,
    use_spaces: bool,
    tab_width: usize,
) -> Result<Transaction, TextError> {
    let _ = (use_spaces, tab_width);
    let head = sel.primary().head;
    let le = buf.line_end(head);
    let indent = line_indent(buf, head);
    let insert = format!("\n{indent}");
    let mut tx = Transaction::edit(buf.len_bytes(), le..le, &insert, Origin::Type)?;
    tx.selection = Some(Selection::cursor(le + insert.len()));
    Ok(tx)
}

/// Open a new line **above** the caret's line, continuing that line's leading indentation, and move
/// the caret onto the end of the new (upper) line (VS Code "Insert Line Above", ⌘⇧⏎).
/// `use_spaces`/`tab_width` are accepted for API symmetry; the new line reuses the current line's
/// literal indent.
pub fn insert_line_above(
    buf: &Buffer,
    sel: &Selection,
    use_spaces: bool,
    tab_width: usize,
) -> Result<Transaction, TextError> {
    let _ = (use_spaces, tab_width);
    let head = sel.primary().head;
    let ls = buf.line_start(head);
    let indent = line_indent(buf, head);
    let insert = format!("{indent}\n");
    let mut tx = Transaction::edit(buf.len_bytes(), ls..ls, &insert, Origin::Type)?;
    // Caret onto the end of the new upper line (just before the inserted '\n').
    tx.selection = Some(Selection::cursor(ls + indent.len()));
    Ok(tx)
}

/// The byte length of a line's leading whitespace (spaces/tabs), and whether the line is blank
/// (only whitespace). `content` must be a single line's body (no trailing terminator).
fn line_indent_len(content: &str) -> (usize, bool) {
    let indent_len: usize = content
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .map(char::len_utf8)
        .sum();
    (indent_len, indent_len == content.len())
}

/// Toggle a `token` line comment over every line the selection touches (VS Code ⌘/).
///
/// Blank (whitespace-only) lines are left untouched and excluded from the decision. When every
/// non-blank line already begins (after its own leading whitespace) with `token`, the comment is
/// REMOVED — `token` plus one optional following space is stripped at each line's first
/// non-whitespace column. Otherwise the comment is ADDED — `token` followed by a single space is
/// inserted at the block's minimum-indent column, so the markers align. Add and remove are exact
/// inverses (adding always writes `token + " "`, which remove then strips whole), so
/// toggle∘toggle is the identity. The whole line block is rewritten through one contiguous
/// `Buffer::apply`, and the primary selection is re-anchored over it.
pub fn toggle_line_comment(
    buf: &Buffer,
    sel: &Selection,
    token: &str,
) -> Result<Transaction, TextError> {
    let (start, end, _f, _l) = line_block(buf, sel);
    let block: String = buf.byte_slice(start..end).chunks().collect();

    // Split each line into (content, terminator) so terminators survive verbatim.
    let split_line = |seg: &str| -> (String, String) {
        match seg.strip_suffix('\n') {
            Some(b) => match b.strip_suffix('\r') {
                Some(b2) => (b2.to_string(), "\r\n".to_string()),
                None => (b.to_string(), "\n".to_string()),
            },
            None => (seg.to_string(), String::new()),
        }
    };
    let lines: Vec<(String, String)> = block.split_inclusive('\n').map(split_line).collect();

    // Minimum indent over the non-blank lines, and whether every non-blank line is already
    // commented (starts with `token` after its own indent).
    let mut min_indent = usize::MAX;
    let mut all_commented = true;
    for (content, _term) in &lines {
        let (indent_len, blank) = line_indent_len(content);
        if blank {
            continue;
        }
        min_indent = min_indent.min(indent_len);
        if !content[indent_len..].starts_with(token) {
            all_commented = false;
        }
    }
    let min_indent = if min_indent == usize::MAX {
        0
    } else {
        min_indent
    };

    let mut out = String::with_capacity(block.len());
    for (content, term) in &lines {
        let (indent_len, blank) = line_indent_len(content);
        if blank {
            out.push_str(content);
            out.push_str(term);
            continue;
        }
        if all_commented {
            // Remove `token` (+ one optional space) at the first non-whitespace column.
            let after_token = &content[indent_len + token.len()..];
            let after_space = after_token.strip_prefix(' ').unwrap_or(after_token);
            out.push_str(&content[..indent_len]);
            out.push_str(after_space);
        } else {
            // Insert `token + " "` at the block's minimum-indent column so markers align.
            out.push_str(&content[..min_indent]);
            out.push_str(token);
            out.push(' ');
            out.push_str(&content[min_indent..]);
        }
        out.push_str(term);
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

/// Toggle a block comment around the selection (VS Code ⇧⌥A). A bare caret (collapsed selection)
/// wraps the caret's whole line (content only, before any terminator). When the target span is
/// already exactly `open`..`close`-wrapped the delimiters are stripped; otherwise the span is
/// wrapped with `open` before and `close` after. One contiguous `Buffer::apply` rewrites the span,
/// and the primary selection is re-anchored over the result.
pub fn toggle_block_comment(
    buf: &Buffer,
    sel: &Selection,
    open: &str,
    close: &str,
) -> Result<Transaction, TextError> {
    let r = sel.primary();
    let (mut lo, mut hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    if lo == hi {
        // A bare caret wraps the current line's content (before its terminator).
        lo = buf.line_start(r.head);
        hi = buf.line_end(r.head);
    }
    let span: String = buf.byte_slice(lo..hi).chunks().collect();
    let wrapped =
        span.len() >= open.len() + close.len() && span.starts_with(open) && span.ends_with(close);
    let out = if wrapped {
        span[open.len()..span.len() - close.len()].to_string()
    } else {
        format!("{open}{span}{close}")
    };
    let mut tx = Transaction::edit(buf.len_bytes(), lo..hi, &out, Origin::Command)?;
    tx.selection = Some(Selection::new(
        vec![SelectionRange {
            anchor: lo,
            head: lo + out.len(),
        }],
        0,
    ));
    Ok(tx)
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

    #[test]
    fn move_line_down_swaps_with_next() {
        let mut b = Buffer::new("a\nb\nc");
        let sel = Selection::cursor(0); // row 0 ("a")
        let tx = move_lines(&b, &sel, LineDir::Down).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "b\na\nc");
    }

    #[test]
    fn move_line_up_at_top_is_noop() {
        let mut b = Buffer::new("a\nb\nc");
        let sel = Selection::cursor(0); // row 0, cannot move up
        let tx = move_lines(&b, &sel, LineDir::Up).unwrap();
        assert!(tx.changes.is_identity());
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a\nb\nc");
    }

    #[test]
    fn move_line_down_at_bottom_is_noop() {
        let mut b = Buffer::new("a\nb\nc");
        let sel = Selection::cursor(4); // row 2 ("c"), cannot move down
        let tx = move_lines(&b, &sel, LineDir::Down).unwrap();
        assert!(tx.changes.is_identity());
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a\nb\nc");
    }

    #[test]
    fn move_line_up_swaps_with_prev() {
        let mut b = Buffer::new("a\nb\nc");
        let sel = Selection::cursor(2); // row 1 ("b")
        let tx = move_lines(&b, &sel, LineDir::Up).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "b\na\nc");
    }

    #[test]
    fn move_last_line_up_preserves_terminators() {
        // Row 2 ("c") has no trailing newline; moving it up must keep exactly one internal break.
        let mut b = Buffer::new("a\nb\nc");
        let sel = Selection::cursor(4); // row 2 ("c")
        let tx = move_lines(&b, &sel, LineDir::Up).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a\nc\nb");
    }

    #[test]
    fn move_penultimate_line_down_preserves_terminators() {
        // Row 1 ("b") moved down past the unterminated final row ("c").
        let mut b = Buffer::new("a\nb\nc");
        let sel = Selection::cursor(2); // row 1 ("b")
        let tx = move_lines(&b, &sel, LineDir::Down).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a\nc\nb");
    }

    #[test]
    fn duplicate_line_down_copies_block() {
        let mut b = Buffer::new("a\nb");
        let sel = Selection::cursor(0);
        let tx = duplicate_lines(&b, &sel, LineDir::Down).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a\na\nb");
    }

    #[test]
    fn duplicate_line_up_copies_block() {
        let mut b = Buffer::new("a\nb");
        let sel = Selection::cursor(0); // row 0 ("a")
        let tx = duplicate_lines(&b, &sel, LineDir::Up).unwrap();
        b.apply(tx).unwrap();
        // The copy lands above; the caret stays on the upper instance (offset 0).
        assert_eq!(b.text(), "a\na\nb");
    }

    #[test]
    fn duplicate_last_line_without_newline_keeps_a_break() {
        // Row 1 ("b") is the unterminated final line; duplicating must synthesize one break so
        // the two copies stay on separate lines (no data-losing concatenation into "bb").
        let mut b = Buffer::new("a\nb");
        let sel = Selection::cursor(2); // row 1 ("b")
        let tx = duplicate_lines(&b, &sel, LineDir::Down).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a\nb\nb");
    }

    #[test]
    fn copy_line_up_moves_caret_to_copy() {
        let mut b = Buffer::new("a\nb");
        let sel = Selection::cursor(0); // row 0 ("a")
        let tx = copy_line(&b, &sel, LineDir::Up).unwrap();
        // The caret head sits on the UPPER copy (byte 0, within the newly inserted "a\n").
        assert_eq!(tx.selection.as_ref().unwrap().primary().head, 0);
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a\na\nb");
    }

    #[test]
    fn copy_line_down_moves_caret_to_lower_copy() {
        let mut b = Buffer::new("a\nb");
        let sel = Selection::cursor(0); // row 0 ("a")
        let tx = copy_line(&b, &sel, LineDir::Down).unwrap();
        // The caret rides down onto the LOWER copy (byte 2, start of the shifted-down "a").
        assert_eq!(tx.selection.as_ref().unwrap().primary().head, 2);
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a\na\nb");
    }

    #[test]
    fn copy_line_last_line_without_newline_keeps_a_break() {
        // Row 1 ("b") is the unterminated final line; copying it must synthesize one break so the
        // two copies stay on separate lines (no data-losing concatenation into "bb").
        let mut b = Buffer::new("a\nb");
        let sel = Selection::cursor(2); // row 1 ("b")
        let tx = copy_line(&b, &sel, LineDir::Down).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a\nb\nb");
    }

    #[test]
    fn join_collapses_break_to_single_space() {
        let mut b = Buffer::new("foo\n   bar");
        let sel = Selection::new(
            vec![SelectionRange {
                anchor: 0,
                head: 10,
            }],
            0,
        );
        let tx = join_lines(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "foo bar");
    }

    #[test]
    fn join_bare_caret_joins_current_and_next() {
        let mut b = Buffer::new("foo\nbar\nbaz");
        let sel = Selection::cursor(0); // collapsed on row 0
        let tx = join_lines(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        // Only row 0 and row 1 join; row 2 ("baz") is untouched.
        assert_eq!(b.text(), "foo bar\nbaz");
    }

    #[test]
    fn join_on_last_line_is_noop() {
        // Row 1 ("b") is the last line — no line below to join to → identity transaction.
        let mut b = Buffer::new("a\nb");
        let sel = Selection::cursor(2); // row 1 ("b")
        let tx = join_lines(&b, &sel).unwrap();
        assert!(tx.changes.is_identity());
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a\nb");
    }

    #[test]
    fn join_multi_line_selection_collapses_all_breaks() {
        let mut b = Buffer::new("a\nb\nc");
        let sel = Selection::new(vec![SelectionRange { anchor: 0, head: 5 }], 0);
        let tx = join_lines(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a b c");
    }

    #[test]
    fn delete_line_removes_the_block() {
        let mut b = Buffer::new("a\nb\nc");
        let sel = Selection::cursor(2); // row 1 ("b")
        let tx = delete_lines(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a\nc");
    }

    #[test]
    fn delete_last_line_consumes_preceding_break() {
        // Row 2 ("c") is the unterminated final line; deleting it must also swallow the preceding
        // `\n` so no dangling blank line remains (result stays a clean two-line document).
        let mut b = Buffer::new("a\nb\nc");
        let sel = Selection::cursor(4); // row 2 ("c")
        let tx = delete_lines(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a\nb");
    }

    #[test]
    fn delete_only_line_clears_to_empty() {
        let mut b = Buffer::new("abc");
        let sel = Selection::cursor(1);
        let tx = delete_lines(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "");
    }

    #[test]
    fn newline_continues_indent_and_opens_block() {
        let mut b = Buffer::new("    foo {");
        let sel = Selection::cursor(9); // end of line, right of '{'
        let tx = newline_with_indent(&b, &sel, true, 4, true).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "    foo {\n        "); // 4 continued + 4 extra
    }

    #[test]
    fn sort_lines_ascending() {
        let mut b = Buffer::new("banana\napple\ncherry");
        let sel = Selection::new(
            vec![SelectionRange {
                anchor: 0,
                head: b.len_bytes(),
            }],
            0,
        );
        let tx = sort_lines(&b, &sel, true).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "apple\nbanana\ncherry");
    }

    #[test]
    fn reverse_lines_flips_order() {
        let mut b = Buffer::new("a\nb\nc");
        let sel = Selection::new(
            vec![SelectionRange {
                anchor: 0,
                head: b.len_bytes(),
            }],
            0,
        );
        let tx = reverse_lines(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "c\nb\na");
    }

    #[test]
    fn dedup_removes_repeats() {
        let mut b = Buffer::new("a\na\nb\na");
        let sel = Selection::new(
            vec![SelectionRange {
                anchor: 0,
                head: b.len_bytes(),
            }],
            0,
        );
        let tx = dedup_lines(&b, &sel).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a\nb");
    }

    #[test]
    fn trim_strips_line_trailing_ws_only() {
        let mut b = Buffer::new("a  \nb\t\nc");
        let tx = trim_trailing_whitespace(&b).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "a\nb\nc");
    }

    #[test]
    fn trim_is_noop_when_clean() {
        let b = Buffer::new("a\nb\nc");
        let tx = trim_trailing_whitespace(&b).unwrap();
        assert!(tx.changes.is_identity());
    }

    #[test]
    fn final_newline_appends_one() {
        let mut b = Buffer::new("abc");
        let tx = insert_final_newline(&b).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "abc\n");
        // Already terminated → identity (no-op).
        let b2 = Buffer::new("abc\n");
        let tx2 = insert_final_newline(&b2).unwrap();
        assert!(tx2.changes.is_identity());
    }

    #[test]
    fn case_transforms_selection_or_word() {
        let mut b = Buffer::new("fooBar");
        let sel = Selection::cursor(0); // no selection → word under caret
        let up = transform_case(&b, &sel, CaseKind::Upper).unwrap();
        b.apply(up).unwrap();
        assert_eq!(b.text(), "FOOBAR");
        let mut b2 = Buffer::new("foo_bar");
        let sel2 = Selection::new(vec![SelectionRange { anchor: 0, head: 7 }], 0);
        let cam = transform_case(&b2, &sel2, CaseKind::Camel).unwrap();
        b2.apply(cam).unwrap();
        assert_eq!(b2.text(), "fooBar");
    }

    #[test]
    fn transpose_swaps_graphemes() {
        let mut b = Buffer::new("ab");
        let sel = Selection::cursor(1);
        let tx = transpose(&b, &sel).unwrap();
        assert_eq!(tx.selection.as_ref().unwrap().primary().head, 2);
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "ba");
    }

    #[test]
    fn transpose_at_doc_bounds_is_noop() {
        let b = Buffer::new("ab");
        assert!(transpose(&b, &Selection::cursor(0))
            .unwrap()
            .changes
            .is_identity());
        assert!(transpose(&b, &Selection::cursor(2))
            .unwrap()
            .changes
            .is_identity());
    }

    #[test]
    fn insert_line_below_opens_indented_line() {
        let mut b = Buffer::new("  foo");
        let sel = Selection::cursor(2); // anywhere on the line
        let tx = insert_line_below(&b, &sel, true, 4).unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "  foo\n  "); // continues the line's indent
    }

    #[test]
    fn insert_line_above_opens_indented_line() {
        let mut b = Buffer::new("  foo");
        let sel = Selection::cursor(2);
        let tx = insert_line_above(&b, &sel, true, 4).unwrap();
        // The caret lands at the end of the new (upper) line's indent.
        assert_eq!(tx.selection.as_ref().unwrap().primary().head, 2);
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "  \n  foo");
    }

    #[test]
    fn toggle_line_comment_round_trips() {
        let mut b = Buffer::new("  foo\n  bar");
        let sel = Selection::new(
            vec![SelectionRange {
                anchor: 0,
                head: b.len_bytes(),
            }],
            0,
        );
        let on = toggle_line_comment(&b, &sel, "//").unwrap();
        b.apply(on).unwrap();
        assert_eq!(b.text(), "  // foo\n  // bar");
        let sel2 = Selection::new(
            vec![SelectionRange {
                anchor: 0,
                head: b.len_bytes(),
            }],
            0,
        );
        let off = toggle_line_comment(&b, &sel2, "//").unwrap();
        b.apply(off).unwrap();
        assert_eq!(b.text(), "  foo\n  bar");
    }

    #[test]
    fn toggle_block_comment_wraps_and_unwraps() {
        let mut b = Buffer::new("foo");
        let sel = Selection::new(vec![SelectionRange { anchor: 0, head: 3 }], 0);
        let on = toggle_block_comment(&b, &sel, "/*", "*/").unwrap();
        b.apply(on).unwrap();
        assert_eq!(b.text(), "/*foo*/");
        let sel2 = Selection::new(
            vec![SelectionRange {
                anchor: 0,
                head: b.len_bytes(),
            }],
            0,
        );
        let off = toggle_block_comment(&b, &sel2, "/*", "*/").unwrap();
        b.apply(off).unwrap();
        assert_eq!(b.text(), "foo");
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

        /// Oracle: moving a single line up/down is the same as swapping it with its neighbor in a
        /// `Vec<String>` of the document's lines, then re-joining with `\n`. No-op at the boundary.
        #[test]
        fn move_line_matches_vec_swap_oracle(
            lines in proptest::collection::vec("[a-z]{1,4}", 1..7),
            row in 0usize..7,
            down in proptest::bool::ANY,
        ) {
            let original = lines.join("\n");
            let row = row % lines.len();
            let mut b = Buffer::new(&original);
            // Caret at the start of `row`.
            let caret = b.point_to_byte(lini_core::Point { row, col: 0 });
            let sel = Selection::cursor(caret);
            let dir = if down { LineDir::Down } else { LineDir::Up };
            let tx = move_lines(&b, &sel, dir).unwrap();
            b.apply(tx).unwrap();

            // Independent Vec<String> oracle.
            let mut oracle = lines.clone();
            let boundary = if down { row + 1 >= oracle.len() } else { row == 0 };
            if !boundary {
                let other = if down { row + 1 } else { row - 1 };
                oracle.swap(row, other);
            }
            proptest::prop_assert_eq!(b.text(), oracle.join("\n"));
        }

        /// Oracle: duplicating a single line is the same as cloning that entry in a `Vec<String>`
        /// of the document's lines (inserting the copy at the same index) then re-joining with `\n`.
        /// The resulting text is identical for both directions; only the caret differs.
        #[test]
        fn duplicate_line_matches_vec_clone_oracle(
            lines in proptest::collection::vec("[a-z]{1,4}", 1..7),
            row in 0usize..7,
            down in proptest::bool::ANY,
        ) {
            let original = lines.join("\n");
            let row = row % lines.len();
            let mut b = Buffer::new(&original);
            let caret = b.point_to_byte(lini_core::Point { row, col: 0 });
            let sel = Selection::cursor(caret);
            let dir = if down { LineDir::Down } else { LineDir::Up };
            let tx = duplicate_lines(&b, &sel, dir).unwrap();
            b.apply(tx).unwrap();

            // Independent Vec<String> oracle: clone the entry at `row`.
            let mut oracle = lines.clone();
            oracle.insert(row, lines[row].clone());
            proptest::prop_assert_eq!(b.text(), oracle.join("\n"));
        }

        /// Oracle: deleting a single line is the same as removing that entry from a `Vec<String>`
        /// of the document's lines, then re-joining with `\n`. Deleting the sole line yields "".
        #[test]
        fn delete_line_matches_vec_remove_oracle(
            lines in proptest::collection::vec("[a-z]{1,4}", 1..7),
            row in 0usize..7,
        ) {
            let original = lines.join("\n");
            let row = row % lines.len();
            let mut b = Buffer::new(&original);
            let caret = b.point_to_byte(lini_core::Point { row, col: 0 });
            let sel = Selection::cursor(caret);
            let tx = delete_lines(&b, &sel).unwrap();
            b.apply(tx).unwrap();

            // Independent Vec<String> oracle: drop the entry at `row`.
            let mut oracle = lines.clone();
            oracle.remove(row);
            proptest::prop_assert_eq!(b.text(), oracle.join("\n"));
        }

        /// Oracle: the inserted line's leading whitespace equals the source line's leading
        /// whitespace up to the caret, plus exactly one unit iff the caret follows an opener.
        #[test]
        fn newline_indent_matches_source_ws(
            text in "[ a-z{}():\n]{0,30}",
            caret_at in 0usize..=30,
            use_spaces in proptest::bool::ANY,
            tab_width in 1usize..6,
            colon_blocks in proptest::bool::ANY,
        ) {
            // Every generated char is ASCII (1 byte), so any index is a valid boundary.
            let caret = caret_at.min(text.len());
            let mut b = Buffer::new(&text);
            let sel = Selection::cursor(caret);
            let tx = newline_with_indent(&b, &sel, use_spaces, tab_width, colon_blocks).unwrap();
            b.apply(tx).unwrap();

            // Independent line-split oracle.
            let line_start = text[..caret].rfind('\n').map(|i| i + 1).unwrap_or(0);
            let line_to_caret = &text[line_start..caret];
            let indent: String = line_to_caret
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            let unit = if use_spaces {
                " ".repeat(tab_width)
            } else {
                "\t".to_string()
            };
            let before = line_to_caret.trim_end();
            let opener = matches!(before.chars().last(), Some('{') | Some('(') | Some('['))
                || (colon_blocks && before.ends_with(':'));
            let expected_insert = if opener {
                format!("\n{indent}{unit}")
            } else {
                format!("\n{indent}")
            };
            let expected = format!("{}{}{}", &text[..caret], expected_insert, &text[caret..]);
            proptest::prop_assert_eq!(b.text(), expected);
        }

        /// Oracle: sorting the selection's lines equals splitting the block on `\n`, sorting a
        /// `Vec<&str>`, and re-joining — for both a terminated and an unterminated final line.
        #[test]
        fn sort_matches_vec_oracle(block in "[a-c\n]{0,20}") {
            let mut b = Buffer::new(&block);
            let whole = Selection::new(
                vec![SelectionRange { anchor: 0, head: b.len_bytes() }],
                0,
            );
            let tx = sort_lines(&b, &whole, true).unwrap();
            b.apply(tx).unwrap();

            // Independent Vec oracle over the same split/trailing-newline convention.
            let trailing_nl = block.ends_with('\n');
            let mut rows: Vec<&str> = block.split('\n').collect();
            if trailing_nl { rows.pop(); }
            rows.sort_unstable();
            let mut expected = rows.join("\n");
            if trailing_nl { expected.push('\n'); }
            proptest::prop_assert_eq!(b.text(), expected);
        }

        /// `to_camel` is the left inverse of `to_snake` for identifiers that begin with a lowercase
        /// letter and contain no separators (snake only inserts `_` before an upper-cased hump, and
        /// camel drops each `_` while re-upper-casing the following letter).
        #[test]
        fn snake_camel_round_trip(x in "[a-z][a-zA-Z0-9]{0,10}") {
            proptest::prop_assert_eq!(to_camel(&to_snake(&x)), x);
        }

        /// Upper- and lower-casing are idempotent: applying either twice equals applying it once.
        #[test]
        fn upper_lower_idempotent(s in "[a-zA-Z0-9 _]{0,12}") {
            proptest::prop_assert_eq!(s.to_uppercase().to_uppercase(), s.to_uppercase());
            proptest::prop_assert_eq!(s.to_lowercase().to_lowercase(), s.to_lowercase());
        }

        /// `toggle_line_comment` is its own inverse: since the generated text contains no `//`,
        /// the first toggle always ADDS `// ` and the second REMOVES it, restoring the original.
        #[test]
        fn toggle_line_comment_idempotent(text in "[ a-z\n]{0,20}") {
            let mut b = Buffer::new(&text);
            let whole = Selection::new(
                vec![SelectionRange { anchor: 0, head: b.len_bytes() }],
                0,
            );
            let tx = toggle_line_comment(&b, &whole, "//").unwrap();
            b.apply(tx).unwrap();
            let whole2 = Selection::new(
                vec![SelectionRange { anchor: 0, head: b.len_bytes() }],
                0,
            );
            let tx2 = toggle_line_comment(&b, &whole2, "//").unwrap();
            b.apply(tx2).unwrap();
            proptest::prop_assert_eq!(b.text(), text);
        }
    }
}
