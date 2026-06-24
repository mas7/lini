//! [`ContextKeys`] — a flat boolean snapshot of the current focus / mode state.
//!
//! The workbench updates a `ContextKeys` value as views gain/lose focus, selections
//! change, and overlays open or close. The snapshot is then passed by reference into
//! [`WhenClause::eval`] to filter which commands are applicable.
//!
//! All reads default to `false` for unknown keys, so callers never need to pre-populate
//! every possible key — only the keys that matter to them.
//!
//! [`WhenClause::eval`]: crate::WhenClause::eval

use std::collections::HashMap;

/// Well-known context key names used by the built-in command set.
///
/// These string constants are shared between the workbench (which sets them) and
/// command `when`-clauses (which read them). Using the constants instead of bare
/// literals catches typos at compile time.
pub mod keys {
    /// `true` when the editor pane has keyboard focus.
    pub const EDITOR_FOCUSED: &str = "editorFocused";
    /// `true` when the file-explorer panel has keyboard focus.
    pub const EXPLORER_FOCUSED: &str = "explorerFocused";
    /// `true` when the active pane (tab strip) has keyboard focus.
    pub const PANE_FOCUSED: &str = "paneFocused";
    /// `true` when the split-pane layout has keyboard focus.
    pub const SPLITS_FOCUSED: &str = "splitsFocused";
    /// `true` when the editor has a non-empty text selection.
    pub const HAS_SELECTION: &str = "hasSelection";
    /// `true` when the command palette overlay is open.
    pub const PALETTE_OPEN: &str = "paletteOpen";
    /// `true` when the project-wide search panel has keyboard focus.
    pub const SEARCH_PANEL_FOCUSED: &str = "searchPanelFocused";
    /// `true` when the buffer-local find bar (⌘F) has keyboard focus.
    pub const FIND_FOCUSED: &str = "findFocused";
}

/// A flat snapshot of `name → bool` context keys, updated by the workbench as
/// focus, selection, and overlay state changes.
///
/// Unknown keys always read as `false`; callers set only the keys that are
/// currently meaningful. This makes forward-compatibility simple: a new key
/// introduced in a future version silently evaluates to `false` in older
/// `when`-clauses that don't know about it.
///
/// # Usage
/// ```rust
/// use lini_commands::{ContextKeys, context::keys};
///
/// let mut ctx = ContextKeys::new();
/// ctx.set(keys::EDITOR_FOCUSED, true);
/// assert!(ctx.get(keys::EDITOR_FOCUSED));
/// assert!(!ctx.get(keys::HAS_SELECTION)); // default false
/// ```
#[derive(Debug, Clone, Default)]
pub struct ContextKeys {
    inner: HashMap<String, bool>,
}

impl ContextKeys {
    /// Create a new, empty `ContextKeys` snapshot (all keys default to `false`).
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the boolean value of a named context key.
    ///
    /// `false` entries are stored explicitly so that repeated `set(key, false)` calls
    /// remain cheap and deterministic.
    pub fn set(&mut self, key: impl Into<String>, value: bool) {
        self.inner.insert(key.into(), value);
    }

    /// Read the value of a named context key.
    ///
    /// Returns `false` for any key that has not been explicitly set — unknown keys are
    /// treated as inactive/false, making `WhenClause` evaluation safe over any key name
    /// a `when`-expression may reference.
    pub fn get(&self, key: &str) -> bool {
        self.inner.get(key).copied().unwrap_or(false)
    }

    /// Convenience: set `editorFocused`.
    pub fn set_editor_focused(&mut self, value: bool) {
        self.set(keys::EDITOR_FOCUSED, value);
    }

    /// Convenience: set `explorerFocused`.
    pub fn set_explorer_focused(&mut self, value: bool) {
        self.set(keys::EXPLORER_FOCUSED, value);
    }

    /// Convenience: set `paneFocused`.
    pub fn set_pane_focused(&mut self, value: bool) {
        self.set(keys::PANE_FOCUSED, value);
    }

    /// Convenience: set `splitsFocused`.
    pub fn set_splits_focused(&mut self, value: bool) {
        self.set(keys::SPLITS_FOCUSED, value);
    }

    /// Convenience: set `hasSelection`.
    pub fn set_has_selection(&mut self, value: bool) {
        self.set(keys::HAS_SELECTION, value);
    }

    /// Convenience: set `paletteOpen`.
    pub fn set_palette_open(&mut self, value: bool) {
        self.set(keys::PALETTE_OPEN, value);
    }

    /// Convenience: set `searchPanelFocused`.
    pub fn set_search_panel_focused(&mut self, value: bool) {
        self.set(keys::SEARCH_PANEL_FOCUSED, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_key_returns_false() {
        let ctx = ContextKeys::new();
        assert!(!ctx.get("anything"));
    }

    #[test]
    fn set_and_get_roundtrip() {
        let mut ctx = ContextKeys::new();
        ctx.set("editorFocused", true);
        assert!(ctx.get("editorFocused"));
        ctx.set("editorFocused", false);
        assert!(!ctx.get("editorFocused"));
    }

    #[test]
    fn typed_setters() {
        let mut ctx = ContextKeys::new();
        ctx.set_editor_focused(true);
        ctx.set_explorer_focused(false);
        ctx.set_pane_focused(true);
        ctx.set_splits_focused(false);
        ctx.set_has_selection(true);
        ctx.set_palette_open(false);
        ctx.set_search_panel_focused(true);

        assert!(ctx.get(keys::EDITOR_FOCUSED));
        assert!(!ctx.get(keys::EXPLORER_FOCUSED));
        assert!(ctx.get(keys::PANE_FOCUSED));
        assert!(!ctx.get(keys::SPLITS_FOCUSED));
        assert!(ctx.get(keys::HAS_SELECTION));
        assert!(!ctx.get(keys::PALETTE_OPEN));
        assert!(ctx.get(keys::SEARCH_PANEL_FOCUSED));
    }

    #[test]
    fn default_is_all_false() {
        let ctx = ContextKeys::default();
        assert!(!ctx.get(keys::EDITOR_FOCUSED));
        assert!(!ctx.get(keys::EXPLORER_FOCUSED));
        assert!(!ctx.get(keys::PANE_FOCUSED));
        assert!(!ctx.get(keys::SPLITS_FOCUSED));
        assert!(!ctx.get(keys::HAS_SELECTION));
        assert!(!ctx.get(keys::PALETTE_OPEN));
        assert!(!ctx.get(keys::SEARCH_PANEL_FOCUSED));
    }

    #[test]
    fn overwrite_updates() {
        let mut ctx = ContextKeys::new();
        ctx.set("k", true);
        ctx.set("k", false);
        assert!(!ctx.get("k"));
    }
}
