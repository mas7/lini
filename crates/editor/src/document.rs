//! `Document` — the durable editor State: a thin owner of one `text::Buffer`, held by the view as
//! `Entity<Document>`. The single mutation path is `apply` (delegating to `Buffer::apply`, the edit
//! chokepoint). Reads (`snapshot`, `selection`, `version`) are cheap; off-thread work uses the
//! `Snapshot`. No view state lives here (spec §3, the State/View seam).

use lini_text::{Buffer, ChangeSet, Selection, Snapshot, TextError, Transaction};

/// One open text document: a `text::Buffer` plus nothing else.
pub struct Document {
    buffer: Buffer,
}

impl Document {
    /// A new empty document.
    pub fn empty() -> Self {
        Self {
            buffer: Buffer::new(""),
        }
    }

    /// A document seeded with `text` (e.g. a CLI file load).
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Self {
        Self {
            buffer: Buffer::new(text),
        }
    }

    /// Apply a transaction — the single edit chokepoint (delegates to `Buffer::apply`). Returns the
    /// applied change so external owners could remap; errors are the buffer's `TextError` (atomic:
    /// a validation error leaves the document untouched).
    pub fn apply(&mut self, tx: Transaction) -> Result<ChangeSet, TextError> {
        self.buffer.apply(tx)
    }

    /// A cheap immutable snapshot for reading/converting (also safe to move off-thread).
    pub fn snapshot(&self) -> Snapshot {
        self.buffer.snapshot()
    }

    /// The current multi-range selection.
    pub fn selection(&self) -> &Selection {
        self.buffer.selection()
    }

    /// The monotonic edit version (bumps on every applied edit) — for change detection.
    pub fn version(&self) -> u64 {
        self.buffer.version()
    }

    /// Undo the most recent (coalesced) edit step. Returns `true` if something was undone.
    pub fn undo(&mut self) -> bool {
        self.buffer.undo()
    }

    /// Redo the most recently undone edit step. Returns `true` if something was redone.
    pub fn redo(&mut self) -> bool {
        self.buffer.redo()
    }

    /// Replace the current selection without going through the edit history.
    pub fn set_selection(&mut self, sel: Selection) {
        self.buffer.set_selection(sel);
    }

    /// A reference to the underlying buffer — used by `input` to call grapheme-motion methods.
    pub(crate) fn buffer_ref(&self) -> &Buffer {
        &self.buffer
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Origin;

    #[test]
    fn apply_inserts_and_bumps_version() {
        let mut d = Document::from_str("hi");
        let v0 = d.version();
        let tx = Transaction::edit(2, 2..2, "!", Origin::Type).unwrap();
        d.apply(tx).unwrap();
        assert_eq!(d.snapshot().text(), "hi!");
        assert!(d.version() > v0);
    }

    #[test]
    fn empty_document_is_empty() {
        let d = Document::empty();
        assert_eq!(d.snapshot().text(), "");
        assert_eq!(d.snapshot().len_bytes(), 0);
    }

    #[gpui::test]
    fn entity_update_and_read_round_trips(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        let doc = cx.new(|_cx| Document::from_str("ab"));
        doc.update(cx, |d, _cx| {
            let tx = Transaction::edit(2, 2..2, "c", Origin::Type).unwrap();
            d.apply(tx).unwrap();
        });
        let text = doc.read_with(cx, |d, _cx| d.snapshot().text());
        assert_eq!(text, "abc");
    }
}
