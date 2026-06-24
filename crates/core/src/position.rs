//! Shared position vocabulary: dependency-free value types used across Lini.

/// A row/column position. `col` is a **byte** offset within the line (tree-sitter–compatible).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Point {
    /// Zero-based line index.
    pub row: usize,
    /// Zero-based byte column within the line.
    pub col: usize,
}

/// Tie-break direction for anchors and grapheme/boundary queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bias {
    /// Stick to the left / earlier position.
    Left,
    /// Stick to the right / later position.
    Right,
}

/// A byte offset into a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ByteOffset(pub usize);

/// A Unicode-scalar (char) offset into a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CharOffset(pub usize);

/// A UTF-16 code-unit offset into a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Utf16Offset(pub usize);

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn point_orders_by_row_then_col() {
        assert!(Point { row: 0, col: 5 } < Point { row: 1, col: 0 });
        assert!(Point { row: 1, col: 1 } > Point { row: 1, col: 0 });
    }

    #[test]
    fn offsets_are_comparable() {
        assert!(ByteOffset(2) > ByteOffset(1));
        assert_eq!(CharOffset(3), CharOffset(3));
    }

    #[test]
    fn position_types_are_hashable() {
        use std::collections::HashSet;
        let mut set: HashSet<Point> = HashSet::new();
        set.insert(Point { row: 0, col: 0 });
        set.insert(Point { row: 0, col: 0 }); // duplicate
        assert_eq!(set.len(), 1);

        let mut bo: HashSet<ByteOffset> = HashSet::new();
        bo.insert(ByteOffset(42));
        assert!(bo.contains(&ByteOffset(42)));

        let mut co: HashSet<CharOffset> = HashSet::new();
        co.insert(CharOffset(7));
        assert!(co.contains(&CharOffset(7)));

        let mut uo: HashSet<Utf16Offset> = HashSet::new();
        uo.insert(Utf16Offset(3));
        assert!(uo.contains(&Utf16Offset(3)));
    }

    #[test]
    fn bias_is_hashable() {
        use std::collections::HashSet;
        let mut set: HashSet<Bias> = HashSet::new();
        set.insert(Bias::Left);
        set.insert(Bias::Right);
        set.insert(Bias::Left); // duplicate
        assert_eq!(set.len(), 2);
    }
}
