//! The bundled default dark theme, embedded as a TOML string literal.
//!
//! The full TOML schema and parse logic are implemented in Phase 3 Task 4.
//! This module provides the `default_dark_theme()` function skeleton so the crate compiles.

use crate::{ResolvedStyle, Rgba, Theme};

/// Return the bundled default dark theme.
///
/// The default style (index 0 / `StyleId::DEFAULT`) is a light-grey foreground on a dark
/// background. The full scope table is populated in Task 4.
pub fn default_dark_theme() -> Theme {
    let default_style = ResolvedStyle {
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
    Theme::new(vec![default_style], std::collections::BTreeMap::new())
}
