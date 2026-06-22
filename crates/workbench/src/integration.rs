//! Phase-4 definition-of-done gate (spec §7): the umbrella flow exercised end-to-end through
//! the fully-assembled [`Workbench`], asserting STATE transitions rather than pixels.
//!
//! Flow: **open-folder → open-file (tab + language) → split (two views, one buffer) →
//! edit (visible in both views) → save (dirty cleared + bytes on disk)**.
//!
//! # Why this lives in `src/` behind `#[cfg(test)]` (not `tests/integration.rs`)
//!
//! The gate asserts *internal* state transitions — the focused pane's tab count, the shared
//! `Entity<Document>` identity across two panes, per-pane dirty flags — which are reachable
//! only through the crate's `#[cfg(test)]` accessors ([`Workbench::splits`],
//! [`Workbench::store`], [`crate::split::SplitView::pane`], `Pane::active_doc_id`). An external
//! `tests/` file sees only the public API and would force us to bloat it with test-only
//! observability. An in-crate `#[cfg(test)]` module is the faithful, non-invasive home.
//!
//! It runs over [`InMemoryFs`] so it is deterministic and disk-free, and it never starts the
//! live filesystem watcher (whose blocking `recv` would hang `run_until_parked`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::TestAppContext;
use lini_fs::{FileSystemProvider, InMemoryFs};
use lini_syntax::LanguageId;
use lini_text::{Origin, Transaction};

use crate::explorer::ExplorerEvent;
use crate::split::Axis;
use crate::Workbench;

const MAIN_RS: &str = "/proj/src/main.rs";

/// Seed an in-memory workspace: `/proj/src/main.rs` (Rust, so language detection fires).
fn seed_workspace() -> Arc<InMemoryFs> {
    let fs = Arc::new(InMemoryFs::new());
    fs.create_dir(Path::new("/proj")).unwrap();
    fs.create_dir(Path::new("/proj/src")).unwrap();
    fs.write(Path::new(MAIN_RS), b"fn main() {}\n").unwrap();
    fs
}

#[gpui::test]
fn dod_open_folder_open_split_edit_save(cx: &mut TestAppContext) {
    let fs = seed_workspace();
    let provider: Arc<dyn FileSystemProvider> = fs.clone();

    // ── 1. open-folder: mount the Workbench over the workspace root ──────────────
    let (wb, vcx) = cx
        .add_window_view(|window, cx| Workbench::new(provider, PathBuf::from("/proj"), window, cx));
    let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
    let splits = wb.read_with(vcx, |w, _| w.splits().clone());
    let store = wb.read_with(vcx, |w, _| w.store().clone());

    // ── 2. open-file: the explorer emits OpenPath (as it does on Enter); the workbench
    //       subscription routes it into the focused pane ─────────────────────────
    explorer.update(vcx, |_, cx| {
        cx.emit(ExplorerEvent::OpenPath(PathBuf::from(MAIN_RS)));
    });
    vcx.run_until_parked();

    let focused = splits.read_with(vcx, |sv, _| sv.focused_id());
    let tab_count = splits.read_with(vcx, |sv, cx| {
        sv.pane(focused)
            .map(|p| p.read(cx).tab_count())
            .unwrap_or(0)
    });
    assert_eq!(
        tab_count, 1,
        "open-file must add exactly one tab to the focused pane"
    );

    // Highlighted: the store detected Rust for the `.rs` file.
    let lang = store.read_with(vcx, |s, _| s.language(Path::new(MAIN_RS)));
    assert_eq!(
        lang,
        Some(LanguageId::Rust),
        "main.rs must be detected as Rust (syntax active)"
    );

    // ── 3. split: the same file in two views over ONE buffer ────────────────────
    splits.update_in(vcx, |sv, window, cx| {
        sv.split_focused(Axis::Horizontal, window, cx);
    });
    vcx.run_until_parked();

    let ids = splits.read_with(vcx, |sv, _| sv.pane_ids());
    assert_eq!(ids.len(), 2, "split must produce two panes");

    let doc_id_a = splits.read_with(vcx, |sv, cx| {
        sv.pane(ids[0]).and_then(|p| p.read(cx).active_doc_id())
    });
    let doc_id_b = splits.read_with(vcx, |sv, cx| {
        sv.pane(ids[1]).and_then(|p| p.read(cx).active_doc_id())
    });
    assert!(
        doc_id_a.is_some() && doc_id_b.is_some(),
        "both panes must show a document"
    );
    assert_eq!(
        doc_id_a, doc_id_b,
        "both panes must share ONE Entity<Document> (two views, one buffer)"
    );

    // ── 4. edit: mutate the shared document → the change is visible in BOTH views ─
    let doc = store.update(vcx, |s, cx| s.open(Path::new(MAIN_RS), cx).unwrap());
    assert!(
        !doc.read_with(vcx, |d, _| d.is_dirty()),
        "freshly opened doc is clean"
    );
    doc.update(vcx, |d, _| {
        let len = d.snapshot().len_bytes();
        let tx = Transaction::edit(len, len..len, "// edited\n", Origin::Type).unwrap();
        d.apply(tx).unwrap();
    });
    vcx.run_until_parked();

    let dirty_a = splits.read_with(vcx, |sv, cx| {
        sv.pane(ids[0])
            .map(|p| p.read(cx).tab_is_dirty(0, cx))
            .unwrap_or(false)
    });
    let dirty_b = splits.read_with(vcx, |sv, cx| {
        sv.pane(ids[1])
            .map(|p| p.read(cx).tab_is_dirty(0, cx))
            .unwrap_or(false)
    });
    assert!(
        dirty_a && dirty_b,
        "the edit must be visible (dirty) in BOTH views — one shared buffer"
    );

    // ── 5. save: dirty clears in both views + the edited bytes reach the provider ─
    let outcome = store.update(vcx, |s, cx| s.save(Path::new(MAIN_RS), cx));
    assert!(
        matches!(outcome, Ok(crate::buffer_store::SaveOutcome::Saved)),
        "save must succeed"
    );
    vcx.run_until_parked();

    assert!(
        !doc.read_with(vcx, |d, _| d.is_dirty()),
        "save must clear dirty"
    );
    let clean_a = splits.read_with(vcx, |sv, cx| {
        sv.pane(ids[0])
            .map(|p| !p.read(cx).tab_is_dirty(0, cx))
            .unwrap_or(false)
    });
    let clean_b = splits.read_with(vcx, |sv, cx| {
        sv.pane(ids[1])
            .map(|p| !p.read(cx).tab_is_dirty(0, cx))
            .unwrap_or(false)
    });
    assert!(clean_a && clean_b, "both views must be clean after save");

    // The provider holds the edited content (the save actually hit disk).
    let on_disk = match fs.read(Path::new(MAIN_RS)).unwrap() {
        lini_fs::FileRead::Text(t) => t,
        lini_fs::FileRead::Large { .. } => panic!("unexpected Large"),
    };
    assert!(
        on_disk.contains("// edited"),
        "saved file must contain the edit, got {on_disk:?}"
    );
}

/// CF1: deleting an open (and dirty) file through the explorer must close its tab and release the
/// buffer, so a subsequent save cannot write the buffer back and resurrect the deleted file.
#[gpui::test]
fn deleting_an_open_file_closes_its_tab_and_does_not_resurrect(cx: &mut TestAppContext) {
    let fs = seed_workspace();
    let provider: Arc<dyn FileSystemProvider> = fs.clone();

    let (wb, vcx) = cx
        .add_window_view(|window, cx| Workbench::new(provider, PathBuf::from("/proj"), window, cx));
    let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
    let splits = wb.read_with(vcx, |w, _| w.splits().clone());
    let store = wb.read_with(vcx, |w, _| w.store().clone());

    // Open main.rs in the focused pane.
    explorer.update(vcx, |_, cx| {
        cx.emit(ExplorerEvent::OpenPath(PathBuf::from(MAIN_RS)));
    });
    vcx.run_until_parked();
    let focused = splits.read_with(vcx, |sv, _| sv.focused_id());
    assert_eq!(
        splits.read_with(vcx, |sv, cx| sv
            .pane(focused)
            .map(|p| p.read(cx).tab_count())
            .unwrap_or(0)),
        1,
        "sanity: the file is open in one tab"
    );

    // Make the buffer dirty WITHOUT keeping a strong handle (a lingering handle would keep the
    // document alive and defeat the close-frees-the-buffer reconciliation that production relies on).
    {
        let doc = splits
            .read_with(vcx, |sv, cx| {
                sv.pane(focused).and_then(|p| p.read(cx).tab_doc(0))
            })
            .unwrap();
        doc.update(vcx, |d, _| {
            let len = d.snapshot().len_bytes();
            d.apply(Transaction::edit(len, len..len, "x", Origin::Type).unwrap())
                .unwrap();
        });
    }

    // Delete main.rs through the explorer (removes it from the provider and emits Deleted).
    explorer.update(vcx, |e, cx| e.reveal(Path::new(MAIN_RS), cx));
    explorer.update(vcx, |e, cx| e.delete_selected(cx).unwrap());
    vcx.run_until_parked();

    // The tab must be gone (the workbench reconciled the delete).
    assert_eq!(
        splits.read_with(vcx, |sv, cx| sv
            .pane(focused)
            .map(|p| p.read(cx).tab_count())
            .unwrap_or(99)),
        0,
        "deleting the open file must close its tab"
    );

    // A save now finds no open buffer → NotOpen, so nothing is written back.
    let outcome = store.update(vcx, |s, cx| s.save(Path::new(MAIN_RS), cx));
    assert!(
        matches!(outcome, Err(crate::WorkbenchError::NotOpen(_))),
        "save after delete must not resurrect the file, got {outcome:?}"
    );
    vcx.run_until_parked();

    // The file stays deleted on disk.
    assert!(
        matches!(
            fs.read(Path::new(MAIN_RS)),
            Err(lini_fs::FsError::NotFound(_))
        ),
        "the deleted file must not be resurrected on disk"
    );
}
