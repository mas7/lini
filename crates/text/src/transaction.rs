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
}
