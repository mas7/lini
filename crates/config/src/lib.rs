//! `lini-config` — the themes-only theme model. See `AGENTS.md` for this crate's charter.

mod theme;
pub use theme::{ResolvedStyle, Rgba, Theme, ThemeBuilder, ThemeError};

mod default_theme;
pub use default_theme::default_dark_theme;
