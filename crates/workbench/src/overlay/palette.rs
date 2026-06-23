//! Command-palette overlay (⌘K) — when-filtered, shows keybindings (spec D10b, D5/D6, Task 18).
//!
//! ## Key type
//!
//! [`FuzzyOverlay<CommandId>`] — the opaque host key is the command id. On
//! `PickerEvent::Activate(id)` the workbench's palette subscription calls
//! [`Workbench::dispatch_palette_action`] to execute the mapped action.
//!
//! ## Items
//!
//! Items are built from `registry.list_for_palette(&context_keys)`:
//!
//! - `label` = `command.title` (matched by the fuzzy engine).
//! - `detail` = the resolved keybinding for that `CommandId` in the active `Keymap`
//!   (e.g. `"cmd-s"` for Save File) or `None` when no binding resolves.
//! - `key` = `command.id.clone()`.
//!
//! ## Keybinding resolution for the `detail` column
//!
//! [`CommandPalette::build_items`] does a reverse lookup: iterate all `Keymap` bindings,
//! take the **last** one whose `command == id` (last-layer-wins, mirroring `Keymap::resolve`),
//! and use `binding.key.to_string()` as the detail string. An empty `ContextKeys` is used for
//! the lookup because the palette shows the canonical binding, not the context-specific one.
//!
//! ## Wiring
//!
//! The workbench holds `palette: Entity<CommandPalette>` and a subscription to its inner
//! `FuzzyOverlay<CommandId>`'s `PickerEvent`. On `Activate(id)` the subscription calls
//! `Workbench::dispatch_palette_action`.

use lini_commands::{CommandId, CommandRegistry, ContextKeys, Keymap};

use crate::async_query::QueryEpoch;
use crate::overlay::{FuzzyOverlay, PickerEvent, PickerItem};
use gpui::{AppContext, Context, Entity, EventEmitter};

// ── CommandPalette ────────────────────────────────────────────────────────────

/// The command-palette host view (⌘K).
///
/// Drives a [`FuzzyOverlay<CommandId>`] with items built from the command registry,
/// `when`-filtered against the current [`ContextKeys`] snapshot, with keybinding
/// strings resolved from the [`Keymap`] as the `detail` column.
///
/// The [`Workbench`] holds this as an `Entity<CommandPalette>`, subscribes to the
/// inner overlay's [`PickerEvent`], and routes activations through
/// [`dispatch_palette_action`].
///
/// [`Workbench`]: crate::workbench::Workbench
/// [`dispatch_palette_action`]: crate::workbench::Workbench::dispatch_palette_action
pub struct CommandPalette {
    /// The inner fuzzy picker, generic over `CommandId`.
    overlay: Entity<FuzzyOverlay<CommandId>>,

    /// Outer epoch guard for the item-list rebuild (D3). Distinct from the overlay's
    /// per-query epoch: this guards the `list_for_palette` + keybinding-resolve step.
    item_epoch: QueryEpoch,

    /// Whether the palette is currently visible.
    open: bool,
}

impl CommandPalette {
    /// Construct a `CommandPalette`. Call from `cx.new(CommandPalette::new)`.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let overlay = cx.new(FuzzyOverlay::<CommandId>::new);
        Self {
            overlay,
            item_epoch: QueryEpoch::new(),
            open: false,
        }
    }

    /// Return a reference to the inner overlay entity (for subscription and render).
    pub fn overlay(&self) -> &Entity<FuzzyOverlay<CommandId>> {
        &self.overlay
    }

    /// Return `true` when the palette is currently open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open the palette with items built from `registry`, filtered by `context_keys`,
    /// with keybinding strings from `keymap` as the `detail` column.
    ///
    /// Resets the query to `""` (shows all applicable commands) and refreshes the item list.
    pub fn open_with_context(
        &mut self,
        registry: &CommandRegistry,
        keymap: &Keymap,
        context_keys: &ContextKeys,
        cx: &mut Context<Self>,
    ) {
        self.open = true;
        // Reset query so the overlay starts with all applicable commands visible.
        self.overlay.update(cx, |o, cx| o.set_query("", cx));
        self.refresh_items(registry, keymap, context_keys, cx);
        cx.notify();
    }

    /// Close the palette.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        cx.notify();
    }

    /// Build the `PickerItem<CommandId>` list from the registry + keymap and install it
    /// into the overlay. Filtered by `context_keys` (D6).
    ///
    /// Pure computation on the main thread (the command list is small — 20 or so items).
    /// The epoch guard prevents a stale install if `open_with_context` is called twice
    /// in quick succession (though in practice the item list is computed synchronously here).
    fn refresh_items(
        &mut self,
        registry: &CommandRegistry,
        keymap: &Keymap,
        context_keys: &ContextKeys,
        cx: &mut Context<Self>,
    ) {
        let _epoch = self.item_epoch.advance();

        // Build the reverse-lookup table: CommandId → canonical keystroke string.
        // We collect the LAST binding per command (last-layer-wins, same as Keymap::resolve).
        let mut key_for: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
        for binding in keymap.bindings() {
            // Overwrite on each match so the last-declared binding wins.
            key_for.insert(binding.command.as_str(), binding.key.to_string());
        }

        let commands = registry.list_for_palette(context_keys);
        let items: Vec<PickerItem<CommandId>> = commands
            .iter()
            .map(|cmd| {
                let detail = key_for.get(cmd.id.as_str()).cloned();
                PickerItem {
                    label: cmd.title.clone(),
                    detail,
                    key: cmd.id.clone(),
                }
            })
            .collect();

        self.overlay.update(cx, |o, cx| o.set_items(items, cx));
    }
}

impl EventEmitter<PickerEvent<CommandId>> for CommandPalette {}

// ── Tests ──────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use gpui::TestAppContext;
    use lini_commands::{context::keys, ContextKeys, Keymap};
    use std::{path::PathBuf, sync::Arc};

    use lini_fs::{FileSystemProvider, InMemoryFs};

    use crate::commands_setup::{
        build_dispatch_table, build_registry, CMD_EDITOR_UNDO, CMD_SAVE_FILE, CMD_TOGGLE_SIDEBAR,
    };
    use crate::workbench::Workbench;

    // ── Helpers ────────────────────────────────────────────────────────────────

    /// Build a minimal in-memory filesystem for workbench construction.
    fn seed_fs() -> Arc<InMemoryFs> {
        let fs = Arc::new(InMemoryFs::new());
        fs.create_dir(std::path::Path::new("/root")).unwrap();
        fs.write(std::path::Path::new("/root/a.rs"), b"fn a() {}")
            .unwrap();
        fs
    }

    // ── Test 1: opening the palette lists registered command titles ─────────────

    /// Opening the command palette with a default `ContextKeys` must list the always-available
    /// workbench commands (e.g. "Save File", "Toggle Sidebar").
    #[gpui::test]
    async fn palette_lists_registered_command_titles(cx: &mut TestAppContext) {
        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        // Open the palette.
        wb.update(vcx, |w, cx| w.open_command_palette(cx));
        vcx.run_until_parked();

        let palette = wb.read_with(vcx, |w, _| w.command_palette().clone());
        let scored_count = palette.read_with(vcx, |p, cx| p.overlay().read(cx).scored().len());

        assert!(
            scored_count >= 2,
            "palette must list at least 2 commands (got {scored_count})"
        );

        // The overlay's display rows must include "Save File" and "Toggle Sidebar".
        let rows = palette.read_with(vcx, |p, cx| p.overlay().read(cx).display_rows());
        let labels: Vec<&str> = rows.iter().map(|(l, _)| l.as_str()).collect();
        assert!(
            labels.contains(&"Save File"),
            "palette must include 'Save File'; got: {labels:?}"
        );
        assert!(
            labels.contains(&"Toggle Sidebar"),
            "palette must include 'Toggle Sidebar'; got: {labels:?}"
        );
    }

    // ── Test 2: typing filters the list ────────────────────────────────────────

    /// Typing "save" must reduce the scored count relative to an empty query.
    #[gpui::test]
    async fn palette_query_filters_commands(cx: &mut TestAppContext) {
        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        wb.update(vcx, |w, cx| w.open_command_palette(cx));
        vcx.run_until_parked();

        let palette = wb.read_with(vcx, |w, _| w.command_palette().clone());
        let before = palette.read_with(vcx, |p, cx| p.overlay().read(cx).scored().len());
        assert!(
            before >= 2,
            "sanity: at least 2 commands loaded before typing"
        );

        // Type "save" — should match "Save File" but reduce the count.
        palette.update(vcx, |p, cx| {
            p.overlay().update(cx, |o, cx| o.set_query("save", cx))
        });
        vcx.run_until_parked();

        let after = palette.read_with(vcx, |p, cx| p.overlay().read(cx).scored().len());
        assert!(
            after < before,
            "query 'save' must reduce scored count (before={before}, after={after})"
        );
    }

    // ── Test 3: when-filtering hides editor-gated commands ─────────────────────

    /// When `editorFocused=false`, editor-gated commands (Undo, Redo) must be absent from
    /// the palette.
    #[gpui::test]
    async fn palette_hides_editor_commands_when_no_editor_focus(cx: &mut TestAppContext) {
        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });
        vcx.run_until_parked();

        // By default, no editor is focused (the explorer is focused on first render).
        // Open the palette — editorFocused=false in the workbench context.
        wb.update(vcx, |w, cx| w.open_command_palette(cx));
        vcx.run_until_parked();

        let palette = wb.read_with(vcx, |w, _| w.command_palette().clone());
        let rows = palette.read_with(vcx, |p, cx| p.overlay().read(cx).display_rows());
        let labels: Vec<&str> = rows.iter().map(|(l, _)| l.as_str()).collect();

        assert!(
            !labels.contains(&"Undo"),
            "Undo must be absent when editorFocused=false; labels: {labels:?}"
        );
        assert!(
            !labels.contains(&"Redo"),
            "Redo must be absent when editorFocused=false; labels: {labels:?}"
        );
    }

    // ── Test 4: when-filtering shows editor-gated commands when editor is focused ─

    /// When `editorFocused=true`, Undo and Redo must appear in the palette.
    #[gpui::test]
    async fn palette_shows_editor_commands_when_editor_focused(cx: &mut TestAppContext) {
        use crate::explorer::ExplorerEvent;

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });
        vcx.run_until_parked();

        // Open a file so the workbench sets editorFocused=true.
        let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
        explorer.update(vcx, |_, cx| {
            cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/root/a.rs")));
        });
        vcx.run_until_parked();

        // Verify editorFocused is set.
        wb.read_with(vcx, |w, _| {
            assert!(
                w.context_keys().get(keys::EDITOR_FOCUSED),
                "editorFocused must be set after opening a file"
            );
        });

        // Open the palette.
        wb.update(vcx, |w, cx| w.open_command_palette(cx));
        vcx.run_until_parked();

        let palette = wb.read_with(vcx, |w, _| w.command_palette().clone());
        let rows = palette.read_with(vcx, |p, cx| p.overlay().read(cx).display_rows());
        let labels: Vec<&str> = rows.iter().map(|(l, _)| l.as_str()).collect();

        assert!(
            labels.contains(&"Undo"),
            "Undo must appear when editorFocused=true; labels: {labels:?}"
        );
        assert!(
            labels.contains(&"Redo"),
            "Redo must appear when editorFocused=true; labels: {labels:?}"
        );
    }

    // ── Test 5: detail column shows keybinding from the keymap ─────────────────

    /// The detail column must show the resolved keybinding string for a command
    /// that has one in the bundled keymap (e.g. "Save File" → "cmd-s").
    #[gpui::test]
    async fn palette_detail_shows_keybinding(cx: &mut TestAppContext) {
        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        wb.update(vcx, |w, cx| w.open_command_palette(cx));
        vcx.run_until_parked();

        let palette = wb.read_with(vcx, |w, _| w.command_palette().clone());
        let rows = palette.read_with(vcx, |p, cx| p.overlay().read(cx).display_rows());

        // Find the "Save File" row and check its keybinding detail.
        let save_row = rows.iter().find(|(label, _)| label == "Save File");
        assert!(
            save_row.is_some(),
            "palette must have a 'Save File' row; got: {rows:?}"
        );
        let detail = &save_row.unwrap().1;
        // The bundled default keymap binds cmd-s to workbench.saveFile.
        assert_eq!(
            detail.as_deref(),
            Some("cmd-s"),
            "Save File detail must be 'cmd-s' (from the bundled keymap); got: {detail:?}"
        );
    }

    // ── Test 6: activate → dispatch runs the mapped action ─────────────────────

    /// Activating "Toggle Sidebar" via the palette's overlay must flip `sidebar_open`.
    #[gpui::test]
    async fn palette_activate_toggle_sidebar_flips_sidebar(cx: &mut TestAppContext) {
        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        let initial_sidebar_open = wb.read_with(vcx, |w, _| w.sidebar_open());
        assert!(initial_sidebar_open, "sidebar must start open");

        wb.update(vcx, |w, cx| w.open_command_palette(cx));
        vcx.run_until_parked();

        // Inject a direct Activate event for ToggleSidebar into the inner overlay.
        let palette = wb.read_with(vcx, |w, _| w.command_palette().clone());
        palette
            .read_with(vcx, |p, _| p.overlay().clone())
            .update(vcx, |_o, cx| {
                cx.emit(crate::overlay::PickerEvent::Activate(
                    lini_commands::CommandId::from_static(CMD_TOGGLE_SIDEBAR),
                ));
            });
        vcx.run_until_parked();

        let after = wb.read_with(vcx, |w, _| w.sidebar_open());
        assert!(
            !after,
            "sidebar_open must flip from true→false after ToggleSidebar palette activation"
        );
    }

    // ── Test 7: activate → SaveFile → save path is observable ──────────────────

    /// Activating "Save File" from the palette must invoke the save path (same as cmd-s).
    /// We open a file, make it dirty, then activate the palette command and assert the
    /// document becomes clean after parking.
    #[gpui::test]
    async fn palette_activate_save_file_saves_active_doc(cx: &mut TestAppContext) {
        use lini_text::{Origin, Transaction};

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });
        vcx.run_until_parked();

        // Open a.rs.
        let store = wb.read_with(vcx, |w, _| w.store().clone());
        let doc = store.update(vcx, |s, cx| {
            s.open(std::path::Path::new("/root/a.rs"), cx).unwrap()
        });

        // Register the file as the focused active path by opening it in the split.
        let splits = wb.read_with(vcx, |w, _| w.splits().clone());
        splits.update_in(vcx, |sv, window, cx| {
            sv.open_in_focused(std::path::Path::new("/root/a.rs"), window, cx)
                .unwrap();
        });
        vcx.run_until_parked();

        // Make the document dirty.
        doc.update(vcx, |d, _| {
            let len = d.snapshot().len_bytes();
            let tx = Transaction::edit(len, len..len, "// test", Origin::Type).unwrap();
            d.apply(tx).unwrap();
        });
        assert!(
            doc.read_with(vcx, |d, _| d.is_dirty()),
            "doc must be dirty after edit"
        );

        // Open the palette and emit Activate(workbench.saveFile).
        wb.update(vcx, |w, cx| w.open_command_palette(cx));
        vcx.run_until_parked();

        let palette = wb.read_with(vcx, |w, _| w.command_palette().clone());
        palette
            .read_with(vcx, |p, _| p.overlay().clone())
            .update(vcx, |_o, cx| {
                cx.emit(crate::overlay::PickerEvent::Activate(
                    lini_commands::CommandId::from_static(CMD_SAVE_FILE),
                ));
            });
        vcx.run_until_parked();

        assert!(
            !doc.read_with(vcx, |d, _| d.is_dirty()),
            "document must be clean after Save File palette activation"
        );
    }

    // ── Test 8: pure registry/dispatch table coverage ──────────────────────────

    /// Headless (no GPUI): the bundled registry resolves keybindings from the default keymap.
    #[test]
    fn palette_items_have_keybinding_details_for_known_commands() {
        let registry = build_registry();
        let _table = build_dispatch_table();
        let ctx = ContextKeys::new();
        let (keymap, errors) = Keymap::parse_layered(&[lini_commands::DEFAULT_KEYMAP_TOML]);
        assert!(
            errors.is_empty(),
            "bundled keymap must parse cleanly: {errors:?}"
        );

        // Build the reverse lookup: CommandId → keystroke string.
        let mut key_for: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
        for binding in keymap.bindings() {
            key_for.insert(binding.command.as_str(), binding.key.to_string());
        }

        let commands = registry.list_for_palette(&ctx);
        // Find "workbench.saveFile" and check its keybinding.
        let save = commands
            .iter()
            .find(|c| c.id.as_str() == CMD_SAVE_FILE)
            .expect("workbench.saveFile must be in the palette");
        let detail = key_for.get(save.id.as_str());
        assert_eq!(
            detail.map(|s| s.as_str()),
            Some("cmd-s"),
            "workbench.saveFile must resolve to 'cmd-s' in the bundled keymap"
        );

        // "editor.undo" must NOT appear in palette when no editor focus.
        let undo = commands.iter().find(|c| c.id.as_str() == CMD_EDITOR_UNDO);
        assert!(
            undo.is_none(),
            "editor.undo must be absent from palette with empty ContextKeys"
        );
    }
}
