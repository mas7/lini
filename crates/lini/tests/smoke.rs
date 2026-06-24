//! Headless smoke tests: verify that the [`Workbench`] boots over a real [`LocalFs`] workspace
//! backed by a temporary directory, renders without panic, and exposes the expected structure.
//!
//! Pixel output is validated manually (120 Hz on ProMotion).  These tests only assert that the
//! wiring constructs cleanly and that a rendered frame does not panic.
//!
//! # Why `start_file_watcher` / `start_config_watcher` are NOT called here
//!
//! Both pump methods block on their respective `recv` calls on a background thread.
//! `gpui::TestAppContext::run_until_parked` drives the deterministic executor to completion, but
//! a blocking `recv` never parks — it would cause `run_until_parked` to hang indefinitely.
//! The reconciliation logic that `start_file_watcher` feeds is covered separately in the
//! `lini-workbench` test suite.  Config hot-reload is tested by calling `reconcile_config`
//! directly with a constructed `Config` (the same seam the pump uses).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{path::PathBuf, sync::Arc};

use lini_config::{Config, DEFAULT_CONFIG_TOML};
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

// ── Task 20: boot with layered config ─────────────────────────────────────────

/// The `Workbench` boots cleanly with a real layered config loaded from a temp workspace dir.
///
/// Seeds a `.lini/config.toml` in the workspace root (workspace layer) that sets `active_theme =
/// "light"`.  Loads via `Config::load_from_dirs` with `DEFAULT_CONFIG_TOML` as the base, then
/// applies the config to the workbench via `reconcile_config`.  Asserts: no panic, sidebar
/// open, render parks — the D7 "never-panic" guarantee at the bin edge.
///
/// NOTE: neither watcher is started — see module-level doc.
#[gpui::test]
fn boot_with_layered_config_applies_cleanly(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = seed_temp_dir(&dir);

    // Seed a workspace-layer config that overrides the active theme.
    let lini_dir = root.join(".lini");
    std::fs::create_dir_all(&lini_dir).expect("create .lini dir");
    std::fs::write(lini_dir.join("config.toml"), b"active_theme = \"light\"\n")
        .expect("write workspace config.toml");

    // Load the layered config exactly as the binary does at boot.
    let (config, warnings) =
        Config::load_from_dirs(DEFAULT_CONFIG_TOML, None, Some(&lini_dir)).unwrap();
    assert!(
        warnings.is_empty(),
        "valid workspace config must yield no warnings"
    );
    assert_eq!(config.active_theme(), "light", "workspace layer must win");

    let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());

    let (wb, vcx) = cx.add_window_view({
        let provider = provider.clone();
        let root = root.clone();
        let config = config.clone();
        move |window, cx| {
            let mut wb = Workbench::new(provider, root, window, cx);
            // Apply the loaded config — mirrors the bin's boot sequence (Task 20). This workspace
            // layer sets only the theme (no keymap selector), so the keymap TOML is `None` (no fs).
            wb.reconcile_config(config, None, Vec::new(), cx);
            wb
        }
    });

    // Must not panic; sidebar open.
    wb.update(vcx, |_w, cx| cx.notify());
    vcx.run_until_parked();

    assert!(
        wb.read_with(vcx, |w, _| w.sidebar_open()),
        "sidebar must be open after layered-config boot"
    );
}

/// A deliberately malformed user/workspace TOML degrades gracefully: boot still succeeds and
/// at least one `ConfigWarning` is surfaced — the workbench still mounts (D7 never-panic guarantee).
///
/// This proves the bin-edge path: `Config::load_from_dirs` returns `Ok((config, warnings))` with
/// ≥1 warning (not `Err`) for a layer with malformed TOML.  The workbench mounts and renders.
///
/// NOTE: neither watcher is started — see module-level doc.
#[gpui::test]
fn malformed_workspace_config_degrades_gracefully(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = seed_temp_dir(&dir);

    // Seed an unparseable workspace config (NOT valid TOML).
    let lini_dir = root.join(".lini");
    std::fs::create_dir_all(&lini_dir).expect("create .lini dir");
    std::fs::write(
        lini_dir.join("config.toml"),
        b"=== this is not valid toml ===",
    )
    .expect("write malformed config.toml");

    // Load: a malformed layer is skipped with a ConfigWarning, not an Err — the result is Ok.
    let result = Config::load_from_dirs(DEFAULT_CONFIG_TOML, None, Some(&lini_dir));
    assert!(
        result.is_ok(),
        "malformed layer must not produce Err; got {result:?}"
    );
    let (config, warnings) = result.unwrap();
    assert!(
        !warnings.is_empty(),
        "malformed workspace layer must produce at least one warning"
    );
    // The defaults still apply (active_theme from DEFAULT_CONFIG_TOML is "dark").
    assert_eq!(
        config.active_theme(),
        "dark",
        "defaults survive a malformed workspace layer"
    );

    let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());

    // The workbench must still mount — D7 never-panic guarantee.
    let (wb, vcx) = cx.add_window_view({
        let provider = provider.clone();
        let root = root.clone();
        let config = config.clone();
        move |window, cx| {
            let mut wb = Workbench::new(provider, root, window, cx);
            // Malformed layer skipped → Default keymap selector → no keymap TOML, no fs read.
            wb.reconcile_config(config, None, warnings, cx);
            wb
        }
    });

    wb.update(vcx, |_w, cx| cx.notify());
    vcx.run_until_parked();

    // Workbench is alive; sidebar open.
    assert!(
        wb.read_with(vcx, |w, _| w.sidebar_open()),
        "workbench must mount even after a malformed config layer"
    );
}

/// The palette / Quick-Open / search surfaces are mounted and reachable via the workbench
/// accessors: the command registry is non-empty (palette has commands), the Quick-Open
/// entity exists, and the search-panel entity exists.
///
/// This proves D5/D10: all surfaces are mounted inside `Workbench::new` without needing the
/// config watcher or the fs watcher.
///
/// NOTE: neither watcher is started — see module-level doc.
#[gpui::test]
fn palette_quickopen_search_surfaces_are_mounted(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.bind_keys(lini_workbench::default_keymap()));

    let dir = tempfile::tempdir().expect("tempdir");
    let root = seed_temp_dir(&dir);

    let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());

    let (wb, vcx) = cx.add_window_view({
        let provider = provider.clone();
        let root = root.clone();
        move |window, cx| Workbench::new(provider, root, window, cx)
    });

    vcx.run_until_parked();

    // Assert: the Quick-Open overlay entity exists and is accessible (closed on boot).
    let qo_is_open = wb.read_with(vcx, |w, cx| w.quick_open().read(cx).is_open());
    assert!(!qo_is_open, "Quick-Open must start closed");

    // Assert: the command palette entity exists and is accessible (closed on boot).
    let palette_is_open = wb.read_with(vcx, |w, cx| w.command_palette().read(cx).is_open());
    assert!(!palette_is_open, "command palette must start closed");

    // Assert: the search panel entity exists and is accessible.
    // We access it via `search_panel()` — it is always mounted, just not focused.
    let _search_panel = wb.read_with(vcx, |w, _| w.search_panel().clone());

    // Assert: opening the palette programmatically (as cmd-k does) works — the registry is
    // non-empty so there are items to show.
    wb.update(vcx, |w, cx| w.open_command_palette(cx));
    vcx.run_until_parked();

    let palette_is_open_after = wb.read_with(vcx, |w, cx| w.command_palette().read(cx).is_open());
    assert!(
        palette_is_open_after,
        "command palette must open on open_command_palette"
    );

    // Close it cleanly.
    wb.update(vcx, |w, cx| w.open_command_palette(cx));
    vcx.run_until_parked();
    let palette_closed = wb.read_with(vcx, |w, cx| !w.command_palette().read(cx).is_open());
    assert!(
        palette_closed,
        "command palette must close on second open_command_palette"
    );
}
