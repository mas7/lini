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

/// A bundled language. Each maps to one tree-sitter grammar; `TypeScript`/`Tsx` share a crate but are
/// distinct grammars. HTML/PHP/CSS are wired outer-language only — injections deferred (spec D7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LanguageId {
    /// Rust.
    Rust,
    /// TypeScript (non-JSX).
    TypeScript,
    /// TSX (TypeScript + JSX).
    Tsx,
    /// JavaScript (and JSX).
    JavaScript,
    /// Python.
    Python,
    /// Go.
    Go,
    /// C.
    C,
    /// JSON.
    Json,
    /// Markdown (the outer block grammar only — inline injections deferred, D7).
    Markdown,
    /// PHP.
    Php,
    /// HTML (outer grammar only — JS/CSS injections deferred, D7).
    Html,
    /// CSS.
    Css,
}

impl LanguageId {
    /// The human-readable display label for this language (e.g. `"Rust"`).
    ///
    /// Used by IDE chrome — notably the workbench status bar — to show the active document's
    /// language. The single source of truth for the id → label mapping (no UI-side hand-rolling).
    pub fn label(self) -> &'static str {
        match self {
            LanguageId::Rust => "Rust",
            LanguageId::TypeScript => "TypeScript",
            LanguageId::Tsx => "TSX",
            LanguageId::JavaScript => "JavaScript",
            LanguageId::Python => "Python",
            LanguageId::Go => "Go",
            LanguageId::C => "C",
            LanguageId::Json => "JSON",
            LanguageId::Markdown => "Markdown",
            LanguageId::Php => "PHP",
            LanguageId::Html => "HTML",
            LanguageId::Css => "CSS",
        }
    }
}

/// Map a path's extension to a bundled language, or `None` if unrecognized.
pub fn language_for_path(path: &Path) -> Option<LanguageId> {
    match path.extension().and_then(|e| e.to_str()) {
        Some("rs") => Some(LanguageId::Rust),
        Some("ts") => Some(LanguageId::TypeScript),
        Some("tsx") => Some(LanguageId::Tsx),
        Some("js" | "jsx" | "mjs" | "cjs") => Some(LanguageId::JavaScript),
        Some("py") => Some(LanguageId::Python),
        Some("go") => Some(LanguageId::Go),
        Some("c" | "h") => Some(LanguageId::C),
        Some("json") => Some(LanguageId::Json),
        Some("md" | "markdown") => Some(LanguageId::Markdown),
        Some("php") => Some(LanguageId::Php),
        Some("html" | "htm") => Some(LanguageId::Html),
        Some("css") => Some(LanguageId::Css),
        _ => None,
    }
}

/// The tree-sitter `Language` + its highlights-query source for `id`. The const adapter selects the
/// right (possibly oddly-named) consts per grammar crate (spec §9; brief §2).
///
/// # Grammar const patterns (confirmed against the pinned crates, task 15):
/// - `tree-sitter-rust 0.24`: `LANGUAGE` / `HIGHLIGHTS_QUERY`.
/// - `tree-sitter-typescript 0.23`: `LANGUAGE_TYPESCRIPT` / `LANGUAGE_TSX`, both `HIGHLIGHTS_QUERY`.
/// - `tree-sitter-javascript 0.25`: `LANGUAGE` / `HIGHLIGHT_QUERY` (singular).
/// - `tree-sitter-python 0.25`, `tree-sitter-go 0.25`, `tree-sitter-json 0.24`,
///   `tree-sitter-html 0.23`, `tree-sitter-css 0.25`: `LANGUAGE` / `HIGHLIGHTS_QUERY`.
/// - `tree-sitter-c 0.24`: `LANGUAGE` / `HIGHLIGHT_QUERY` (singular).
/// - `tree-sitter-md 0.5`: `LANGUAGE` (outer block grammar) / `HIGHLIGHT_QUERY_BLOCK`.
/// - `tree-sitter-php 0.24`: `LANGUAGE_PHP` (full) / `HIGHLIGHTS_QUERY`.
pub fn grammar(id: LanguageId) -> (tree_sitter::Language, &'static str) {
    match id {
        LanguageId::Rust => (
            tree_sitter::Language::from(tree_sitter_rust::LANGUAGE),
            tree_sitter_rust::HIGHLIGHTS_QUERY,
        ),
        LanguageId::TypeScript => (
            tree_sitter::Language::from(tree_sitter_typescript::LANGUAGE_TYPESCRIPT),
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
        ),
        LanguageId::Tsx => (
            tree_sitter::Language::from(tree_sitter_typescript::LANGUAGE_TSX),
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
        ),
        LanguageId::JavaScript => (
            tree_sitter::Language::from(tree_sitter_javascript::LANGUAGE),
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ),
        LanguageId::Python => (
            tree_sitter::Language::from(tree_sitter_python::LANGUAGE),
            tree_sitter_python::HIGHLIGHTS_QUERY,
        ),
        LanguageId::Go => (
            tree_sitter::Language::from(tree_sitter_go::LANGUAGE),
            tree_sitter_go::HIGHLIGHTS_QUERY,
        ),
        LanguageId::C => (
            tree_sitter::Language::from(tree_sitter_c::LANGUAGE),
            tree_sitter_c::HIGHLIGHT_QUERY,
        ),
        LanguageId::Json => (
            tree_sitter::Language::from(tree_sitter_json::LANGUAGE),
            tree_sitter_json::HIGHLIGHTS_QUERY,
        ),
        LanguageId::Markdown => (
            tree_sitter::Language::from(tree_sitter_md::LANGUAGE),
            tree_sitter_md::HIGHLIGHT_QUERY_BLOCK,
        ),
        LanguageId::Php => (
            tree_sitter::Language::from(tree_sitter_php::LANGUAGE_PHP),
            tree_sitter_php::HIGHLIGHTS_QUERY,
        ),
        LanguageId::Html => (
            tree_sitter::Language::from(tree_sitter_html::LANGUAGE),
            tree_sitter_html::HIGHLIGHTS_QUERY,
        ),
        LanguageId::Css => (
            tree_sitter::Language::from(tree_sitter_css::LANGUAGE),
            tree_sitter_css::HIGHLIGHTS_QUERY,
        ),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::{highlight, reparse, HighlightMap};
    use lini_core::StyleId;
    use lini_text::Buffer;
    use std::path::Path;

    #[test]
    fn extensions_map_to_languages() {
        assert_eq!(language_for_path(Path::new("a.rs")), Some(LanguageId::Rust));
        assert_eq!(
            language_for_path(Path::new("a.ts")),
            Some(LanguageId::TypeScript)
        );
        assert_eq!(language_for_path(Path::new("a.tsx")), Some(LanguageId::Tsx));
        assert_eq!(
            language_for_path(Path::new("a.jsx")),
            Some(LanguageId::JavaScript)
        );
        assert_eq!(
            language_for_path(Path::new("a.py")),
            Some(LanguageId::Python)
        );
        assert_eq!(language_for_path(Path::new("a.go")), Some(LanguageId::Go));
        assert_eq!(language_for_path(Path::new("a.h")), Some(LanguageId::C));
        assert_eq!(
            language_for_path(Path::new("a.json")),
            Some(LanguageId::Json)
        );
        assert_eq!(
            language_for_path(Path::new("a.md")),
            Some(LanguageId::Markdown)
        );
        assert_eq!(language_for_path(Path::new("a.php")), Some(LanguageId::Php));
        assert_eq!(
            language_for_path(Path::new("a.htm")),
            Some(LanguageId::Html)
        );
        assert_eq!(language_for_path(Path::new("a.css")), Some(LanguageId::Css));
        assert_eq!(language_for_path(Path::new("noext")), None);
        assert_eq!(language_for_path(Path::new("a.unknown")), None);
    }

    /// Golden: every bundled grammar loads with a compatible ABI (`set_language` succeeds — this is
    /// the per-language ABI assertion, TypeScript being the known laggard), its highlights query
    /// compiles, a known snippet parses, and (where the grammar captures anything in the snippet) the
    /// highlight pass yields at least one non-default run. Markdown uses the block-only query (D7), so
    /// it is asserted parse+compile only.
    #[test]
    fn every_grammar_loads_compiles_and_styles() {
        // (language, snippet, expect a styled run)
        let cases: &[(LanguageId, &str, bool)] = &[
            (LanguageId::Rust, "fn main() { let x = 1; }", true),
            (
                LanguageId::TypeScript,
                "function f(): number { return 1; }",
                true,
            ),
            (LanguageId::Tsx, "const x: number = 1;\n", true),
            (LanguageId::JavaScript, "function f() { return 1; }", true),
            (LanguageId::Python, "def f():\n    return 1\n", true),
            (LanguageId::Go, "package main\nfunc main() {}\n", true),
            (LanguageId::C, "int main(void) { return 0; }", true),
            (LanguageId::Json, "{\"a\": 1, \"b\": [true, null]}", true),
            (
                LanguageId::Markdown,
                "# Title\n\nsome **bold** text\n",
                false,
            ),
            (LanguageId::Php, "<?php function f() { return 1; }", true),
            (LanguageId::Html, "<div class=\"x\">hi</div>", true),
            (LanguageId::Css, "a { color: red; }", true),
        ];
        for &(id, src, expect_styled) in cases {
            let (lang, query_src) = grammar(id);
            let mut parser = tree_sitter::Parser::new();
            parser
                .set_language(&lang)
                .unwrap_or_else(|e| panic!("{id:?}: ABI-incompatible with tree-sitter 0.26: {e}"));
            let query = tree_sitter::Query::new(&lang, query_src)
                .unwrap_or_else(|e| panic!("{id:?}: highlights query failed to compile: {e}"));
            let snap = Buffer::new(src).snapshot();
            let tree = reparse(&snap, None, id, &|| false)
                .unwrap_or_else(|| panic!("{id:?}: reparse returned None"));
            let names: Vec<&str> = query.capture_names().to_vec();
            // Each capture name → a distinct non-default StyleId, so any capture is observable.
            let map = HighlightMap::build(&names, |n| {
                let idx = names
                    .iter()
                    .position(|m| *m == n)
                    .map(|i| i + 1)
                    .unwrap_or(0);
                StyleId(idx as u32)
            });
            let cache = highlight(&tree, &snap, 0..snap.len_bytes(), &query, &map);
            if expect_styled {
                let styled = (0..snap.len_lines())
                    .any(|row| cache.runs(row).iter().any(|r| r.style != StyleId::DEFAULT));
                assert!(
                    styled,
                    "{id:?}: expected at least one styled run over {src:?}"
                );
            }
        }
    }
}
