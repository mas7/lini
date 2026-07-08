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

    /// Apply [`degrade`] only if `started` equals the current generation — i.e. no newer edit
    /// has superseded the background decision that triggered this degrade.
    ///
    /// Returns `true` when the degrade was applied; `false` when discarded as stale.
    /// The caller should `cx.notify()` only on `true`.
    ///
    /// [`degrade`]: Self::degrade
    pub fn degrade_if_current(&mut self, started: usize) -> bool {
        if self.generation.load(Ordering::SeqCst) != started {
            return false;
        }
        self.degrade();
        true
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

    /// Apply `f` to the current parse tree, returning `Some(R)`, or `None` when no tree is
    /// available (plain-text mode or before the first background parse completes).
    ///
    /// Used by `EditorView::on_expand_selection` to query tree-sitter node ranges without
    /// exposing the private `Syntax` field.
    pub fn with_tree<R>(&self, f: impl FnOnce(&tree_sitter::Tree) -> R) -> Option<R> {
        self.syntax.tree().map(f)
    }

    /// Rebuild the [`HighlightMap`] under `theme` (live theme reload, Task 19).
    ///
    /// Each capture name in the compiled query is re-resolved against the new theme so subsequent
    /// `rehighlight` / `install_if_current` calls paint with the new colours.  The compiled `Query`
    /// and the parse tree are unchanged; only the style lookup table is swapped.  The token cache is
    /// also cleared so stale (now wrongly-coloured) cached runs are not rendered until the next
    /// `rehighlight` call overwrites them.
    pub fn rebuild_highlight_map(&mut self, theme: &Theme) {
        let names: Vec<&str> = self.query.capture_names().to_vec();
        self.map = HighlightMap::build(&names, |n| theme.resolve(n));
        // Drop the stale cache: runs still reference the OLD style ids, which would render
        // incorrectly. The caller (`EditorView::set_theme`) follows up with `rehighlight_visible`.
        self.cache = None;
    }
}

/// A compact whole-file color summary for the minimap: (StyleId, byte-length) runs per line.
///
/// Built either from the plain-text fallback (`from_snapshot_plain`) — one DEFAULT run per line —
/// or (in future) from a completed whole-file highlight pass. The minimap element reads this
/// to paint colored blocks without re-running the syntax highlighter.
#[derive(Debug, Clone, Default)]
pub struct LineColorDigest {
    lines: Vec<Vec<(lini_core::StyleId, u32)>>,
}

impl LineColorDigest {
    /// Plain-text fallback: one `StyleId::DEFAULT` run covering each line's byte length.
    ///
    /// Used before the first background parse completes, or in degraded mode.
    pub fn from_snapshot_plain(snap: &lini_text::Snapshot) -> Self {
        let lines = (0..snap.len_lines())
            .map(|r| vec![(lini_core::StyleId::DEFAULT, snap.line(r).len_bytes() as u32)])
            .collect();
        Self { lines }
    }

    /// The number of lines in this digest.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// The (StyleId, byte-length) runs for `row`, or an empty slice if `row` is out of range.
    pub fn line(&self, row: usize) -> &[(lini_core::StyleId, u32)] {
        self.lines.get(row).map(|v| v.as_slice()).unwrap_or(&[])
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Buffer;

    /// Build a minimal `EditorSyntax` for Rust (the grammar that is always available).
    fn make_syntax() -> EditorSyntax {
        EditorSyntax::new(
            lini_syntax::LanguageId::Rust,
            &lini_config::default_dark_theme(),
        )
        .expect("Rust grammar must load")
    }

    /// Parse a small Rust snippet to get a real `tree_sitter::Tree`.
    fn parse_snippet(src: &str) -> tree_sitter::Tree {
        let buf = Buffer::new(src);
        let snap = buf.snapshot();
        lini_syntax::reparse(&snap, None, lini_syntax::LanguageId::Rust, &|| false)
            .expect("parse must succeed for a valid Rust snippet")
    }

    /// `install_if_current` with a stale generation must return `false` and leave the cache `None`.
    #[test]
    fn install_if_current_rejects_stale_generation() {
        let mut es = make_syntax();
        // Bump the generation to 1 (simulating an edit that arrived after the parse started).
        es.on_edit(&[]);
        assert_eq!(
            es.current_generation(),
            1,
            "sanity: one edit = generation 1"
        );

        let src = "fn main() {}";
        let tree = parse_snippet(src);
        let snap = Buffer::new(src).snapshot();

        // Call install_if_current with started=0 (stale) vs live generation=1.
        let installed = es.install_if_current(tree, 0, &snap, 0..snap.len_bytes());
        assert!(!installed, "a stale generation must be rejected");
        assert!(
            es.cache().is_none(),
            "cache must remain None after a stale install"
        );
    }

    /// `install_if_current` with the current generation must return `true` and populate the cache.
    #[test]
    fn install_if_current_accepts_current_generation() {
        let mut es = make_syntax();
        // One edit takes generation to 1; parse started=1 matches the live generation.
        es.on_edit(&[]);
        let started = es.current_generation();
        assert_eq!(started, 1);

        let src = "fn main() {}";
        let tree = parse_snippet(src);
        let snap = Buffer::new(src).snapshot();

        let installed = es.install_if_current(tree, started, &snap, 0..snap.len_bytes());
        assert!(installed, "current generation must be accepted");
        assert!(
            es.cache().is_some(),
            "cache must be populated after a current install"
        );
    }

    /// `degrade_if_current` with a stale generation must return `false` and leave the state unchanged.
    #[test]
    fn degrade_if_current_rejects_stale_generation() {
        let mut es = make_syntax();
        es.on_edit(&[]); // generation → 1
        let started = es.current_generation(); // 1
        es.on_edit(&[]); // generation → 2 (newer edit)

        // started=1 is stale vs live generation=2 → must return false, leave cache unchanged.
        let applied = es.degrade_if_current(started);
        assert!(!applied, "stale generation must be rejected");
    }

    /// `degrade_if_current` with the current generation must return `true` and clear the cache.
    #[test]
    fn degrade_if_current_accepts_current_generation() {
        let mut es = make_syntax();
        // Install a tree so degrade has something to clear.
        es.on_edit(&[]);
        let started = es.current_generation(); // 1
        let src = "fn main() {}";
        let tree = parse_snippet(src);
        let snap = Buffer::new(src).snapshot();
        let _ = es.install_if_current(tree, started, &snap, 0..snap.len_bytes());
        assert!(es.cache().is_some(), "precondition: cache populated");

        // Degrade at the current generation — must succeed and clear the cache.
        let applied = es.degrade_if_current(started);
        assert!(applied, "current generation must be accepted");
        assert!(es.cache().is_none(), "degrade must clear the cache");
    }

    /// A second (newer) edit supersedes a pending install: generation N+1 vs started=N → rejected.
    #[test]
    fn install_if_current_supersedes_when_newer_edit_arrives() {
        let mut es = make_syntax();
        es.on_edit(&[]); // generation → 1 (parse started here)
        let started = es.current_generation(); // 1
        es.on_edit(&[]); // generation → 2 (newer edit arrives while parse was in flight)

        let src = "fn main() {}";
        let tree = parse_snippet(src);
        let snap = Buffer::new(src).snapshot();

        // The parse started at generation 1 but the live generation is now 2 → must be rejected.
        let installed = es.install_if_current(tree, started, &snap, 0..snap.len_bytes());
        assert!(
            !installed,
            "a superseded parse (started=1, live=2) must be discarded"
        );
        assert!(
            es.cache().is_none(),
            "cache must remain None for a superseded parse"
        );
    }

    #[test]
    fn digest_has_one_entry_per_line() {
        let snap = lini_text::Buffer::new("fn main() {}\nlet x = 1;\n").snapshot();
        let digest = LineColorDigest::from_snapshot_plain(&snap);
        assert_eq!(digest.line_count(), snap.len_lines());
    }
}
