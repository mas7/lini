//! Built-in palette command registry and workbench-side dispatch table (Task 18, Phase 5).
//!
//! ## What is registered (and why)
//!
//! The palette shows commands that are **invocable by name** — actions the user intentionally
//! triggers once (open a file, toggle a panel, save, split a pane). Excluded from the palette:
//!
//! - Raw cursor-motion primitives (`editor.moveLeft`, `editor.moveRight`, `editor.moveUp`, …)
//!   and their selection variants. These are always bound via keystrokes; surfacing 21 entries
//!   labeled "Move Left" / "Select to End of Line" / … would drown the palette in noise without
//!   adding discoverability value. They remain **commands** (the keymap routes through them) — they
//!   are simply not registered in the palette set. This is consistent with D5: "everything is a
//!   command bound via the keymap; not everything need appear in the palette."
//! - `editor.insertNewline` and the other raw insertion primitives (same reasoning).
//! - Explorer modal operations (`explorer.newFile`, `explorer.newFolder`, `explorer.rename`) are
//!   not included because they require follow-up name input — dispatching them as one-shot actions
//!   would do nothing useful without the modal. They are accessible via the explorer panel directly.
//!
//! ## Dispatch
//!
//! The palette receives a `CommandId` on activation. It cannot dispatch a gpui `Action` directly
//! because `Box<dyn gpui::Action>` is not object-safe for cloning. Instead, the workbench holds a
//! [`DispatchTable`] mapping each `CommandId` → a [`PaletteAction`] enum variant that the workbench
//! pattern-matches to call the appropriate handler. This keeps all mutable gpui state in the
//! workbench and this module free of gpui lifetimes.
//!
//! ## `when` guards used in this module
//!
//! - No `when` / `None` → always available in the palette.
//! - `WhenClause::Key("editorFocused")` → only shown when an editor pane has focus.

use std::collections::HashMap;

use lini_commands::{CommandId, CommandRegistry};

// ── Command ids (named constants — no magic strings) ─────────────────────────

/// `workbench.saveFile` — save the active file (⌘S).
pub const CMD_SAVE_FILE: &str = "workbench.saveFile";
/// `workbench.toggleSidebar` — show / hide the file-explorer sidebar (⌘B).
pub const CMD_TOGGLE_SIDEBAR: &str = "workbench.toggleSidebar";
/// `workbench.quickOpen` — open the fuzzy file / symbol picker (⌘P).
pub const CMD_QUICK_OPEN: &str = "workbench.quickOpen";
/// `workbench.commandPalette` — open the command palette itself (⌘K).
pub const CMD_COMMAND_PALETTE: &str = "workbench.commandPalette";
/// `workbench.focusSearch` — move focus to the project-wide search panel (⌘⇧F).
pub const CMD_FOCUS_SEARCH: &str = "workbench.focusSearch";
/// `splits.splitRight` — split the active pane to the right (⌘\).
pub const CMD_SPLIT_RIGHT: &str = "splits.splitRight";
/// `splits.splitDown` — split the active pane downward (⌘⇧\).
pub const CMD_SPLIT_DOWN: &str = "splits.splitDown";
/// `splits.closePane` — close the active pane (⌘⌥W).
pub const CMD_CLOSE_PANE: &str = "splits.closePane";
/// `pane.closeActiveTab` — close the active tab in the focused pane (⌘W).
pub const CMD_CLOSE_ACTIVE_TAB: &str = "pane.closeActiveTab";
/// `editor.undo` — undo the last edit (⌘Z), gated on `editorFocused`.
pub const CMD_EDITOR_UNDO: &str = "editor.undo";
/// `editor.redo` — redo the last undone edit (⌘⇧Z), gated on `editorFocused`.
pub const CMD_EDITOR_REDO: &str = "editor.redo";
/// `editor.cut` — cut the selection (or caret line) to the clipboard (⌘X), gated on `editorFocused`.
pub const CMD_EDITOR_CUT: &str = "editor.cut";
/// `editor.copy` — copy the selection (or caret line) to the clipboard (⌘C), gated on `editorFocused`.
pub const CMD_EDITOR_COPY: &str = "editor.copy";
/// `editor.paste` — paste clipboard text over the selection (⌘V), gated on `editorFocused`.
pub const CMD_EDITOR_PASTE: &str = "editor.paste";
/// `editor.selectAll` — select the entire document (⌘A), gated on `editorFocused`.
pub const CMD_EDITOR_SELECT_ALL: &str = "editor.selectAll";
/// `explorer.delete` — delete the selected entry in the explorer (Delete / Backspace).
pub const CMD_EXPLORER_DELETE: &str = "explorer.delete";
/// `pane.openFind` — open the buffer-local find bar (⌘F), gated on `editorFocused`.
pub const CMD_OPEN_FIND: &str = "pane.openFind";
/// `pane.findNext` — advance to the next find match (Enter), gated on `findFocused`.
pub const CMD_FIND_NEXT: &str = "pane.findNext";
/// `pane.findPrev` — move to the previous find match (Shift-Enter), gated on `findFocused`.
pub const CMD_FIND_PREV: &str = "pane.findPrev";
/// `pane.findDismiss` — close the find bar (Escape), gated on `findFocused`.
pub const CMD_FIND_DISMISS: &str = "pane.findDismiss";
/// `editor.jumpToBracket` — jump the caret to the matching bracket (gated on `editorFocused`).
pub const CMD_JUMP_TO_BRACKET: &str = "editor.jumpToBracket";
/// `editor.selectToBracket` — extend the selection to the matching bracket (gated on `editorFocused`).
pub const CMD_SELECT_TO_BRACKET: &str = "editor.selectToBracket";
/// `pane.replace` — replace the active find match (gated on `findFocused`; no default binding).
pub const CMD_REPLACE: &str = "pane.replace";
/// `pane.replaceAll` — replace all find matches (gated on `findFocused`; no default binding).
pub const CMD_REPLACE_ALL: &str = "pane.replaceAll";
/// `pane.toggleReplace` — toggle the replace input row in the find bar (gated on `editorFocused`;
/// no default binding).
pub const CMD_TOGGLE_REPLACE: &str = "pane.toggleReplace";

// ── Registry builder ──────────────────────────────────────────────────────────

/// Build the [`CommandRegistry`] of built-in palette-visible commands.
///
/// Registration order defines the default palette ordering (always-available
/// workbench commands first, then splits/pane, then editor-gated, then explorer).
///
/// This is a thin shim over the extension crate's built-in command contributions
/// ([`command_contributions`] → [`command_registry_from_contributions`]) so the running
/// editor's palette metadata flows *through* the contribution registry. The `CMD_*` id
/// constants and [`build_dispatch_table`] remain the workbench's source of truth for
/// dispatch; only the registry *metadata* (id, title, `when`) now comes from contributions.
///
/// [`command_contributions`]: lini_extension::builtins::command_contributions
/// [`command_registry_from_contributions`]: lini_extension::builtins::command_registry_from_contributions
pub fn build_registry() -> CommandRegistry {
    let (registry, warnings) = lini_extension::builtins::command_registry_from_contributions(
        &lini_extension::builtins::command_contributions(),
    );
    for w in &warnings {
        // Built-in contributions are statically valid; a warning here is a build-time regression.
        debug_assert!(false, "built-in command contribution warning: {w}");
        eprintln!("[lini-workbench] built-in command contribution warning: {w}");
    }
    registry
}

// ── Dispatch table ─────────────────────────────────────────────────────────────

/// The workbench action that a palette command fires.
///
/// Using an enum instead of `Box<dyn Fn>` makes the table inspectable, satisfies the
/// charter's `no unwrap` constraint cleanly, and avoids any object-safety concerns.
/// The workbench's [`dispatch_palette_action`] matches on the variant and calls the
/// appropriate handler.
///
/// [`dispatch_palette_action`]: crate::workbench::Workbench::dispatch_palette_action
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    /// Toggle the sidebar visibility.
    ToggleSidebar,
    /// Save the active file.
    SaveFile,
    /// Open the fuzzy Quick-Open overlay.
    ToggleQuickOpen,
    /// Open / close the command palette.
    ToggleCommandPalette,
    /// Give focus to the search panel.
    FocusSearch,
    /// Split the focused pane to the right.
    SplitRight,
    /// Split the focused pane downward.
    SplitDown,
    /// Close the focused pane.
    ClosePane,
    /// Close the active tab in the focused pane.
    CloseActiveTab,
    /// Undo the last edit in the focused editor.
    EditorUndo,
    /// Redo the last undone edit in the focused editor.
    EditorRedo,
    /// Cut the selection (or caret line) from the focused editor to the clipboard.
    EditorCut,
    /// Copy the selection (or caret line) from the focused editor to the clipboard.
    EditorCopy,
    /// Paste clipboard text over the selection in the focused editor.
    EditorPaste,
    /// Select the entire document in the focused editor.
    EditorSelectAll,
    /// Delete the selected entry in the explorer.
    ExplorerDelete,
    /// Open the buffer-local find bar over the focused pane's active editor.
    OpenFind,
    /// Advance the focused pane's find bar to the next match.
    FindNext,
    /// Move the focused pane's find bar to the previous match.
    FindPrev,
    /// Dismiss the focused pane's find bar.
    FindDismiss,
    /// Jump the caret to the matching bracket in the focused editor.
    JumpToBracket,
    /// Extend the selection to the matching bracket in the focused editor.
    SelectToBracket,
    /// Replace the active find match in the focused pane's find bar.
    Replace,
    /// Replace all find matches in the focused pane's find bar.
    ReplaceAll,
    /// Toggle the replace input row in the focused pane's find bar.
    ToggleReplace,
}

/// A lookup table from [`CommandId`] to the workbench action it should fire.
///
/// Built once at workbench startup via [`build_dispatch_table`]. On palette activation
/// the workbench calls [`DispatchTable::get`] and pattern-matches the returned
/// [`PaletteAction`] variant.
#[derive(Debug, Default)]
pub struct DispatchTable {
    inner: HashMap<CommandId, PaletteAction>,
}

impl DispatchTable {
    /// Look up the action for a `CommandId`. Returns `None` when the id is not
    /// in the table (unknown / extension command).
    pub fn get(&self, id: &CommandId) -> Option<&PaletteAction> {
        self.inner.get(id)
    }
}

/// Build the [`DispatchTable`] that maps each palette `CommandId` to its [`PaletteAction`].
///
/// The table covers exactly the commands registered by [`build_registry`].
pub fn build_dispatch_table() -> DispatchTable {
    let mut t = DispatchTable::default();
    let mut ins = |id: &'static str, act: PaletteAction| {
        t.inner.insert(CommandId::from_static(id), act);
    };

    ins(CMD_SAVE_FILE, PaletteAction::SaveFile);
    ins(CMD_TOGGLE_SIDEBAR, PaletteAction::ToggleSidebar);
    ins(CMD_QUICK_OPEN, PaletteAction::ToggleQuickOpen);
    ins(CMD_COMMAND_PALETTE, PaletteAction::ToggleCommandPalette);
    ins(CMD_FOCUS_SEARCH, PaletteAction::FocusSearch);
    ins(CMD_SPLIT_RIGHT, PaletteAction::SplitRight);
    ins(CMD_SPLIT_DOWN, PaletteAction::SplitDown);
    ins(CMD_CLOSE_PANE, PaletteAction::ClosePane);
    ins(CMD_CLOSE_ACTIVE_TAB, PaletteAction::CloseActiveTab);
    ins(CMD_EDITOR_UNDO, PaletteAction::EditorUndo);
    ins(CMD_EDITOR_REDO, PaletteAction::EditorRedo);
    ins(CMD_EDITOR_CUT, PaletteAction::EditorCut);
    ins(CMD_EDITOR_COPY, PaletteAction::EditorCopy);
    ins(CMD_EDITOR_PASTE, PaletteAction::EditorPaste);
    ins(CMD_EDITOR_SELECT_ALL, PaletteAction::EditorSelectAll);
    ins(CMD_EXPLORER_DELETE, PaletteAction::ExplorerDelete);
    ins(CMD_OPEN_FIND, PaletteAction::OpenFind);
    ins(CMD_FIND_NEXT, PaletteAction::FindNext);
    ins(CMD_FIND_PREV, PaletteAction::FindPrev);
    ins(CMD_FIND_DISMISS, PaletteAction::FindDismiss);
    ins(CMD_JUMP_TO_BRACKET, PaletteAction::JumpToBracket);
    ins(CMD_SELECT_TO_BRACKET, PaletteAction::SelectToBracket);
    ins(CMD_REPLACE, PaletteAction::Replace);
    ins(CMD_REPLACE_ALL, PaletteAction::ReplaceAll);
    ins(CMD_TOGGLE_REPLACE, PaletteAction::ToggleReplace);

    t
}

// ── Tests ──────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use lini_commands::{context::keys, ContextKeys};

    use super::*;

    // ── Registry: backed by the contribution registry (shim parity) ─────────────

    /// `build_registry` is now a thin shim over the extension crate's built-in command
    /// contributions. This freezes the exact `(id, title, when.is_some())` rows in order so
    /// the contribution-backed path stays byte-for-byte identical to the hand-written set it
    /// replaced — any drift (added/removed/reordered/retitled command) trips this test.
    #[test]
    fn build_registry_is_backed_by_contributions_unchanged() {
        let reg = build_registry();
        let rows: Vec<(&str, &str, bool)> = reg
            .all()
            .map(|c| (c.id.as_str(), c.title.as_str(), c.when.is_some()))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("workbench.saveFile", "Save File", false),
                ("workbench.toggleSidebar", "Toggle Sidebar", false),
                ("workbench.quickOpen", "Quick Open\u{2026}", false),
                ("workbench.commandPalette", "Command Palette\u{2026}", false),
                ("workbench.focusSearch", "Search in Files", false),
                ("splits.splitRight", "Split Right", false),
                ("splits.splitDown", "Split Down", false),
                ("splits.closePane", "Close Pane", false),
                ("pane.closeActiveTab", "Close Tab", false),
                ("editor.undo", "Undo", true),
                ("editor.redo", "Redo", true),
                ("editor.cut", "Cut", true),
                ("editor.copy", "Copy", true),
                ("editor.paste", "Paste", true),
                ("editor.selectAll", "Select All", true),
                ("explorer.delete", "Delete Selected", false),
                ("pane.openFind", "Find in File", true),
                ("pane.findNext", "Find Next", true),
                ("pane.findPrev", "Find Previous", true),
                ("pane.findDismiss", "Close Find", true),
                ("editor.jumpToBracket", "Jump to Bracket", true),
                ("editor.selectToBracket", "Select to Bracket", true),
                ("pane.replace", "Replace in File", true),
                ("pane.replaceAll", "Replace All in File", true),
                ("pane.toggleReplace", "Toggle Replace Bar", true),
            ],
        );
    }

    // ── Registry: basic completeness ────────────────────────────────────────────

    /// Every command id registered in `build_registry` must appear in the dispatch table.
    #[test]
    fn every_registered_command_has_a_dispatch_entry() {
        let registry = build_registry();
        let table = build_dispatch_table();
        for cmd in registry.all() {
            assert!(
                table.get(&cmd.id).is_some(),
                "command {:?} is registered in the palette but missing from the dispatch table",
                cmd.id.as_str()
            );
        }
    }

    /// Every entry in the dispatch table must correspond to a registered command.
    #[test]
    fn every_dispatch_entry_has_a_registered_command() {
        let registry = build_registry();
        let table = build_dispatch_table();
        for id in table.inner.keys() {
            assert!(
                registry.get(id).is_some(),
                "dispatch table entry {:?} is NOT in the registry",
                id.as_str()
            );
        }
    }

    /// No duplicate command ids in the registry (registration order is stable).
    #[test]
    fn registry_has_no_duplicate_ids() {
        let registry = build_registry();
        let mut seen = std::collections::HashSet::new();
        for cmd in registry.all() {
            assert!(
                seen.insert(cmd.id.as_str()),
                "duplicate command id {:?} in registry",
                cmd.id.as_str()
            );
        }
    }

    // ── ContextKeys filtering ───────────────────────────────────────────────────

    /// With no context keys set, editor-gated commands (Undo, Redo, …) must be absent.
    #[test]
    fn editor_gated_commands_hidden_when_no_editor_focus() {
        let registry = build_registry();
        let ctx = ContextKeys::new(); // all false
        let visible: Vec<&str> = registry
            .list_for_palette(&ctx)
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert!(
            !visible.contains(&CMD_EDITOR_UNDO),
            "editor.undo must be hidden when editorFocused=false"
        );
        assert!(
            !visible.contains(&CMD_EDITOR_REDO),
            "editor.redo must be hidden when editorFocused=false"
        );
        // cut/copy/paste/selectAll are also editor-gated — hidden without editor focus.
        assert!(
            !visible.contains(&CMD_EDITOR_CUT),
            "editor.cut must be hidden when editorFocused=false"
        );
        assert!(
            !visible.contains(&CMD_EDITOR_COPY),
            "editor.copy must be hidden when editorFocused=false"
        );
        assert!(
            !visible.contains(&CMD_EDITOR_PASTE),
            "editor.paste must be hidden when editorFocused=false"
        );
        assert!(
            !visible.contains(&CMD_EDITOR_SELECT_ALL),
            "editor.selectAll must be hidden when editorFocused=false"
        );
    }

    /// With `editorFocused=true`, all editor-gated commands must appear.
    #[test]
    fn editor_gated_commands_visible_when_editor_focused() {
        let registry = build_registry();
        let mut ctx = ContextKeys::new();
        ctx.set(keys::EDITOR_FOCUSED, true);
        let visible: Vec<&str> = registry
            .list_for_palette(&ctx)
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert!(
            visible.contains(&CMD_EDITOR_UNDO),
            "editor.undo must be visible when editorFocused=true"
        );
        assert!(
            visible.contains(&CMD_EDITOR_REDO),
            "editor.redo must be visible when editorFocused=true"
        );
        // redo is also editor-gated.
        assert!(
            visible.contains(&CMD_EDITOR_REDO),
            "editor.redo must be visible when editorFocused=true (2nd check)"
        );
    }

    /// Always-available commands appear regardless of context.
    #[test]
    fn workbench_commands_always_visible() {
        for ctx in [ContextKeys::new(), {
            let mut ctx = ContextKeys::new();
            ctx.set(keys::EDITOR_FOCUSED, true);
            ctx
        }] {
            let registry = build_registry();
            let visible: Vec<&str> = registry
                .list_for_palette(&ctx)
                .iter()
                .map(|c| c.id.as_str())
                .collect();
            assert!(
                visible.contains(&CMD_SAVE_FILE),
                "workbench.saveFile must always be visible"
            );
            assert!(
                visible.contains(&CMD_TOGGLE_SIDEBAR),
                "workbench.toggleSidebar must always be visible"
            );
            assert!(
                visible.contains(&CMD_QUICK_OPEN),
                "workbench.quickOpen must always be visible"
            );
        }
    }

    /// The cursor-motion primitives (explicitly excluded from palette) must NOT be registered.
    #[test]
    fn cursor_motion_primitives_are_not_in_palette() {
        let registry = build_registry();
        let motion_ids = [
            "editor.moveLeft",
            "editor.moveRight",
            "editor.moveUp",
            "editor.moveDown",
            "editor.lineStart",
            "editor.lineEnd",
            "editor.selectLeft",
            "editor.selectRight",
        ];
        for id in &motion_ids {
            let cid = CommandId::from(id.to_string());
            assert!(
                registry.get(&cid).is_none(),
                "cursor motion primitive {:?} must NOT be in the palette registry",
                id
            );
        }
    }
}
