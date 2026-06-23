//! [`CommandRegistry`] — an in-memory index of [`Command`] descriptors.
//!
//! The registry is a pure data store: it accepts [`Command`] metadata at registration
//! time and answers lookup/iteration queries. **No handler closures live here** — the
//! workbench maps `CommandId`s to closures separately, keeping this crate free of GPUI
//! lifetimes and executor coupling.
//!
//! ## Iteration order
//!
//! `all()` and `list_for_palette()` return commands in **registration order** (insertion
//! order). Last-write-wins for duplicate ids: registering a command whose id already
//! exists replaces the entry while preserving the original insertion position. This
//! gives built-in commands a deterministic, predictable order in the palette.

use std::collections::HashMap;

use crate::{Command, CommandId, ContextKeys};

/// An in-memory index of [`Command`] descriptors keyed by [`CommandId`].
///
/// Registration is write-once-per-id at startup; lookup and palette-filtering are the
/// hot paths at runtime. Iteration order equals registration (insertion) order.
///
/// # Examples
/// ```rust
/// use lini_commands::{Command, CommandId, CommandRegistry, ContextKeys};
///
/// let mut registry = CommandRegistry::new();
/// registry.register(Command::always("file.save", "Save File"));
///
/// let id: CommandId = "file.save".into();
/// assert!(registry.get(&id).is_some());
/// ```
#[derive(Debug, Default)]
pub struct CommandRegistry {
    /// Commands in insertion order — the canonical storage.
    slots: Vec<Command>,
    /// Maps each registered id to its index in `slots`.
    index: HashMap<CommandId, usize>,
}

impl CommandRegistry {
    /// Create an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a command, replacing any existing entry with the same id.
    ///
    /// Duplicate registration **preserves the original insertion position** — useful
    /// when extension code re-registers a built-in command to update its title or
    /// `when` clause without reordering the palette.
    pub fn register(&mut self, cmd: Command) {
        if let Some(&idx) = self.index.get(&cmd.id) {
            // Replace in place, keep original position.
            self.slots[idx] = cmd;
        } else {
            let idx = self.slots.len();
            self.index.insert(cmd.id.clone(), idx);
            self.slots.push(cmd);
        }
    }

    /// Look up a command by id.
    ///
    /// Returns `None` if no command with that id has been registered.
    pub fn get(&self, id: &CommandId) -> Option<&Command> {
        self.index.get(id).map(|&i| &self.slots[i])
    }

    /// Iterate over all registered commands in registration order.
    ///
    /// The order is stable across multiple calls as long as no new commands are
    /// registered between them.
    pub fn all(&self) -> impl Iterator<Item = &Command> {
        self.slots.iter()
    }

    /// Return the commands that are currently applicable under the given context.
    ///
    /// A command is included when its `when` clause evaluates to `true` against
    /// `ctx`, or when it has no `when` clause (`None` → always applicable).
    /// Results preserve registration order — the palette shows commands in the order
    /// they were first registered.
    pub fn list_for_palette<'a>(&'a self, ctx: &ContextKeys) -> Vec<&'a Command> {
        self.slots
            .iter()
            .filter(|cmd| match &cmd.when {
                None => true,
                Some(clause) => clause.eval(ctx),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use proptest::prelude::*;

    use super::*;
    use crate::{context::keys, WhenClause};

    fn make_cmd(id: &'static str) -> Command {
        Command::always(id, id)
    }

    // ── Unit: basic register / get ────────────────────────────────────────────

    #[test]
    fn register_and_get_roundtrip() {
        let mut reg = CommandRegistry::new();
        reg.register(make_cmd("file.save"));
        let id: CommandId = "file.save".into();
        let found = reg.get(&id).expect("registered command must be found");
        assert_eq!(found.id.as_str(), "file.save");
    }

    #[test]
    fn get_missing_returns_none() {
        let reg = CommandRegistry::new();
        let id: CommandId = "nonexistent".into();
        assert!(reg.get(&id).is_none());
    }

    #[test]
    fn duplicate_registration_replaces() {
        let mut reg = CommandRegistry::new();
        reg.register(Command::always("cmd", "First"));
        reg.register(Command::always("cmd", "Second"));
        let id: CommandId = "cmd".into();
        let found = reg.get(&id).expect("must exist");
        assert_eq!(found.title, "Second");
    }

    #[test]
    fn duplicate_preserves_insertion_order() {
        let mut reg = CommandRegistry::new();
        reg.register(make_cmd("a"));
        reg.register(make_cmd("b"));
        reg.register(Command::always("a", "A-updated")); // re-register 'a'
        reg.register(make_cmd("c"));

        let ids: Vec<&str> = reg.all().map(|c| c.id.as_str()).collect();
        // 'a' keeps its original position (index 0), then b, then c.
        assert_eq!(ids, vec!["a", "b", "c"]);
    }

    // ── Unit: all() order ─────────────────────────────────────────────────────

    #[test]
    fn all_returns_registration_order() {
        let mut reg = CommandRegistry::new();
        reg.register(make_cmd("z"));
        reg.register(make_cmd("a"));
        reg.register(make_cmd("m"));
        let ids: Vec<&str> = reg.all().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec!["z", "a", "m"]);
    }

    #[test]
    fn all_on_empty_registry() {
        let reg = CommandRegistry::new();
        assert_eq!(reg.all().count(), 0);
    }

    // ── Unit: list_for_palette ────────────────────────────────────────────────

    #[test]
    fn always_available_command_always_listed() {
        let mut reg = CommandRegistry::new();
        reg.register(make_cmd("file.save"));
        let ctx = ContextKeys::new();
        let visible = reg.list_for_palette(&ctx);
        assert_eq!(visible.len(), 1);
    }

    #[test]
    fn when_false_hides_command() {
        let mut reg = CommandRegistry::new();
        reg.register(Command::when(
            "editor.copy",
            "Copy",
            WhenClause::Key("hasSelection".into()),
        ));
        let ctx = ContextKeys::new(); // hasSelection = false
        let visible = reg.list_for_palette(&ctx);
        assert!(visible.is_empty());
    }

    #[test]
    fn when_true_shows_command() {
        let mut reg = CommandRegistry::new();
        reg.register(Command::when(
            "editor.copy",
            "Copy",
            WhenClause::Key("hasSelection".into()),
        ));
        let mut ctx = ContextKeys::new();
        ctx.set(keys::HAS_SELECTION, true);
        let visible = reg.list_for_palette(&ctx);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id.as_str(), "editor.copy");
    }

    #[test]
    fn mixed_when_clauses() {
        let mut reg = CommandRegistry::new();
        reg.register(make_cmd("always.available"));
        reg.register(Command::when(
            "editor.copy",
            "Copy",
            WhenClause::Key("hasSelection".into()),
        ));
        reg.register(Command::when(
            "editor.paste",
            "Paste",
            WhenClause::Key("editorFocused".into()),
        ));

        // No context keys set.
        let ctx = ContextKeys::new();
        let visible: Vec<&str> = reg
            .list_for_palette(&ctx)
            .into_iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(visible, vec!["always.available"]);

        // Set hasSelection.
        let mut ctx2 = ContextKeys::new();
        ctx2.set_has_selection(true);
        let visible2: Vec<&str> = reg
            .list_for_palette(&ctx2)
            .into_iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(visible2, vec!["always.available", "editor.copy"]);

        // Set both.
        let mut ctx3 = ContextKeys::new();
        ctx3.set_has_selection(true);
        ctx3.set_editor_focused(true);
        let visible3: Vec<&str> = reg
            .list_for_palette(&ctx3)
            .into_iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(
            visible3,
            vec!["always.available", "editor.copy", "editor.paste"]
        );
    }

    #[test]
    fn palette_order_is_registration_order() {
        let mut reg = CommandRegistry::new();
        reg.register(make_cmd("z"));
        reg.register(make_cmd("a"));
        reg.register(make_cmd("m"));
        let ctx = ContextKeys::new();
        let ids: Vec<&str> = reg
            .list_for_palette(&ctx)
            .into_iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(ids, vec!["z", "a", "m"]);
    }

    // ── Proptests ─────────────────────────────────────────────────────────────

    proptest! {
        /// Registering N distinct commands then calling `all()` yields exactly N entries.
        #[test]
        fn proptest_register_count(ids in prop::collection::vec("[a-z]{1,8}", 1usize..=20)) {
            let mut reg = CommandRegistry::new();
            let mut seen = std::collections::HashSet::new();
            for id in &ids {
                seen.insert(id.clone());
                reg.register(Command::always(id.clone(), id.clone()));
            }
            prop_assert_eq!(reg.all().count(), seen.len());
        }

        /// `list_for_palette` with all-false context returns only always-available commands.
        #[test]
        fn proptest_palette_no_context(
            n_always in 0usize..=10,
            n_gated in 0usize..=10,
        ) {
            let mut reg = CommandRegistry::new();
            for i in 0..n_always {
                // Use owned strings — no Box::leak needed.
                reg.register(Command::always(format!("always_{i}"), format!("always_{i}")));
            }
            for i in 0..n_gated {
                let key = format!("key_{i}");
                reg.register(Command::when(
                    format!("gated_{i}"),
                    "gated",
                    WhenClause::Key(key),
                ));
            }
            let ctx = ContextKeys::new();
            let visible = reg.list_for_palette(&ctx);
            prop_assert_eq!(visible.len(), n_always);
        }

        /// If a command's `when` clause is `WhenClause::True`, it always appears in palette.
        #[test]
        fn proptest_true_clause_always_visible(
            has_selection in any::<bool>(),
            editor_focused in any::<bool>(),
        ) {
            let mut reg = CommandRegistry::new();
            reg.register(Command::when("always", "Always", WhenClause::True));
            let mut ctx = ContextKeys::new();
            ctx.set_has_selection(has_selection);
            ctx.set_editor_focused(editor_focused);
            let visible = reg.list_for_palette(&ctx);
            prop_assert_eq!(visible.len(), 1);
        }

        /// If a command's `when` clause is `WhenClause::False`, it never appears in palette.
        #[test]
        fn proptest_false_clause_never_visible(has_selection in any::<bool>()) {
            let mut reg = CommandRegistry::new();
            reg.register(Command::when("never", "Never", WhenClause::False));
            let mut ctx = ContextKeys::new();
            ctx.set_has_selection(has_selection);
            let visible = reg.list_for_palette(&ctx);
            prop_assert_eq!(visible.len(), 0);
        }
    }
}
