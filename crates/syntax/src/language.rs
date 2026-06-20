//! Language registry: maps file paths to grammar IDs and provides the tree-sitter language +
//! highlights query for each bundled language. Filled in tasks 7–10.

use std::path::Path;

/// The set of languages bundled with lini. Filled in task 7 (Rust) and task 15 (remaining 10).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LanguageId {
    /// The Rust programming language.
    Rust,
}

/// Errors from grammar loading or highlight-query compilation.
#[derive(Debug, thiserror::Error)]
pub enum SyntaxError {
    /// The grammar for the requested language could not be loaded.
    #[error("grammar load failed for {language}: {reason}")]
    GrammarLoad {
        /// The language whose grammar failed to load.
        language: &'static str,
        /// A human-readable description of the failure.
        reason: String,
    },
    /// A highlight query failed to compile.
    #[error("query compile failed for {language}: {reason}")]
    QueryCompile {
        /// The language whose query failed.
        language: &'static str,
        /// A human-readable description of the failure.
        reason: String,
    },
}

/// Map a file-system path to its language, based on file extension.
///
/// Returns `None` for extensions not covered by the bundled registry.
pub fn language_for_path(_path: &Path) -> Option<LanguageId> {
    // Populated in task 7.
    None
}

/// Return the tree-sitter `Language` and its highlights-query source for `id`.
///
/// The two values form one locked unit — they are always derived from the same pinned grammar crate.
pub fn grammar(_id: LanguageId) -> (tree_sitter::Language, &'static str) {
    // Populated in task 7.
    unimplemented!("grammar registry is populated in task 7")
}
