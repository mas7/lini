//! Syntactic range expansion for smart-select (spec §3.5, CURSOR-E1).
//!
//! [`syntactic_expand`] walks the tree-sitter tree upward from the smallest node containing
//! `range` until it finds a node strictly larger than `range`, so each call to "expand selection"
//! grows to the next enclosing syntactic boundary.

use std::ops::Range;

/// The smallest tree-sitter node range strictly larger than `range` that fully contains it.
///
/// Starting from the deepest node that contains `[range.start, range.end)`, this walks up via
/// `node.parent()` until it finds a node whose byte span is strictly wider than `range` on at
/// least one side. Returns `None` when the tree has no such ancestor (i.e., `range` already
/// covers the whole document, or the tree is empty).
///
/// The returned range is `node.start_byte()..node.end_byte()` for the first ancestor that
/// satisfies: `nr.start <= range.start && nr.end >= range.end && (nr.start < range.start || nr.end > range.end)`.
pub fn syntactic_expand(tree: &tree_sitter::Tree, range: Range<usize>) -> Option<Range<usize>> {
    let mut node = tree
        .root_node()
        .descendant_for_byte_range(range.start, range.end)?;
    loop {
        let nr = node.start_byte()..node.end_byte();
        if nr.start <= range.start
            && nr.end >= range.end
            && (nr.start < range.start || nr.end > range.end)
        {
            return Some(nr);
        }
        node = node.parent()?;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn syntactic_expand_grows_to_containing_node() {
        let snap = lini_text::Buffer::new("fn main() { let x = 1; }").snapshot();
        let tree = crate::reparse(&snap, None, crate::LanguageId::Rust, &|| false).unwrap();
        // caret inside "x" (byte 16..17) expands to a strictly larger node
        let e = syntactic_expand(&tree, 16..17).unwrap();
        assert!(
            e.start <= 16 && e.end >= 17 && (e.start < 16 || e.end > 17),
            "expanded range {e:?} must strictly contain 16..17"
        );
        // expanding again grows further
        let e2 = syntactic_expand(&tree, e.clone()).unwrap();
        assert!(
            e2.start <= e.start && e2.end >= e.end && (e2.start < e.start || e2.end > e.end),
            "second expansion {e2:?} must strictly contain {e:?}"
        );
    }

    #[test]
    fn syntactic_expand_from_full_document_returns_none() {
        // A range that already covers the whole document should have no strictly-larger ancestor.
        let src = "fn f() {}";
        let snap = lini_text::Buffer::new(src).snapshot();
        let tree = crate::reparse(&snap, None, crate::LanguageId::Rust, &|| false).unwrap();
        let root = tree.root_node();
        let full = root.start_byte()..root.end_byte();
        // When the range equals the root node there is no strictly larger ancestor → None.
        assert!(
            syntactic_expand(&tree, full).is_none(),
            "expanding from the root must return None"
        );
    }

    #[test]
    fn syntactic_expand_from_collapsed_caret_expands() {
        // A collapsed caret (start == end) inside an expression should expand to cover the
        // immediately enclosing named node.
        let src = "fn main() { let x = 42; }";
        let snap = lini_text::Buffer::new(src).snapshot();
        let tree = crate::reparse(&snap, None, crate::LanguageId::Rust, &|| false).unwrap();
        // Byte 20..20 is a collapsed caret inside "42".
        let expanded = syntactic_expand(&tree, 20..20).unwrap();
        // Must cover at least byte 20 and be non-empty (or just larger than 20..20 on some side).
        assert!(
            expanded.start <= 20 && expanded.end >= 20,
            "expanded range {expanded:?} must contain byte 20"
        );
        assert!(
            expanded.start < 20 || expanded.end > 20,
            "expansion of a collapsed caret must produce a non-collapsed range"
        );
    }
}
