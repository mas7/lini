//! Workbench-level actions and the composed `default_keymap()`.
//!
//! This module wires together the keymaps from all sub-components (`lini_editor`,
//! the explorer, the pane) with the two workbench-level bindings:
//!
//! - `cmd-s` → [`SaveFile`] (scoped to `"Workbench"`)
//! - `cmd-b` → [`ToggleSidebar`] (scoped to `"Workbench"`)
//!
//! [`default_keymap`] returns the concatenated `Vec<KeyBinding>` that the binary
//! passes to `cx.bind_keys(...)` once at startup.
//!
//! # D10 deviation
//!
//! Phase-4 hard-codes keybindings here because the data-driven `lini-commands`
//! registry (Phase 5) does not yet exist.  `default_keymap()` will be replaced
//! by a call into `lini-commands` in Phase 5 without any change to the call site
//! in the binary.

use gpui::KeyBinding;

// ── Actions ────────────────────────────────────────────────────────────────────
//
// Declared in a private module so the `actions!`-generated unit structs do NOT
// appear on the crate's public surface (no `missing_docs` allow needed).

mod actions {
    gpui::actions!(workbench, [ToggleSidebar, SaveFile]);
}

pub(crate) use actions::{SaveFile, ToggleSidebar};

// ── default_keymap ─────────────────────────────────────────────────────────────

/// Compose the full application keymap from all sub-component keymaps.
///
/// Returns the concatenated [`Vec<KeyBinding>`] that the binary should pass to
/// `cx.bind_keys(...)` once at startup.  The vector contains:
///
/// 1. `lini_editor::default_keymap()` — editor-level bindings.
/// 2. `explorer_keymap()` — explorer-panel bindings (`"Explorer"` context).
/// 3. `pane_keymap()` — pane-level bindings (`"Pane"` context).
/// 4. Workbench-level bindings (`"Workbench"` context):
///    - `cmd-s` → [`SaveFile`]
///    - `cmd-b` → [`ToggleSidebar`]
pub fn default_keymap() -> Vec<KeyBinding> {
    let mut bindings = lini_editor::default_keymap();
    bindings.extend(crate::explorer::explorer_keymap());
    bindings.extend(crate::pane::pane_keymap());
    bindings.extend(crate::split::splits_keymap());
    bindings.extend([
        KeyBinding::new("cmd-s", actions::SaveFile, Some("Workbench")),
        KeyBinding::new("cmd-b", actions::ToggleSidebar, Some("Workbench")),
    ]);
    bindings
}
