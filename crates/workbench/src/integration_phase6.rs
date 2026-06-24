//! Phase-6 extension-host definition-of-done gate (design §4.6).
//!
//! The acceptance proof for the "built-ins are contributions too" change: the themes and commands
//! present AFTER the registry-driven populate are byte-for-byte the same as the pre-change oracle.
//! The pure-state portion (theme/command parity) lives as headless `lini-extension` unit tests
//! (`no_theme_drift_vs_bundled_oracle` / `no_command_drift_vs_handwritten_oracle`); THIS gate pins
//! the END-TO-END property: an assembled `Workbench`, constructed through the registry-injected
//! `new_with_registry` seam the binary uses, lists the same always-available built-ins as before —
//! and the editor-gated ones stay absent with no focus context (no `when` drift).
//!
//! As in the other Phase-6/5.1 gates this runs in the NORMAL `cargo xtask check` (it asserts
//! internal state via the crate's `#[cfg(test)]` accessors, never pixels) and never starts the live
//! fs/config watcher.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::TestAppContext;
use lini_fs::{FileSystemProvider, InMemoryFs};

use crate::Workbench;

/// Build an `InMemoryFs` rooted at `/proj` (the hermetic, disk-free workspace seam — mirrors the
/// `integration_phase5_1` harness).
fn seed_proj() -> Arc<InMemoryFs> {
    let fs = Arc::new(InMemoryFs::new());
    fs.create_dir(Path::new("/proj")).unwrap();
    fs
}

// ════════════════════════════════════════════════════════════════════════════════
// §4.6 — built-ins-as-contributions: zero theme/command drift, end-to-end.
// ════════════════════════════════════════════════════════════════════════════════

/// §4.6 (the no-drift acceptance proof). Themes: the registry path yields exactly the bundled
/// `dark` + `light` names with no warnings. Commands: an assembled `Workbench` built through the
/// registry-injected `new_with_registry` seam lists the always-available built-ins
/// (`workbench.saveFile`, `workbench.commandPalette`) and OMITS the editor-gated `editor.undo` with
/// no focus context (proving the `when` clauses survived the contribution round-trip unchanged).
#[gpui::test]
fn built_ins_as_contributions_no_drift(cx: &mut TestAppContext) {
    use lini_extension::builtins::{
        builtin_registry, command_registry_from_contributions, theme_set_from_contributions,
    };

    // Themes: the registry path yields exactly the bundled names, warning-free. `reg.themes()`
    // returns borrows; the populate fn takes owned values, so collect+clone.
    let reg = builtin_registry();
    let theme_contribs: Vec<_> = reg.themes().into_iter().cloned().collect();
    let (theme_set, tw) = theme_set_from_contributions(&theme_contribs);
    assert!(tw.is_empty(), "built-in themes must parse cleanly: {tw:?}");
    assert!(theme_set.themes().contains_key("dark"), "dark present");
    assert!(theme_set.themes().contains_key("light"), "light present");

    // Commands: assemble a workbench from the registry-populated command set (the binary's seam).
    let command_contribs: Vec<_> = reg.commands().into_iter().cloned().collect();
    let (command_registry, cw) = command_registry_from_contributions(&command_contribs);
    assert!(cw.is_empty(), "built-in `when` clauses must parse: {cw:?}");

    let provider: Arc<dyn FileSystemProvider> = seed_proj();
    let (wb, vcx) = cx.add_window_view(|window, cx| {
        Workbench::new_with_registry(
            provider,
            PathBuf::from("/proj"),
            command_registry,
            window,
            cx,
        )
    });
    vcx.run_until_parked();

    wb.read_with(vcx, |wb, _| {
        let ctx = lini_commands::ContextKeys::new();
        let ids: Vec<&str> = wb
            .command_registry()
            .list_for_palette(&ctx)
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert!(
            ids.contains(&"workbench.saveFile"),
            "the always-available Save File built-in must list"
        );
        assert!(
            ids.contains(&"workbench.commandPalette"),
            "the always-available Command Palette built-in must list"
        );
        // editor.undo is editor-gated → absent with no focus context (no drift in `when`).
        assert!(
            !ids.contains(&"editor.undo"),
            "editor.undo is editor-gated and must stay hidden with no focus context"
        );
    });
}
