//! Per-language auto-pairing bracket/quote table (spec §3.2, EDIT-D3).
use crate::LanguageId;

/// One auto-pairing pair. `open`/`close` are single chars; `is_quote` suppresses pairing before
/// word chars (no `""` mid-identifier).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BracketPair {
    /// The opening char typed by the user.
    pub open: char,
    /// The closing char auto-inserted after the caret.
    pub close: char,
    /// Whether this pair is a quote (open == close), which gates pairing before word chars.
    pub is_quote: bool,
}

/// The bracket/quote pairs used for source code and plain text.
pub const DEFAULT_PAIRS: &[BracketPair] = &[
    BracketPair {
        open: '(',
        close: ')',
        is_quote: false,
    },
    BracketPair {
        open: '[',
        close: ']',
        is_quote: false,
    },
    BracketPair {
        open: '{',
        close: '}',
        is_quote: false,
    },
    BracketPair {
        open: '"',
        close: '"',
        is_quote: true,
    },
    BracketPair {
        open: '\'',
        close: '\'',
        is_quote: true,
    },
];

/// The auto-pairs for `lang`. Every bundled language shares [`DEFAULT_PAIRS`] today; the match is
/// exhaustive (no catch-all) so adding a language forces a deliberate choice here.
pub fn bracket_pairs(lang: LanguageId) -> &'static [BracketPair] {
    use LanguageId::*;
    match lang {
        Rust | JavaScript | TypeScript | Tsx | Python | Go | C | Json | Markdown | Php | Html
        | Css => DEFAULT_PAIRS,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::LanguageId;
    #[test]
    fn rust_has_five_pairs() {
        let p = bracket_pairs(LanguageId::Rust);
        assert_eq!(p.len(), 5);
        assert!(p
            .iter()
            .any(|b| b.open == '(' && b.close == ')' && !b.is_quote));
        assert!(p.iter().any(|b| b.open == '"' && b.is_quote));
    }
    #[test]
    fn default_pairs_nonempty() {
        assert!(!DEFAULT_PAIRS.is_empty());
    }
}
