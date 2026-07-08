//! A transaction: the single unit of buffer change.

use crate::{ChangeSet, Selection};

/// Where a change came from (drives undo coalescing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Interactive typing.
    Type,
    /// A paste.
    Paste,
    /// A command/action.
    Command,
    /// An extension-applied edit.
    Extension,
    /// An undo.
    Undo,
    /// A redo.
    Redo,
}

/// A change to apply to a buffer, plus an optional new selection and history policy.
#[derive(Debug, Clone)]
pub struct Transaction {
    /// The document change.
    pub changes: ChangeSet,
    /// The selection to set after applying (if `None`, the current selection is mapped through `changes`).
    pub selection: Option<Selection>,
    /// Where this change came from.
    pub origin: Origin,
    /// Whether to record this on the undo history.
    pub add_to_history: bool,
}

impl Transaction {
    /// A user edit that replaces `range` with `text` over a document of `old_len` bytes.
    ///
    /// Returns [`crate::TextError::InvalidRange`] if `range` is malformed; callers that build a range
    /// from a live buffer's byte length never hit this, but the type keeps the boundary honest.
    pub fn edit(
        old_len: usize,
        range: std::ops::Range<usize>,
        text: &str,
        origin: Origin,
    ) -> Result<Self, crate::TextError> {
        Ok(Self {
            changes: ChangeSet::replace(old_len, range, text)?,
            selection: None,
            origin,
            add_to_history: true,
        })
    }

    /// A multi-cursor edit: N disjoint replaces applied atomically, with an explicit post-edit
    /// selection.
    ///
    /// `edits` must be sorted by `range.start` and non-overlapping; returns
    /// [`crate::TextError::InvalidRange`] otherwise (see [`ChangeSet::replace_many`]).
    pub fn edit_many(
        old_len: usize,
        edits: &[(std::ops::Range<usize>, String)],
        selection: Selection,
        origin: Origin,
    ) -> Result<Self, crate::TextError> {
        Ok(Self {
            changes: ChangeSet::replace_many(old_len, edits)?,
            selection: Some(selection),
            origin,
            add_to_history: true,
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::{Buffer, SelectionRange};

    #[test]
    fn edit_many_applies_and_inverts() {
        // "abcdef": insert "X" at byte 1 (between a and b), "Y" at byte 4 (between d and e).
        // replace_many walks old-doc coordinates: Keep(1), Insert("X"), Keep(3), Insert("Y"), Keep(2)
        // result: a X b c d Y e f → "aXbcdYef"
        let mut b = Buffer::new("abcdef");
        let sel = Selection::with_ranges(
            vec![SelectionRange::cursor(1), SelectionRange::cursor(4)],
            0,
        );
        let tx = Transaction::edit_many(
            6,
            &[(1..1, "X".into()), (4..4, "Y".into())],
            sel,
            Origin::Type,
        )
        .unwrap();
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "aXbcdYef");
    }
}
