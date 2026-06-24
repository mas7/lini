//! The bundled default themes (dark + light, embedded TOML → `Theme`), and the shared TOML parser.

use crate::theme::{ResolvedStyle, Rgba, Theme, ThemeBuilder, ThemeError};

/// The embedded dark theme source (parsed once on call).
const DARK_TOML: &str = include_str!("../themes/dark.toml");

/// The embedded light theme source (parsed once on call).
const LIGHT_TOML: &str = include_str!("../themes/light.toml");

/// Parse the bundled dark theme. Panics only on a malformed *bundled* theme — which is a build-time
/// invariant covered by the unit test, never a runtime input — so the binary edge uses the
/// `Result`-returning [`parse_theme`] for any externally-sourced TOML later.
pub fn default_dark_theme() -> Theme {
    #[allow(
        clippy::expect_used,
        reason = "the bundled theme is a build-time constant, pinned by a unit test"
    )]
    parse_theme(DARK_TOML).expect("bundled dark theme must parse")
}

/// Parse the bundled light ("Daylight") theme. Panics only on a malformed *bundled* theme — a
/// build-time invariant pinned by a unit test, never reachable from runtime input.
pub fn default_light_theme() -> Theme {
    #[allow(
        clippy::expect_used,
        reason = "the bundled theme is a build-time constant, pinned by a unit test"
    )]
    parse_theme(LIGHT_TOML).expect("bundled light theme must parse")
}

/// Parse a theme from TOML. Each entry is either a `"#rrggbb"` string (fg only) or a table
/// `{ fg, bold, italic, underline }`. Returns `ThemeError` on malformed TOML or a bad color.
///
/// This is `pub` (and re-exported from the crate root) so that `Config`, the bundled-theme
/// constructor functions, AND the `lini-extension` contribution bridge can share the same parser
/// without code duplication — the contribution path and the user-`[themes]` path run through ONE
/// parser, yielding one warning shape. Callers wanting the *active* theme should still prefer the
/// typed `Config::theme()` accessor.
pub fn parse_theme(src: &str) -> Result<Theme, ThemeError> {
    let table: toml::Table = src
        .parse()
        .map_err(|e: toml::de::Error| ThemeError::Toml(e.to_string()))?;
    let mut b = ThemeBuilder::new(ResolvedStyle::default());
    for (scope, value) in &table {
        let style = parse_style(scope, value)?;
        let id = b.intern(style);
        b.scope(scope, id);
    }
    Ok(b.build())
}

/// Parse one scope's value (string fg, or a table with optional modifiers).
fn parse_style(scope: &str, value: &toml::Value) -> Result<ResolvedStyle, ThemeError> {
    match value {
        toml::Value::String(s) => Ok(ResolvedStyle {
            color: Rgba::parse(s, scope)?,
            ..Default::default()
        }),
        toml::Value::Table(t) => {
            let color = match t.get("fg").and_then(|v| v.as_str()) {
                Some(s) => Rgba::parse(s, scope)?,
                None => Rgba::default(),
            };
            let flag = |k: &str| t.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
            Ok(ResolvedStyle {
                color,
                bold: flag("bold"),
                italic: flag("italic"),
                underline: flag("underline"),
            })
        }
        _ => Err(ThemeError::Color {
            literal: value.to_string(),
            scope: scope.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_core::StyleId;

    #[test]
    fn bundled_theme_parses_and_resolves_canonical_scopes() {
        let t = default_dark_theme();
        for scope in [
            "keyword",
            "keyword.control",
            "function.builtin",
            "type",
            "string.escape",
            "comment.block.doc",
            "constant.numeric",
            "variable.parameter",
            "punctuation.bracket",
            "operator",
            "namespace",
            "tag",
            "constructor",
        ] {
            assert_ne!(
                t.resolve(scope),
                StyleId::DEFAULT,
                "{scope} should resolve to a real style"
            );
        }
        // comment is italic per the TOML table form.
        assert!(t.style(t.resolve("comment")).italic);
        // a child falls back to its dotted parent.
        assert_eq!(
            t.resolve("keyword.control.conditional"),
            t.resolve("keyword.control")
        );
    }

    #[test]
    fn unmatched_scope_resolves_to_default() {
        let t = default_dark_theme();
        assert_eq!(t.resolve("nonsense.xyz"), StyleId::DEFAULT);
    }

    #[test]
    fn parse_theme_errors_on_bad_toml() {
        let result = parse_theme("not valid toml ===");
        assert!(result.is_err());
    }

    #[test]
    fn parse_theme_errors_on_bad_color() {
        let result = parse_theme(r#"keyword = "notacolor""#);
        assert!(matches!(result, Err(ThemeError::Color { .. })));
    }

    /// The canonical scope list — must resolve to a non-DEFAULT id in BOTH bundled themes.
    const CANONICAL_SCOPES: &[&str] = &[
        "keyword",
        "keyword.control",
        "function.builtin",
        "type",
        "string.escape",
        "comment.block.doc",
        "constant.numeric",
        "variable.parameter",
        "punctuation.bracket",
        "operator",
        "namespace",
        "tag",
        "constructor",
    ];

    #[test]
    fn bundled_light_theme_parses_and_resolves_canonical_scopes() {
        let t = default_light_theme();
        for scope in CANONICAL_SCOPES {
            assert_ne!(
                t.resolve(scope),
                StyleId::DEFAULT,
                "light theme: {scope} should resolve to a real style"
            );
        }
        // comment is italic per the TOML table form.
        assert!(t.style(t.resolve("comment")).italic);
        // a child falls back to its dotted parent.
        assert_eq!(
            t.resolve("keyword.control.conditional"),
            t.resolve("keyword.control")
        );
    }

    #[test]
    fn dark_and_light_cover_the_same_canonical_scopes() {
        let dark = default_dark_theme();
        let light = default_light_theme();
        for scope in CANONICAL_SCOPES {
            assert_ne!(
                dark.resolve(scope),
                StyleId::DEFAULT,
                "dark: {scope} missing"
            );
            assert_ne!(
                light.resolve(scope),
                StyleId::DEFAULT,
                "light: {scope} missing"
            );
        }
    }

    #[test]
    fn default_light_theme_round_trips() {
        // Ensure `default_light_theme()` is idempotent — two calls yield equal style counts.
        let a = default_light_theme();
        let b = default_light_theme();
        assert_eq!(a.style_count(), b.style_count());
    }
}
