//! `lini-syntax` — the pure, headless syntax engine. See `AGENTS.md` for this crate's charter.

mod language;
pub use language::{grammar, language_for_path, LanguageId, SyntaxError};

mod edit;
pub use edit::input_edit_from_change;

mod parse;
pub use parse::{reparse, Syntax};

mod highlight;
pub use highlight::{highlight, HighlightMap, TokenCache, TokenRun};

mod degraded;
pub use degraded::{should_highlight, MAX_LINE_BYTES};

mod symbols;
pub use symbols::{symbols, tags_query, Symbol, SymbolKind};

mod lang_config;
pub use lang_config::{comment_config, indent_config, CommentConfig, IndentConfig};

mod brackets;
pub use brackets::{bracket_pairs, BracketPair, DEFAULT_PAIRS};

mod select;
pub use select::syntactic_expand;
