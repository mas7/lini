//! Multi-theme registry: bundles `dark` + `light`, plus any user-/workspace-supplied themes, and
//! resolves the active theme by name with a safe dark-theme fallback (spec D7).

use crate::default_theme::{default_dark_theme, default_light_theme, parse_theme};
use crate::error::ConfigWarning;
use crate::theme::Theme;
use std::collections::BTreeMap;

/// Name of the bundled dark theme.
pub const THEME_NAME_DARK: &str = "dark";

/// Name of the bundled light theme.
pub const THEME_NAME_LIGHT: &str = "light";

/// A collection of parsed [`Theme`]s keyed by name.
///
/// Always contains at least the bundled `"dark"` and `"light"` themes. User- or workspace-supplied
/// themes are layered on top (same name overwrites; malformed entries are skipped with a
/// [`ConfigWarning::UserThemeParse`]).
#[derive(Debug, Clone)]
pub struct ThemeSet {
    themes: BTreeMap<String, Theme>,
}

impl ThemeSet {
    /// Construct a [`ThemeSet`] pre-loaded with the two bundled themes.
    pub(crate) fn bundled() -> Self {
        let mut themes = BTreeMap::new();
        themes.insert(THEME_NAME_DARK.to_string(), default_dark_theme());
        themes.insert(THEME_NAME_LIGHT.to_string(), default_light_theme());
        Self { themes }
    }

    /// Test-only: the pre-registry bundled set (`dark` + `light`), for cross-crate no-drift
    /// oracles. Gated behind the `testing` feature so it is reachable from another crate's tests
    /// (e.g. `lini-extension`) without making the internal `bundled()` constructor `pub`.
    #[cfg(feature = "testing")]
    pub fn bundled_for_test() -> Self {
        Self::bundled()
    }

    /// Construct an EMPTY [`ThemeSet`] — no bundled themes. Used when the themes are supplied
    /// entirely by the contribution registry (the `lini-extension` bridge populates them via
    /// [`insert`](Self::insert)), so the bundled themes are not loaded twice. `bundled()` remains
    /// for `lini_config`'s own non-registry path.
    ///
    /// The bridge inserts every contributed theme (including `dark`/`light`) before any
    /// [`resolve`](Self::resolve), so the dark-fallback invariant `resolve` relies on is restored by
    /// the populate step.
    pub fn empty() -> Self {
        Self {
            themes: BTreeMap::new(),
        }
    }

    /// Insert (or overwrite) a theme by name. `pub` so the contribution bridge in `lini-extension`
    /// can populate the set from registry contributions through the same path as the user-`[themes]`
    /// loader.
    pub fn insert(&mut self, name: String, theme: Theme) {
        self.themes.insert(name, theme);
    }

    /// All themes in the set, keyed by name.
    pub fn themes(&self) -> &BTreeMap<String, Theme> {
        &self.themes
    }

    /// Resolve a named theme, returning it (and no warning) if found, or the bundled dark theme
    /// plus a [`ConfigWarning::MissingTheme`] when the name does not match any known theme. Never
    /// panics.
    pub fn resolve<'a>(&'a self, name: &str) -> (&'a Theme, Option<ConfigWarning>) {
        match self.themes.get(name) {
            Some(theme) => (theme, None),
            None => {
                let warning = ConfigWarning::MissingTheme {
                    name: name.to_string(),
                };
                // Safety: the bundled dark theme is always present — we inserted it in `bundled()`.
                #[allow(
                    clippy::expect_used,
                    reason = "the bundled dark theme is always present in the set (inserted in bundled())"
                )]
                let dark = self
                    .themes
                    .get(THEME_NAME_DARK)
                    .expect("bundled dark theme is always present");
                (dark, Some(warning))
            }
        }
    }
}

/// Parse any user-supplied `[themes]` entries from the already-merged config table, inserting
/// valid ones into `set` and pushing a [`ConfigWarning::UserThemeParse`] for each malformed one.
/// Entries that successfully parse overwrite a bundled theme of the same name (intentional: a user
/// can provide their own `dark` or `light` override).
///
/// The `[themes]` top-level key is expected to be a TOML table whose values are themselves inline
/// TOML theme tables (scope → color / style). If the `themes` key is absent, this is a no-op.
pub(crate) fn load_user_themes(
    merged: &toml::Table,
    set: &mut ThemeSet,
    warnings: &mut Vec<ConfigWarning>,
) {
    let Some(themes_value) = merged.get("themes") else {
        return;
    };
    let Some(themes_table) = themes_value.as_table() else {
        // The [themes] key exists but is not a TOML table — skip the entire themes block.
        // The schema validator catches structural type errors via TypeMismatch; we do not
        // double-warn here.
        return;
    };
    for (name, value) in themes_table {
        // Each value must be a TOML inline table that we serialize back to a TOML string and run
        // through `parse_theme`. If it is not a table, skip it.
        let Some(inner_table) = value.as_table() else {
            warnings.push(ConfigWarning::UserThemeParse {
                name: name.clone(),
                message: "expected a TOML table of scope → color/style entries".to_string(),
            });
            continue;
        };
        // Re-serialize the inner table so `parse_theme` can parse it with the same parser used for
        // the bundled themes. This is cheap (the table is already in memory) and keeps the parser
        // centralized.
        let toml_src = toml::to_string(inner_table).unwrap_or_default();
        match parse_theme(&toml_src) {
            Ok(theme) => {
                set.insert(name.clone(), theme);
            }
            Err(e) => {
                warnings.push(ConfigWarning::UserThemeParse {
                    name: name.clone(),
                    message: e.to_string(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::error::ConfigWarning;

    #[test]
    fn bundled_set_contains_dark_and_light() {
        let set = ThemeSet::bundled();
        assert!(
            set.themes().contains_key(THEME_NAME_DARK),
            "bundled set must contain 'dark'"
        );
        assert!(
            set.themes().contains_key(THEME_NAME_LIGHT),
            "bundled set must contain 'light'"
        );
    }

    #[test]
    fn resolve_known_theme_returns_it_without_warning() {
        let set = ThemeSet::bundled();
        let (_, warn) = set.resolve(THEME_NAME_DARK);
        assert!(warn.is_none(), "a known theme must not produce a warning");
        let (_, warn) = set.resolve(THEME_NAME_LIGHT);
        assert!(warn.is_none(), "a known theme must not produce a warning");
    }

    #[test]
    fn resolve_unknown_theme_falls_back_to_dark_and_warns() {
        let set = ThemeSet::bundled();
        let (theme, warn) = set.resolve("phantom");
        // The returned theme should be the dark one (same style count).
        let dark = set.themes().get(THEME_NAME_DARK).unwrap();
        assert_eq!(
            theme.style_count(),
            dark.style_count(),
            "fallback theme must be the bundled dark theme"
        );
        assert!(
            matches!(warn, Some(ConfigWarning::MissingTheme { ref name }) if name == "phantom"),
            "missing theme must emit exactly one MissingTheme warning"
        );
    }

    #[test]
    fn load_user_themes_valid_entry_is_inserted() {
        let mut set = ThemeSet::bundled();
        let mut warnings = Vec::new();
        // Build the TOML string without embedding a `#` in a raw-string literal.
        let toml_src = "[themes.custom]\nkeyword = \"#ff0000\"\n";
        let merged: toml::Table = toml_src.parse().unwrap();
        load_user_themes(&merged, &mut set, &mut warnings);
        assert!(
            set.themes().contains_key("custom"),
            "valid user theme must be inserted"
        );
        assert!(warnings.is_empty(), "valid theme must not produce warnings");
    }

    #[test]
    fn load_user_themes_malformed_color_warns_and_skips() {
        let mut set = ThemeSet::bundled();
        let mut warnings = Vec::new();
        // The value for 'broken' is a string, not a table → UserThemeParse warning.
        let toml_src = r#"
[themes]
broken = "not-a-table"
"#;
        let merged: toml::Table = toml_src.parse().unwrap();
        load_user_themes(&merged, &mut set, &mut warnings);
        assert!(
            !set.themes().contains_key("broken"),
            "malformed user theme must not be inserted"
        );
        assert_eq!(warnings.len(), 1);
        assert!(
            matches!(&warnings[0], ConfigWarning::UserThemeParse { name, .. } if name == "broken")
        );
    }

    #[test]
    fn load_user_themes_absent_key_is_noop() {
        let mut set = ThemeSet::bundled();
        let mut warnings = Vec::new();
        let merged: toml::Table = "active_theme = \"dark\"\n".parse().unwrap();
        load_user_themes(&merged, &mut set, &mut warnings);
        // Only the two bundled themes.
        assert_eq!(set.themes().len(), 2);
        assert!(warnings.is_empty());
    }

    #[test]
    fn load_user_themes_can_override_bundled_dark() {
        let mut set = ThemeSet::bundled();
        let mut warnings = Vec::new();
        // Override the bundled 'dark' with a minimal theme.
        let toml_src = "[themes.dark]\nkeyword = \"#aabbcc\"\n";
        let merged: toml::Table = toml_src.parse().unwrap();
        load_user_themes(&merged, &mut set, &mut warnings);
        assert!(warnings.is_empty(), "valid override must not warn");
        // The style count differs from the original bundled dark theme.
        let overridden = set.themes().get(THEME_NAME_DARK).unwrap();
        // The minimal theme has fewer scopes than the bundled dark; if equal something is wrong.
        let bundled_dark_count = default_dark_theme().style_count();
        assert_ne!(
            overridden.style_count(),
            bundled_dark_count,
            "override replaced the bundled theme"
        );
    }
}
