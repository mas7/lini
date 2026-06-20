//! The language registry: extension → `LanguageId` → `(Language, highlights query)`. The const
//! adapter papers over grammar-crate naming inconsistencies (spec §9; brief §2).

use std::path::Path;

/// Errors from the language layer (grammar load / query compile).
#[derive(Debug, thiserror::Error)]
pub enum SyntaxError {
    /// A grammar's ABI is incompatible with the pinned tree-sitter core.
    #[error("grammar for {language:?} is ABI-incompatible: {source}")]
    Abi {
        /// Which language failed.
        language: LanguageId,
        /// The underlying tree-sitter error.
        #[source]
        source: tree_sitter::LanguageError,
    },
    /// A highlights query failed to compile.
    #[error("highlights query for {language:?} failed to compile: {source}")]
    Query {
        /// Which language failed.
        language: LanguageId,
        /// The underlying tree-sitter error.
        #[source]
        source: tree_sitter::QueryError,
    },
}

/// A bundled language. The fan-out task (15) adds the other 10 variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LanguageId {
    /// Rust.
    Rust,
}

/// Map a path's extension to a bundled language, or `None` if unrecognized.
pub fn language_for_path(path: &Path) -> Option<LanguageId> {
    match path.extension().and_then(|e| e.to_str()) {
        Some("rs") => Some(LanguageId::Rust),
        _ => None,
    }
}

/// The tree-sitter `Language` + its highlights-query source for `id`. The const adapter selects the
/// right (possibly oddly-named) consts per grammar crate (spec §9; brief §2).
///
/// # Grammar const patterns (verified against pinned crates — update in task 15):
/// - Rust (`tree-sitter-rust 0.24.2`): `tree_sitter_rust::LANGUAGE` (`LanguageFn`) →
///   `tree_sitter::Language::from(...)` ; `tree_sitter_rust::HIGHLIGHTS_QUERY` (`&'static str`).
pub fn grammar(id: LanguageId) -> (tree_sitter::Language, &'static str) {
    match id {
        LanguageId::Rust => (
            tree_sitter::Language::from(tree_sitter_rust::LANGUAGE),
            tree_sitter_rust::HIGHLIGHTS_QUERY,
        ),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use std::path::Path;

    #[test]
    fn rust_extension_maps_to_rust() {
        assert_eq!(
            language_for_path(Path::new("foo/bar.rs")),
            Some(LanguageId::Rust)
        );
        assert_eq!(language_for_path(Path::new("noext")), None);
        assert_eq!(language_for_path(Path::new("foo.unknown")), None);
    }

    #[test]
    fn rust_grammar_loads_without_abi_panic() {
        let (lang, query_src) = grammar(LanguageId::Rust);
        // set_language must accept the grammar (no LanguageError::Version) ...
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&lang)
            .expect("rust grammar ABI-compatible with tree-sitter 0.26");
        // ... and its highlights query must compile.
        let query =
            tree_sitter::Query::new(&lang, query_src).expect("rust highlights query compiles");
        assert!(!query.capture_names().is_empty());
    }
}
