//! Quick-Open overlay (⌘P) — files + tree-sitter symbols (spec D10b, D4, Task 16).
//!
//! ## Key type
//!
//! [`QuickOpenKey`] unifies two candidate sources so ONE [`FuzzyOverlay`] can list both:
//!
//! - **Files** — every loaded file in the [`Workspace`] tree, via
//!   [`lini_search::file_candidates`] (the reserved `search→fs` arrow, spec D2).
//! - **Symbols** — for the ACTIVE document only, via [`lini_syntax::symbols`] (spec D4).
//!   Languages without a bundled `tags.scm` contribute `[]` — no error, documented seam.
//!
//! ## Activation (spec D10b)
//!
//! On [`QuickOpenKey::File`]: `SplitView::open_in_focused` + `focus_active_editor`.
//! On [`QuickOpenKey::Symbol`]: open the file, set a collapsed selection at the symbol's
//!   line-start byte offset, then `focus_active_editor`.
//!
//! ## Off-thread + epoch-superseded (spec D3)
//!
//! [`QuickOpen::open_panel_from_candidates`] accepts pre-collected workspace candidates
//! (a plain `Vec<Candidate>` safe to move to the background executor) and the active
//! document's `Snapshot` + `LanguageId` (both `Send`).  The background task builds the
//! full `PickerItem` list and installs it into the overlay only when the epoch is
//! still current.
//!
//! ## `ToggleQuickOpen` action
//!
//! Declared in `crate::keymap` and bound to `cmd-p` in the `"Workbench"` key context.
//! The [`Workbench`] subscribes to [`PickerEvent::Activate`] emitted by the inner
//! [`FuzzyOverlay`] entity and routes activations through [`handle_activation`].

use std::path::PathBuf;

use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Window};
use lini_search::{file_candidates, Candidate};
use lini_syntax::{symbols, LanguageId};
use lini_text::{Selection, SelectionRange, Snapshot};

use crate::async_query::QueryEpoch;
use crate::buffer_store::BufferStore;
use crate::overlay::{FuzzyOverlay, PickerEvent, PickerItem};
use crate::split::SplitView;

// ── QuickOpenKey ───────────────────────────────────────────────────────────────

/// The unified key for the Quick-Open picker — covers both candidate sources.
///
/// [`FuzzyOverlay<QuickOpenKey>`] uses this type so ONE picker handles files and
/// symbols without the host duplicating filtering or selection logic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickOpenKey {
    /// A workspace file candidate.  Activation opens it in the focused pane.
    File(PathBuf),
    /// A document symbol in `path` at `line` (1-based).
    /// Activation opens the file and navigates to the symbol's line.
    Symbol {
        /// Absolute path of the file containing the symbol.
        path: PathBuf,
        /// 1-based line of the symbol definition (from [`lini_syntax::Symbol::line`]).
        line: u32,
    },
}

// ── QuickOpen ─────────────────────────────────────────────────────────────────

/// The Quick-Open host view (⌘P).
///
/// Drives a [`FuzzyOverlay<QuickOpenKey>`] with file + symbol candidates.  The
/// [`Workbench`] holds this as an `Entity<QuickOpen>`, subscribes to the inner
/// overlay's [`PickerEvent`], and routes activations through [`handle_activation`].
///
/// # Candidate collection
///
/// Because [`lini_fs::Workspace`] is not `Send`, the [`Workbench`] collects the flat
/// file-candidate list and the active-document snapshot on the UI thread before calling
/// [`open_panel_from_candidates`].  The resulting `Vec<Candidate>` and `Option<Snapshot>`
/// are `Send` and are moved to the background executor inside this view.
pub struct QuickOpen {
    /// The inner fuzzy picker.
    overlay: Entity<FuzzyOverlay<QuickOpenKey>>,

    /// Epoch counter for the off-thread candidate-enumeration step (D3).
    /// Distinct from the overlay's own `QueryEpoch` (which guards per-keystroke filter
    /// runs): this outer epoch guards the initial candidate-list build.
    candidate_epoch: QueryEpoch,

    /// Whether the Quick-Open panel is currently visible.
    open: bool,
}

impl QuickOpen {
    /// Construct a `QuickOpen` view.  Call from `cx.new(QuickOpen::new)`.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let overlay = cx.new(FuzzyOverlay::<QuickOpenKey>::new);
        Self {
            overlay,
            candidate_epoch: QueryEpoch::new(),
            open: false,
        }
    }

    /// Returns a reference to the inner overlay entity (for the workbench subscription and render).
    pub fn overlay(&self) -> &Entity<FuzzyOverlay<QuickOpenKey>> {
        &self.overlay
    }

    /// Returns `true` when the Quick-Open panel is currently visible.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open the panel with pre-collected candidates.
    ///
    /// The [`Workbench`] calls this with:
    /// - `raw_candidates` — the output of [`file_candidates`] called on the
    ///   current [`Workspace`] (collected on the UI thread, before this call).
    /// - `root` — the workspace root `PathBuf` for absolute-path reconstruction.
    /// - `active_snapshot` — `Some((path, snapshot, lang))` when the focused pane has
    ///   an open document whose language is known; `None` otherwise (produces no symbol
    ///   rows — the documented D4 seam for tagless languages or no active file).
    ///
    /// Resets the overlay query to `""` (shows all candidates) and dispatches an
    /// off-thread task that builds the full [`PickerItem`] list and installs it
    /// under the epoch guard (D3).
    pub fn open_panel_from_candidates(
        &mut self,
        raw_candidates: Vec<Candidate>,
        root: PathBuf,
        active_snapshot: Option<(PathBuf, Snapshot, LanguageId)>,
        cx: &mut Context<Self>,
    ) {
        self.open = true;
        // Reset the query so the overlay starts with all candidates visible.
        self.overlay.update(cx, |o, cx| o.set_query("", cx));
        self.refresh_candidates(raw_candidates, root, active_snapshot, cx);
        cx.notify();
    }

    /// Close the Quick-Open panel.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        cx.notify();
    }

    /// Enumerate candidates off-thread and install them into the overlay (D3).
    ///
    /// Takes pre-collected data (no `Workspace` ref — it is non-`Send`):
    ///
    /// - **Files**: iterate `raw_candidates`, reconstruct the absolute path from
    ///   `root + candidate.text` (the relative path string), split into file-name
    ///   `label` + optional dir `detail`, emit `QuickOpenKey::File(abs)`.
    /// - **Symbols**: if `active_snapshot` is `Some`, call
    ///   [`lini_syntax::symbols`] on the `Snapshot` (returns `[]` for tagless
    ///   languages — documented seam D4), emit `QuickOpenKey::Symbol{path,line}`.
    ///
    /// The epoch is advanced before the spawn; a stale result (epoch superseded by a
    /// newer call to this method) is discarded at install time via the `debounce_token`.
    fn refresh_candidates(
        &mut self,
        raw_candidates: Vec<Candidate>,
        root: PathBuf,
        active_snapshot: Option<(PathBuf, Snapshot, LanguageId)>,
        cx: &mut Context<Self>,
    ) {
        let _epoch = self.candidate_epoch.advance();
        let token = self.candidate_epoch.debounce_token();
        let overlay = self.overlay.downgrade();

        cx.spawn(async move |_this, cx| {
            let items = cx
                .background_executor()
                .spawn(async move {
                    if token.is_cancelled() {
                        return None;
                    }

                    let mut items: Vec<PickerItem<QuickOpenKey>> =
                        Vec::with_capacity(raw_candidates.len());

                    // ── FILES source ──────────────────────────────────────────
                    for cand in &raw_candidates {
                        // `cand.text` is the relative path; reconstruct the absolute key.
                        let rel = std::path::Path::new(&cand.text);
                        let abs = root.join(rel);

                        // Split into file-name label + optional dir detail.
                        let label = rel
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| cand.text.clone());
                        let detail = rel
                            .parent()
                            .filter(|p| *p != std::path::Path::new(""))
                            .map(|p| p.to_string_lossy().into_owned());

                        items.push(PickerItem {
                            label,
                            detail,
                            key: QuickOpenKey::File(abs),
                        });
                    }

                    if token.is_cancelled() {
                        return None;
                    }

                    // ── SYMBOLS source ────────────────────────────────────────
                    // `symbols` returns `[]` for languages with no tags query
                    // (documented seam, D4) — no error needed.
                    if let Some((path, snapshot, lang)) = active_snapshot {
                        for sym in symbols(&snapshot, lang) {
                            items.push(PickerItem {
                                label: sym.name,
                                detail: Some(format!("{:?}", sym.kind)),
                                key: QuickOpenKey::Symbol {
                                    path: path.clone(),
                                    line: sym.line,
                                },
                            });
                        }
                    }

                    Some(items)
                })
                .await;

            // Install on the UI thread — epoch guard discards stale results (D3).
            overlay
                .update(cx, |ov, cx| {
                    if let Some(it) = items {
                        ov.set_items(it, cx);
                    }
                })
                .ok();
        })
        .detach();
    }
}

impl EventEmitter<PickerEvent<QuickOpenKey>> for QuickOpen {}

// ── Activation handler ─────────────────────────────────────────────────────────

/// Handle a [`PickerEvent::Activate`] from the Quick-Open overlay.
///
/// Called by the workbench's subscription to the inner overlay entity.
/// Routes to the correct open + navigate action depending on the key variant.
pub fn handle_activation(
    key: &QuickOpenKey,
    splits: &Entity<SplitView>,
    store: &Entity<BufferStore>,
    window: &mut Window,
    cx: &mut App,
) {
    match key {
        QuickOpenKey::File(path) => {
            let path = path.clone();
            splits.update(cx, |sv, cx| {
                if let Err(e) = sv.open_in_focused(&path, window, cx) {
                    eprintln!("[lini-workbench] quick_open: open_in_focused failed: {e}");
                    return;
                }
                sv.focus_active_editor(window, cx);
            });
        }
        QuickOpenKey::Symbol { path, line } => {
            let path = path.clone();
            let line = *line;

            // Open the file in the focused pane.
            let open_result = splits.update(cx, |sv, cx| sv.open_in_focused(&path, window, cx));
            if let Err(e) = open_result {
                eprintln!("[lini-workbench] quick_open symbol: open_in_focused failed: {e}");
                return;
            }

            // Resolve the document and set a collapsed selection at the line's byte start.
            let doc_result = store.update(cx, |s, cx| s.open(&path, cx));
            match doc_result {
                Ok(doc) => {
                    doc.update(cx, |d, _| {
                        let snap = d.snapshot();
                        // Convert 1-based `line` to a 0-based row, then sum preceding
                        // line byte lengths to find the byte offset of that line's start.
                        let row = (line as usize).saturating_sub(1);
                        let byte_offset: usize = snap.line_byte_lens().take(row).sum();
                        // Clamp to document length in case `line` exceeds the file.
                        let byte_offset = byte_offset.min(snap.len_bytes());
                        // Collapsed selection: anchor == head at the line start.
                        d.set_selection(Selection::new(
                            vec![SelectionRange {
                                anchor: byte_offset,
                                head: byte_offset,
                            }],
                            0,
                        ));
                    });
                }
                Err(e) => {
                    eprintln!(
                        "[lini-workbench] quick_open symbol: failed to resolve document: {e}"
                    );
                }
            }

            splits.update(cx, |sv, cx| sv.focus_active_editor(window, cx));
        }
    }
}

// Note: `subscribe_overlay_activation` is intentionally NOT a free function because
// `subscribe_in` is a method on `Context<T>`, not on `App`.  The workbench wires the
// subscription directly via `cx.subscribe_in` in `Workbench::new`, calling
// `handle_activation` from the handler closure.  This avoids an awkward generic
// parameter that would bleed `Workbench` into this module.

// ── Workspace candidate helper (called by the Workbench on the UI thread) ─────

/// Enumerate file candidates from the currently-loaded workspace flat list.
///
/// This free function is a thin wrapper over [`file_candidates`] so the
/// workbench can call it without importing `lini_search::file_candidates`
/// directly.  Called on the UI thread; returns a plain `Vec<Candidate>`
/// that is `Send` and can be moved into the background executor.
pub fn collect_file_candidates(workspace: &lini_fs::Workspace) -> Vec<Candidate> {
    file_candidates(workspace)
}

// ── Tests ──────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::{path::Path, sync::Arc};

    use gpui::TestAppContext;
    use lini_fs::{FileSystemProvider, InMemoryFs};

    use crate::workbench::Workbench;

    use super::*;

    // ── Helpers ────────────────────────────────────────────────────────────────

    /// Seed:  /root/a.rs  +  /root/b.txt
    fn seed_fs() -> Arc<InMemoryFs> {
        let fs = Arc::new(InMemoryFs::new());
        fs.create_dir(Path::new("/root")).unwrap();
        fs.write(Path::new("/root/a.rs"), b"fn main() {}").unwrap();
        fs.write(Path::new("/root/b.txt"), b"hello").unwrap();
        fs
    }

    /// Seed:  /root/lib.rs  with Rust source containing ≥1 symbol.
    fn seed_fs_rust() -> Arc<InMemoryFs> {
        let fs = Arc::new(InMemoryFs::new());
        fs.create_dir(Path::new("/root")).unwrap();
        fs.write(
            Path::new("/root/lib.rs"),
            b"pub fn foo() {}\npub struct Bar;\n",
        )
        .unwrap();
        fs
    }

    // ── Test 1: opening Quick-Open lists file candidates ──────────────────────

    /// Opening Quick-Open over a seeded workspace must list ≥2 file candidates.
    #[gpui::test]
    async fn quick_open_lists_file_candidates(cx: &mut TestAppContext) {
        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        wb.update(vcx, |w, cx| w.open_quick_open(cx));
        vcx.run_until_parked();

        let qo = wb.read_with(vcx, |w, _| w.quick_open().clone());
        let scored_count = qo.read_with(vcx, |q, cx| q.overlay().read(cx).scored().len());
        assert!(
            scored_count >= 2,
            "Quick-Open must list at least 2 file candidates; got {scored_count}"
        );
    }

    // ── Test 2: typing a query filters candidates ─────────────────────────────

    /// Typing "a.rs" must reduce the scored count relative to an empty query.
    #[gpui::test]
    async fn quick_open_query_filters_candidates(cx: &mut TestAppContext) {
        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        wb.update(vcx, |w, cx| w.open_quick_open(cx));
        vcx.run_until_parked();

        let qo = wb.read_with(vcx, |w, _| w.quick_open().clone());
        let before = qo.read_with(vcx, |q, cx| q.overlay().read(cx).scored().len());
        assert!(before >= 2, "sanity: at least 2 candidates loaded");

        // Type "a.rs" — should match only a.rs, not b.txt.
        qo.update(vcx, |q, cx| {
            q.overlay().update(cx, |o, cx| o.set_query("a.rs", cx))
        });
        vcx.run_until_parked();

        let after = qo.read_with(vcx, |q, cx| q.overlay().read(cx).scored().len());
        assert!(
            after < before,
            "query 'a.rs' must reduce scored count (before={before}, after={after})"
        );
    }

    // ── Test 3: activating a File opens a tab in the focused pane ─────────────

    /// Activating the first candidate (a file) must open a tab in the focused pane.
    #[gpui::test]
    async fn quick_open_activate_file_opens_tab(cx: &mut TestAppContext) {
        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        wb.update(vcx, |w, cx| w.open_quick_open(cx));
        vcx.run_until_parked();

        // Activate the first candidate via the overlay.
        let qo = wb.read_with(vcx, |w, _| w.quick_open().clone());
        let has_candidates = qo.read_with(vcx, |q, cx| !q.overlay().read(cx).scored().is_empty());
        assert!(has_candidates, "need at least one candidate to activate");

        qo.update(vcx, |q, cx| q.overlay().update(cx, |o, cx| o.activate(cx)));
        vcx.run_until_parked();

        let splits = wb.read_with(vcx, |w, _| w.splits().clone());
        let focused_id = splits.read_with(vcx, |sv, _| sv.focused_id());
        let tab_count = splits.read_with(vcx, |sv, cx| {
            sv.pane(focused_id)
                .map(|p| p.read(cx).tab_count())
                .unwrap_or(0)
        });
        assert!(
            tab_count >= 1,
            "focused pane must have at least one tab after Quick-Open file activation"
        );
    }

    // ── Test 4: Quick-Open lists symbols for Rust fixture ─────────────────────

    /// Over a Rust fixture (active document), `symbols` returns ≥1 entry and the
    /// overlay must have MORE items than plain file count (symbols appended).
    #[gpui::test]
    async fn quick_open_lists_symbols_for_rust_fixture(cx: &mut TestAppContext) {
        let fs = seed_fs_rust();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        // Open lib.rs as the active document.
        let splits = wb.read_with(vcx, |w, _| w.splits().clone());
        splits.update_in(vcx, |sv, window, cx| {
            sv.open_in_focused(Path::new("/root/lib.rs"), window, cx)
                .unwrap();
        });
        vcx.run_until_parked();

        // Now open Quick-Open — it sees lib.rs as the active doc and adds symbol rows.
        wb.update(vcx, |w, cx| w.open_quick_open(cx));
        vcx.run_until_parked();

        let qo = wb.read_with(vcx, |w, _| w.quick_open().clone());
        // 1 file + ≥2 symbols (foo + Bar) = >1 total.
        let total = qo.read_with(vcx, |q, cx| q.overlay().read(cx).scored().len());
        assert!(
            total > 1,
            "Quick-Open over a Rust fixture must have >1 items (1 file + symbols); got {total}"
        );
    }

    // ── Test 5: tagless language contributes no symbol rows ───────────────────

    /// When the active document's language has no tags query, Quick-Open still
    /// lists file candidates but adds no symbol rows.
    #[gpui::test]
    async fn quick_open_no_symbols_for_tagless_language(cx: &mut TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        fs.create_dir(Path::new("/root")).unwrap();
        // JSON has no tags query (documented seam, D4).
        fs.write(Path::new("/root/data.json"), b"{\"a\":1}")
            .unwrap();
        let provider: Arc<dyn FileSystemProvider> = fs;

        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        let splits = wb.read_with(vcx, |w, _| w.splits().clone());
        splits.update_in(vcx, |sv, window, cx| {
            sv.open_in_focused(Path::new("/root/data.json"), window, cx)
                .unwrap();
        });
        vcx.run_until_parked();

        wb.update(vcx, |w, cx| w.open_quick_open(cx));
        vcx.run_until_parked();

        let qo = wb.read_with(vcx, |w, _| w.quick_open().clone());
        // Exactly 1 candidate (the JSON file) — no symbol rows.
        let count = qo.read_with(vcx, |q, cx| q.overlay().read(cx).scored().len());
        assert_eq!(
            count, 1,
            "tagless language must yield exactly 1 candidate (the file itself); got {count}"
        );
    }

    // ── Test 6: activating a Symbol opens the file at the symbol's line ───────

    /// Activating a `Symbol` key must open the file AND set the selection anchor
    /// to the line-start byte offset of that symbol.
    #[gpui::test]
    async fn quick_open_activate_symbol_opens_file_at_line(cx: &mut TestAppContext) {
        let fs = seed_fs_rust();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        // Emit a direct activation event (Symbol at line 2 = "pub struct Bar;").
        // We bypass the UI and inject a `PickerEvent` straight from the inner overlay
        // entity so the workbench subscription fires exactly as it would on Enter.
        let qo = wb.read_with(vcx, |w, _| w.quick_open().clone());
        qo.read_with(vcx, |q, _| q.overlay().clone())
            .update(vcx, |_o, cx| {
                cx.emit(PickerEvent::Activate(QuickOpenKey::Symbol {
                    path: PathBuf::from("/root/lib.rs"),
                    line: 2, // "pub struct Bar;" is on line 2
                }));
            });
        vcx.run_until_parked();

        // Assert: the file was opened (tab present).
        let splits = wb.read_with(vcx, |w, _| w.splits().clone());
        let focused_id = splits.read_with(vcx, |sv, _| sv.focused_id());
        let tab_count = splits.read_with(vcx, |sv, cx| {
            sv.pane(focused_id)
                .map(|p| p.read(cx).tab_count())
                .unwrap_or(0)
        });
        assert!(
            tab_count >= 1,
            "focused pane must have a tab after symbol activation"
        );

        // Assert: selection is at line-2 byte start.
        // "pub fn foo() {}\n" = 16 bytes → line 2 starts at byte 16.
        // (15 visible chars + 1 newline = 16)
        let store = wb.read_with(vcx, |w, _| w.store().clone());
        let doc = store.update(vcx, |s, cx| s.open(Path::new("/root/lib.rs"), cx).unwrap());
        let primary = doc.read_with(vcx, |d, _| d.selection().primary());
        let expected_byte: usize = "pub fn foo() {}\n".len(); // 16
        assert_eq!(
            primary.anchor, expected_byte,
            "selection anchor must be at line-2 start (byte {expected_byte})"
        );
        assert_eq!(
            primary.head, expected_byte,
            "selection must be collapsed (head == anchor)"
        );
    }
}
