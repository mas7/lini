//! Bridge contributions into live Phase-5 state: build a [`lini_config::ThemeSet`] from
//! [`ThemeContribution`]s.
//!
//! This is the "ThemeSet populated FROM the registry" path (spec §3.2, DoD §4.6). It reuses
//! `lini_config::parse_theme` so the contribution path and the user-`[themes]` path share ONE
//! parser (and one warning shape), and degrades on malformed input with a
//! [`ContributionWarning`] — never a panic, never an aborted load.

use lini_config::{parse_theme, ThemeSet};

use crate::error::ContributionWarning;
use crate::manifest::{ThemeContribution, ThemeScopeStyle};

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
}
