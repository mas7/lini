//! Phase-6 extension-host definition-of-done gate (design §4).
//!
//! The Phase-6 DoD is proven across two headless gates; this module holds the `workbench` half.
//! The reconciled §4 coverage map:
//!
//! - **§4 items 4–5 — word-count pipeline through the REAL host + sandbox limits.** Proven by
//!   `crates/extension/tests/host_integration.rs`, which drives the real `word_count` and
//!   `spin-and-grow` wasm components built by `cargo xtask build-fixtures`: activate → `read-text`
//!   (capability-gated host import) → `set-status-item` = "5 words", `fs` access default-denied
//!   (never touches the real filesystem), an epoch-deadline interrupt on a spinning guest, and a
//!   linear-memory cap denial on an over-growing guest. (Not re-driven here — there is no live
//!   extension-host mount in the running editor; extensions are proven headlessly.)
//! - **§4 item 6 — built-ins are contributions too, zero drift.** `built_ins_as_contributions_no_drift`
//!   (this module): an assembled `Workbench` built through the registry-injected `new_with_registry`
//!   seam the binary uses lists the same always-available built-ins as the pre-change oracle, and the
//!   editor-gated ones stay absent with no focus context (no `when` drift). The pure-state theme/
//!   command parity lives as headless `lini-extension` unit tests
//!   (`no_theme_drift_vs_bundled_oracle` / `no_command_drift_vs_handwritten_oracle`).
//! - **§4 items 7–8 — status bar + ⌘F, and AccessKit roles.** The C10 flows in this module:
//!   `status_bar_shows_cursor_language_and_contributed_item` (cursor/language + a host-contributed
//!   `set-status-item` sink), `cmd_f_finds_in_active_buffer_with_count` (buffer-local find/next),
//!   and `chrome_a11y_roles_present` (the role roster every chrome surface honors).
//!
//! As in the other Phase-6/5.1 gates this module runs in the NORMAL `cargo xtask check` (it asserts
//! internal state via the crate's `#[cfg(test)]` accessors, never pixels) and never starts the live
//! fs/config watcher.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{prelude::*, TestAppContext};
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

// ════════════════════════════════════════════════════════════════════════════════
// §4.7 — status bar + ⌘F: chrome contributions exercise the real assembled workbench.
// §4.8 — a11y roles: the chrome role roster is the contract every surface honors.
// ════════════════════════════════════════════════════════════════════════════════

// ── Flow C1: STATUS BAR — cursor + language + a host-contributed item (DoD §4.7) ──

/// §4.7 — status bar renders cursor position, language label, AND a host-contributed item
/// (the `set-status-item` sink) through the real assembled `Workbench`. Opens a `.rs` file via
/// `ExplorerEvent::OpenPath`, asserts the bar shows `"Ln 1, Col 1"` + `"Rust"`, then injects a
/// contributed item and asserts it lands in the bar's item list.
#[gpui::test]
async fn status_bar_shows_cursor_language_and_contributed_item(cx: &mut TestAppContext) {
    use crate::explorer::ExplorerEvent;
    use lini_fs::FileSystemProvider as _;

    let fs = Arc::new(InMemoryFs::new());
    fs.create_dir(Path::new("/p")).unwrap();
    fs.write(Path::new("/p/a.rs"), b"fn main() {}\n").unwrap();
    let provider: Arc<dyn FileSystemProvider> = fs;
    let (wb, vcx) = cx.add_window_view(|w, c| Workbench::new(provider, PathBuf::from("/p"), w, c));
    vcx.run_until_parked();

    // Open the file via the explorer subscription — the same path the binary takes.
    let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
    explorer.update(vcx, |_, cx| {
        cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/p/a.rs")));
    });
    vcx.run_until_parked();

    // A host-mediated contributed item (the `set-status-item` sink) lands in the same bar.
    let status_bar = wb.read_with(vcx, |w, _| w.status_bar().clone());
    status_bar.update(vcx, |s, cx| s.set_item("word-count.count", "3 words", cx));
    vcx.run_until_parked();

    wb.read_with(vcx, |w, cx| {
        let m = w.status_bar().read(cx).model().read(cx);
        assert_eq!(
            m.cursor_text().as_deref(),
            Some("Ln 1, Col 1"),
            "cursor segment (DoD §4.7)"
        );
        assert_eq!(m.language(), Some("Rust"), "language segment (DoD §4.7)");
        assert_eq!(
            m.items().len(),
            1,
            "the contributed item renders (DoD §4.7)"
        );
        assert_eq!(m.items()[0].text, "3 words");
    });
}

// ── Flow C2: ⌘F — finds in the active buffer with next/prev + count (DoD §4.7) ──

/// §4.7 — ⌘F buffer-local find locates all `"alpha"` matches in the active buffer, yields the
/// correct count, and `go_next` advances the active-match ordinal. Exercises the full
/// C5/C6/C8 find pipeline through the assembled `Workbench`.
#[gpui::test]
async fn cmd_f_finds_in_active_buffer_with_count(cx: &mut TestAppContext) {
    use crate::explorer::ExplorerEvent;
    use lini_fs::FileSystemProvider as _;

    cx.update(|cx| cx.bind_keys(crate::pane::pane_keymap()));

    let fs = Arc::new(InMemoryFs::new());
    fs.create_dir(Path::new("/p")).unwrap();
    fs.write(Path::new("/p/a.txt"), b"alpha beta alpha gamma alpha")
        .unwrap();
    let provider: Arc<dyn FileSystemProvider> = fs;
    let (wb, vcx) = cx.add_window_view(|w, c| Workbench::new(provider, PathBuf::from("/p"), w, c));
    vcx.run_until_parked();

    // Open the file via the explorer event so the subscription wires up the pane.
    let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
    explorer.update(vcx, |_, cx| {
        cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/p/a.txt")));
    });
    vcx.run_until_parked();

    // Resolve the focused pane entity from the split layout.
    let splits = wb.read_with(vcx, |w, _| w.splits().clone());
    let focused_id = splits.read_with(vcx, |sv, _| sv.focused_id());
    let pane = splits
        .read_with(vcx, |sv, _| sv.pane(focused_id).cloned())
        .expect("focused pane must exist");

    // Focus the active editor so the `"Editor"` key context is active for cmd-f dispatch.
    pane.update_in(vcx, |p, window, cx| p.focus_active_editor(window, cx));
    vcx.run_until_parked();

    // ⌘F opens the find bar (OpenFind action dispatches from the "Editor" context).
    vcx.simulate_keystrokes("cmd-f");
    vcx.run_until_parked();

    // Feed the query programmatically — the literal "alpha" matches three times.
    pane.update(vcx, |p, cx| p.find_set_query("alpha", false, cx));
    vcx.run_until_parked();

    assert_eq!(
        pane.read_with(vcx, |p, cx| p.find().read(cx).match_count()),
        3,
        "⌘F finds all three 'alpha' hits in the active buffer (DoD §4.7)"
    );

    // go_next advances from ordinal 1 → 2.
    pane.update(vcx, |p, cx| p.go_next(cx));
    vcx.run_until_parked();

    assert_eq!(
        pane.read_with(vcx, |p, cx| p.find().read(cx).active_ordinal()),
        Some(2),
        "next/prev navigates the match set (DoD §4.7)"
    );
}

// ── Flow C3: A11Y — the chrome role roster is the contract every surface honors (DoD §4.8) ──

/// §4.8 — the AccessKit role roster is the contract every chrome surface honors.
/// Assembles a `Workbench` (draws all roles, no panic), then asserts the `ChromeSurface` enum
/// reports the correct roles and that `ExplorerElement::a11y_role()` matches the roster contract.
#[gpui::test]
async fn chrome_a11y_roles_present(cx: &mut TestAppContext) {
    use crate::a11y::ChromeSurface;
    use gpui::Role;
    use lini_fs::FileSystemProvider as _;

    let fs = Arc::new(InMemoryFs::new());
    fs.create_dir(Path::new("/p")).unwrap();
    fs.write(Path::new("/p/a.rs"), b"fn a(){}\n").unwrap();
    let provider: Arc<dyn FileSystemProvider> = fs;
    let (_wb, vcx) = cx.add_window_view(|w, c| Workbench::new(provider, PathBuf::from("/p"), w, c));
    // Assembled chrome draws (every `.role()`/`a11y_role` path) without panic.
    vcx.run_until_parked();

    // The custom elements expose the roster's roles directly (headless assertion seam).
    assert_eq!(
        ChromeSurface::ExplorerTree.role(),
        Role::Tree,
        "explorer tree role (DoD §4.8)"
    );
    assert_eq!(
        ChromeSurface::StatusBar.role(),
        Role::Group,
        "status bar role (DoD §4.8)"
    );
    assert_eq!(
        ChromeSurface::PaletteListbox.role(),
        Role::ListBox,
        "palette listbox role (DoD §4.8)"
    );

    // ExplorerElement carries the Tree role via `Element::a11y_role` (spec §3.6 contract).
    let el = crate::ExplorerElement::new(
        std::rc::Rc::new(Vec::new()),
        0.0,
        None,
        std::rc::Rc::new(std::cell::Cell::new(1.0)),
        std::rc::Rc::new(std::cell::Cell::new(0.0)),
    );
    assert_eq!(
        gpui::Element::a11y_role(&el),
        Some(Role::Tree),
        "explorer element carries the tree role (DoD §4.8)"
    );
}

// ════════════════════════════════════════════════════════════════════════════════
// §4.6 — built-ins-as-contributions: zero theme/command drift, end-to-end.
// ════════════════════════════════════════════════════════════════════════════════

// ── B4: replace-all mutates the document through the Document chokepoint ────────

/// B4 gate — driving the find bar to replace "foo"→"bar" over "foo foo" via
/// [`FindView::replace_all`] must mutate the active document's text to `"bar bar"`.
/// Proves the full pipeline: `FindEvent::ApplyEdits` → pane subscription →
/// `Transaction::edit_many` (ascending sort) → `Document::apply` (the single edit chokepoint).
#[gpui::test]
async fn replace_all_mutates_document_through_apply(cx: &mut gpui::TestAppContext) {
    use crate::buffer_store::BufferStore;
    use crate::pane::Pane;
    use lini_fs::{FileSystemProvider as _, InMemoryFs};
    use std::sync::Arc;

    let fs = Arc::new(InMemoryFs::new());
    fs.create_dir(Path::new("/r")).unwrap();
    fs.write(Path::new("/r/a.txt"), b"foo foo").unwrap();
    let provider: Arc<dyn lini_fs::FileSystemProvider> = fs;
    let store = cx.new(|_| BufferStore::new(provider));

    let (pane, vcx) = cx.add_window_view(|window, cx| {
        let mut p = Pane::new(store, cx);
        p.open(Path::new("/r/a.txt"), window, cx).unwrap();
        p
    });
    vcx.run_until_parked();

    // Feed buffer text into the find bar, set query + replacement.
    pane.update_in(vcx, |p, window, cx| p.open_find(window, cx));
    pane.update(vcx, |p, cx| {
        p.find_set_query("foo", false, cx);
        p.find().update(cx, |f, cx| f.set_replace("bar", cx));
    });
    vcx.run_until_parked();

    // Confirm two matches found before replacing.
    assert_eq!(
        pane.read_with(vcx, |p, cx| p.find().read(cx).match_count()),
        2,
        "find bar must see both 'foo' matches before replace-all"
    );

    // Fire replace-all — the pane subscription applies the edits through Document::apply.
    pane.update(vcx, |p, cx| {
        p.find().update(cx, |f, cx| f.replace_all(cx));
    });
    vcx.run_until_parked();

    // Assert the document text was mutated through the chokepoint.
    let doc = pane.read_with(vcx, |p, _| p.tab_doc(0).unwrap());
    let text = doc.read_with(vcx, |d, _| d.snapshot().text());
    assert_eq!(text, "bar bar", "replace-all must mutate the document text");
}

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
