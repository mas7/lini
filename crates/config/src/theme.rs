//! The theme model: colors, resolved styles, and the scope → `StyleId` index (spec §7).

use lini_core::StyleId;
use std::collections::BTreeMap;

/// Errors building a theme from TOML.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ThemeError {
    /// The embedded/parsed TOML was not valid.
    #[error("theme TOML is invalid: {0}")]
    Toml(String),
    /// A color literal was not `#rrggbb` or `#rrggbbaa`.
    #[error("invalid color literal {literal:?} for scope {scope:?}")]
    Color {
        /// The offending color string.
        literal: String,
        /// The scope it was attached to.
        scope: String,
    },
}

/// An 8-bit-per-channel RGBA color parsed from a `#rrggbb` / `#rrggbbaa` literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rgba {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
    /// Alpha channel (`0xff` = opaque).
    pub a: u8,
}

impl Rgba {
    /// An opaque color from RGB channels.
    pub fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 0xff }
    }

    /// Parse a `#rrggbb` or `#rrggbbaa` literal. `scope` is only used to build a precise error.
    pub fn parse(literal: &str, scope: &str) -> Result<Self, ThemeError> {
        let hex = literal.strip_prefix('#').unwrap_or(literal);
        let err = || ThemeError::Color {
            literal: literal.to_string(),
            scope: scope.to_string(),
        };
        let byte = |i: usize| {
            u8::from_str_radix(hex.get(i..i + 2).ok_or_else(err)?, 16).map_err(|_| err())
        };
        match hex.len() {
            6 => Ok(Self {
                r: byte(0)?,
                g: byte(2)?,
                b: byte(4)?,
                a: 0xff,
            }),
            8 => Ok(Self {
                r: byte(0)?,
                g: byte(2)?,
                b: byte(4)?,
                a: byte(6)?,
            }),
            _ => Err(err()),
        }
    }
}

/// A concrete style a `StyleId` resolves to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ResolvedStyle {
    /// Foreground color.
    pub color: Rgba,
    /// Bold weight.
    pub bold: bool,
    /// Italic slant.
    pub italic: bool,
    /// Underline decoration.
    pub underline: bool,
}

/// A theme: a style table indexed by `StyleId` + a scope → `StyleId` index.
#[derive(Debug, Clone)]
pub struct Theme {
    styles: Vec<ResolvedStyle>,
    scopes: BTreeMap<String, StyleId>,
}

impl Theme {
    /// Resolve a tree-sitter capture scope (e.g. `keyword.control`) to a `StyleId` via longest
    /// dotted-prefix fallback, dot-boundary checked so `key` does not match `keyword`. An unknown
    /// scope resolves to `StyleId::DEFAULT`.
    pub fn resolve(&self, scope: &str) -> StyleId {
        let mut probe = scope;
        loop {
            if let Some(&id) = self.scopes.get(probe) {
                return id;
            }
            // Strip the last `.segment`; the remaining `probe` is a strict dotted prefix, so the
            // boundary check is implicit (we only ever look up whole dot-delimited prefixes).
            match probe.rfind('.') {
                Some(dot) => probe = &probe[..dot],
                None => return StyleId::DEFAULT,
            }
        }
    }

    /// The concrete style for a `StyleId` (index 0 = the default/foreground style).
    pub fn style(&self, id: StyleId) -> &ResolvedStyle {
        self.styles
            .get(id.get() as usize)
            .unwrap_or(&self.styles[0])
    }

    /// The number of styles in the table (for tests / cache sizing).
    pub fn style_count(&self) -> usize {
        self.styles.len()
    }

    /// The scope → `#rrggbb` color map for this theme, in deterministic (sorted) order.
    ///
    /// This is the inverse of [`crate::default_theme::parse_theme`]'s color column: it lets a caller
    /// (the extension crate's built-in theme exporter) reconstruct the theme as a
    /// `ThemeContribution` without duplicating the bundled color tables. The result is keyed by the
    /// `scopes` index (already a `BTreeMap`, so iteration is sorted/deterministic) and each value is
    /// the opaque-foreground color formatted as `#rrggbb` — exactly the form [`Rgba::parse`] reads,
    /// so it round-trips. The alpha channel is not emitted (the contribution color column is RGB).
    pub fn scope_colors(&self) -> BTreeMap<String, String> {
        self.scopes
            .iter()
            .map(|(scope, &id)| {
                let c = self.style(id).color;
                (scope.clone(), format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b))
            })
            .collect()
    }
}

/// Accumulates de-duplicated styles into a `StyleId` table while building a `Theme`. `StyleId(0)` is
/// always the supplied default style.
pub struct ThemeBuilder {
    styles: Vec<ResolvedStyle>,
    scopes: BTreeMap<String, StyleId>,
}

impl ThemeBuilder {
    /// Start a builder with `default_style` interned at `StyleId::DEFAULT`.
    pub fn new(default_style: ResolvedStyle) -> Self {
        Self {
            styles: vec![default_style],
            scopes: BTreeMap::new(),
        }
    }

    /// Intern a style, returning its `StyleId` (de-duplicating identical styles).
    pub fn intern(&mut self, style: ResolvedStyle) -> StyleId {
        if let Some(i) = self.styles.iter().position(|s| *s == style) {
            return StyleId(i as u32);
        }
        let id = StyleId(self.styles.len() as u32);
        self.styles.push(style);
        id
    }

    /// Map a scope string to an interned `StyleId`.
    pub fn scope(&mut self, scope: &str, id: StyleId) {
        self.scopes.insert(scope.to_string(), id);
    }

    /// Finalize the theme.
    pub fn build(self) -> Theme {
        Theme {
            styles: self.styles,
            scopes: self.scopes,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_core::StyleId;

    /// A tiny hand-built theme: keyword (1), keyword.control (2), function (3).
    fn fixture() -> Theme {
        let mut b = ThemeBuilder::new(ResolvedStyle::default());
        let kw = b.intern(ResolvedStyle {
            color: Rgba::rgb(0xc5, 0x86, 0xc0),
            ..Default::default()
        });
        let kwc = b.intern(ResolvedStyle {
            color: Rgba::rgb(0x56, 0x9c, 0xd6),
            bold: true,
            ..Default::default()
        });
        let func = b.intern(ResolvedStyle {
            color: Rgba::rgb(0xdc, 0xdc, 0xaa),
            ..Default::default()
        });
        b.scope("keyword", kw);
        b.scope("keyword.control", kwc);
        b.scope("function", func);
        b.build()
    }

    #[test]
    fn longest_dotted_prefix_resolves() {
        let t = fixture();
        // An exact scope resolves to its own interned style (kwc: bold, blue) — not the default,
        // not the parent `keyword` style.
        let kwc = t.style(t.resolve("keyword.control"));
        assert!(kwc.bold, "keyword.control resolves to the bold kwc style");
        assert_eq!(kwc.color, Rgba::rgb(0x56, 0x9c, 0xd6));
        assert_ne!(t.resolve("keyword.control"), t.resolve("keyword"));
        assert_eq!(
            t.resolve("keyword.control.conditional"),
            t.resolve("keyword.control")
        );
        assert_eq!(t.resolve("function.builtin"), t.resolve("function"));
        // unknown -> DEFAULT.
        assert_eq!(t.resolve("nonsense"), StyleId::DEFAULT);
    }

    #[test]
    fn dot_boundary_prevents_substring_match() {
        let t = fixture();
        // "key" must NOT match the "keyword" entry — only a dot boundary counts.
        assert_eq!(t.resolve("key"), StyleId::DEFAULT);
    }

    #[test]
    fn style_roundtrips_styleid() {
        let t = fixture();
        let id = t.resolve("keyword.control");
        assert!(t.style(id).bold);
        assert_eq!(t.style(StyleId::DEFAULT), &ResolvedStyle::default());
    }

    #[test]
    fn theme_exposes_scope_color_pairs_in_sorted_order() {
        let t = crate::default_dark_theme();
        let pairs = t.scope_colors();
        // The dark theme defines a `keyword` scope; its value is a 7-char #rrggbb string.
        let kw = pairs.get("keyword").expect("dark theme defines `keyword`");
        assert!(kw.starts_with('#') && kw.len() == 7, "got {kw:?}");
        // Sorted: keys are in ascending order (BTreeMap invariant, asserted explicitly).
        let keys: Vec<&String> = pairs.keys().collect();
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(
            keys, sorted,
            "scope_colors must be deterministically ordered"
        );
    }

    #[test]
    fn scope_colors_round_trips_through_parse() {
        // Each emitted `#rrggbb` is exactly what `Rgba::parse` consumes: the color round-trips.
        let t = crate::default_dark_theme();
        for (scope, hex) in t.scope_colors() {
            let parsed = Rgba::parse(&hex, &scope).expect("emitted color must re-parse");
            assert_eq!(parsed, t.style(t.resolve(&scope)).color);
        }
    }

    proptest::proptest! {
        #[test]
        fn resolve_is_total_and_prefix_consistent(scope in "[a-z]{1,8}(\\.[a-z]{1,8}){0,4}") {
            let t = fixture();
            let id = t.resolve(&scope);                  // never panics
            // The child of any resolvable scope resolves to the same id (longest-prefix is stable).
            let child = format!("{scope}.x");
            proptest::prop_assert_eq!(t.resolve(&child), id);
        }
    }
}
