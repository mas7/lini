//! [`Command`] and [`CommandId`] — the core metadata types for Lini's command registry.
//!
//! A [`CommandId`] is an opaque, cheaply clonable identifier for a command (e.g.
//! `"workbench.togglePalette"`). A [`Command`] bundles the id with a human-readable
//! `title` and an optional [`WhenClause`] restricting when the command is applicable.
//!
//! **No handler closures live here.** Dispatch is owned by the workbench; this module
//! is pure data.

use std::borrow::Cow;

use crate::when::WhenClause;

/// An opaque, cheap identifier for a command — a newtype over a copy-on-write string.
///
/// Built-in command ids are `&'static str` literals such as `"workbench.togglePalette"`;
/// dynamically constructed ids use an owned `String`. Both forms satisfy `Eq + Hash + Ord`
/// so the registry can use `CommandId` as a map key.
///
/// # Examples
/// ```rust
/// use lini_commands::CommandId;
/// let id: CommandId = CommandId::from("workbench.togglePalette");
/// assert_eq!(id.as_str(), "workbench.togglePalette");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CommandId(Cow<'static, str>);

impl CommandId {
    /// Create a `CommandId` from a static string literal — zero allocation.
    ///
    /// Prefer this constructor for built-in command ids known at compile time.
    pub const fn from_static(s: &'static str) -> Self {
        Self(Cow::Borrowed(s))
    }

    /// Return the underlying identifier string.
    pub fn as_str(&self) -> &str {
        self.0.as_ref()
    }
}

impl From<&'static str> for CommandId {
    fn from(s: &'static str) -> Self {
        Self(Cow::Borrowed(s))
    }
}

impl From<String> for CommandId {
    fn from(s: String) -> Self {
        Self(Cow::Owned(s))
    }
}

impl std::fmt::Display for CommandId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The full descriptor for a Lini command — metadata only, no handler closure.
///
/// - `id` — the unique, dot-scoped command identifier (e.g. `"editor.selectAll"`).
/// - `title` — a human-readable label shown in the command palette.
/// - `when` — an optional boolean expression evaluated against [`ContextKeys`] to determine
///   whether the command is currently applicable. `None` means *always available*.
///
/// [`ContextKeys`]: crate::ContextKeys
#[derive(Debug, Clone)]
pub struct Command {
    /// The unique dot-scoped identifier for this command.
    pub id: CommandId,
    /// The human-readable label shown in the command palette.
    pub title: String,
    /// The optional `when`-clause restricting command applicability.
    ///
    /// `None` → the command is always available (equivalent to `WhenClause::True`).
    pub when: Option<WhenClause>,
}

impl Command {
    /// Construct a new [`Command`] that is always available (no `when` guard).
    pub fn always(id: impl Into<CommandId>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            when: None,
        }
    }

    /// Construct a new [`Command`] gated by a [`WhenClause`].
    pub fn when(id: impl Into<CommandId>, title: impl Into<String>, clause: WhenClause) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            when: Some(clause),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_id_from_static() {
        let id = CommandId::from_static("file.save");
        assert_eq!(id.as_str(), "file.save");
    }

    #[test]
    fn command_id_from_str_ref() {
        let id: CommandId = "editor.selectAll".into();
        assert_eq!(id.as_str(), "editor.selectAll");
    }

    #[test]
    fn command_id_from_string() {
        let id: CommandId = String::from("dynamic.cmd").into();
        assert_eq!(id.as_str(), "dynamic.cmd");
    }

    #[test]
    fn command_id_eq_and_hash() {
        use std::collections::HashSet;
        let a: CommandId = "x".into();
        let b: CommandId = "x".into();
        let c: CommandId = "y".into();
        assert_eq!(a, b);
        assert_ne!(a, c);
        let mut set = HashSet::new();
        set.insert(a.clone());
        assert!(set.contains(&b));
    }

    #[test]
    fn command_id_ord() {
        let a: CommandId = "aaa".into();
        let b: CommandId = "bbb".into();
        assert!(a < b);
    }

    #[test]
    fn command_id_display() {
        let id: CommandId = "foo.bar".into();
        assert_eq!(format!("{id}"), "foo.bar");
    }

    #[test]
    fn command_always() {
        let cmd = Command::always("file.save", "Save File");
        assert_eq!(cmd.id.as_str(), "file.save");
        assert_eq!(cmd.title, "Save File");
        assert!(cmd.when.is_none());
    }

    #[test]
    fn command_when() {
        let clause = WhenClause::True;
        let cmd = Command::when("foo", "Foo", clause);
        assert!(cmd.when.is_some());
    }
}
