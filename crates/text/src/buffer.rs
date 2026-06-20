//! The text buffer (rope) and its read-only snapshot. The single edit chokepoint and the single
//! unit-conversion site.

use ropey::Rope;

/// An editable text buffer backed by a rope.
pub struct Buffer {
    rope: Rope,
    version: u64,
}

impl std::str::FromStr for Buffer {
    type Err = std::convert::Infallible;

    /// Create a buffer from a string slice.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Ok(Self {
            rope: Rope::from_str(text),
            version: 0,
        })
    }
}

impl Buffer {
    /// Total length in bytes.
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Number of lines (a trailing newline yields a final empty line, per ropey semantics).
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// The whole buffer text as a `String`.
    pub fn text(&self) -> String {
        self.rope.chunks().collect::<String>()
    }

    /// The monotonic edit version.
    pub fn version(&self) -> u64 {
        self.version
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn reads_basics() {
        let b = "héllo\nworld".parse::<Buffer>().unwrap();
        assert_eq!(b.text(), "héllo\nworld");
        assert_eq!(b.len_bytes(), "héllo\nworld".len()); // é is 2 bytes
        assert_eq!(b.len_lines(), 2);
        assert_eq!(b.version(), 0);
    }
}
