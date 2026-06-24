//! The two bundled themes (`dark`, `light`) re-expressed as registry [`ThemeContribution`]s.
//!
//! This is the data-only half of "built-ins are contributions too": instead of
//! `lini_config::ThemeSet::bundled()` being the source of truth, the contribution registry is — and
//! these contributions feed it at startup. The style tables are NOT duplicated here; they are read
//! from `lini_config`'s bundled `Theme`s via [`lini_config::Theme::scope_styles`].

use std::collections::BTreeMap;

use lini_config::{default_dark_theme, default_light_theme, THEME_NAME_DARK, THEME_NAME_LIGHT};

use crate::manifest::{ThemeContribution, ThemeScopeStyle};

/// Map a bundled `Theme`'s resolved scope styles into the contribution form, formatting each
/// foreground as `#rrggbb` (the form [`lini_config::Rgba::parse`] reads) and carrying the
/// bold/italic/underline modifiers verbatim so the rebuild is lossless.
fn to_scope_styles(t: &lini_config::Theme) -> BTreeMap<String, ThemeScopeStyle> {
    t.scope_styles()
        .into_iter()
        .map(|(scope, rs)| {
            (
                scope,
                ThemeScopeStyle {
                    color: format!("#{:02x}{:02x}{:02x}", rs.color.r, rs.color.g, rs.color.b),
                    bold: rs.bold,
                    italic: rs.italic,
                    underline: rs.underline,
                },
            )
        })
        .collect()
}

/// Build the built-in theme contributions, in bundled order (`dark`, then `light`).
///
/// Each is a path-less [`ThemeContribution`] carrying its style data inline (via
/// [`lini_config::Theme::scope_styles`]); the registry is later populated from this list (Task B3),
/// so a user/workspace theme contributed at a higher precedence tier can replace one by name
/// without this code changing.
pub fn theme_contributions() -> Vec<ThemeContribution> {
    vec![
        ThemeContribution {
            name: THEME_NAME_DARK.to_string(),
            path: String::new(),
            scopes: to_scope_styles(&default_dark_theme()),
        },
        ThemeContribution {
            name: THEME_NAME_LIGHT.to_string(),
            path: String::new(),
            scopes: to_scope_styles(&default_light_theme()),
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
        // The exported map is exactly the bundled dark theme's resolved styles.
        assert_eq!(dark.scopes, to_scope_styles(&default_dark_theme()));
        assert!(!dark.scopes.is_empty(), "dark theme must contribute scopes");
        // A STYLED scope survives losslessly: `comment` is italic in the bundled dark theme, and
        // its color is a 7-char `#rrggbb` literal — the regression guard that the full style
        // (not just color) crosses the contribution boundary.
        let comment = dark.scopes.get("comment").expect("dark defines `comment`");
        assert!(comment.italic, "comment's italic modifier must survive");
        let keyword = dark.scopes.get("keyword").expect("dark defines `keyword`");
        assert!(
            keyword.color.starts_with('#') && keyword.color.len() == 7,
            "keyword color is #rrggbb, got {:?}",
            keyword.color
        );
    }

    #[test]
    fn light_contribution_mirrors_bundled_light_theme() {
        let c = theme_contributions();
        let light = c
            .iter()
            .find(|t| t.name == THEME_NAME_LIGHT)
            .expect("light present");
        assert_eq!(light.scopes, to_scope_styles(&default_light_theme()));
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
