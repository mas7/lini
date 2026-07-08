//! `Document` — the durable editor State: a thin owner of one `text::Buffer`, held by the view as
//! `Entity<Document>`. The single mutation path is `apply` (delegating to `Buffer::apply`, the edit
//! chokepoint). Reads (`snapshot`, `selection`, `version`) are cheap; off-thread work uses the
//! `Snapshot`. No view state lives here (spec §3, the State/View seam).
//!
//! `Document` is **disk-agnostic**: it stores the file *identity* (`path`) and a dirty baseline
//! (`saved_version`) but never touches the filesystem. The actual file read/write and line-ending
//! handling live in the workbench buffer-store (Phase 4, Task 10).

use std::path::{Path, PathBuf};

use lini_core::DecorationId;
use lini_text::{
    Buffer, ChangeSet, Decoration, DecorationStore, Selection, Snapshot, TextError, Transaction,
};

/// One open text document: a `text::Buffer` plus file identity and a dirty baseline.
///
/// `Document` is disk-agnostic — it carries the file *path* (identity) and a `saved_version`
/// (the [`version()`](Document::version) at last open/save) but never reads from or writes to
/// disk. The workbench buffer-store performs the disk I/O (Phase 4 Task 10).
pub struct Document {
    buffer: Buffer,
    /// The path this document was opened from (or will be saved to). `None` for scratch buffers.
    path: Option<PathBuf>,
    /// The [`version()`](Document::version) at the time this document was last opened or saved.
    /// Used to derive [`is_dirty()`](Document::is_dirty).
    saved_version: u64,
    /// Edit-tracked interval store for decorations (diagnostics, search hits, diff hunks, etc.).
    /// Remapped automatically through the `ChangeSet` returned by every `apply` call.
    decorations: DecorationStore,
}

impl Document {
    /// A new empty scratch document (no path, not dirty).
    pub fn empty() -> Self {
        let buffer = Buffer::new("");
        let saved_version = buffer.version();
        Self {
            buffer,
            path: None,
            saved_version,
            decorations: DecorationStore::default(),
        }
    }

    /// A scratch document seeded with `text` (no path, not dirty at construction).
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Self {
        let buffer = Buffer::new(text);
        let saved_version = buffer.version();
        Self {
            buffer,
            path: None,
            saved_version,
            decorations: DecorationStore::default(),
        }
    }

    /// A document loaded from `path` with initial content `text`.
    ///
    /// `saved_version` is set to the initial [`version()`](Document::version), so the document
    /// starts as **not dirty** (a freshly-loaded file has no unsaved changes).
    pub fn from_file(path: PathBuf, text: &str) -> Self {
        let buffer = Buffer::new(text);
        let saved_version = buffer.version();
        Self {
            buffer,
            path: Some(path),
            saved_version,
            decorations: DecorationStore::default(),
        }
    }

    /// Apply a transaction — the single edit chokepoint (delegates to `Buffer::apply`). Returns the
    /// applied change so external owners could remap; errors are the buffer's `TextError` (atomic:
    /// a validation error leaves the document untouched).
    ///
    /// After a successful apply the decoration store is remapped through the returned `ChangeSet`
    /// so all decorations follow the edit automatically.
    pub fn apply(&mut self, tx: Transaction) -> Result<ChangeSet, TextError> {
        let change = self.buffer.apply(tx)?;
        self.decorations.map(&change);
        Ok(change)
    }

    /// Add a range decoration; it is remapped automatically on every subsequent edit.
    pub fn add_decoration(&mut self, d: Decoration) {
        self.decorations.insert(d);
    }

    /// Remove a decoration by id. Returns `true` if anything was removed.
    pub fn remove_decoration(&mut self, id: DecorationId) -> bool {
        self.decorations.remove(id)
    }

    /// The current decoration store (read-only; queried per-viewport by the element).
    pub fn decorations(&self) -> &DecorationStore {
        &self.decorations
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

    /// The file path this document was opened from (or will be saved to). `None` for scratch
    /// buffers.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The [`version()`](Document::version) at the time this document was last opened or saved.
    /// The workbench calls this to know which snapshot it should compare against.
    pub fn saved_version(&self) -> u64 {
        self.saved_version
    }

    /// Returns `true` if the buffer has been edited since it was last opened or saved.
    ///
    /// # Monotonic version semantics
    ///
    /// `version()` is a **monotonic counter** — it never decreases. Undo/redo increment it just
    /// like edits do. This means that after an edit followed by an undo, `version()` is still
    /// greater than `saved_version`, so `is_dirty()` returns `true` even if the text content
    /// matches the saved state. This is intentional and documented: dirty tracking here is
    /// version-based, not content-hash-based.
    pub fn is_dirty(&self) -> bool {
        self.version() != self.saved_version
    }

    /// Record the current save point. The workbench calls this with the version of the snapshot
    /// it just wrote to disk, so subsequent comparisons against `is_dirty()` are accurate.
    ///
    /// Passing a version other than the current one is valid (e.g. the workbench wrote a slightly
    /// older snapshot); the document will be dirty again on the next edit.
    pub fn mark_saved(&mut self, version: u64) {
        self.saved_version = version;
    }

    /// The clipboard payload for the current selection (whole-line when the caret is collapsed).
    ///
    /// Read-only. Used by the workbench to service the palette `editor.copy` command; the keyboard
    /// path (⌘C) goes through the view's `on_copy` handler instead.
    pub fn copy_payload(&self) -> crate::input::ClipboardPayload {
        crate::input::copy_payload(&self.buffer, self.buffer.selection())
    }

    /// Cut the current selection (or caret line): apply the deletion and return the clipboard payload.
    ///
    /// The caller writes the returned payload to the app clipboard. Serves the palette `editor.cut`
    /// command; the keyboard path (⌘X) goes through the view's `on_cut` handler.
    pub fn cut(&mut self) -> Result<crate::input::ClipboardPayload, TextError> {
        let (payload, tx) = crate::input::cut(&self.buffer, self.buffer.selection())?;
        self.buffer.apply(tx)?;
        Ok(payload)
    }

    /// Paste `text` over the current selection (a `whole_line` payload inserts at the caret's line start).
    ///
    /// Serves the palette `editor.paste` command; the keyboard path (⌘V) goes through the view's
    /// `on_paste` handler.
    pub fn paste(&mut self, text: &str, whole_line: bool) -> Result<(), TextError> {
        let tx = crate::input::paste(&self.buffer, self.buffer.selection(), text, whole_line)?;
        self.buffer.apply(tx)?;
        Ok(())
    }

    /// Select the entire document. Serves the palette `editor.selectAll` command; the keyboard path
    /// (⌘A) goes through the view's `on_select_all` handler.
    pub fn select_all(&mut self) {
        let sel = crate::input::select_all(&self.buffer);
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
    fn decorations_remap_on_apply() {
        use lini_core::{Bias, DecorationId};
        use lini_text::{Decoration, Origin, Transaction};
        let mut d = Document::from_str("hello");
        d.add_decoration(Decoration {
            id: DecorationId(1),
            range: 2..4,
            start_bias: Bias::Right,
            end_bias: Bias::Left,
            collapse: false,
        });
        // Insert "XY" at 0 -> the decoration shifts to 4..6.
        d.apply(Transaction::edit(5, 0..0, "XY", Origin::Type).unwrap())
            .unwrap();
        assert_eq!(d.decorations().all()[0].range, 4..6);
    }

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

    // --- file identity + dirty tracking ---

    #[test]
    fn from_str_is_not_dirty_and_has_no_path() {
        let d = Document::from_str("x");
        assert!(
            !d.is_dirty(),
            "freshly constructed from_str should not be dirty"
        );
        assert!(d.path().is_none(), "from_str has no path");
    }

    #[test]
    fn empty_is_not_dirty_and_has_no_path() {
        let d = Document::empty();
        assert!(
            !d.is_dirty(),
            "freshly constructed empty() should not be dirty"
        );
        assert!(d.path().is_none(), "empty() has no path");
    }

    #[test]
    fn from_file_is_not_dirty_and_path_roundtrips() {
        let path = PathBuf::from("/tmp/test.txt");
        let d = Document::from_file(path.clone(), "hello");
        assert!(!d.is_dirty(), "freshly loaded file should not be dirty");
        assert_eq!(
            d.path(),
            Some(path.as_path()),
            "path() must return the supplied path"
        );
    }

    #[test]
    fn edit_makes_dirty_mark_saved_clears_it_and_further_edit_redirties() {
        let mut d = Document::from_str("hello");
        assert!(!d.is_dirty());

        // Apply an edit — document becomes dirty.
        let tx = Transaction::edit(5, 5..5, " world", Origin::Type).unwrap();
        d.apply(tx).unwrap();
        assert!(d.is_dirty(), "after an edit the document must be dirty");

        // Mark saved at the current version — no longer dirty.
        let v = d.version();
        d.mark_saved(v);
        assert!(
            !d.is_dirty(),
            "after mark_saved at current version the document is clean"
        );
        assert_eq!(d.saved_version(), v);

        // A further edit makes it dirty again.
        let tx2 = Transaction::edit(11, 11..11, "!", Origin::Type).unwrap();
        d.apply(tx2).unwrap();
        assert!(
            d.is_dirty(),
            "a new edit after mark_saved must be dirty again"
        );
    }

    #[test]
    fn undo_redo_bump_version_and_stay_dirty_vs_saved_baseline() {
        // Documented behavior: version() is a MONOTONIC counter. Undo does NOT reset it to a
        // prior value. So after edit + undo the document is still dirty even though the text
        // content matches the saved state.
        let mut d = Document::from_str("abc");
        let saved_v = d.version();
        d.mark_saved(saved_v); // baseline

        // Apply one edit.
        let tx = Transaction::edit(3, 3..3, "d", Origin::Type).unwrap();
        d.apply(tx).unwrap();
        let after_edit = d.version();
        assert!(after_edit > saved_v);
        assert!(d.is_dirty());

        // Undo — version increments again (monotonic), does NOT return to saved_v.
        let undone = d.undo();
        assert!(undone, "undo should succeed");
        assert!(
            d.version() > saved_v,
            "version is monotonic: undo increments it, does not rewind to saved baseline"
        );
        assert!(
            d.is_dirty(),
            "after edit+undo the doc is still dirty (version > saved_version) — documented behavior"
        );

        // Redo — version increments once more.
        let redone = d.redo();
        assert!(redone, "redo should succeed");
        assert!(
            d.version() > after_edit,
            "redo increments version beyond the post-edit version"
        );
        assert!(d.is_dirty());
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
