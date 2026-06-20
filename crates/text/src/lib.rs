//! `lini-text` — the pure, headless editor data core (rope buffer, transactions, selection, undo).
//! See `AGENTS.md` for this crate's charter.

mod buffer;
pub use buffer::Buffer;

mod change;
pub use change::{ChangeSet, Section};

mod selection;
pub use selection::{Selection, SelectionRange};
