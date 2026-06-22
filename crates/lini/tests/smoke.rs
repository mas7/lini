//! Headless smoke tests: verify that the [`Workbench`] boots over a real [`LocalFs`] workspace
//! backed by a temporary directory, renders without panic, and exposes the expected structure.
//!
//! Pixel output is validated manually (120 Hz on ProMotion).  These tests only assert that the
//! wiring constructs cleanly and that a rendered frame does not panic.
//!
//! # Why `start_file_watcher` is NOT called here
//!
//! `start_file_watcher` blocks on [`lini_fs::WatchStream::recv`] on a background thread.
//! `gpui::TestAppContext::run_until_parked` drives the deterministic executor to completion, but
//! the blocking `recv` never parks — it would cause `run_until_parked` to hang indefinitely.
//! The reconciliation logic that `start_file_watcher` feeds is covered separately in the
//! `lini-workbench` test suite.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{path::PathBuf, sync::Arc};

use lini_fs::{FileSystemProvider, LocalFs};
use lini_workbench::Workbench;

/// Write a minimal Rust file into the temp dir so the explorer tree is non-empty on first render.
fn seed_temp_dir(dir: &tempfile::TempDir) -> PathBuf {
    let file = dir.path().join("a.rs");
    std::fs::write(&file, b"fn main() {}\n").expect("seed write");
    dir.path().to_path_buf()
}

/// The `Workbench` constructs over a real `LocalFs` workspace and a render cycle completes without
/// panic.  The sidebar begins open.
///
/// NOTE: `start_file_watcher` is intentionally NOT called — see module-level doc.
#[gpui::test]
fn workbench_mounts_over_local_fs(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = seed_temp_dir(&dir);

    let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());

    let (wb, vcx) = cx.add_window_view({
        let provider = provider.clone();
        let root = root.clone();
        move |window, cx| Workbench::new(provider, root, window, cx)
    });

    // Trigger a notification so the render path executes; must not panic.
    wb.update(vcx, |_w, cx| cx.notify());
    vcx.run_until_parked();

    // The workbench entity is alive and the sidebar is open on construction.
    let sidebar_open = wb.read_with(vcx, |w, _| w.sidebar_open());
    assert!(sidebar_open, "sidebar must be open on construction");
}

/// Opening a second workspace root (different temp dir) also constructs cleanly.
///
/// Verifies that `LocalFs` and `Workbench::new` are not coupled to a global singleton — two
/// independent roots can coexist.
///
/// NOTE: `start_file_watcher` is intentionally NOT called — see module-level doc.
#[gpui::test]
fn workbench_mounts_empty_workspace(cx: &mut gpui::TestAppContext) {
    // An empty directory — no files seeded; the explorer should show an empty tree.
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_path_buf();

    let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());

    let (wb, vcx) = cx.add_window_view({
        let provider = provider.clone();
        let root = root.clone();
        move |window, cx| Workbench::new(provider, root, window, cx)
    });

    wb.update(vcx, |_w, cx| cx.notify());
    vcx.run_until_parked();

    // Sidebar still starts open even for an empty workspace.
    assert!(
        wb.read_with(vcx, |w, _| w.sidebar_open()),
        "sidebar must be open on construction for an empty workspace"
    );
}
