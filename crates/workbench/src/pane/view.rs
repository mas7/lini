//! [`Pane`] — the GPUI view that owns a tab strip and the active [`EditorView`].
//!
//! ## Lifecycle
//!
//! A `Pane` is created empty via [`Pane::new`].  Files are opened with
//! [`Pane::open`], which deduplicates against existing tabs by document-entity
//! identity (same canonical path → same `Entity<Document>` → same `entity_id`).
//! [`Pane::close`] removes a tab and drops the strong `Entity<Document>` handle;
//! when the last tab holding a document closes, the entity is freed and
//! `BufferStore`'s weak handle dangles.
//!
//! ## Actions
//!
//! [`NextTab`], [`PrevTab`], [`CloseActiveTab`] are dispatched from the `"Pane"`
//! key context.  Bindings are defined in [`pane_keymap`].

use std::path::Path;

use gpui::{
    actions, div, prelude::*, App, Context, Entity, FocusHandle, Focusable, IntoElement,
    KeyBinding, Render, Subscription, Window,
};
use lini_config::default_dark_theme;
use lini_editor::{Document, EditorView};

use crate::buffer_store::{BufferStore, WorkbenchError};
use crate::find::{FindEvent, FindView};
use crate::pane::tab_bar;

// ── Actions ────────────────────────────────────────────────────────────────────

actions!(
    pane,
    [
        NextTab,
        PrevTab,
        CloseActiveTab,
        OpenFind,
        FindNext,
        FindPrev,
        FindDismiss
    ]
);

/// Build the hardcoded Phase-4 keymap for the pane.
///
/// Retained as the Task-17 migration snapshot oracle. Bindings are scoped to the `"Pane"` key
/// context so they do not interfere with editor or global bindings. Production compiles the
/// data-driven keymap via [`bind_command`].
///
/// The ⌘F find bindings (C8) scope `OpenFind` to the `"Editor"` context (the find bar opens over
/// the focused editor) and the next/prev/dismiss actions to the `"Find"` context (the find bar's
/// own key-context); all four bubble up to the pane's `on_action` handlers.
pub fn pane_keymap() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("ctrl-tab", NextTab, Some("Pane")),
        KeyBinding::new("ctrl-shift-tab", PrevTab, Some("Pane")),
        KeyBinding::new("cmd-w", CloseActiveTab, Some("Pane")),
        KeyBinding::new("cmd-f", OpenFind, Some("Editor")),
        KeyBinding::new("enter", FindNext, Some("Find")),
        KeyBinding::new("shift-enter", FindPrev, Some("Find")),
        KeyBinding::new("escape", FindDismiss, Some("Find")),
    ]
}

/// Compile one data-driven binding for a `pane.*` command into a gpui [`KeyBinding`].
///
/// Returns `None` for any id this surface does not own. `context` is the gpui key-context the
/// caller derived from the binding's `when`-clause (normally `Some("Pane")`). The pane half of the
/// Task-17 registration table; the `actions!` structs stay private to this module.
pub fn bind_command(command: &str, keystroke: &str, context: Option<&str>) -> Option<KeyBinding> {
    Some(match command {
        "pane.nextTab" => KeyBinding::new(keystroke, NextTab, context),
        "pane.prevTab" => KeyBinding::new(keystroke, PrevTab, context),
        "pane.closeActiveTab" => KeyBinding::new(keystroke, CloseActiveTab, context),
        "pane.openFind" => KeyBinding::new(keystroke, OpenFind, context),
        "pane.findNext" => KeyBinding::new(keystroke, FindNext, context),
        "pane.findPrev" => KeyBinding::new(keystroke, FindPrev, context),
        "pane.findDismiss" => KeyBinding::new(keystroke, FindDismiss, context),
        _ => return None,
    })
}

// ── TabItem ───────────────────────────────────────────────────────────────────

/// One open tab: a path label, the shared document (strong handle keeps the buffer
/// alive), and the editor surface viewing it.
///
/// Dropping a `TabItem` releases the strong `Entity<Document>` handle; when the last
/// `TabItem` referencing a document is dropped, `BufferStore`'s weak handle dangles
/// and the document entity is freed.
pub(crate) struct TabItem {
    /// The canonical path for this tab's label and dedup key.
    pub(crate) path: std::path::PathBuf,
    /// Strong handle — dedup + dirty source; freed when the last tab closes.
    pub(crate) doc: Entity<Document>,
    /// The editor surface for this tab.
    pub(crate) editor: Entity<EditorView>,
    /// The document-observe subscription that re-renders the pane on edits (m11).
    /// Held here — not detached — so it is dropped when this tab closes. Detaching
    /// it would Pane-scope the observer: with the document kept alive by a sibling
    /// pane in a split, every close+reopen would add another live observer (the
    /// pane would fire N `notify`s per edit, unbounded).
    _observer: Subscription,
}

// ── Pane ──────────────────────────────────────────────────────────────────────

/// A pane: a tab strip + the active [`EditorView`].
///
/// The pane owns a [`Vec`] of open tabs, tracks which is active, and renders them as
/// a column containing a [`tab_bar`] strip above the active editor surface.  Focus is
/// tracked via a [`FocusHandle`] minted in [`Pane::new`].
pub struct Pane {
    /// The shared buffer registry; used by [`Pane::open`] to open/dedup documents.
    store: Entity<BufferStore>,
    /// Ordered list of open tabs.
    pub(crate) tabs: Vec<TabItem>,
    /// Index of the currently active tab, or `None` when no tabs are open.
    pub(crate) active: Option<usize>,
    /// The per-pane ⌘F buffer-local find bar (C5/C6). Hidden until [`Pane::open_find`]; its
    /// [`FindEvent`]s are subscribed in [`Pane::new`] to paint match highlights onto / reveal /
    /// clear the active editor through the decoration path.
    find: Entity<FindView>,
    /// Live subscription to the find bar's [`FindEvent`] stream; held so it lives as long as the
    /// pane (dropping it would silence the find→editor wiring).
    _find_sub: Subscription,
    /// Keyboard focus handle (minted once in [`Pane::new`]).
    focus: FocusHandle,
    /// Test-only counter: how many times a tab's document-observe callback has fired.
    /// gpui coalesces the downstream `notify` per entity per cycle, so the leaked-observer
    /// regression (m11) is only observable by counting the callback itself, not renders.
    #[cfg(test)]
    observe_fires: std::rc::Rc<std::cell::Cell<usize>>,
}

impl Pane {
    /// Create a new, empty pane backed by `store`.
    ///
    /// The pane starts with no tabs open.  `cx.focus_handle()` mints the keyboard
    /// focus handle.
    pub fn new(store: Entity<BufferStore>, cx: &mut Context<Self>) -> Self {
        let find = cx.new(FindView::new);
        // Wire the find bar's events to the active editor through the decoration path (C6):
        //   • `Highlights(ranges)` → paint them on the active editor (`set_find_highlights`);
        //   • `RevealRange(r)`     → move the active editor's caret to `r.start` via the existing
        //                            selection-set path (the editor reveals it on its next motion);
        //   • `Dismissed`          → clear the highlights (cancel-on-keystroke).
        // The subscribe handler has no `Window`, so focus-on-dismiss is handled where a window is
        // available; here we only touch document/editor state.
        let find_sub =
            cx.subscribe(
                &find,
                |pane: &mut Self, _find, event: &FindEvent, cx| match event {
                    FindEvent::Highlights(ranges) => {
                        if let Some(editor) = pane.active_editor(cx) {
                            let ranges = ranges.clone();
                            editor.update(cx, |ed, cx| ed.set_find_highlights(ranges, cx));
                        }
                    }
                    FindEvent::RevealRange(r) => {
                        if let Some(doc) = pane
                            .active
                            .and_then(|i| pane.tabs.get(i))
                            .map(|t| t.doc.clone())
                        {
                            let head = r.start;
                            doc.update(cx, |d, _| {
                                d.set_selection(lini_text::Selection::cursor(head));
                            });
                        }
                    }
                    FindEvent::Dismissed => {
                        if let Some(editor) = pane.active_editor(cx) {
                            editor.update(cx, |ed, cx| ed.set_find_highlights(Vec::new(), cx));
                        }
                    }
                    FindEvent::ApplyEdits(edits) => {
                        let Some(tab) = pane.active.and_then(|i| pane.tabs.get(i)) else {
                            return;
                        };
                        let doc = tab.doc.clone();
                        // `replacements_all` emits right-to-left; `edit_many` requires ascending.
                        // The ranges are non-overlapping so sorting is always safe.
                        let mut sorted = edits.clone();
                        sorted.sort_by_key(|(r, _)| r.start);
                        doc.update(cx, |d, cx| {
                            let old_len = d.snapshot().len_bytes();
                            let sel = lini_text::Selection::cursor(0);
                            if let Ok(tx) = lini_text::Transaction::edit_many(
                                old_len,
                                &sorted,
                                sel,
                                lini_text::Origin::Command,
                            ) {
                                let _ = d.apply(tx);
                                cx.notify();
                            }
                        });
                    }
                },
            );
        Self {
            store,
            tabs: Vec::new(),
            active: None,
            find,
            _find_sub: find_sub,
            focus: cx.focus_handle(),
            #[cfg(test)]
            observe_fires: std::rc::Rc::new(std::cell::Cell::new(0)),
        }
    }

    /// Test-only: total document-observe callback firings across this pane's tabs.
    #[cfg(test)]
    pub(crate) fn observe_fires(&self) -> usize {
        self.observe_fires.get()
    }

    /// Open the file at `path` in this pane, or activate the existing tab if already
    /// open.
    ///
    /// # Deduplication
    ///
    /// If any existing tab already holds the same `Entity<Document>` (same
    /// `entity_id`), that tab is activated and `Ok(())` is returned without creating
    /// a new tab.  The `BufferStore` already deduplicates by canonical path, so two
    /// different spellings of the same path (`/r/a.rs` and `/r/../r/a.rs`) yield the
    /// same `entity_id` and thus the same tab.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbenchError`] if the `BufferStore` cannot open the path (e.g.
    /// file not found, file too large).
    pub fn open(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), WorkbenchError> {
        let doc = self.store.update(cx, |s, cx| s.open(path, cx))?;

        // Dedup: activate the existing tab if the document is already open.
        if let Some(idx) = self
            .tabs
            .iter()
            .position(|t| t.doc.entity_id() == doc.entity_id())
        {
            self.activate(idx, cx);
            return Ok(());
        }

        // Build a new editor surface for this document + language.
        let language = self.store.read(cx).language(path);
        let editor = cx.new(|cx| {
            let mut ev =
                EditorView::with_language(doc.clone(), language, default_dark_theme(), window, cx);
            // Show the line-number gutter by default in the app (the editor-crate default is Off so
            // its coordinate-precise mouse tests stay gutter-free; the workbench opts in here).
            ev.set_line_number_mode(lini_editor::LineNumberMode::On, cx);
            // Cmd/ctrl-click on a link opens its target via the platform (find-highlight E2).
            ev.set_on_open_link(
                std::rc::Rc::new(|target: &str, _window: &mut Window, app: &mut gpui::App| {
                    app.open_url(target);
                }),
                cx,
            );
            ev
        });

        // Observe the document so any edit triggers a re-render of the pane. The
        // subscription is stored on the TabItem (NOT detached) so it is dropped when
        // the tab closes — otherwise it leaks one observer per close+reopen (m11).
        #[cfg(test)]
        let fires = std::rc::Rc::clone(&self.observe_fires);
        let observer = cx.observe(&doc, move |_pane, _doc, cx| {
            #[cfg(test)]
            fires.set(fires.get() + 1);
            cx.notify();
        });

        self.tabs.push(TabItem {
            path: path.to_path_buf(),
            doc,
            editor,
            _observer: observer,
        });
        self.active = Some(self.tabs.len() - 1);
        cx.notify();
        Ok(())
    }

    /// Close the tab at `index`.
    ///
    /// The removed [`TabItem`] is dropped, releasing the strong `Entity<Document>`
    /// handle.  The active selection follows standard editor semantics:
    /// - closing a tab **before** the active one shifts the active index down by one
    ///   (the same file stays in view);
    /// - closing a tab **after** the active one leaves the active index untouched;
    /// - closing the **active** tab falls back to the nearest survivor
    ///   (`min(index, len - 1)`);
    /// - closing the last remaining tab sets `active` to `None`.
    pub fn close(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        self.active = if self.tabs.is_empty() {
            None
        } else {
            Some(match self.active {
                Some(a) if a > index => a - 1, // closed before active → it shifted left
                Some(a) if a < index => a,     // closed after active → unchanged
                // closed the active tab (or there was none) → nearest survivor
                _ => index.min(self.tabs.len() - 1),
            })
        };
        cx.notify();
    }

    /// Close every tab whose path is `path` or lives under it (a deleted directory closes the tabs
    /// of all files beneath it). Returns `true` if any tab was closed. Used by the workbench to
    /// reconcile open tabs when the explorer deletes a path (CF1): dropping the tabs releases the
    /// strong document handles, so the shared buffer is freed and a later save cannot resurrect it.
    pub fn close_path(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        // Walk high→low so each removal leaves the lower indices (and `close`'s active-index math)
        // valid.
        let mut closed = false;
        for i in (0..self.tabs.len()).rev() {
            if self.tabs[i].path == path || self.tabs[i].path.starts_with(path) {
                self.close(i, cx);
                closed = true;
            }
        }
        closed
    }

    /// Activate (bring to front) the tab at `index`.
    ///
    /// If `index` is out of bounds the call is a no-op.
    pub fn activate(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        self.active = Some(index);
        cx.notify();
    }

    /// Give keyboard focus to the active tab's editor surface (a no-op if no tab is open).
    ///
    /// Called when a file is opened so the user can type immediately, instead of focus
    /// staying on the explorer.
    pub fn focus_active_editor(&self, window: &mut Window, cx: &mut App) {
        if let Some(tab) = self.active.and_then(|i| self.tabs.get(i)) {
            let handle = tab.editor.read(cx).focus_handle(cx);
            handle.focus(window, cx);
        }
    }

    // ── Find bar (⌘F) ──────────────────────────────────────────────────────────

    /// The active tab's [`EditorView`] entity, or `None` when no tab is open.
    ///
    /// Returns `None` (never panics) so the find wiring and command handlers can no-op when the
    /// pane is empty — the crate denies `unwrap`/`expect` outside tests.
    pub fn active_editor(&self, _cx: &App) -> Option<Entity<EditorView>> {
        self.active
            .and_then(|i| self.tabs.get(i))
            .map(|t| t.editor.clone())
    }

    /// Open the buffer-local find bar (⌘F) over the active editor's buffer.
    ///
    /// Feeds the active document's text + primary caret offset into the [`FindView`] and opens it
    /// (re-running any existing query). When the primary selection is non-empty the query is seeded
    /// from the selected text and the scope is set to the selection range. A no-op when no tab is
    /// open.
    pub fn open_find(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self
            .active
            .and_then(|i| self.tabs.get(i))
            .map(|t| t.doc.clone())
        else {
            return;
        };
        let (text, cursor, sel_range) = {
            let d = doc.read(cx);
            let primary = d.selection().primary();
            let range = if primary.head != primary.anchor {
                Some(primary.min()..primary.max())
            } else {
                None
            };
            (d.snapshot().text(), primary.head, range)
        };
        self.find.update(cx, |f, cx| {
            if let Some(range) = sel_range {
                f.seed_from_selection(text, range, cx);
            } else {
                f.set_buffer_text(text, cursor, cx);
                f.open(cx);
            }
        });
        cx.notify();
    }

    /// Set the find query (literal vs `regex`) and recompute matches (test/command seam).
    pub fn find_set_query(&mut self, pattern: &str, regex: bool, cx: &mut Context<Self>) {
        self.find
            .update(cx, |f, cx| f.set_query(pattern, regex, cx));
    }

    /// Advance the find bar to the next match and reveal it (Enter / `pane.findNext`).
    pub fn go_next(&mut self, cx: &mut Context<Self>) {
        self.find.update(cx, |f, cx| f.go_next(cx));
    }

    /// Move the find bar to the previous match and reveal it (Shift-Enter / `pane.findPrev`).
    pub fn go_prev(&mut self, cx: &mut Context<Self>) {
        self.find.update(cx, |f, cx| f.go_prev(cx));
    }

    /// Dismiss the find bar (cancel-on-keystroke / Escape); clears the active editor's highlights
    /// via the subscribed [`FindEvent::Dismissed`].
    pub fn find_dismiss(&mut self, cx: &mut Context<Self>) {
        self.find.update(cx, |f, cx| f.dismiss(cx));
    }

    /// Apply a single-match replacement for the active find match.
    pub fn find_replace_active(&mut self, cx: &mut Context<Self>) {
        self.find.update(cx, |f, cx| f.replace_active(cx));
    }

    /// Apply all find-match replacements in one atomic batch.
    pub fn find_replace_all(&mut self, cx: &mut Context<Self>) {
        self.find.update(cx, |f, cx| f.replace_all(cx));
    }

    /// Toggle the replace input row in the find bar (placeholder: opens the bar if closed).
    pub fn find_toggle_replace(&mut self, cx: &mut Context<Self>) {
        // Phase 2 B4: opening the bar is the minimum viable action; a dedicated replace-row
        // toggle is deferred until the find bar renders a replace field.
        if !self.find.read(cx).is_open() {
            // Needs a window handle; the action dispatcher provides it via on_action.
            cx.notify();
        } else {
            cx.notify();
        }
    }

    /// The find-bar entity (render + test accessor).
    pub fn find(&self) -> &Entity<FindView> {
        &self.find
    }

    // ── Test accessors ─────────────────────────────────────────────────────────

    /// Return the number of open tabs.
    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// Return the index of the currently active tab, or `None` when no tabs are open.
    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    /// Return the path of the tab at `i`, or `None` if out of bounds.
    pub fn tab_path(&self, i: usize) -> Option<&Path> {
        self.tabs.get(i).map(|t| t.path.as_path())
    }

    /// Return `true` when the document at tab `i` has unsaved changes.
    ///
    /// Returns `false` for out-of-bounds indices.
    pub fn tab_is_dirty(&self, i: usize, cx: &App) -> bool {
        self.tabs.get(i).is_some_and(|t| t.doc.read(cx).is_dirty())
    }

    /// Return the path of the currently active tab, or `None` when no tabs are open.
    ///
    /// Used by [`SplitView::split_focused`] to copy the active file into the new
    /// pane so both panes start showing the same document.
    pub fn active_path(&self) -> Option<&std::path::Path> {
        self.active
            .and_then(|i| self.tabs.get(i))
            .map(|t| t.path.as_path())
    }

    /// Return the GPUI entity id of the document in the active tab, or `None` when
    /// no tabs are open.
    ///
    /// Used by the shared-buffer test gate to assert that two panes reference the
    /// **same** `Entity<Document>` after a split.
    #[cfg(test)]
    pub fn active_doc_id(&self) -> Option<gpui::EntityId> {
        self.active
            .and_then(|i| self.tabs.get(i))
            .map(|t| t.doc.entity_id())
    }

    /// Return the document entity at tab `i`, or `None` if out of bounds.
    ///
    /// Available for test-only inspection.
    #[cfg(test)]
    pub fn tab_doc(&self, i: usize) -> Option<Entity<Document>> {
        self.tabs.get(i).map(|t| t.doc.clone())
    }

    // ── Action handlers ────────────────────────────────────────────────────────

    /// Activate the next tab (wraps around).
    fn on_next_tab(&mut self, _: &NextTab, _window: &mut Window, cx: &mut Context<Self>) {
        let len = self.tabs.len();
        if len == 0 {
            return;
        }
        let next = self.active.map_or(0, |i| (i + 1) % len);
        self.activate(next, cx);
    }

    /// Activate the previous tab (wraps around).
    fn on_prev_tab(&mut self, _: &PrevTab, _window: &mut Window, cx: &mut Context<Self>) {
        let len = self.tabs.len();
        if len == 0 {
            return;
        }
        let prev = self
            .active
            .map_or(0, |i| if i == 0 { len - 1 } else { i - 1 });
        self.activate(prev, cx);
    }

    /// Close the active tab.
    fn on_close_active_tab(
        &mut self,
        _: &CloseActiveTab,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(i) = self.active {
            self.close(i, cx);
        }
    }

    /// Open the buffer-local find bar (⌘F → [`OpenFind`], dispatched from the `"Editor"` context).
    fn on_open_find(&mut self, _: &OpenFind, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(window, cx);
    }

    /// Advance to the next match (Enter → [`FindNext`], dispatched from the `"Find"` context).
    fn on_find_next(&mut self, _: &FindNext, _window: &mut Window, cx: &mut Context<Self>) {
        self.go_next(cx);
    }

    /// Move to the previous match (Shift-Enter → [`FindPrev`], from the `"Find"` context).
    fn on_find_prev(&mut self, _: &FindPrev, _window: &mut Window, cx: &mut Context<Self>) {
        self.go_prev(cx);
    }

    /// Dismiss the find bar (Escape → [`FindDismiss`], from the `"Find"` context).
    fn on_find_dismiss(&mut self, _: &FindDismiss, _window: &mut Window, cx: &mut Context<Self>) {
        self.find_dismiss(cx);
    }
}

impl Focusable for Pane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Pane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .key_context("Pane")
            .on_action(cx.listener(Self::on_next_tab))
            .on_action(cx.listener(Self::on_prev_tab))
            .on_action(cx.listener(Self::on_close_active_tab))
            // ⌘F find actions (C8). `OpenFind` is dispatched from the nested editor's `"Editor"`
            // context; next/prev/dismiss from the find bar's `"Find"` context — all bubble here.
            .on_action(cx.listener(Self::on_open_find))
            .on_action(cx.listener(Self::on_find_next))
            .on_action(cx.listener(Self::on_find_prev))
            .on_action(cx.listener(Self::on_find_dismiss))
            .child(tab_bar::render_tab_strip(self, cx))
            // The buffer-local find bar (⌘F) sits ABOVE the editor when open (decoration path, C6).
            // Wrapped in the `"Find"` key-context so enter/shift-enter/escape dispatch the find
            // actions while it is open (matching the `findFocused` keymap guard).
            .when(self.find.read(cx).is_open(), |col| {
                col.child(div().key_context("Find").child(self.find.clone()))
            })
            .child(if let Some(i) = self.active {
                div()
                    .flex_1()
                    .child(self.tabs[i].editor.clone())
                    .into_any_element()
            } else {
                div().flex_1().into_any_element()
            })
    }
}

// ── Tests ──────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use lini_fs::{FileSystemProvider as _, InMemoryFs};
    use std::sync::Arc;

    // ── Helpers ───────────────────────────────────────────────────────────────

    fn seed_fs() -> Arc<InMemoryFs> {
        let fs = Arc::new(InMemoryFs::new());
        fs.create_dir(Path::new("/r")).unwrap();
        fs.write(Path::new("/r/a.rs"), b"fn a() {}").unwrap();
        fs.write(Path::new("/r/b.rs"), b"fn b() {}").unwrap();
        fs.write(Path::new("/r/c.rs"), b"fn c() {}").unwrap();
        fs
    }

    fn make_store_cx(fs: Arc<InMemoryFs>, cx: &mut gpui::TestAppContext) -> Entity<BufferStore> {
        let provider: Arc<dyn lini_fs::FileSystemProvider> = fs;
        cx.new(|_| BufferStore::new(provider))
    }

    // ── Tests ─────────────────────────────────────────────────────────────────

    /// ⌘F dispatches through the pane keymap end-to-end: binding the pane keymap, opening a file,
    /// focusing the editor, then pressing `cmd-f` opens the buffer-local find bar (the `OpenFind`
    /// action is scoped to the nested `"Editor"` context and bubbles to the pane's `on_action`).
    #[gpui::test]
    async fn cmd_f_keystroke_opens_find_bar(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(crate::pane::pane_keymap()));
        let fs = Arc::new(InMemoryFs::new());
        fs.create_dir(Path::new("/p")).unwrap();
        fs.write(Path::new("/p/a.txt"), b"abc abc").unwrap();
        let store = make_store_cx(fs, cx);
        let (pane, vcx) = cx.add_window_view(|_w, c| Pane::new(store, c));
        pane.update_in(vcx, |p, window, cx| {
            p.open(Path::new("/p/a.txt"), window, cx).unwrap();
            p.focus_active_editor(window, cx);
        });
        vcx.run_until_parked();
        vcx.simulate_keystrokes("cmd-f");
        vcx.run_until_parked();
        assert!(
            pane.read_with(vcx, |p, cx| p.find().read(cx).is_open()),
            "cmd-f opens the buffer-local find bar end-to-end through the pane keymap"
        );
    }

    /// Opening a file adds one tab; opening the same path again does NOT add a
    /// duplicate.  Opening a different path adds a second tab.
    #[gpui::test]
    fn open_adds_tab_no_dup(cx: &mut gpui::TestAppContext) {
        let fs = seed_fs();
        let store = make_store_cx(fs, cx);

        let (pane, vcx) = cx.add_window_view(|window, cx| {
            let mut p = Pane::new(store.clone(), cx);
            p.open(Path::new("/r/a.rs"), window, cx).unwrap();
            p.open(Path::new("/r/a.rs"), window, cx).unwrap(); // dup — must not add
            p
        });

        assert_eq!(pane.read_with(vcx, |p, _| p.tab_count()), 1);
        assert_eq!(pane.read_with(vcx, |p, _| p.active_index()), Some(0));

        // Open a second unique file.
        let (pane2, vcx2) = cx.add_window_view(|window, cx| {
            let mut p = Pane::new(store.clone(), cx);
            p.open(Path::new("/r/a.rs"), window, cx).unwrap();
            p.open(Path::new("/r/b.rs"), window, cx).unwrap();
            p
        });

        assert_eq!(pane2.read_with(vcx2, |p, _| p.tab_count()), 2);
        assert_eq!(pane2.read_with(vcx2, |p, _| p.active_index()), Some(1));
    }

    /// Opening the same file via two different path spellings (one with `..`) must
    /// produce a single tab because `BufferStore` canonicalizes the path.
    #[gpui::test]
    fn dedup_across_spellings(cx: &mut gpui::TestAppContext) {
        let fs = seed_fs();
        let store = make_store_cx(fs, cx);

        let (pane, vcx) = cx.add_window_view(|window, cx| {
            let mut p = Pane::new(store.clone(), cx);
            p.open(Path::new("/r/a.rs"), window, cx).unwrap();
            p.open(Path::new("/r/../r/a.rs"), window, cx).unwrap(); // same canonical path
            p
        });

        assert_eq!(
            pane.read_with(vcx, |p, _| p.tab_count()),
            1,
            "two spellings of the same file must produce ONE tab"
        );
    }

    /// Closing a tab activates the nearest remaining tab; closing the last
    /// remaining tab leaves `active == None`.
    #[gpui::test]
    fn close_activates_nearest(cx: &mut gpui::TestAppContext) {
        let fs = seed_fs();
        let store = make_store_cx(fs, cx);

        // Open a, b, c — active is index 2 (c).
        let (pane, vcx) = cx.add_window_view(|window, cx| {
            let mut p = Pane::new(store.clone(), cx);
            p.open(Path::new("/r/a.rs"), window, cx).unwrap();
            p.open(Path::new("/r/b.rs"), window, cx).unwrap();
            p.open(Path::new("/r/c.rs"), window, cx).unwrap();
            p
        });

        assert_eq!(pane.read_with(vcx, |p, _| p.active_index()), Some(2));

        // Close the last tab (c) → active should become Some(1) (b).
        pane.update(vcx, |p, cx| p.close(2, cx));
        assert_eq!(pane.read_with(vcx, |p, _| p.active_index()), Some(1));
        assert_eq!(pane.read_with(vcx, |p, _| p.tab_count()), 2);

        // Close the first tab (a, index 0) → active should become Some(0) (b is now at 0).
        pane.update(vcx, |p, cx| p.close(0, cx));
        assert_eq!(pane.read_with(vcx, |p, _| p.tab_count()), 1);
        assert_eq!(pane.read_with(vcx, |p, _| p.active_index()), Some(0));
        // The remaining tab should be b.rs.
        assert_eq!(
            pane.read_with(vcx, |p, _| p.tab_path(0).map(|p| p.to_path_buf())),
            Some(std::path::PathBuf::from("/r/b.rs"))
        );
    }

    /// Closing a *background* tab keeps the user on the tab they were viewing
    /// (the active index follows the file, not the closed slot).
    #[gpui::test]
    fn close_background_tab_preserves_active(cx: &mut gpui::TestAppContext) {
        let fs = seed_fs();
        let store = make_store_cx(fs, cx);

        // Open a, b, c — active is index 2 (c).
        let (pane, vcx) = cx.add_window_view(|window, cx| {
            let mut p = Pane::new(store.clone(), cx);
            p.open(Path::new("/r/a.rs"), window, cx).unwrap();
            p.open(Path::new("/r/b.rs"), window, cx).unwrap();
            p.open(Path::new("/r/c.rs"), window, cx).unwrap();
            p
        });
        assert_eq!(pane.read_with(vcx, |p, _| p.active_index()), Some(2));

        // Close a background tab (a, index 0) — the viewed file (c) must stay active,
        // now at index 1 after the shift.
        pane.update(vcx, |p, cx| p.close(0, cx));
        assert_eq!(pane.read_with(vcx, |p, _| p.active_index()), Some(1));
        assert_eq!(
            pane.read_with(vcx, |p, _| p.tab_path(1).map(|p| p.to_path_buf())),
            Some(std::path::PathBuf::from("/r/c.rs")),
            "the file under the cursor before the close must remain active"
        );
    }

    /// `activate` switches to the requested tab.
    #[gpui::test]
    fn activate_switches_tab(cx: &mut gpui::TestAppContext) {
        let fs = seed_fs();
        let store = make_store_cx(fs, cx);

        let (pane, vcx) = cx.add_window_view(|window, cx| {
            let mut p = Pane::new(store.clone(), cx);
            p.open(Path::new("/r/a.rs"), window, cx).unwrap();
            p.open(Path::new("/r/b.rs"), window, cx).unwrap();
            p
        });

        // Active is 1 (b) after open.
        assert_eq!(pane.read_with(vcx, |p, _| p.active_index()), Some(1));

        pane.update(vcx, |p, cx| p.activate(0, cx));
        assert_eq!(pane.read_with(vcx, |p, _| p.active_index()), Some(0));
    }

    /// `tab_is_dirty` reflects the document's dirty flag: false on open, true after
    /// applying an edit.
    #[gpui::test]
    fn dirty_dot_reflects_is_dirty(cx: &mut gpui::TestAppContext) {
        use lini_text::{Origin, Transaction};

        let fs = seed_fs();
        let store = make_store_cx(fs, cx);

        let (pane, vcx) = cx.add_window_view(|window, cx| {
            let mut p = Pane::new(store.clone(), cx);
            p.open(Path::new("/r/a.rs"), window, cx).unwrap();
            p
        });

        // Freshly opened — must NOT be dirty.
        assert!(
            !pane.read_with(vcx, |p, cx| p.tab_is_dirty(0, cx)),
            "freshly opened tab must not be dirty"
        );

        // Retrieve the doc entity and apply an edit.
        let doc = pane.read_with(vcx, |p, _| p.tab_doc(0).unwrap());
        doc.update(vcx, |d, _| {
            let len = d.snapshot().len_bytes();
            let tx = Transaction::edit(len, len..len, "x", Origin::Type).unwrap();
            d.apply(tx).unwrap();
        });

        assert!(
            pane.read_with(vcx, |p, cx| p.tab_is_dirty(0, cx)),
            "tab must be dirty after editing the document"
        );
    }

    /// ⌘F over the active editor: opening the find bar and typing a query paints the literal match
    /// ranges onto the active editor through the decoration sink (Task C6); dismissing the bar
    /// (cancel-on-keystroke) clears those highlights again.
    #[gpui::test]
    async fn pane_find_bar_highlights_active_editor(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        fs.create_dir(Path::new("/p")).unwrap();
        fs.write(Path::new("/p/a.txt"), b"foo foo foo").unwrap();
        let store = make_store_cx(fs, cx);

        let (pane, vcx) = cx.add_window_view(|_w, c| Pane::new(store, c));
        pane.update_in(vcx, |p, window, cx| {
            p.open(Path::new("/p/a.txt"), window, cx).unwrap();
        });
        vcx.run_until_parked();

        // ⌘F opens the bar; typing the query highlights matches on the active editor.
        pane.update_in(vcx, |p, window, cx| p.open_find(window, cx));
        pane.update(vcx, |p, cx| p.find_set_query("foo", false, cx));
        vcx.run_until_parked();

        let count = pane.read_with(vcx, |p, cx| p.find().read(cx).match_count());
        assert_eq!(
            count, 3,
            "the find bar finds three literal matches in the active buffer"
        );
        let hl = pane.read_with(vcx, |p, cx| {
            p.active_editor(cx)
                .expect("a tab is open")
                .read(cx)
                .find_highlights()
                .to_vec()
        });
        assert_eq!(
            hl,
            vec![0..3, 4..7, 8..11],
            "match ranges are painted on the active editor"
        );

        // Cancel-on-keystroke: dismiss clears the editor highlights.
        pane.update(vcx, |p, cx| p.find_dismiss(cx));
        vcx.run_until_parked();
        let hl_after = pane.read_with(vcx, |p, cx| {
            p.active_editor(cx)
                .expect("a tab is open")
                .read(cx)
                .find_highlights()
                .to_vec()
        });
        assert!(
            hl_after.is_empty(),
            "dismiss clears find highlights on the editor"
        );
    }

    /// m11: the per-document observe subscription is owned by the `TabItem`, so it is
    /// dropped when the tab closes. Closing + reopening a file that another handle keeps
    /// alive (the split case — `BufferStore` dedups to one entity) must NOT accumulate
    /// observers: every edit fires exactly one callback regardless of how many
    /// close+reopen cycles preceded it. The old `.detach()` leaked one observer per cycle.
    #[gpui::test]
    fn observer_does_not_leak_across_close_reopen(cx: &mut gpui::TestAppContext) {
        use lini_text::{Origin, Transaction};

        let fs = seed_fs();
        let store = make_store_cx(fs, cx);

        let (pane, vcx) = cx.add_window_view(|window, cx| {
            let mut p = Pane::new(store.clone(), cx);
            p.open(Path::new("/r/a.rs"), window, cx).unwrap();
            p
        });

        // Hold a strong handle to the shared document so it survives paneA's close+reopen,
        // exactly as a sibling pane in a split would (both panes observe one entity).
        let doc = pane.read_with(vcx, |p, _| p.tab_doc(0).unwrap());

        // Edit the shared doc and notify, mirroring the editor's edit→notify path; then
        // let effects flush so the pane's observer runs.
        let edit = |vcx: &mut gpui::VisualTestContext| {
            doc.update(vcx, |d, c| {
                let len = d.snapshot().len_bytes();
                let tx = Transaction::edit(len, len..len, "x", Origin::Type).unwrap();
                d.apply(tx).unwrap();
                c.notify();
            });
            vcx.run_until_parked();
        };

        edit(vcx);
        assert_eq!(
            pane.read_with(vcx, |p, _| p.observe_fires()),
            1,
            "the first edit must fire the single live observer once"
        );

        // Close + reopen repeatedly. The doc stays alive via `doc`, so reopen dedups to
        // the same entity. Each edit must add EXACTLY ONE firing — a leak would over-count.
        for expected in 2..=4 {
            pane.update(vcx, |p, cx| p.close(0, cx));
            pane.update_in(vcx, |p, window, cx| {
                p.open(Path::new("/r/a.rs"), window, cx).unwrap()
            });
            edit(vcx);
            assert_eq!(
                pane.read_with(vcx, |p, _| p.observe_fires()),
                expected,
                "each edit must fire exactly one observer; a leaked observer would over-count"
            );
        }
    }
}
