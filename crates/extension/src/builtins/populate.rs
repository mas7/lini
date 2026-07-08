//! Bridge contributions into live Phase-5 state: build a [`lini_config::ThemeSet`] from
//! [`ThemeContribution`]s.
//!
//! This is the "ThemeSet populated FROM the registry" path (spec §3.2, DoD §4.6). It reuses
//! `lini_config::parse_theme` so the contribution path and the user-`[themes]` path share ONE
//! parser (and one warning shape), and degrades on malformed input with a
//! [`ContributionWarning`] — never a panic, never an aborted load.

use lini_commands::{Command, CommandRegistry, WhenClause};
use lini_config::{parse_theme, ThemeSet};

use crate::error::ContributionWarning;
use crate::manifest::{CommandContribution, ThemeContribution, ThemeScopeStyle};

/// Serialize one contributed scope to the exact TOML line `parse_theme` consumes.
///
/// The scope KEY is always quoted (`"keyword.control"`): tree-sitter scope names contain dots,
/// which a bare TOML key would split into nested tables — quoting forces a single literal key. A
/// color-only style emits the string form `"<scope>" = "<color>"`; any font modifier promotes the
/// value to the table form `{ fg = "<color>", bold = true, … }`, emitting only the modifiers that
/// are set (the others default to `false` in `parse_theme`, so omitting them round-trips exactly).
///
/// Scope names and `#rrggbb` colors never contain `"` or `\`, so plain quoting is a faithful TOML
/// basic string here; no escaping pass is needed for the built-in (and contribution-typed) inputs.
fn scope_to_toml_line(scope: &str, style: &ThemeScopeStyle) -> String {
    if !style.bold && !style.italic && !style.underline {
        return format!("{:?} = {:?}\n", scope, style.color);
    }
    let mut table = format!("fg = {:?}", style.color);
    if style.bold {
        table.push_str(", bold = true");
    }
    if style.italic {
        table.push_str(", italic = true");
    }
    if style.underline {
        table.push_str(", underline = true");
    }
    format!("{scope:?} = {{ {table} }}\n")
}

/// Build a [`ThemeSet`] from a slice of theme contributions, returning it alongside any non-fatal
/// [`ContributionWarning`]s.
///
/// Each contribution's scope map is re-serialized to the TOML shape [`parse_theme`] consumes and
/// run through that SAME parser (so the contribution path and the user-`[themes]` path produce
/// identical themes + identical warning shapes). A contribution whose scope table fails to parse is
/// SKIPPED and recorded as a [`ContributionWarning::ThemeParse`]; the rest are inserted in slice
/// order (a later same-name entry overwrites an earlier one — the registry has already applied
/// precedence, so this is a faithful copy). Builds onto [`ThemeSet::empty`], so the bundled themes
/// are not double-loaded. Total: never panics, never `unwrap`s.
pub fn theme_set_from_contributions(
    contributions: &[ThemeContribution],
) -> (ThemeSet, Vec<ContributionWarning>) {
    let mut set = ThemeSet::empty();
    let mut warnings = Vec::new();
    for c in contributions {
        let toml_src: String = c
            .scopes
            .iter()
            .map(|(scope, style)| scope_to_toml_line(scope, style))
            .collect();
        match parse_theme(&toml_src) {
            Ok(theme) => set.insert(c.name.clone(), theme),
            Err(e) => warnings.push(ContributionWarning::ThemeParse {
                name: c.name.clone(),
                message: e.to_string(),
            }),
        }
    }
    (set, warnings)
}

/// Build a [`CommandRegistry`] from command contributions, in slice (registration) order, returning
/// it with any non-fatal [`ContributionWarning`]s. A contribution with no `when` becomes
/// [`Command::always`]; a contribution whose `when` parses becomes [`Command::when`]; a malformed
/// `when` degrades to always-available and pushes a [`ContributionWarning::CommandWhenParse`]
/// (the command is kept, never dropped). The registry carries METADATA ONLY — dispatch stays in the
/// workbench (consistent with the `commands` charter).
pub fn command_registry_from_contributions(
    contributions: &[CommandContribution],
) -> (CommandRegistry, Vec<ContributionWarning>) {
    let mut reg = CommandRegistry::new();
    let mut warnings = Vec::new();
    for c in contributions {
        let cmd = match c.when.as_deref() {
            None => Command::always(c.id.clone(), c.title.clone()),
            Some(expr) => match WhenClause::parse(expr) {
                Ok(clause) => Command::when(c.id.clone(), c.title.clone(), clause),
                Err(e) => {
                    warnings.push(ContributionWarning::CommandWhenParse {
                        id: c.id.clone(),
                        message: e.to_string(),
                    });
                    Command::always(c.id.clone(), c.title.clone())
                }
            },
        };
        reg.register(cmd);
    }
    (reg, warnings)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::builtins::theme_contributions;
    use lini_config::{default_dark_theme, THEME_NAME_DARK, THEME_NAME_LIGHT};

    #[test]
    fn theme_set_from_builtin_contributions_is_faithful_and_warning_free() {
        let (set, warnings) = theme_set_from_contributions(&theme_contributions());
        assert!(
            warnings.is_empty(),
            "built-in themes must parse cleanly: {warnings:?}"
        );
        assert!(set.themes().contains_key(THEME_NAME_DARK));
        assert!(set.themes().contains_key(THEME_NAME_LIGHT));
        // Faithful: the rebuilt dark theme has the same scope/style count as the bundled one.
        let (dark, _) = set.resolve(THEME_NAME_DARK);
        assert_eq!(dark.style_count(), default_dark_theme().style_count());
    }

    #[test]
    fn rebuilt_dark_resolves_each_scope_identically_to_the_bundled_theme() {
        // Parity spot-check (designed with B5 in mind): every scope the bundled dark theme defines
        // must resolve to the SAME resolved style (color + modifiers) in the rebuilt theme. This is
        // stronger than `style_count` and catches a serialization/quoting regression directly.
        let (set, warnings) = theme_set_from_contributions(&theme_contributions());
        assert!(warnings.is_empty(), "{warnings:?}");
        let (rebuilt, _) = set.resolve(THEME_NAME_DARK);
        let bundled = default_dark_theme();
        for (scope, expected) in bundled.scope_styles() {
            let got = *rebuilt.style(rebuilt.resolve(&scope));
            assert_eq!(got, expected, "scope {scope:?} resolved differently");
        }
        // Explicit: `comment` is italic in the bundled dark theme; it must survive the round-trip.
        assert!(
            rebuilt.style(rebuilt.resolve("comment")).italic,
            "comment must stay italic through the contribution → parse_theme round-trip"
        );
    }

    #[test]
    fn malformed_scope_warns_and_skips_without_panicking() {
        let mut bad = theme_contributions();
        bad[0].scopes.insert(
            "keyword".to_string(),
            ThemeScopeStyle {
                color: "not-a-color".to_string(),
                bold: false,
                italic: false,
                underline: false,
            },
        );
        let (set, warnings) = theme_set_from_contributions(&bad);
        assert_eq!(warnings.len(), 1, "exactly one warning for the bad theme");
        assert!(matches!(
            &warnings[0],
            ContributionWarning::ThemeParse { name, .. } if name == THEME_NAME_DARK
        ));
        // Non-fatal: the bad theme is skipped, the rest still load.
        assert!(
            !set.themes().contains_key(THEME_NAME_DARK),
            "the malformed theme is skipped"
        );
        assert!(
            set.themes().contains_key(THEME_NAME_LIGHT),
            "the well-formed light theme still loads"
        );
    }

    #[test]
    fn dotted_and_styled_scope_keys_round_trip() {
        // A dotted key (`keyword.control`) must stay one literal scope, not nest as a table; a
        // styled key (`comment`, italic) must keep its modifier. Build a minimal contribution by
        // hand to pin the serialization shape directly.
        let mut scopes = std::collections::BTreeMap::new();
        scopes.insert(
            "keyword.control".to_string(),
            ThemeScopeStyle {
                color: "#569cd6".to_string(),
                bold: true,
                italic: false,
                underline: false,
            },
        );
        scopes.insert(
            "comment".to_string(),
            ThemeScopeStyle {
                color: "#6a9955".to_string(),
                bold: false,
                italic: true,
                underline: false,
            },
        );
        let contrib = ThemeContribution {
            name: "mini".to_string(),
            path: String::new(),
            scopes,
        };
        let (set, warnings) = theme_set_from_contributions(std::slice::from_ref(&contrib));
        assert!(warnings.is_empty(), "{warnings:?}");
        let (theme, _) = set.resolve("mini");
        // Dotted key stayed one scope (not nested) and kept its bold modifier.
        let kwc = theme.style(theme.resolve("keyword.control"));
        assert!(kwc.bold, "keyword.control kept its bold modifier");
        // A child still falls back to its dotted parent (the dot boundary is intact).
        assert_eq!(
            theme.resolve("keyword.control.conditional"),
            theme.resolve("keyword.control")
        );
        assert!(
            theme.style(theme.resolve("comment")).italic,
            "comment kept its italic modifier"
        );
    }

    #[test]
    fn empty_contributions_yield_an_empty_set_with_no_warnings() {
        let (set, warnings) = theme_set_from_contributions(&[]);
        assert!(set.themes().is_empty(), "no contributions → no themes");
        assert!(warnings.is_empty());
    }

    #[test]
    fn command_registry_from_builtins_matches_frozen_set() {
        use crate::builtins::command_contributions;
        use lini_commands::{context::keys, ContextKeys};

        let (reg, warnings) = command_registry_from_contributions(&command_contributions());
        assert!(
            warnings.is_empty(),
            "built-in `when` clauses must parse: {warnings:?}"
        );

        // Order + ids preserved.
        let ids: Vec<&str> = reg.all().map(|c| c.id.as_str()).collect();
        assert_eq!(ids[0], "workbench.saveFile");
        assert_eq!(ids.last(), Some(&"pane.toggleReplace"));
        assert_eq!(ids.len(), 25);

        // `when` semantics preserved: editor.undo hidden with no focus, shown when editorFocused.
        let undo: lini_commands::CommandId = "editor.undo".into();
        let no_ctx = ContextKeys::new();
        assert!(
            !reg.list_for_palette(&no_ctx).iter().any(|c| c.id == undo),
            "editor.undo must be hidden when editorFocused=false"
        );
        let mut ctx = ContextKeys::new();
        ctx.set(keys::EDITOR_FOCUSED, true);
        assert!(
            reg.list_for_palette(&ctx).iter().any(|c| c.id == undo),
            "editor.undo must be visible when editorFocused=true"
        );
    }

    #[test]
    fn no_theme_drift_vs_bundled_oracle() {
        use crate::builtins::theme_contributions;
        use lini_config::ThemeSet;

        // Oracle: the pre-change bundled set (the historical `bundled()` constructor, reachable
        // cross-crate via the `testing` feature). Actual: built from contributions through the
        // registry path. The two must be byte-faithful (DoD §4.6 no-drift acceptance proof).
        let oracle = ThemeSet::bundled_for_test();
        let (actual, warnings) = theme_set_from_contributions(&theme_contributions());
        assert!(warnings.is_empty(), "{warnings:?}");

        // Same theme NAME set.
        let oracle_names: Vec<&String> = oracle.themes().keys().collect();
        let actual_names: Vec<&String> = actual.themes().keys().collect();
        assert_eq!(oracle_names, actual_names, "theme NAME set drifted");

        // Same per-theme style count (color-faithful round-trip through parse_theme).
        for name in oracle.themes().keys() {
            let (o, _) = oracle.resolve(name);
            let (a, _) = actual.resolve(name);
            assert_eq!(
                o.style_count(),
                a.style_count(),
                "theme {name:?} drifted in style count"
            );
        }
    }

    #[test]
    fn no_command_drift_vs_handwritten_oracle() {
        use crate::builtins::command_contributions;

        // Oracle: the pre-change hand-written (id, title, when-present) list, frozen.
        const ORACLE: &[(&str, &str, bool)] = &[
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
        ];
        let (reg, warnings) = command_registry_from_contributions(&command_contributions());
        assert!(warnings.is_empty(), "{warnings:?}");
        let actual: Vec<(&str, &str, bool)> = reg
            .all()
            .map(|c| (c.id.as_str(), c.title.as_str(), c.when.is_some()))
            .collect();
        assert_eq!(
            actual,
            ORACLE.to_vec(),
            "command set drifted from the pre-change oracle"
        );
    }

    #[test]
    fn malformed_when_degrades_to_always_available_and_warns() {
        use crate::manifest::CommandContribution;
        let bad = vec![CommandContribution {
            id: "x.bad".to_string(),
            title: "Bad".to_string(),
            when: Some("&& ||".to_string()), // unparseable
        }];
        let (reg, warnings) = command_registry_from_contributions(&bad);
        assert_eq!(warnings.len(), 1);
        assert!(matches!(
            &warnings[0],
            crate::error::ContributionWarning::CommandWhenParse { id, .. } if id == "x.bad"
        ));
        // Still registered, just always-available (no `when`).
        let id: lini_commands::CommandId = "x.bad".into();
        assert!(reg.get(&id).map(|c| c.when.is_none()).unwrap_or(false));
    }
}
