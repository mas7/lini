//! [`builtin_registry`] — a [`Registry`] pre-loaded with Lini's built-in themes and commands at the
//! [`PrecedenceTier::Default`] tier.
//!
//! This is the single startup seam (spec §3.2): the binary calls `builtin_registry()`, then ingests
//! any third-party manifests on top (at `Extend`/`Override`), then populates the live `ThemeSet` /
//! `CommandRegistry` from the result (Task B4/B5). Loading built-ins at `Default` (not `Fallback`)
//! lets a user/workspace contribution at `Override` replace one by key while a truly-last-resort
//! `Fallback` contribution can never shadow a built-in.

use crate::builtins::{commands::command_contributions, themes::theme_contributions};
use crate::manifest::Contributions;
use crate::registry::{PrecedenceTier, Registry};

/// The id under which built-in contributions are registered (surfaced in diagnostics).
pub const BUILTIN_MANIFEST_ID: &str = "lini.builtins";

/// Build a [`Registry`] containing only Lini's built-in contributions (themes + commands) at the
/// [`PrecedenceTier::Default`] tier.
///
/// The ingest is infallible by construction: the built-in set has no two contributions sharing a key
/// at the same tier, so [`Registry::ingest_contributions`] cannot return
/// [`crate::RegistryError::DuplicateAtTier`] here. The `Result` is matched (never `unwrap`/`expect`)
/// to stay panic-free; the error arm is unreachable for the fixed built-in set.
pub fn builtin_registry() -> Registry {
    let mut reg = Registry::default();
    let contributions = Contributions {
        themes: theme_contributions(),
        commands: command_contributions(),
        ..Contributions::default()
    };
    // Infallible for the built-in set (no same-tier key collisions); if a future edit to the
    // built-in tables introduced a duplicate, the registry would simply drop the second — the
    // built-in set is the canonical source, so a collision here is a logic error to fix at the
    // table, never a runtime panic. Matched (not `unwrap`) to honour the never-panic invariant.
    if let Err(_e) =
        reg.ingest_contributions(BUILTIN_MANIFEST_ID, &contributions, PrecedenceTier::Default)
    {
        debug_assert!(
            false,
            "built-in contributions must not collide at the same tier: {_e}"
        );
    }
    reg
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::manifest::{Contributions, ThemeContribution, ThemeScopeStyle};
    use crate::registry::PrecedenceTier;
    use std::collections::BTreeMap;

    #[test]
    fn builtin_registry_contains_themes_and_commands() {
        let reg = builtin_registry();
        let theme_names: Vec<&str> = reg.themes().iter().map(|t| t.name.as_str()).collect();
        assert_eq!(theme_names, vec!["dark", "light"]);
        assert_eq!(reg.commands().len(), 16, "all 16 built-in commands present");
        assert_eq!(
            reg.commands()[0].id,
            "workbench.saveFile",
            "registration order preserved (not id-sorted)"
        );
    }

    #[test]
    fn override_tier_replaces_builtin_theme_by_name() {
        let mut reg = builtin_registry();
        let mut scopes = BTreeMap::new();
        scopes.insert(
            "keyword".to_string(),
            ThemeScopeStyle {
                color: "#abcdef".to_string(),
                bold: false,
                italic: false,
                underline: false,
            },
        );
        reg.ingest_contributions(
            "user",
            &Contributions {
                themes: vec![ThemeContribution {
                    name: "dark".to_string(),
                    path: String::new(),
                    scopes,
                }],
                ..Contributions::default()
            },
            PrecedenceTier::Override,
        )
        .expect("override-tier ingest of a fresh theme name must not collide");
        let dark = reg
            .themes()
            .iter()
            .find(|t| t.name == "dark")
            .copied()
            .expect("dark present");
        assert_eq!(
            dark.scopes.get("keyword").map(|s| s.color.as_str()),
            Some("#abcdef"),
            "Override tier must win over the built-in Default theme"
        );
        // Still exactly two themes — override replaces, does not append a duplicate.
        assert_eq!(reg.themes().len(), 2);
    }
}
