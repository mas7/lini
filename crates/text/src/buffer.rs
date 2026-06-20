//! The text buffer (rope) and its read-only snapshot. The single edit chokepoint and the single
//! unit-conversion site.

use ropey::Rope;

/// An editable text buffer backed by a rope.
pub struct Buffer {
    rope: Rope,
    version: u64,
    selection: crate::Selection,
}

impl Buffer {
    /// Create a buffer from a string slice.
    pub fn new(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
            version: 0,
            selection: crate::Selection::cursor(0),
        }
    }

    /// Total length in bytes.
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Number of lines (a trailing newline yields a final empty line, per ropey semantics).
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// The whole buffer text as a `String`.
    pub fn text(&self) -> String {
        self.rope.chunks().collect::<String>()
    }

    /// The monotonic edit version.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Replace the selection.
    pub fn set_selection(&mut self, sel: crate::Selection) {
        self.selection = sel;
    }

    /// The current selection.
    pub fn selection(&self) -> &crate::Selection {
        &self.selection
    }

    /// Apply a transaction — the single edit chokepoint. Returns the applied change so external
    /// anchor/decoration owners can remap. (Undo recording is added in the next task.)
    pub fn apply(&mut self, tx: crate::Transaction) -> Result<crate::ChangeSet, crate::TextError> {
        let expected = self.rope.len_bytes();
        if tx.changes.old_len() != expected {
            return Err(crate::TextError::LengthMismatch {
                expected,
                got: tx.changes.old_len(),
            });
        }
        self.rope = tx.changes.apply(&self.rope);
        self.selection = match tx.selection {
            Some(s) => s,
            None => self.selection.map(&tx.changes),
        };
        self.version += 1;
        Ok(tx.changes)
    }
}

impl std::str::FromStr for Buffer {
    type Err = std::convert::Infallible;

    /// Create a buffer from a string slice.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self::new(s))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn reads_basics() {
        let b = Buffer::new("héllo\nworld");
        assert_eq!(b.text(), "héllo\nworld");
        assert_eq!(b.len_bytes(), "héllo\nworld".len()); // é is 2 bytes
        assert_eq!(b.len_lines(), 2);
        assert_eq!(b.version(), 0);
    }

    #[test]
    fn apply_edits_and_maps_selection() {
        use crate::{Origin, Selection, Transaction};
        let mut b = Buffer::new("hello world");
        b.set_selection(Selection::cursor(11));
        let tx = Transaction::edit(b.len_bytes(), 0..0, "say ", Origin::Type); // insert at start
        let applied = b.apply(tx).unwrap();
        assert_eq!(b.text(), "say hello world");
        assert_eq!(b.selection().primary().head, 15); // 11 + 4
        assert_eq!(applied.new_len(), 15);
        assert_eq!(b.version(), 1);
    }

    #[test]
    fn apply_rejects_length_mismatch() {
        use crate::{Origin, Transaction};
        let mut b = Buffer::new("hello");
        let tx = Transaction::edit(99, 0..0, "x", Origin::Type); // wrong old_len
        assert!(b.apply(tx).is_err());
    }
}
