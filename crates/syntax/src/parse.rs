//! Per-buffer incremental tree-sitter parsing against `Snapshot`s.
//!
//! Filled in tasks 8–9.

use lini_text::Snapshot;
use tree_sitter::Tree;

use crate::LanguageId;

/// The per-buffer syntax state: an incrementally-maintained tree-sitter `Tree` for one language.
#[derive(Debug)]
pub struct Syntax {
    tree: Tree,
    language: LanguageId,
    parsed_version: u64,
}

impl Syntax {
    /// The current parsed tree.
    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// The language this syntax state tracks.
    pub fn language(&self) -> LanguageId {
        self.language
    }

    /// The buffer version at which this tree was last fully parsed.
    pub fn parsed_version(&self) -> u64 {
        self.parsed_version
    }

    /// Apply an `InputEdit` to the tree, invalidating the affected ranges.
    pub fn edit(&mut self, edit: &tree_sitter::InputEdit) {
        self.tree.edit(edit);
    }

    /// Replace the tree with a freshly parsed one and record the buffer version.
    pub fn set_tree(&mut self, tree: Tree, version: u64) {
        self.tree = tree;
        self.parsed_version = version;
    }
}

/// Parse or re-parse `text` against `lang`, optionally starting from an `old` edited tree.
///
/// Returns `None` if the `cancelled` callback returns `true` before parsing completes.
/// This function is pure and `Send`-safe: it takes an immutable `Snapshot` and has no side-effects.
pub fn reparse(
    _text: &Snapshot,
    _old: Option<&Tree>,
    _lang: LanguageId,
    _cancelled: &dyn Fn() -> bool,
) -> Option<Tree> {
    // Populated in tasks 8–9.
    None
}
