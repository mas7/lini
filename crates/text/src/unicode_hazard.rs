//! `unicode_hazard` — flag invisible / bidi-control / confusable characters per row (spec §3.6).
//!
//! Pure, dependency-free classification. The editor turns each [`Hazard`] into a background
//! decoration so hidden or spoofable characters become visible. Ranges are buffer-absolute
//! (the caller passes the row's start byte offset).

use std::ops::Range;

/// Why a character is flagged as a hazard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HazardKind {
    /// A zero-width, invisible, or format character (e.g. ZWSP, ZWNJ, BOM).
    Invisible,
    /// A bidirectional-control character (e.g. RLO/LRO/PDI) — used in "Trojan Source" attacks.
    Bidi,
    /// A confusable / ambiguous character that looks like a common ASCII letter
    /// (e.g. Cyrillic `а` vs Latin `a`).
    Ambiguous,
}

/// A flagged character: its buffer-absolute byte range and why it was flagged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hazard {
    /// Buffer-absolute byte range of the flagged character.
    pub range: Range<usize>,
    /// Why the character was flagged.
    pub kind: HazardKind,
}

/// Classify a single `char` as a hazard, or `None` if it is benign.
///
/// Ordinary printable ASCII and common whitespace (`' '`, `'\t'`, `'\n'`, `'\r'`) are never
/// flagged. Bidi controls take precedence over the generic invisible/format bucket.
fn classify(c: char) -> Option<HazardKind> {
    match c {
        // Bidi controls (explicit embeddings/overrides + isolates + implicit marks).
        '\u{202A}'..='\u{202E}'
        | '\u{2066}'..='\u{2069}'
        | '\u{200E}'
        | '\u{200F}'
        | '\u{061C}' => Some(HazardKind::Bidi),
        // Zero-width / joiners / BOM.
        '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}' => {
            Some(HazardKind::Invisible)
        }
        // A representative confusables set (Cyrillic/Greek lookalikes of ASCII letters).
        '\u{0430}' | '\u{0435}' | '\u{043E}' | '\u{0440}' | '\u{0441}' | '\u{0445}'
        | '\u{0391}' | '\u{0392}' | '\u{0395}' | '\u{039F}' => Some(HazardKind::Ambiguous),
        // Other invisible format characters (general category Cf) not caught above.
        c if is_format_char(c) => Some(HazardKind::Invisible),
        _ => None,
    }
}

/// Whether `c` is an "other, format" (Cf) character we treat as invisible. Covers the common
/// ranges without pulling in a Unicode-data dependency (the `text` crate has no external deps).
fn is_format_char(c: char) -> bool {
    matches!(c as u32,
        0x00AD                    // soft hyphen
        | 0x180E                  // Mongolian vowel separator
        | 0x2061..=0x2064         // invisible math operators
        | 0xFFF9..=0xFFFB         // interlinear annotation
    )
}

/// Scan `row_text` and return every hazardous character as a buffer-absolute [`Hazard`].
///
/// `row_start` is the byte offset of the row's first character in the buffer, so each returned
/// range is `row_start + <char byte offset within the row>`.
pub fn hazards_in_row(row_text: &str, row_start: usize) -> Vec<Hazard> {
    row_text
        .char_indices()
        .filter_map(|(i, c)| {
            classify(c).map(|kind| Hazard {
                range: (row_start + i)..(row_start + i + c.len_utf8()),
                kind,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn flags_zero_width_and_bidi() {
        // "a\u{200B}b\u{202E}c" — ZWSP (invisible) + RLO (bidi).
        let hz = hazards_in_row("a\u{200B}b\u{202E}c", 10);
        assert!(hz.iter().any(|h| h.kind == HazardKind::Invisible));
        assert!(hz.iter().any(|h| h.kind == HazardKind::Bidi));
        assert!(hz.iter().all(|h| h.range.start >= 10));
    }

    #[test]
    fn plain_ascii_has_no_hazards() {
        assert!(hazards_in_row("hello world", 0).is_empty());
    }

    #[test]
    fn ranges_are_buffer_absolute_and_char_sized() {
        // The ZWSP is 3 bytes in UTF-8; 'a' is 1 byte, so the hazard covers bytes 101..104.
        let hz = hazards_in_row("a\u{200B}", 100);
        assert_eq!(hz.len(), 1);
        assert_eq!(hz[0].range, 101..104);
    }

    #[test]
    fn cyrillic_lookalike_is_ambiguous() {
        // "pа" — the second char is Cyrillic а (U+0430), a confusable for Latin a.
        let hz = hazards_in_row("p\u{0430}", 0);
        assert_eq!(hz.len(), 1);
        assert_eq!(hz[0].kind, HazardKind::Ambiguous);
    }
}
