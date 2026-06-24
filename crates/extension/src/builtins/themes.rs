//! The two bundled themes (`dark`, `light`) re-expressed as registry [`ThemeContribution`]s.
//!
//! This is the data-only half of "built-ins are contributions too": instead of
//! `lini_config::ThemeSet::bundled()` being the source of truth, the contribution registry is — and
//! these contributions feed it at startup. The color tables are NOT duplicated here; they are read
//! from `lini_config`'s bundled `Theme`s via [`lini_config::Theme::scope_colors`].

use lini_config::{default_dark_theme, default_light_theme, THEME_NAME_DARK, THEME_NAME_LIGHT};

use crate::manifest::ThemeContribution;

/// Build the built-in theme contributions, in bundled order (`dark`, then `light`).
///
/// Each is a path-less [`ThemeContribution`] carrying its color data inline (via
/// [`lini_config::Theme::scope_colors`]); the registry is later populated from this list (Task B3),
/// so a user/workspace theme contributed at a higher precedence tier can replace one by name
/// without this code changing.
pub fn theme_contributions() -> Vec<ThemeContribution> {
    vec![
        ThemeContribution {
            name: THEME_NAME_DARK.to_string(),
            path: String::new(),
            scopes: default_dark_theme().scope_colors(),
        },
        ThemeContribution {
            name: THEME_NAME_LIGHT.to_string(),
            path: String::new(),
            scopes: default_light_theme().scope_colors(),
        },
    ]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_config::{default_dark_theme, default_light_theme, THEME_NAME_DARK, THEME_NAME_LIGHT};

    #[test]
    fn exports_exactly_dark_and_light_in_order() {
        let c = theme_contributions();
        let names: Vec<&str> = c.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec![THEME_NAME_DARK, THEME_NAME_LIGHT]);
    }

    #[test]
    fn dark_contribution_mirrors_bundled_dark_theme() {
        let c = theme_contributions();
        let dark = c
            .iter()
            .find(|t| t.name == THEME_NAME_DARK)
            .expect("dark present");
        assert_eq!(dark.scopes, default_dark_theme().scope_colors());
        assert!(!dark.scopes.is_empty(), "dark theme must contribute scopes");
    }

    #[test]
    fn light_contribution_mirrors_bundled_light_theme() {
        let c = theme_contributions();
        let light = c
            .iter()
            .find(|t| t.name == THEME_NAME_LIGHT)
            .expect("light present");
        assert_eq!(light.scopes, default_light_theme().scope_colors());
        assert!(
            !light.scopes.is_empty(),
            "light theme must contribute scopes"
        );
    }

    #[test]
    fn built_in_contributions_carry_no_file_path() {
        // Built-ins are inline-only: they have no extension-root file to load.
        for t in theme_contributions() {
            assert!(t.path.is_empty(), "built-in {} must be path-less", t.name);
        }
    }
}
