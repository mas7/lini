//! Incremental, off-thread tree-sitter parsing on `Snapshot`s (spec §5). `reparse` is pure and
//! `Send`: the editor spawns it on the background executor and supersedes by version.

use crate::language::{grammar, LanguageId};
use lini_text::Snapshot;
use std::ops::ControlFlow;

/// Per-buffer parse state: the current tree, its language, and the buffer version it was parsed at.
pub struct Syntax {
    tree: Option<tree_sitter::Tree>,
    language: LanguageId,
    parsed_version: u64,
}

impl Syntax {
    /// A fresh parse state for `language` (no tree yet → the editor renders plain until the first
    /// parse lands).
    pub fn new(language: LanguageId) -> Self {
        Self {
            tree: None,
            language,
            parsed_version: 0,
        }
    }

    /// The current tree, if any.
    pub fn tree(&self) -> Option<&tree_sitter::Tree> {
        self.tree.as_ref()
    }

    /// This state's language.
    pub fn language(&self) -> LanguageId {
        self.language
    }

    /// The version the current tree was parsed at.
    pub fn parsed_version(&self) -> u64 {
        self.parsed_version
    }

    /// Interpolate the current tree across an edit (cheap, UI-thread; keeps stale tokens roughly
    /// positioned). No-op if there is no tree yet.
    pub fn edit(&mut self, edit: &tree_sitter::InputEdit) {
        if let Some(tree) = self.tree.as_mut() {
            tree.edit(edit);
        }
    }

    /// Install a freshly parsed tree at `version` (called on the UI thread when a background reparse
    /// completes and is still current).
    pub fn set_tree(&mut self, tree: tree_sitter::Tree, version: u64) {
        self.tree = Some(tree);
        self.parsed_version = version;
    }

    /// Drop the current tree so the next `reparse` is a full parse. Used when an edit's `ChangeSet`
    /// is unavailable (undo/redo), where reusing the stale tree as `old_tree` would be incorrect.
    pub fn clear_tree(&mut self) {
        self.tree = None;
    }
}

/// Reparse `text` (a `Snapshot`), reusing `old_tree` for subtree sharing. Feeds the rope
/// chunk-by-chunk via `Snapshot::chunk_at_byte` (no whole-document `String`). `cancelled` is checked
/// via the `ParseOptions` progress callback; when it returns `true` the parse aborts and this
/// returns `None`. Pure and `Send` — the editor spawns it off-thread (spec §5, §10).
pub fn reparse(
    text: &Snapshot,
    old_tree: Option<&tree_sitter::Tree>,
    language: LanguageId,
    cancelled: &dyn Fn() -> bool,
) -> Option<tree_sitter::Tree> {
    let (lang, _query) = grammar(language);
    let mut parser = tree_sitter::Parser::new();
    // A grammar pinned ABI-compatible never fails set_language; on the impossible error we abort the
    // parse (return None) rather than unwrap (AGENTS.md error rule).
    if parser.set_language(&lang).is_err() {
        return None;
    }
    let mut read_callback = |byte: usize, _pos: tree_sitter::Point| -> &[u8] {
        if byte >= text.len_bytes() {
            return &[]; // EOF
        }
        let (chunk, start) = text.chunk_at_byte(byte);
        &chunk.as_bytes()[byte - start..]
    };
    // progress_callback takes &'a mut F, so the closure must be a named binding first.
    let mut progress = |_state: &tree_sitter::ParseState| -> ControlFlow<()> {
        if cancelled() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let options = tree_sitter::ParseOptions::default().progress_callback(&mut progress);
    parser.parse_with_options(&mut read_callback, old_tree, Some(options))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::input_edit_from_change;
    use crate::LanguageId;
    use lini_text::{Buffer, Origin, Transaction};

    fn snap(src: &str) -> lini_text::Snapshot {
        Buffer::new(src).snapshot()
    }

    // ── Syntax state-machine unit tests ──────────────────────────────────────
    // These exercise every method of `Syntax` directly in this headless test
    // binary (lini-syntax), satisfying the ≥90% headless coverage mandate.
    // They were absent before (parse.rs was 58%/46% line/function covered).

    #[test]
    fn syntax_new_initial_state() {
        let s = Syntax::new(LanguageId::Rust);
        assert!(s.tree().is_none(), "new Syntax must have no tree");
        assert_eq!(
            s.language(),
            LanguageId::Rust,
            "language must match constructor arg"
        );
        assert_eq!(s.parsed_version(), 0, "parsed_version must start at 0");
    }

    #[test]
    fn syntax_edit_without_tree_is_noop() {
        // edit() when no tree is installed must not panic and tree stays None.
        let mut s = Syntax::new(LanguageId::Rust);
        let dummy_edit = tree_sitter::InputEdit {
            start_byte: 0,
            old_end_byte: 0,
            new_end_byte: 3,
            start_position: tree_sitter::Point { row: 0, column: 0 },
            old_end_position: tree_sitter::Point { row: 0, column: 0 },
            new_end_position: tree_sitter::Point { row: 0, column: 3 },
        };
        s.edit(&dummy_edit); // must not panic
        assert!(
            s.tree().is_none(),
            "tree must stay None after edit with no tree installed"
        );
    }

    #[test]
    fn syntax_set_tree_installs_tree_and_version() {
        let src = "fn main() {}";
        let text = snap(src);
        let tree = reparse(&text, None, LanguageId::Rust, &|| false).expect("parse");
        let mut s = Syntax::new(LanguageId::Rust);
        s.set_tree(tree, 42);
        assert!(s.tree().is_some(), "tree() must be Some after set_tree");
        assert_eq!(
            s.parsed_version(),
            42,
            "parsed_version must be the supplied version"
        );
    }

    #[test]
    fn syntax_edit_after_set_tree_mutates_tree_without_panic() {
        // Install a tree then apply an edit — tree-sitter interpolates it in place.
        let src = "fn main() {}";
        let mut buf = Buffer::new(src);
        let before = buf.snapshot();
        let tree = reparse(&before, None, LanguageId::Rust, &|| false).expect("parse");

        let tx = Transaction::edit(buf.len_bytes(), 12..12, " ", Origin::Type).unwrap();
        let change = buf.apply(tx).unwrap();
        let after = buf.snapshot();

        let edits = input_edit_from_change(&change, &before, &after);
        assert!(!edits.is_empty(), "expected at least one InputEdit");

        let mut s = Syntax::new(LanguageId::Rust);
        s.set_tree(tree, 1);
        for e in &edits {
            s.edit(e); // must not panic; tree stays Some
        }
        assert!(s.tree().is_some(), "tree must remain Some after edit");
    }

    #[test]
    fn syntax_clear_tree_resets_to_none() {
        let src = "fn f() {}";
        let text = snap(src);
        let tree = reparse(&text, None, LanguageId::Rust, &|| false).expect("parse");
        let mut s = Syntax::new(LanguageId::Rust);
        s.set_tree(tree, 7);
        assert!(s.tree().is_some());
        s.clear_tree();
        assert!(s.tree().is_none(), "tree() must be None after clear_tree");
    }

    #[test]
    fn syntax_clear_tree_does_not_reset_parsed_version() {
        // The clear_tree() implementation only nils the tree field; parsed_version is unchanged.
        // This test asserts the actual behaviour so any future change is caught explicitly.
        let src = "fn f() {}";
        let text = snap(src);
        let tree = reparse(&text, None, LanguageId::Rust, &|| false).expect("parse");
        let mut s = Syntax::new(LanguageId::Rust);
        s.set_tree(tree, 99);
        s.clear_tree();
        assert_eq!(
            s.parsed_version(),
            99,
            "clear_tree does not reset parsed_version — it only nils the tree"
        );
    }

    #[test]
    fn syntax_full_state_transition_sequence() {
        // new → set_tree(v1) → clear_tree → set_tree(v2): verify each step.
        let src = "fn a() {} fn b() {}";
        let text = snap(src);
        let tree1 = reparse(&text, None, LanguageId::Rust, &|| false).expect("parse v1");
        let tree2 = reparse(&text, None, LanguageId::Rust, &|| false).expect("parse v2");

        let mut s = Syntax::new(LanguageId::Rust);
        // Step 1: fresh state
        assert!(s.tree().is_none());
        assert_eq!(s.parsed_version(), 0);

        // Step 2: install first tree
        s.set_tree(tree1, 1);
        assert!(s.tree().is_some());
        assert_eq!(s.parsed_version(), 1);

        // Step 3: clear to force a full reparse next cycle
        s.clear_tree();
        assert!(s.tree().is_none());

        // Step 4: install a new tree after full reparse
        s.set_tree(tree2, 2);
        assert!(s.tree().is_some());
        assert_eq!(s.parsed_version(), 2);
    }

    // ── reparse() unit tests ──────────────────────────────────────────────────

    #[test]
    fn parses_a_rust_snippet() {
        let s = snap("fn main() { let x = 1; }");
        let tree = reparse(&s, None, LanguageId::Rust, &|| false).expect("parse");
        assert_eq!(tree.root_node().kind(), "source_file");
    }

    #[test]
    fn always_cancelled_reparse_returns_none() {
        // Source must be large enough that tree-sitter invokes the progress callback at least
        // once before completing (tiny inputs can finish before the first progress check).
        let big = "fn main() {\n".to_string() + &"    let _ = 1;\n".repeat(400) + "}\n";
        let s = snap(&big);
        assert!(reparse(&s, None, LanguageId::Rust, &|| true).is_none());
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]
        #[test]
        fn incremental_reparse_equals_full_reparse(
            insert in "[a-z0-9 (){};=\n]{0,8}", at in 0usize..35, del_len in 0usize..6
        ) {
            let src = "fn main() { let x = 1; let y = 2; }";
            let mut b = Buffer::new(src);
            let before = b.snapshot();
            let full_old = reparse(&before, None, LanguageId::Rust, &|| false).unwrap();

            // A real edit of one of three kinds: insert (start==end, insert non-empty), delete
            // (start<end, insert empty), or replace (start<end, insert non-empty). The src is ASCII,
            // so every byte offset is a char boundary. Skip only the trivial no-op (proves nothing).
            let start = at.min(b.len_bytes());
            let end = (start + del_len).min(b.len_bytes());
            proptest::prop_assume!(!(start == end && insert.is_empty()));
            let tx = Transaction::edit(b.len_bytes(), start..end, &insert, Origin::Type).unwrap();
            let change = b.apply(tx).unwrap();
            let after = b.snapshot();

            // Incremental: edit the old tree, then parse with Some(old).
            let mut incremental_old = full_old.clone();
            for e in input_edit_from_change(&change, &before, &after) {
                incremental_old.edit(&e);
            }
            let incremental = reparse(&after, Some(&incremental_old), LanguageId::Rust, &|| false).unwrap();
            // Full: parse the new text from scratch.
            let full = reparse(&after, None, LanguageId::Rust, &|| false).unwrap();

            proptest::prop_assert_eq!(
                incremental.root_node().to_sexp(),
                full.root_node().to_sexp()
            );
        }
    }
}
