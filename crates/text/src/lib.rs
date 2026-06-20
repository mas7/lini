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
}

mod buffer;
pub use buffer::{Buffer, Snapshot};

mod history;

mod change;
pub use change::{ChangeSet, Section};

mod selection;
pub use selection::{Selection, SelectionRange};

mod transaction;
pub use transaction::{Origin, Transaction};

mod motion;
