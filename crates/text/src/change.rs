//! CodeMirror 6-style change sets: a sequence of sections describing a document edit, with
//! position mapping, composition, and inversion added in the next task.

use ropey::Rope;

/// One section of a change. Read in order, the sections transform the old document into the new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Section {
    /// Copy `n` bytes unchanged from old → new.
    Keep(usize),
    /// Insert this text into the new document (consumes no old bytes).
    Insert(String),
    /// Remove `n` bytes from the old document (produces no new bytes).
    Remove(usize),
}

/// A document change as an ordered list of sections.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChangeSet {
    sections: Vec<Section>,
}

impl ChangeSet {
    /// Build a change that replaces `old[range]` with `text` over a document of `old_len` bytes.
    pub fn replace(old_len: usize, range: std::ops::Range<usize>, text: &str) -> Self {
        let mut sections = Vec::new();
        if range.start > 0 {
            sections.push(Section::Keep(range.start));
        }
        if !text.is_empty() {
            sections.push(Section::Insert(text.to_string()));
        }
        if range.end > range.start {
            sections.push(Section::Remove(range.end - range.start));
        }
        if range.end < old_len {
            sections.push(Section::Keep(old_len - range.end));
        }
        Self { sections }
    }

    /// The old-document byte length this change spans.
    pub fn old_len(&self) -> usize {
        self.sections
            .iter()
            .map(|s| match s {
                Section::Keep(n) | Section::Remove(n) => *n,
                Section::Insert(_) => 0,
            })
            .sum()
    }

    /// The new-document byte length this change produces.
    pub fn new_len(&self) -> usize {
        self.sections
            .iter()
            .map(|s| match s {
                Section::Keep(n) => *n,
                Section::Insert(t) => t.len(),
                Section::Remove(_) => 0,
            })
            .sum()
    }

    /// Apply this change to a rope, producing the new rope.
    pub fn apply(&self, rope: &Rope) -> Rope {
        let src: String = rope.chunks().collect();
        let mut out = String::with_capacity(self.new_len());
        let mut old = 0usize;
        for sec in &self.sections {
            match sec {
                Section::Keep(n) => {
                    out.push_str(&src[old..old + n]);
                    old += n;
                }
                Section::Insert(t) => out.push_str(t),
                Section::Remove(n) => old += n,
            }
        }
        Rope::from_str(&out)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn apply_insert_delete_replace() {
        let r = Rope::from_str("hello world");
        let inserted: String = ChangeSet::replace(11, 0..0, "say ")
            .apply(&r)
            .chunks()
            .collect();
        assert_eq!(inserted, "say hello world");
        let replaced: String = ChangeSet::replace(11, 6..11, "there")
            .apply(&r)
            .chunks()
            .collect();
        assert_eq!(replaced, "hello there");
        let deleted: String = ChangeSet::replace(11, 5..11, "")
            .apply(&r)
            .chunks()
            .collect();
        assert_eq!(deleted, "hello");
    }

    #[test]
    fn lengths() {
        let c = ChangeSet::replace(11, 6..11, "there");
        assert_eq!(c.old_len(), 11);
        assert_eq!(c.new_len(), 6 + 5); // "hello " (6 bytes) + "there" (5 bytes)
    }
}
