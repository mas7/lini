//! `lini-text` — the pure, headless editor data core (rope buffer, transactions, selection, undo).
//! See `AGENTS.md` for this crate's charter.

/// Errors from the text core.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TextError {
    /// A change-set's old length does not match the buffer's byte length.
    #[error("change spans {got} bytes but the buffer is {expected}")]
    LengthMismatch {
        /// The buffer's actual byte length.
        expected: usize,
        /// The change-set's declared old length.
        got: usize,
    },
    /// `compose(a, b)` requires `a.new_len() == b.old_len()`; otherwise composition would
    /// silently drop or duplicate sections, corrupting the document. Returned instead of the
    /// old `debug_assert!` so the invariant holds in release builds too.
    #[error("compose: left.new_len ({left_new}) != right.old_len ({right_old})")]
    MismatchedChangeSets {
        /// The new-document length the left change produces.
        left_new: usize,
        /// The old-document length the right change expects.
        right_old: usize,
    },
    /// `invert` requires the supplied `old` rope to match the change-set's declared old length,
    /// since it slices removed runs out of that rope to reconstruct the inverse.
    #[error("invert: old rope is {rope} bytes but the change spans {change_old}")]
    InvertLengthMismatch {
        /// The supplied old rope's byte length.
        rope: usize,
        /// The change-set's declared old length.
        change_old: usize,
    },
    /// An edit boundary fell mid-multibyte. Snapping is the caller's job (it has the document);
    /// the chokepoint refuses to corrupt UTF-8 rather than panic deep inside ropey.
    #[error("edit boundary at byte {offset} is not on a char boundary")]
    NotCharBoundary {
        /// The offending byte offset.
        offset: usize,
    },
    /// A replacement range was malformed (`start > end`, or `end` past the document).
    #[error("invalid range {start}..{end} over a {old_len}-byte document")]
    InvalidRange {
        /// Range start (bytes).
        start: usize,
        /// Range end (bytes).
        end: usize,
        /// The document's byte length.
        old_len: usize,
    },
}

mod buffer;
pub use buffer::{Buffer, Snapshot};

mod rope_ops;
pub use rope_ops::TextSlice;

mod history;

mod change;
pub use change::ChangeSet;

mod selection;
pub use selection::{Selection, SelectionRange};

mod transaction;
pub use transaction::{Origin, Transaction};

mod motion;

pub mod decoration;
pub use decoration::{Decoration, DecorationStore};

mod bracket;
pub use bracket::{match_at, BracketPair, DEFAULT_PAIRS};

mod replace_case;
pub use replace_case::apply_case_of;

mod search_in_buffer;

pub mod occurrence;
pub use occurrence::{occurrences, word_at};

pub mod unicode_hazard;
pub use unicode_hazard::{hazards_in_row, Hazard, HazardKind};

pub mod link;
pub use link::{link_at, links_in_row, Link};

mod edit_ops;
pub use edit_ops::{
    copy_line, dedup_lines, delete_lines, duplicate_lines, indent_lines, insert_final_newline,
    insert_line_above, insert_line_below, join_lines, move_lines, newline_with_indent,
    outdent_lines, reverse_lines, sort_lines, tab_insert, toggle_block_comment,
    toggle_line_comment, transform_case, transpose, trim_trailing_whitespace, CaseKind, LineDir,
};

#[cfg(test)]
mod error_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::TextError;

    #[test]
    fn variants_render_human_messages() {
        let cases = [
            (
                TextError::MismatchedChangeSets {
                    left_new: 3,
                    right_old: 5,
                },
                "compose",
            ),
            (
                TextError::InvertLengthMismatch {
                    rope: 4,
                    change_old: 7,
                },
                "invert",
            ),
            (TextError::NotCharBoundary { offset: 2 }, "char boundary"),
            (
                TextError::InvalidRange {
                    start: 5,
                    end: 2,
                    old_len: 9,
                },
                "range",
            ),
        ];
        for (err, needle) in cases {
            assert!(
                err.to_string().contains(needle),
                "`{err:?}` message {:?} lacks {needle:?}",
                err.to_string()
            );
        }
    }
}
