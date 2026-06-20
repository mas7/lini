//! The editor-side syntax holder: the per-buffer `Syntax`, the compiled highlights `Query`, the
//! `HighlightMap` (theme-applied), and the current `TokenCache`. Owns the scheduling glue that
//! `syntax` (headless) deliberately does not (spec §10).

use lini_config::Theme;
use lini_syntax::{grammar, highlight, HighlightMap, LanguageId, Syntax, TokenCache, TokenRun};
use lini_text::Snapshot;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// Holds everything the editor needs to highlight one buffer.
pub struct EditorSyntax {
    syntax: Syntax,
    query: Arc<tree_sitter::Query>,
    map: HighlightMap,
    cache: Option<Rc<TokenCache>>,
    /// Bumped on every edit; a background reparse is stale if a newer generation exists.
    generation: Arc<AtomicUsize>,
}

impl EditorSyntax {
    /// Build the holder for `language` under `theme`. Compiles the highlights query once and builds
    /// the `HighlightMap` once (per grammar, theme).
    pub fn new(language: LanguageId, theme: &Theme) -> Result<Self, lini_syntax::SyntaxError> {
        let (lang, query_src) = grammar(language);
        let query = tree_sitter::Query::new(&lang, query_src)
            .map_err(|source| lini_syntax::SyntaxError::Query { language, source })?;
        let names: Vec<&str> = query.capture_names().to_vec();
        let map = HighlightMap::build(&names, |n| theme.resolve(n));
        Ok(Self {
            syntax: Syntax::new(language),
            query: Arc::new(query),
            map,
            cache: None,
            generation: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// The token runs for a visible row (empty → the element paints one default run).
    pub fn runs(&self, row: usize) -> &[TokenRun] {
        match &self.cache {
            Some(c) => c.runs(row),
            None => &[],
        }
    }

    /// A cheap `Rc` clone of the current token cache (for the element's per-row run closure).
    pub fn cache(&self) -> Option<Rc<TokenCache>> {
        self.cache.clone()
    }

    /// Interpolate the tree across an edit and bump the generation (UI thread, cheap).
    pub fn on_edit(&mut self, edits: &[tree_sitter::InputEdit]) {
        for e in edits {
            self.syntax.edit(e);
        }
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    /// The current generation (the spawned reparse compares against this to supersede).
    pub fn current_generation(&self) -> usize {
        self.generation.load(Ordering::SeqCst)
    }

    /// A clone of the generation counter for the background task's cancellation check.
    pub fn generation_handle(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.generation)
    }

    /// The language (for the spawned `reparse`).
    pub fn language(&self) -> LanguageId {
        self.syntax.language()
    }

    /// A clone of the current tree for the spawned reparse's `old_tree` (interpolated by `on_edit`).
    pub fn tree_for_reparse(&self) -> Option<tree_sitter::Tree> {
        self.syntax.tree().cloned()
    }

    /// Install a completed reparse (UI thread) IF still current, then re-highlight `viewport`.
    /// Returns `true` if installed (caller then `cx.notify()`s); `false` if discarded as stale.
    pub fn install_if_current(
        &mut self,
        tree: tree_sitter::Tree,
        parsed_generation: usize,
        text: &Snapshot,
        viewport: std::ops::Range<usize>,
    ) -> bool {
        if parsed_generation != self.generation.load(Ordering::SeqCst) {
            return false; // a newer edit superseded this parse
        }
        let version = text.version();
        self.syntax.set_tree(tree, version);
        self.rehighlight(text, viewport);
        true
    }

    /// Enter degraded (plain-text) mode: drop the token cache so the element renders plain, drop the
    /// tree (a later return to highlightable does a full parse), and bump the generation to supersede
    /// any in-flight parse. Used when a file becomes too large / has a too-long line to highlight.
    pub fn degrade(&mut self) {
        self.cache = None;
        self.invalidate(); // clears the tree + bumps the generation
    }

    /// Invalidate the current tree (the next reparse becomes a full parse) and bump the generation
    /// so any in-flight background parse is superseded. Used on undo/redo, which produce no
    /// `ChangeSet` to interpolate the tree with.
    pub fn invalidate(&mut self) {
        self.syntax.clear_tree();
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    /// Re-highlight `viewport` from the current tree (called on install and on scroll).
    pub fn rehighlight(&mut self, text: &Snapshot, viewport: std::ops::Range<usize>) {
        if let Some(tree) = self.syntax.tree() {
            self.cache = Some(Rc::new(highlight(
                tree,
                text,
                viewport,
                &self.query,
                &self.map,
            )));
        }
    }
}
