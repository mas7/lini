//! Per-language indent/comment configuration (this area owns it). Pure data; the transforms in
//! `lini_text` receive these as plain params so `text` stays language-agnostic.
use crate::LanguageId;

/// Indentation settings for a language (soft vs hard tabs, tab width).
#[derive(Debug, Clone, Copy)]
pub struct IndentConfig {
    /// Insert spaces (soft tabs) rather than a hard `\t`.
    pub use_spaces: bool,
    /// The number of columns one indent unit occupies.
    pub tab_width: usize,
    /// Whether a trailing `:` opens a new indented block (Python/YAML style).
    pub colon_blocks: bool,
}
impl Default for IndentConfig {
    fn default() -> Self {
        Self {
            use_spaces: true,
            tab_width: 4,
            colon_blocks: false,
        }
    }
}
/// The indent config for `lang` (Python/YAML use colon blocks; the Go family uses hard tabs).
pub fn indent_config(lang: LanguageId) -> IndentConfig {
    match lang {
        LanguageId::Go => IndentConfig {
            use_spaces: false,
            tab_width: 4,
            colon_blocks: false,
        },
        LanguageId::Python => IndentConfig {
            use_spaces: true,
            tab_width: 4,
            colon_blocks: true,
        },
        _ => IndentConfig::default(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn go_uses_hard_tabs() {
        let c = indent_config(LanguageId::Go);
        assert!(!c.use_spaces);
        assert!(!c.colon_blocks);
    }

    #[test]
    fn python_uses_colon_blocks_and_spaces() {
        let c = indent_config(LanguageId::Python);
        assert!(c.use_spaces);
        assert!(c.colon_blocks);
        assert_eq!(c.tab_width, 4);
    }

    #[test]
    fn default_is_four_spaces_no_colon_blocks() {
        let c = indent_config(LanguageId::Rust);
        assert!(c.use_spaces);
        assert_eq!(c.tab_width, 4);
        assert!(!c.colon_blocks);
        // `Default` matches the fall-through arm.
        let d = IndentConfig::default();
        assert_eq!(c.use_spaces, d.use_spaces);
        assert_eq!(c.tab_width, d.tab_width);
        assert_eq!(c.colon_blocks, d.colon_blocks);
    }
}
