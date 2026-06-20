//! Viewport-first token highlighting over an incrementally-`edit`ed `Tree`.
//!
//! Filled in tasks 9–10.

use std::sync::Arc;

use lini_core::StyleId;
use lini_text::Snapshot;
use tree_sitter::Tree;

/// A map from tree-sitter capture indices to `StyleId`s, built once per (grammar, theme) pair.
///
/// Access via `get(capture_id)` is O(1); indices past the end return `StyleId::DEFAULT`.
#[derive(Debug, Clone)]
pub struct HighlightMap(Arc<[StyleId]>);

impl HighlightMap {
    /// Build a `HighlightMap` from the capture names exported by a grammar's highlight query.
    ///
    /// `resolve` maps each capture name (e.g. `"keyword"`) to a `StyleId` in the current theme.
    pub fn build(capture_names: &[&str], resolve: impl Fn(&str) -> StyleId) -> Self {
        let ids: Arc<[StyleId]> = capture_names.iter().map(|n| resolve(n)).collect();
        Self(ids)
    }

    /// Return the `StyleId` for capture index `idx`, or `StyleId::DEFAULT` for out-of-range.
    pub fn get(&self, idx: usize) -> StyleId {
        self.0.get(idx).copied().unwrap_or(StyleId::DEFAULT)
    }
}

/// A single contiguous run of text sharing one `StyleId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenRun {
    /// The style to apply to this run.
    pub style: StyleId,
    /// The byte length of this run.
    pub len: u32,
}

/// A per-visible-row token cache: one `Vec<TokenRun>` per row in the viewport.
#[derive(Debug, Default, Clone)]
pub struct TokenCache(pub Vec<Vec<TokenRun>>);

/// Highlight the visible viewport of `tree` in `text` using `map`.
///
/// Uses a raw `QueryCursor` with `set_byte_range(viewport)` — not `tree-sitter-highlight` — so the
/// caller controls viewport boundaries and match limits directly.
///
/// Returns a `TokenCache` containing one row of `TokenRun`s per line in the viewport.
pub fn highlight(
    _tree: &Tree,
    _text: &Snapshot,
    _viewport: std::ops::Range<usize>,
    _map: &HighlightMap,
) -> TokenCache {
    // Populated in tasks 9–10.
    TokenCache::default()
}
