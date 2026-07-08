//! `link` — per-row detection of clickable links (URLs) in buffer text (spec §3.5).
//!
//! Pure and dependency-free (the `text` crate pulls in no crates), so link detection is a hand
//! rolled scan rather than a regex: find a scheme prefix (`http://`, `https://`, `file:`), then
//! consume up to the next ASCII whitespace, trimming trailing punctuation that is unlikely to be
//! part of the target.

use std::ops::Range;

/// A detected link: its buffer-absolute byte range and the target string to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Buffer-absolute byte range of the link text.
    pub range: Range<usize>,
    /// The target (URL) to open.
    pub target: String,
}

/// The recognized URL scheme prefixes.
const SCHEMES: &[&str] = &["https://", "http://", "file:"];

/// Trailing characters trimmed from a detected link (common sentence punctuation that is rarely
/// part of the URL itself).
fn is_trailing_punct(b: u8) -> bool {
    matches!(
        b,
        b'.' | b',' | b';' | b':' | b')' | b']' | b'}' | b'"' | b'\'' | b'>' | b'!' | b'?'
    )
}

/// Scan `row_text` for links; `line_start` is the buffer byte offset of the row's first byte so
/// the returned ranges are buffer-absolute. Overlapping/adjacent schemes are scanned left to right.
pub fn links_in_row(row_text: &str, line_start: usize) -> Vec<Link> {
    let bytes = row_text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        // Does a scheme start at `i`? Match on the byte slice (not `row_text[i..]`, which would
        // panic when `i` is mid-UTF-8-character); schemes are ASCII so a match implies `i` is a
        // char boundary, keeping the later `row_text[i..end]` slice valid.
        let scheme = SCHEMES
            .iter()
            .find(|s| bytes[i..].starts_with(s.as_bytes()))
            .copied();
        if let Some(s) = scheme {
            // Consume until ASCII whitespace.
            let mut end = i;
            while end < bytes.len() && !bytes[end].is_ascii_whitespace() {
                end += 1;
            }
            // Trim trailing punctuation, but never back past the scheme.
            while end > i + s.len() && is_trailing_punct(bytes[end - 1]) {
                end -= 1;
            }
            // Accept only if there is a target after the scheme (a bare "http://" is not a link).
            if end > i + s.len() {
                out.push(Link {
                    range: (line_start + i)..(line_start + end),
                    target: row_text[i..end].to_string(),
                });
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    out
}

/// The target of the link whose range contains `byte`, if any (buffer-absolute `byte`). Used by
/// the editor's cmd-click hit-test.
pub fn link_at(links: &[Link], byte: usize) -> Option<&str> {
    links
        .iter()
        .find(|l| l.range.start <= byte && byte < l.range.end)
        .map(|l| l.target.as_str())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn detects_url_with_buffer_absolute_range() {
        let links = links_in_row("see https://example.com now", 100);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target, "https://example.com");
        assert_eq!(links[0].range, 104..123, "range offset by line_start=100");
    }

    #[test]
    fn no_link_is_empty() {
        assert!(links_in_row("plain text", 0).is_empty());
    }

    #[test]
    fn trims_trailing_sentence_punctuation() {
        let links = links_in_row("go to https://a.io.", 0);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target, "https://a.io", "trailing '.' trimmed");
    }

    #[test]
    fn detects_multiple_links() {
        let links = links_in_row("http://a.com and https://b.org", 0);
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].target, "http://a.com");
        assert_eq!(links[1].target, "https://b.org");
    }

    #[test]
    fn multibyte_text_does_not_panic() {
        // Multibyte chars before/after the URL must not cause a mid-char slice panic.
        assert!(links_in_row("日本語 テキスト", 0).is_empty());
        let links = links_in_row("你好 https://例え.jp 世界", 0);
        assert_eq!(links.len(), 1);
        assert!(links[0].target.starts_with("https://"));
    }

    #[test]
    fn link_at_finds_target_within_range() {
        let links = links_in_row("x https://q.io", 0);
        assert_eq!(link_at(&links, 5), Some("https://q.io")); // inside the URL
        assert_eq!(link_at(&links, 0), None); // on 'x'
    }
}
