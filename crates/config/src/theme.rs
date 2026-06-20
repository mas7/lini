//! Theme model: `Theme`, `ResolvedStyle`, `Rgba`, and `ThemeError`.
//!
//! The full implementation arrives in Phase 3 Task 3. This module currently exports
//! the type skeletons so the crate compiles and the public surface is established.

use lini_core::StyleId;

/// A parsed RGBA colour (8-bit channels).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    /// Red channel (0–255).
    pub r: u8,
    /// Green channel (0–255).
    pub g: u8,
    /// Blue channel (0–255).
    pub b: u8,
    /// Alpha channel (0–255, 255 = fully opaque).
    pub a: u8,
}

/// A fully resolved text style: a foreground colour plus decoration flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedStyle {
    /// Foreground colour.
    pub color: Rgba,
    /// Bold weight.
    pub bold: bool,
    /// Italic slant.
    pub italic: bool,
    /// Underline decoration.
    pub underline: bool,
}

/// Errors produced when loading or parsing a theme.
#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
    /// The TOML source was not valid.
    #[error("TOML parse error: {0}")]
    Toml(#[from] toml::de::Error),
    /// A colour literal could not be parsed.
    #[error("malformed colour `{0}`")]
    MalformedColor(String),
}

/// A theme: a `StyleId`-indexed style table plus a scope→`StyleId` resolver.
///
/// The full longest-dotted-prefix resolution logic is implemented in Task 3.
#[derive(Debug)]
pub struct Theme {
    /// Style table indexed by `StyleId::get()`. Index 0 is always `StyleId::DEFAULT`'s style.
    styles: Vec<ResolvedStyle>,
    /// Scope string → `StyleId` map (populated at load time).
    scopes: std::collections::BTreeMap<String, StyleId>,
}

impl Theme {
    /// Construct a `Theme` directly from a style table and scope map.
    ///
    /// `styles[0]` must correspond to `StyleId::DEFAULT`.
    pub fn new(
        styles: Vec<ResolvedStyle>,
        scopes: std::collections::BTreeMap<String, StyleId>,
    ) -> Self {
        Self { styles, scopes }
    }

    /// Resolve a TextMate scope string to a `StyleId` using longest-dotted-prefix matching.
    ///
    /// An unknown scope returns `StyleId::DEFAULT`; this method never panics.
    pub fn resolve(&self, scope: &str) -> StyleId {
        // Full implementation in Task 3.
        self.scopes.get(scope).copied().unwrap_or(StyleId::DEFAULT)
    }

    /// The `ResolvedStyle` at index 0 (`StyleId::DEFAULT`'s slot).
    ///
    /// Invariant: `styles` always contains at least one entry (the default foreground style)
    /// inserted by `Theme::new`. This accessor exposes it without indexing.
    fn default_style(&self) -> &ResolvedStyle {
        // SAFETY invariant: `styles[0]` is always present — `Theme::new` requires a non-empty
        // style table whose first entry is the DEFAULT style.
        self.styles.first().unwrap_or_else(|| {
            // This branch is unreachable by construction; if reached, return a compile-time
            // constant so the invariant violation does not panic in release builds.
            const FALLBACK: &ResolvedStyle = &ResolvedStyle {
                color: Rgba {
                    r: 0xcc,
                    g: 0xcc,
                    b: 0xcc,
                    a: 0xff,
                },
                bold: false,
                italic: false,
                underline: false,
            };
            FALLBACK
        })
    }

    /// Look up the `ResolvedStyle` for a `StyleId`.
    ///
    /// Returns the DEFAULT style if the id is out of range.
    pub fn style(&self, id: StyleId) -> &ResolvedStyle {
        self.styles
            .get(id.get() as usize)
            .unwrap_or_else(|| self.default_style())
    }
}
